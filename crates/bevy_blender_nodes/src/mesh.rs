//! Conversion of `BBNDPK02` [`PackedMesh`] buffers and procedural [`TriangulatedMeshPart`]s
//! into Bevy `0.20.1` [`Mesh`] assets with uniform custom `@location(8..)` vertex attributes.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, Mesh, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    render::render_resource::{
        RenderPipelineDescriptor, SpecializedMeshPipelineError, VertexFormat,
    },
};
use bevy_blender_nodes_core::{TriangulatedMeshPart, blender_dir_to_bevy, blender_pos_to_bevy};
use bevy_blender_nodes_ir::{AttributeFormatIr, PackedMesh};
use bevy_math::Vec3;
use openpbr_core::expr::GENERATED_ATTRIBUTE;
use std::collections::BTreeMap;

/// Backing data source for a custom vertex attribute attached to a Bevy [`Mesh`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexAttrSource {
    /// Named custom mesh attribute (`PackedVertexAttribute::name` or procedural point/corner attribute).
    CustomAttribute(&'static str),
    /// Named shape-key morph target delta (`PackedMorphTarget::name`).
    MorphTarget(&'static str),
}

/// Descriptor binding a custom mesh attribute or shape-key morph delta to a fixed WGSL
/// `@location(N)` (`N >= 8`) and deterministic [`MeshVertexAttribute`].
#[derive(Debug, Clone, Copy)]
pub struct ExtraVertexAttrSpec {
    /// Bevy vertex attribute handle (`name`, unique `id`, and [`VertexFormat`]).
    pub attribute: MeshVertexAttribute,
    /// Fixed WGSL `@location(...)` index (`>= 8`).
    pub shader_location: u32,
    /// Scalar/vector arity (`Float32`..`Float32x4`).
    pub format: AttributeFormatIr,
    /// Attribute or morph-target lookup key.
    pub source: VertexAttrSource,
    /// `true` when `Float32x3` data represents an authoring Z-up direction/displacement that must
    /// be rotated into Bevy Y-up space via [`blender_dir_to_bevy`].
    pub convert_zup_vector: bool,
}

impl ExtraVertexAttrSpec {
    /// Constructs a [`MeshVertexAttribute`] matching `id` and `format`.
    pub const fn make_attribute(
        name: &'static str,
        id: u64,
        format: AttributeFormatIr,
    ) -> MeshVertexAttribute {
        let vf = match format {
            AttributeFormatIr::Float32 => VertexFormat::Float32,
            AttributeFormatIr::Float32x2 => VertexFormat::Float32x2,
            AttributeFormatIr::Float32x3 => VertexFormat::Float32x3,
            AttributeFormatIr::Float32x4 => VertexFormat::Float32x4,
        };
        MeshVertexAttribute::new(name, id, vf)
    }
}

/// Appends any present [`ExtraVertexAttrSpec`] attributes from `layout` into `descriptor`'s primary
/// vertex buffer layout during [`MaterialExtension::specialize`].
///
/// # Errors
///
/// Returns [`SpecializedMeshPipelineError`] if a declared attribute present in `layout` has an
/// incompatible vertex format.
pub fn specialize_extra_vertex_attributes<E: MaterialExtension>(
    _pipeline: &MaterialExtensionPipeline,
    descriptor: &mut RenderPipelineDescriptor,
    layout: &MeshVertexBufferLayoutRef,
    _key: MaterialExtensionKey<E>,
    specs: &[ExtraVertexAttrSpec],
) -> Result<(), SpecializedMeshPipelineError> {
    let mut locations = Vec::with_capacity(specs.len());
    for spec in specs {
        if layout.0.contains(spec.attribute) {
            locations.push(spec.attribute.at_shader_location(spec.shader_location));
        }
    }
    if !locations.is_empty() {
        let extra_layout = layout.0.get_layout(&locations)?;
        descriptor.vertex.buffers[0]
            .attributes
            .extend(extra_layout.attributes);
    }
    Ok(())
}

/// Converts a `BBNDPK02` [`PackedMesh`] (stored in authoring Z-up meters) into a Bevy `0.20.1`
/// Y-up [`Mesh`], populating all `extra_specs` (with zero-filled buffers when an individual part
/// omits an optional attribute or shape key).
pub fn packed_mesh_to_bevy_mesh(pm: &PackedMesh, extra_specs: &[ExtraVertexAttrSpec]) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    let vertex_count = pm.positions.len();
    let positions: Vec<[f32; 3]> = pm
        .positions
        .iter()
        .map(|&p| blender_pos_to_bevy(Vec3::from_array(p)).to_array())
        .collect();
    let normals: Vec<[f32; 3]> = pm
        .normals
        .iter()
        .map(|&n| {
            blender_dir_to_bevy(Vec3::from_array(n))
                .normalize_or_zero()
                .to_array()
        })
        .collect();

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);

    if pm.uv0.len() == vertex_count {
        let uvs: Vec<[f32; 2]> = pm.uv0.iter().map(|&[u, v]| [u, 1.0 - v]).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    } else {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0_f32, 0.0]; vertex_count]);
    }

    if pm.tangents.len() == vertex_count {
        let tangents: Vec<[f32; 4]> = pm
            .tangents
            .iter()
            .map(|&[tx, ty, tz, tw]| {
                let t = blender_dir_to_bevy(Vec3::new(tx, ty, tz)).normalize_or_zero();
                [t.x, t.y, t.z, tw]
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    }

    if let Some(colors) = &pm.colors
        && colors.len() == vertex_count
    {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors.clone());
    }

    for spec in extra_specs {
        insert_extra_attr_from_packed(&mut mesh, pm, spec, vertex_count);
    }

    mesh.insert_indices(Indices::U32(pm.indices.clone()));
    mesh
}

