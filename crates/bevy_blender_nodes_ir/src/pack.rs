//! Compact binary mesh pack format (`BBNDPK02`) supporting standard PBR vertex streams,
//! arbitrary named custom vertex attributes, and named morph targets (shape keys).

use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use thiserror::Error;

/// Eight-byte magic header identifying a `bevy_blender_nodes` v2 binary mesh pack.
pub const PACK_MAGIC: &[u8; 8] = b"BBNDPK02";

/// Errors returned when reading or writing `.bbn.json` files and `BBNDPK02` binary mesh packs.
#[derive(Debug, Error)]
pub enum IrIoError {
    /// Filesystem I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization failure.
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    /// The project was exported using an incompatible schema.
    #[error("unsupported project schema {0}; re-export the Blender asset with the schema {expected} exporter", expected = crate::BLENDER_NODES_IR_VERSION)]
    UnsupportedSchema(u32),
    /// Corrupt or unrecognized binary mesh pack header or payload length.
    #[error("invalid binary mesh pack header or corrupt stream")]
    InvalidPackFormat,
}

/// Element arity of a [`PackedVertexAttribute`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttributeFormatIr {
    /// One `f32` per vertex.
    Float32 = 1,
    /// Two `f32`s per vertex.
    Float32x2 = 2,
    /// Three `f32`s per vertex.
    Float32x3 = 3,
    /// Four `f32`s per vertex.
    Float32x4 = 4,
}

impl AttributeFormatIr {
    /// Number of `f32` scalars per vertex (`1..=4`).
    pub const fn components(self) -> usize {
        match self {
            Self::Float32 => 1,
            Self::Float32x2 => 2,
            Self::Float32x3 => 3,
            Self::Float32x4 => 4,
        }
    }

    const fn from_tag(tag: u32) -> Result<Self, IrIoError> {
        match tag {
            1 => Ok(Self::Float32),
            2 => Ok(Self::Float32x2),
            3 => Ok(Self::Float32x3),
            4 => Ok(Self::Float32x4),
            _ => Err(IrIoError::InvalidPackFormat),
        }
    }
}

/// Generic named per-vertex float attribute stored inside a [`PackedMesh`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackedVertexAttribute {
    /// Attribute name as authored in Blender (or synthesized by static AO baking).
    pub name: String,
    /// Per-vertex component count (`Float32`..`Float32x4`).
    pub format: AttributeFormatIr,
    /// Contiguous `f32` buffer of length `vertex_count * format.components()`.
    pub data: Vec<f32>,
}

/// Named morph target (Blender shape key delta) stored inside a [`PackedMesh`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackedMorphTarget {
    /// Shape key name as authored in Blender (`key_blocks[name]`).
    pub name: String,
    /// Per-vertex authoring Z-up position displacement `target - basis` in meters.
    pub position_deltas: Vec<[f32; 3]>,
}

/// Triangulated static mesh stored in a `BBNDPK02` binary sidecar pack.
///
/// Vertex positions, normals, tangents, and morph deltas are stored in **Blender authoring Z-up
/// meters** and converted once into Bevy Y-up space when uploaded to `Assets<Mesh>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackedMesh {
    /// Deduplicated mesh identifier referenced by `PrototypePartIr::mesh_id`.
    pub mesh_id: u32,
    /// Blender mesh datablock name.
    pub name: String,
    /// Authoring Z-up vertex positions in meters.
    pub positions: Vec<[f32; 3]>,
    /// Authoring Z-up unit corner normals.
    pub normals: Vec<[f32; 3]>,
    /// Primary UV0 coordinates in Blender bottom-up UV convention.
    pub uv0: Vec<[f32; 2]>,
    /// Authoring Z-up MikkTSpace tangents `[tx, ty, tz, sign]`.
    pub tangents: Vec<[f32; 4]>,
    /// Optional linear RGBA vertex color stream.
    pub colors: Option<Vec<[f32; 4]>>,
    /// Arbitrary named custom vertex attributes.
    pub custom_attributes: Vec<PackedVertexAttribute>,
    /// Named shape-key morph targets.
    pub morph_targets: Vec<PackedMorphTarget>,
    /// Triangle index buffer (`3 * triangle_count` indices).
    pub indices: Vec<u32>,
}

