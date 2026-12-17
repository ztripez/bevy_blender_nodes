//! File importers backing the Geometry Nodes `Import CSV/Text/OBJ/PLY/STL` nodes.
//!
//! Every importer reads the file eagerly and returns plain [`GeoData`] in Blender's authoring
//! (Z-up) space. Paths starting with `//` are relative to the directory of the `.blend` file.

use crate::domain::{AttrColumn, GeoData, PointTable};
use crate::primitives::{complete_edges, recompute_vertex_normals};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Resolves a Blender file path: `//relative` paths are joined to `blend_dir`.
#[must_use]
pub fn resolve_path(path: &str, blend_dir: &str) -> PathBuf {
    path.strip_prefix("//").map_or_else(
        || PathBuf::from(path),
        |rest| Path::new(blend_dir).join(rest),
    )
}

/// Reads `path` as text (`GeometryNodeImportText`); unreadable files produce an empty string.
#[must_use]
pub fn import_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// CSV
// ---------------------------------------------------------------------------

fn split_csv_line(line: &str, delimiter: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.is_empty() {
            quoted = true;
        } else if c == delimiter {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// Parses CSV text into a point cloud: one point per data row, one attribute per column.
///
/// A column is an `Int` attribute when every value is an integer and a `Float` attribute
/// otherwise. When `x`, `y` and `z` columns exist they also set the point positions.
#[must_use]
pub fn parse_csv(text: &str, delimiter: char) -> GeoData {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    let Some(header_line) = lines.find(|l| !l.is_empty()) else {
        return GeoData::default();
    };
    let header = split_csv_line(header_line, delimiter);
    let rows: Vec<Vec<String>> = lines
        .filter(|l| !l.is_empty())
        .map(|l| split_csv_line(l, delimiter))
        .collect();
    let n = rows.len();
    let mut pt = PointTable {
        is_point_cloud: true,
        positions: vec![Vec3::ZERO; n],
        normals: vec![Vec3::Z; n],
        radii: vec![0.05; n],
        ..PointTable::default()
    };
    let mut float_cols: BTreeMap<String, Vec<f32>> = BTreeMap::new();
    for (c, name) in header.iter().enumerate() {
        let field = |r: &Vec<String>| r.get(c).map_or("", |s| s.trim()).to_string();
        let raw: Vec<String> = rows.iter().map(field).collect();
        let ints: Option<Vec<i32>> = raw.iter().map(|s| s.parse::<i32>().ok()).collect();
        let col = if let Some(values) = ints {
            AttrColumn::Int(values)
        } else {
            let values: Vec<f32> = raw
                .iter()
                .map(|s| s.parse::<f32>().unwrap_or(0.0))
                .collect();
            float_cols.insert(name.clone(), values.clone());
            AttrColumn::Float(values)
        };
        if let AttrColumn::Int(v) = &col {
            float_cols.insert(name.clone(), v.iter().map(|&i| i as f32).collect());
        }
        pt.attributes
            .insert((AttrDomainIr::Point, name.clone()), col);
    }
    if let (Some(x), Some(y), Some(z)) = (
        float_cols.get("x"),
        float_cols.get("y"),
        float_cols.get("z"),
    ) {
        for i in 0..n {
            pt.positions[i] = Vec3::new(x[i], y[i], z[i]);
        }
    }
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

/// Imports a CSV file; unreadable files and invalid delimiters yield empty geometry.
#[must_use]
pub fn import_csv(path: &Path, delimiter: &str) -> GeoData {
    let mut chars = delimiter.chars();
    let (Some(d), None) = (chars.next(), chars.next()) else {
        return GeoData::default();
    };
    if matches!(d, '\n' | '\r' | '"' | '\\') {
        return GeoData::default();
    }
    std::fs::read_to_string(path).map_or_else(|_| GeoData::default(), |t| parse_csv(&t, d))
}

// ---------------------------------------------------------------------------
// Shared mesh assembly
// ---------------------------------------------------------------------------

/// Raw polygon mesh read from a file before it becomes a [`GeoData`].
#[derive(Debug, Clone, Default)]
pub struct RawMesh {
    /// Vertex positions.
    pub positions: Vec<Vec3>,
    /// Face corner offsets (`faces + 1` entries).
    pub face_offsets: Vec<u32>,
    /// Vertex index per corner.
    pub face_corners: Vec<u32>,
    /// UV coordinate per corner (empty when the file has none).
    pub corner_uvs: Vec<[f32; 2]>,
    /// Material index per face (empty means all zero).
    pub face_materials: Vec<u16>,
    /// Per-face smooth flag (empty means flat shading).
    pub face_smooth: Vec<bool>,
}

impl RawMesh {
    /// Converts the raw mesh into Blender-compatible [`GeoData`].
    #[must_use]
    pub fn into_geo(self) -> GeoData {
        let faces = self.face_offsets.len().saturating_sub(1);
        let mut pt = PointTable {
            normals: vec![Vec3::Z; self.positions.len()],
            positions: self.positions,
            face_offsets: self.face_offsets,
            face_corners: self.face_corners,
            corner_uvs: self.corner_uvs,
            face_materials: self.face_materials,
            face_smooth: self.face_smooth,
            ..PointTable::default()
        };
        pt.face_materials.resize(faces, 0);
        pt.face_smooth.resize(faces, false);
        complete_edges(&mut pt);
        recompute_vertex_normals(&mut pt);
        GeoData {
            points: pt,
            ..GeoData::default()
        }
    }
}

// ---------------------------------------------------------------------------
// STL
// ---------------------------------------------------------------------------

fn f32_at(b: &[u8], o: usize) -> f32 {
    b.get(o..o + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0.0, f32::from_le_bytes)
}

fn parse_stl_triangles(bytes: &[u8]) -> Vec<[Vec3; 3]> {
    let binary_len = bytes
        .get(80..84)
        .and_then(|s| s.try_into().ok())
        .map_or(0usize, |s| {
            usize::try_from(u32::from_le_bytes(s)).unwrap_or(0) * 50 + 84
        });
    let looks_ascii = bytes.starts_with(b"solid") && binary_len != bytes.len();
    if looks_ascii {
        let text = String::from_utf8_lossy(bytes);
        let mut verts = Vec::new();
        let mut tris = Vec::new();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("vertex") {
                let c: Vec<f32> = it.filter_map(|t| t.parse().ok()).collect();
                if c.len() == 3 {
                    verts.push(Vec3::new(c[0], c[1], c[2]));
                }
                if verts.len() == 3 {
                    tris.push([verts[0], verts[1], verts[2]]);
                    verts.clear();
                }
            }
        }
        return tris;
    }
    let count = (bytes.len().saturating_sub(84)) / 50;
    (0..count)
        .map(|t| {
            let base = 84 + t * 50 + 12;
            let v = |k: usize| {
                Vec3::new(
                    f32_at(bytes, base + k * 12),
                    f32_at(bytes, base + k * 12 + 4),
                    f32_at(bytes, base + k * 12 + 8),
                )
            };
            [v(0), v(1), v(2)]
        })
        .collect()
}

/// Parses an STL (binary or ASCII) file, merging vertices with identical coordinates.
#[must_use]
pub fn parse_stl(bytes: &[u8]) -> RawMesh {
    let tris = parse_stl_triangles(bytes);
    let mut mesh = RawMesh::default();
    let mut lookup: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    mesh.face_offsets.push(0);
    for tri in tris {
        let mut idx = [0u32; 3];
        for (k, p) in tri.iter().enumerate() {
            let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
            idx[k] = *lookup.entry(key).or_insert_with(|| {
                mesh.positions.push(*p);
                u32::try_from(mesh.positions.len() - 1).unwrap_or(u32::MAX)
            });
        }
        if idx[0] == idx[1] || idx[1] == idx[2] || idx[0] == idx[2] {
            continue;
        }
        mesh.face_corners.extend_from_slice(&idx);
        mesh.face_offsets
            .push(u32::try_from(mesh.face_corners.len()).unwrap_or(u32::MAX));
    }
    mesh
}

/// Imports an STL file.
#[must_use]
pub fn import_stl(path: &Path) -> GeoData {
    std::fs::read(path).map_or_else(|_| GeoData::default(), |b| parse_stl(&b).into_geo())
}

// ---------------------------------------------------------------------------
// PLY
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlyFormat {
    Ascii,
    Little,
    Big,
}

#[derive(Debug, Clone)]
struct PlyProperty {
    name: String,
    ty: String,
    list_count: Option<String>,
}

#[derive(Debug, Clone)]
struct PlyElement {
    name: String,
    count: usize,
    props: Vec<PlyProperty>,
}

struct PlyReader<'a> {
    bytes: &'a [u8],
    pos: usize,
    format: PlyFormat,
    tokens: std::vec::IntoIter<String>,
}

impl PlyReader<'_> {
    fn scalar(&mut self, ty: &str) -> f64 {
        if self.format == PlyFormat::Ascii {
            return self
                .tokens
                .next()
                .and_then(|t| t.parse().ok())
                .unwrap_or(0.0);
        }
        let size = match ty {
            "char" | "int8" | "uchar" | "uint8" => 1,
            "short" | "int16" | "ushort" | "uint16" => 2,
            "double" | "float64" => 8,
            _ => 4,
        };
        let Some(raw) = self.bytes.get(self.pos..self.pos + size) else {
            return 0.0;
        };
        self.pos += size;
        let mut buf = [0u8; 8];
        buf[..size].copy_from_slice(raw);
        if self.format == PlyFormat::Big {
            buf[..size].reverse();
        }
        match ty {
            "char" | "int8" => f64::from(i8::from_le_bytes([buf[0]])),
            "uchar" | "uint8" => f64::from(buf[0]),
            "short" | "int16" => f64::from(i16::from_le_bytes([buf[0], buf[1]])),
            "ushort" | "uint16" => f64::from(u16::from_le_bytes([buf[0], buf[1]])),
            "int" | "int32" => f64::from(i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            "uint" | "uint32" => f64::from(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            "double" | "float64" => f64::from_le_bytes(buf),
            _ => f64::from(f32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
        }
    }
}

fn parse_ply_header(bytes: &[u8]) -> Option<(PlyFormat, Vec<PlyElement>, usize)> {
    let marker = b"end_header";
    let at = bytes.windows(marker.len()).position(|w| w == marker)?;
    let mut end = at + marker.len();
    while end < bytes.len() && bytes[end] != b'\n' {
        end += 1;
    }
    end += 1;
    let header = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut format = PlyFormat::Ascii;
    let mut elements: Vec<PlyElement> = Vec::new();
    for line in header.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts.as_slice() {
            ["format", f, ..] => {
                format = match *f {
                    "binary_little_endian" => PlyFormat::Little,
                    "binary_big_endian" => PlyFormat::Big,
                    _ => PlyFormat::Ascii,
                };
            }
            ["element", name, count] => elements.push(PlyElement {
                name: (*name).to_string(),
                count: count.parse().unwrap_or(0),
                props: Vec::new(),
            }),
            ["property", "list", count_ty, item_ty, name] => {
                if let Some(e) = elements.last_mut() {
                    e.props.push(PlyProperty {
                        name: (*name).to_string(),
                        ty: (*item_ty).to_string(),
                        list_count: Some((*count_ty).to_string()),
                    });
                }
            }
            ["property", ty, name] => {
                if let Some(e) = elements.last_mut() {
                    e.props.push(PlyProperty {
                        name: (*name).to_string(),
                        ty: (*ty).to_string(),
                        list_count: None,
                    });
                }
            }
            _ => {}
        }
    }
    Some((format, elements, end))
}

/// Parses a PLY file (ASCII or binary) into a polygon mesh with per-corner UVs.
#[must_use]
pub fn parse_ply(bytes: &[u8]) -> RawMesh {
    let Some((format, elements, body)) = parse_ply_header(bytes) else {
        return RawMesh::default();
    };
    let tokens: Vec<String> = if format == PlyFormat::Ascii {
        String::from_utf8_lossy(&bytes[body.min(bytes.len())..])
            .split_whitespace()
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    let mut reader = PlyReader {
        bytes,
        pos: body,
        format,
        tokens: tokens.into_iter(),
    };
    let mut positions = Vec::new();
    let mut vertex_uv: Vec<[f32; 2]> = Vec::new();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    for el in &elements {
        for _ in 0..el.count {
            let mut vals: BTreeMap<&str, f64> = BTreeMap::new();
            let mut list: Option<Vec<u32>> = None;
            for p in &el.props {
                if let Some(ct) = &p.list_count {
                    let n = reader.scalar(ct) as usize;
                    let items: Vec<u32> = (0..n).map(|_| reader.scalar(&p.ty) as u32).collect();
                    if matches!(p.name.as_str(), "vertex_indices" | "vertex_index") {
                        list = Some(items);
                    }
                } else {
                    let v = reader.scalar(&p.ty);
                    vals.insert(p.name.as_str(), v);
                }
            }
            let g = |k: &str| vals.get(k).copied().unwrap_or(0.0) as f32;
            match el.name.as_str() {
                "vertex" => {
                    positions.push(Vec3::new(g("x"), g("y"), g("z")));
                    let (u, v) = if vals.contains_key("s") {
                        (g("s"), g("t"))
                    } else {
                        (g("u"), g("v"))
                    };
                    vertex_uv.push([u, v]);
                }
                "face" => {
                    if let Some(f) = list {
                        faces.push(f);
                    }
                }
                _ => {}
            }
        }
    }
    let has_uv = elements.iter().any(|e| {
        e.name == "vertex"
            && e.props
                .iter()
                .any(|p| matches!(p.name.as_str(), "s" | "u" | "texture_u"))
    });
    let mut mesh = RawMesh {
        positions,
        ..RawMesh::default()
    };
    mesh.face_offsets.push(0);
    for f in faces {
        if f.len() < 3 {
            continue;
        }
        for &c in &f {
            mesh.face_corners.push(c);
            if has_uv {
                mesh.corner_uvs
                    .push(vertex_uv.get(c as usize).copied().unwrap_or([0.0; 2]));
            }
        }
        mesh.face_offsets
            .push(u32::try_from(mesh.face_corners.len()).unwrap_or(u32::MAX));
    }
    mesh
}

/// Imports a PLY file.
#[must_use]
pub fn import_ply(path: &Path) -> GeoData {
    std::fs::read(path).map_or_else(|_| GeoData::default(), |b| parse_ply(&b).into_geo())
}

// ---------------------------------------------------------------------------
// OBJ
// ---------------------------------------------------------------------------

/// One `o` / `g` object parsed from an OBJ file.
#[derive(Debug, Clone, Default)]
pub struct ObjObject {
    /// Object name.
    pub name: String,
    /// The object's mesh (vertices re-indexed to the object).
    pub mesh: RawMesh,
}

fn obj_index(token: &str, len: usize) -> Option<usize> {
    let i: i64 = token.parse().ok()?;
    let len = i64::try_from(len).ok()?;
    let idx = if i < 0 { len + i } else { i - 1 };
    usize::try_from(idx)
        .ok()
        .filter(|&u| u < usize::try_from(len).unwrap_or(0))
}

#[derive(Default)]
struct ObjBuilder {
    mesh: RawMesh,
    remap: BTreeMap<usize, u32>,
}

impl ObjBuilder {
    fn vertex(&mut self, global: usize, positions: &[Vec3]) -> u32 {
        *self.remap.entry(global).or_insert_with(|| {
            self.mesh.positions.push(positions[global]);
            u32::try_from(self.mesh.positions.len() - 1).unwrap_or(u32::MAX)
        })
    }
}

/// Parses OBJ text into one mesh per `o` / `g` object. Faces are kept as n-gons.
#[must_use]
pub fn parse_obj(text: &str) -> Vec<ObjObject> {
    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut normals = 0usize;
    let mut objects: Vec<(String, ObjBuilder)> = Vec::new();
    let mut materials: BTreeMap<String, u16> = BTreeMap::new();
    let mut cur_mat = 0u16;
    let mut smooth = false;
    let start_object = |name: &str, objects: &mut Vec<(String, ObjBuilder)>| {
        let mut b = ObjBuilder::default();
        b.mesh.face_offsets.push(0);
        objects.push((name.to_string(), b));
    };
    for raw in text.lines() {
        let line = raw.trim();
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let c: Vec<f32> = it.filter_map(|t| t.parse().ok()).collect();
                if c.len() >= 3 {
                    positions.push(Vec3::new(c[0], c[1], c[2]));
                }
            }
            Some("vt") => {
                let c: Vec<f32> = it.filter_map(|t| t.parse().ok()).collect();
                uvs.push([
                    c.first().copied().unwrap_or(0.0),
                    c.get(1).copied().unwrap_or(0.0),
                ]);
            }
            Some("vn") => normals += 1,
            Some("o" | "g") => {
                let name = line
                    .split_once(char::is_whitespace)
                    .map_or("", |x| x.1.trim());
                start_object(name, &mut objects);
            }
            Some("s") => {
                smooth = !matches!(it.next(), Some("off" | "0") | None);
            }
            Some("usemtl") => {
                let name = it.next().unwrap_or("").to_string();
                let next = u16::try_from(materials.len()).unwrap_or(u16::MAX);
                cur_mat = *materials.entry(name).or_insert(next);
            }
            Some("f") => {
                if objects.is_empty() {
                    start_object("", &mut objects);
                }
                let b = &mut objects.last_mut().expect("object just created").1;
                let mut corners = Vec::new();
                let mut corner_uvs = Vec::new();
                for tok in it {
                    let mut parts = tok.split('/');
                    let Some(vi) = parts.next().and_then(|t| obj_index(t, positions.len())) else {
                        continue;
                    };
                    let ti = parts.next().and_then(|t| obj_index(t, uvs.len()));
                    corners.push(b.vertex(vi, &positions));
                    corner_uvs.push(ti.map_or([0.0; 2], |t| uvs[t]));
                }
                if corners.len() < 3 {
                    continue;
                }
                b.mesh.face_corners.extend(corners);
                if !uvs.is_empty() {
                    b.mesh.corner_uvs.extend(corner_uvs);
                }
                b.mesh
                    .face_offsets
                    .push(u32::try_from(b.mesh.face_corners.len()).unwrap_or(u32::MAX));
                b.mesh.face_materials.push(cur_mat);
                b.mesh.face_smooth.push(smooth || normals > 0 && smooth);
            }
            _ => {}
        }
    }
    objects
        .into_iter()
        .map(|(name, b)| ObjObject { name, mesh: b.mesh })
        .collect()
}

/// Imports an OBJ file as an instances geometry with one instance per object.
#[must_use]
pub fn import_obj(path: &Path) -> GeoData {
    let Ok(text) = std::fs::read_to_string(path) else {
        return GeoData::default();
    };
    let pieces: Vec<std::sync::Arc<GeoData>> = parse_obj(&text)
        .into_iter()
        .map(|o| std::sync::Arc::new(o.mesh.into_geo()))
        .collect();
    GeoData::geometry_to_instances(pieces)
}