fn insert_extra_attr_from_packed(
    mesh: &mut Mesh,
    pm: &PackedMesh,
    spec: &ExtraVertexAttrSpec,
    vertex_count: usize,
) {
    match spec.source {
        VertexAttrSource::MorphTarget(target_name) => {
            let deltas: Vec<[f32; 3]> = pm
                .morph_targets
                .iter()
                .find(|m| m.name == target_name && m.position_deltas.len() == vertex_count)
                .map_or_else(
                    || vec![[0.0_f32; 3]; vertex_count],
                    |m| {
                        m.position_deltas
                            .iter()
                            .map(|&d| {
                                let v = Vec3::from_array(d);
                                if spec.convert_zup_vector {
                                    blender_dir_to_bevy(v).to_array()
                                } else {
                                    v.to_array()
                                }
                            })
                            .collect()
                    },
                );
            insert_vec3_as_format(mesh, spec, deltas);
        }
        VertexAttrSource::CustomAttribute(attr_name) => {
            if let Some(found) = pm.custom_attributes.iter().find(|a| a.name == attr_name) {
                insert_raw_packed_floats(mesh, spec, &found.data, found.format, vertex_count);
            } else if attr_name == GENERATED_ATTRIBUTE {
                insert_vec3_as_format(mesh, spec, blender_generated(&pm.positions));
            } else {
                insert_zero_attribute(mesh, spec, vertex_count);
            }
        }
    }
}

/// Converts a runtime-triangulated procedural [`TriangulatedMeshPart`] (already in
/// `CoordSpace::BevyYUp`) into a Bevy `0.20.1` [`Mesh`], populating all `extra_specs`.
///
/// Copies the buffers of `part`. Use [`triangulated_part_into_bevy_mesh`] when it is not needed
/// afterwards.
pub fn triangulated_part_to_bevy_mesh(
    part: &TriangulatedMeshPart,
    extra_specs: &[ExtraVertexAttrSpec],
) -> Mesh {
    let mut mesh = triangle_list();
    insert_extra_attributes(&mut mesh, part, extra_specs);
    let streams = TriangulatedMeshPart {
        material_index: part.material_index,
        positions: part.positions.clone(),
        normals: part.normals.clone(),
        uvs: part.uvs.clone(),
        tangents: part.tangents.clone(),
        custom_vec3_attrs: BTreeMap::new(),
        indices: part.indices.clone(),
    };
    insert_streams(&mut mesh, streams);
    mesh
}