impl PackedMesh {
    /// Returns the number of deduplicated vertices in this mesh.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Returns the number of triangles (`indices.len() / 3`) in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Writes `meshes` to `path` in the compact little-endian `BBNDPK02` binary format.
///
/// # Errors
///
/// Returns [`IrIoError::Io`] if creating or writing `path` fails.
pub fn save_mesh_pack(path: &Path, meshes: &[PackedMesh]) -> Result<(), IrIoError> {
    let mut f = std::io::BufWriter::new(fs::File::create(path)?);
    f.write_all(PACK_MAGIC)?;
    f.write_all(&(meshes.len() as u32).to_le_bytes())?;
    for m in meshes {
        f.write_all(&m.mesh_id.to_le_bytes())?;
        write_str(&mut f, &m.name)?;
        let vcount = m.positions.len() as u32;
        let icount = m.indices.len() as u32;
        let has_colors = u32::from(m.colors.is_some());
        f.write_all(&vcount.to_le_bytes())?;
        f.write_all(&icount.to_le_bytes())?;
        f.write_all(&has_colors.to_le_bytes())?;
        f.write_all(&(m.custom_attributes.len() as u32).to_le_bytes())?;
        f.write_all(&(m.morph_targets.len() as u32).to_le_bytes())?;

        f.write_all(bytemuck::cast_slice(&m.positions))?;
        f.write_all(bytemuck::cast_slice(&m.normals))?;
        f.write_all(bytemuck::cast_slice(&m.uv0))?;
        f.write_all(bytemuck::cast_slice(&m.tangents))?;
        if let Some(cols) = &m.colors {
            f.write_all(bytemuck::cast_slice(cols))?;
        }
        for attr in &m.custom_attributes {
            write_str(&mut f, &attr.name)?;
            f.write_all(&(attr.format as u32).to_le_bytes())?;
            f.write_all(bytemuck::cast_slice(&attr.data))?;
        }
        for morph in &m.morph_targets {
            write_str(&mut f, &morph.name)?;
            f.write_all(bytemuck::cast_slice(&morph.position_deltas))?;
        }
        f.write_all(bytemuck::cast_slice(&m.indices))?;
    }
    f.flush()?;
    Ok(())
}

/// Reads all [`PackedMesh`] entries from a `BBNDPK02` binary mesh pack at `path`.
///
/// # Errors
///
/// Returns [`IrIoError::Io`] if `path` cannot be read, or [`IrIoError::InvalidPackFormat`]
/// if the magic header or stream lengths are invalid.
pub fn load_mesh_pack(path: &Path) -> Result<Vec<PackedMesh>, IrIoError> {
    decode_mesh_pack(&fs::read(path)?)
}

/// Decodes a binary mesh pack from a plugin's embedded bytes.
///
/// # Errors
///
/// Returns an error when the header, stream sizes or encoded attribute types are invalid.
pub fn decode_mesh_pack(bytes: &[u8]) -> Result<Vec<PackedMesh>, IrIoError> {
    let mut cur = bytes;
    let mut magic = [0u8; 8];
    cur.read_exact(&mut magic)
        .map_err(|_| IrIoError::InvalidPackFormat)?;
    if &magic != PACK_MAGIC {
        return Err(IrIoError::InvalidPackFormat);
    }
    let count = read_u32(&mut cur)? as usize;
    // Each mesh starts with at least seven u32 header fields, including its name length.
    if count > cur.len() / 28 {
        return Err(IrIoError::InvalidPackFormat);
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let mesh_id = read_u32(&mut cur)?;
        let name = read_str(&mut cur)?;
        let vcount = read_u32(&mut cur)? as usize;
        let icount = read_u32(&mut cur)? as usize;
        let has_colors = read_u32(&mut cur)? != 0;
        let attr_count = read_u32(&mut cur)? as usize;
        let morph_count = read_u32(&mut cur)? as usize;

        let positions = read_pod_vec::<[f32; 3]>(&mut cur, vcount)?;
        let normals = read_pod_vec::<[f32; 3]>(&mut cur, vcount)?;
        let uv0 = read_pod_vec::<[f32; 2]>(&mut cur, vcount)?;
        let tangents = read_pod_vec::<[f32; 4]>(&mut cur, vcount)?;
        let colors = if has_colors {
            Some(read_pod_vec::<[f32; 4]>(&mut cur, vcount)?)
        } else {
            None
        };
        if attr_count > cur.len() / 8 {
            return Err(IrIoError::InvalidPackFormat);
        }
        let mut custom_attributes = Vec::with_capacity(attr_count);
        for _ in 0..attr_count {
            let aname = read_str(&mut cur)?;
            let fmt = AttributeFormatIr::from_tag(read_u32(&mut cur)?)?;
            let floats = vcount
                .checked_mul(fmt.components())
                .ok_or(IrIoError::InvalidPackFormat)?;
            let data = read_pod_vec::<f32>(&mut cur, floats)?;
            custom_attributes.push(PackedVertexAttribute {
                name: aname,
                format: fmt,
                data,
            });
        }
        if morph_count > cur.len() / 4 {
            return Err(IrIoError::InvalidPackFormat);
        }
        let mut morph_targets = Vec::with_capacity(morph_count);
        for _ in 0..morph_count {
            let mname = read_str(&mut cur)?;
            let position_deltas = read_pod_vec::<[f32; 3]>(&mut cur, vcount)?;
            morph_targets.push(PackedMorphTarget {
                name: mname,
                position_deltas,
            });
        }
        let indices = read_pod_vec::<u32>(&mut cur, icount)?;
        if !icount.is_multiple_of(3) || indices.iter().any(|&i| i as usize >= vcount) {
            return Err(IrIoError::InvalidPackFormat);
        }
        out.push(PackedMesh {
            mesh_id,
            name,
            positions,
            normals,
            uv0,
            tangents,
            colors,
            custom_attributes,
            morph_targets,
            indices,
        });
    }
    Ok(out)
}

fn write_str(w: &mut impl Write, s: &str) -> Result<(), IrIoError> {
    let b = s.as_bytes();
    w.write_all(&(b.len() as u32).to_le_bytes())?;
    w.write_all(b)?;
    Ok(())
}

fn read_u32(cur: &mut &[u8]) -> Result<u32, IrIoError> {
    let mut buf = [0u8; 4];
    cur.read_exact(&mut buf)
        .map_err(|_| IrIoError::InvalidPackFormat)?;
    Ok(u32::from_le_bytes(buf))
}

fn read_str(cur: &mut &[u8]) -> Result<String, IrIoError> {
    let len = read_u32(cur)? as usize;
    if cur.len() < len {
        return Err(IrIoError::InvalidPackFormat);
    }
    let mut buf = vec![0u8; len];
    cur.read_exact(&mut buf)
        .map_err(|_| IrIoError::InvalidPackFormat)?;
    String::from_utf8(buf).map_err(|_| IrIoError::InvalidPackFormat)
}

fn read_pod_vec<T: bytemuck::Pod>(cur: &mut &[u8], count: usize) -> Result<Vec<T>, IrIoError> {
    let byte_len = count
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(IrIoError::InvalidPackFormat)?;
    if cur.len() < byte_len {
        return Err(IrIoError::InvalidPackFormat);
    }
    let mut out = vec![T::zeroed(); count];
    cur.read_exact(bytemuck::cast_slice_mut(&mut out))
        .map_err(|_| IrIoError::InvalidPackFormat)?;
    Ok(out)
}