/// As [`triangulated_part_to_bevy_mesh`], moving the buffers of `part` into the mesh.
pub fn triangulated_part_into_bevy_mesh(
    part: TriangulatedMeshPart,
    extra_specs: &[ExtraVertexAttrSpec],
) -> Mesh {
    let mut mesh = triangle_list();
    insert_extra_attributes(&mut mesh, &part, extra_specs);
    insert_streams(&mut mesh, part);
    mesh
}

fn triangle_list() -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
}

fn insert_streams(mesh: &mut Mesh, part: TriangulatedMeshPart) {
    let vertex_count = part.positions.len();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, part.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, part.normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, part.uvs);
    if part.tangents.len() == vertex_count {
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, part.tangents);
    }
    mesh.insert_indices(Indices::U32(part.indices));
}

fn insert_extra_attributes(
    mesh: &mut Mesh,
    part: &TriangulatedMeshPart,
    extra_specs: &[ExtraVertexAttrSpec],
) {
    let vertex_count = part.positions.len();
    for spec in extra_specs {
        match spec.source {
            VertexAttrSource::CustomAttribute(attr_name) => {
                if let Some(vals) = part.custom_vec3_attrs.get(attr_name)
                    && vals.len() == vertex_count
                {
                    let converted: Vec<[f32; 3]> = if spec.convert_zup_vector {
                        vals.iter()
                            .map(|&v| blender_dir_to_bevy(Vec3::from_array(v)).to_array())
                            .collect()
                    } else {
                        vals.clone()
                    };
                    insert_vec3_as_format(mesh, spec, converted);
                } else if attr_name == GENERATED_ATTRIBUTE {
                    let zup: Vec<[f32; 3]> =
                        part.positions.iter().map(|&[x, y, z]| [x, -z, y]).collect();
                    insert_vec3_as_format(mesh, spec, blender_generated(&zup));
                } else {
                    insert_zero_attribute(mesh, spec, vertex_count);
                }
            }
            VertexAttrSource::MorphTarget(_) => {
                insert_zero_attribute(mesh, spec, vertex_count);
            }
        }
    }
}

/// Blender's Generated coordinates for Z-up `positions`: the automatic texture space spans
/// the bounds, and Cycles maps it to `(P - location) / (2 * size) + 0.5`. An axis with no
/// extent gets size 1, as in `BKE_mesh_texspace_calc`, so it reads 0.5.
pub fn blender_generated(positions: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let (min, max) = positions.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), &p| (lo.min(Vec3::from(p)), hi.max(Vec3::from(p))),
    );
    if positions.is_empty() {
        return Vec::new();
    }
    let location = (min + max) * 0.5;
    let size = ((max - min) * 0.5)
        .to_array()
        .map(|s| if s == 0.0 { 1.0 } else { s.max(0.000_01) });
    let size = Vec3::from(size);
    positions
        .iter()
        .map(|&p| ((Vec3::from(p) - location) / (2.0 * size) + 0.5).to_array())
        .collect()
}

fn insert_zero_attribute(mesh: &mut Mesh, spec: &ExtraVertexAttrSpec, vertex_count: usize) {
    match spec.format {
        AttributeFormatIr::Float32 => {
            mesh.insert_attribute(spec.attribute, vec![0.0_f32; vertex_count]);
        }
        AttributeFormatIr::Float32x2 => {
            mesh.insert_attribute(spec.attribute, vec![[0.0_f32; 2]; vertex_count]);
        }
        AttributeFormatIr::Float32x3 => {
            mesh.insert_attribute(spec.attribute, vec![[0.0_f32; 3]; vertex_count]);
        }
        AttributeFormatIr::Float32x4 => {
            mesh.insert_attribute(spec.attribute, vec![[0.0_f32; 4]; vertex_count]);
        }
    }
}

fn insert_vec3_as_format(mesh: &mut Mesh, spec: &ExtraVertexAttrSpec, vecs: Vec<[f32; 3]>) {
    match spec.format {
        AttributeFormatIr::Float32 => {
            let out: Vec<f32> = vecs.iter().map(|v| v[0]).collect();
            mesh.insert_attribute(spec.attribute, out);
        }
        AttributeFormatIr::Float32x2 => {
            let out: Vec<[f32; 2]> = vecs.iter().map(|v| [v[0], v[1]]).collect();
            mesh.insert_attribute(spec.attribute, out);
        }
        AttributeFormatIr::Float32x3 => {
            mesh.insert_attribute(spec.attribute, vecs);
        }
        AttributeFormatIr::Float32x4 => {
            let out: Vec<[f32; 4]> = vecs.iter().map(|v| [v[0], v[1], v[2], 1.0]).collect();
            mesh.insert_attribute(spec.attribute, out);
        }
    }
}

fn insert_raw_packed_floats(
    mesh: &mut Mesh,
    spec: &ExtraVertexAttrSpec,
    data: &[f32],
    src_format: AttributeFormatIr,
    vertex_count: usize,
) {
    let stride = src_format.components();
    if data.len() != vertex_count * stride {
        insert_zero_attribute(mesh, spec, vertex_count);
        return;
    }
    let get_vec4 = |i: usize| -> [f32; 4] {
        let base = i * stride;
        let x = data[base];
        // Blender reads a float attribute as a gray color, so splat scalars.
        let y = match stride {
            1 => x,
            _ => data[base + 1],
        };
        let z = match stride {
            1 => x,
            2 => 0.0,
            _ => data[base + 2],
        };
        let w = if stride >= 4 { data[base + 3] } else { 1.0 };
        if spec.convert_zup_vector && stride >= 3 {
            let r = blender_dir_to_bevy(Vec3::new(x, y, z));
            [r.x, r.y, r.z, w]
        } else {
            [x, y, z, w]
        }
    };
    match spec.format {
        AttributeFormatIr::Float32 => {
            let out: Vec<f32> = (0..vertex_count).map(|i| get_vec4(i)[0]).collect();
            mesh.insert_attribute(spec.attribute, out);
        }
        AttributeFormatIr::Float32x2 => {
            let out: Vec<[f32; 2]> = (0..vertex_count)
                .map(|i| {
                    let v = get_vec4(i);
                    [v[0], v[1]]
                })
                .collect();
            mesh.insert_attribute(spec.attribute, out);
        }
        AttributeFormatIr::Float32x3 => {
            let out: Vec<[f32; 3]> = (0..vertex_count)
                .map(|i| {
                    let v = get_vec4(i);
                    [v[0], v[1], v[2]]
                })
                .collect();
            mesh.insert_attribute(spec.attribute, out);
        }
        AttributeFormatIr::Float32x4 => {
            let out: Vec<[f32; 4]> = (0..vertex_count).map(get_vec4).collect();
            mesh.insert_attribute(spec.attribute, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::blender_generated;

    #[test]
    fn generated_spans_the_bounds_and_flat_axes_read_half() {
        // A 4 x 2 plane at z = -1: X and Y map to [0, 1], the flat Z to 0.5 as in Blender.
        let got = blender_generated(&[[-2.0, 0.0, -1.0], [2.0, 2.0, -1.0], [0.0, 1.0, -1.0]]);
        assert_eq!(got, vec![[0.0, 0.0, 0.5], [1.0, 1.0, 0.5], [0.5, 0.5, 0.5]]);
        assert!(blender_generated(&[]).is_empty());
    }
}
