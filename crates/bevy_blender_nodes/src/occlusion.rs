//! Directional ambient visibility for one assembled procedural asset.
//!
//! The corner bake already includes each prototype's own triangles. Trace only against
//! other placed parts, in world units, then multiply the two visibility estimates.
//! Four probe values fit in a Bevy mesh tag without duplicating meshes or materials.

mod hierarchy;
#[cfg(test)]
mod tests;

use crate::{EvaluatedMeshSource, EvaluatedPartInstance, ExtraVertexAttrSpec, VertexAttrSource};
use anyhow::Context;
use bevy::{
    camera::visibility::Visibility,
    mesh::{Mesh, VertexAttributeValues},
    shape::{Aabb3d, BoundingVolume},
    tasks::{ComputeTaskPool, ParallelSliceMut},
};
use bevy_blender_nodes_core::blender_dir_to_bevy;
use bevy_blender_nodes_ir::{AttributeFormatIr, DirectionalOcclusion};
use bevy_math::{Affine3A, Mat3A, Quat, Vec3, Vec3A};
use hierarchy::{Hierarchy, Ray};
use std::collections::BTreeMap;

type Triangle = [Vec3A; 3];

fn triangle_bounds([a, b, c]: &Triangle) -> Aabb3d {
    Aabb3d::from_min_max(a.min(*b).min(*c), a.max(*b).max(*c))
}

// Two-sided Möller–Trumbore. Accept either winding, including mirrored instances.
fn intersects(ray: &Ray, &[a, b, c]: &Triangle) -> bool {
    let edge1 = b - a;
    let edge2 = c - a;
    let p = ray.direction.cross(edge2);
    let inverse = edge1.dot(p).recip();
    let delta = ray.origin - a;
    let u = delta.dot(p) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = delta.cross(edge1);
    let v = ray.direction.dot(q) * inverse;
    let t = edge2.dot(q) * inverse;
    v >= 0.0 && u + v <= 1.0 && t > 1e-5 && t <= 1.0
}

fn triangles(mesh: &Mesh) -> Hierarchy<Triangle> {
    // Both mesh converters retain indexed triangle lists in the main world.
    // Losing access to their vertices would make every receiver appear exposed.
    let faces = mesh
        .triangles()
        .unwrap_or_else(|err| panic!("cannot read generated mesh for ambient occlusion: {err}"))
        .map(|t| t.vertices.map(Vec3A::from))
        .collect();
    Hierarchy::new(faces, triangle_bounds, 8)
}

// Divide the two longest local axes into quadrants. Sample the center of the
// vertices in each quadrant so curved and tilted surfaces follow the prototype.
// The spare Y/Z components of the scalar bake hold bilinear probe coordinates.
fn probes(mesh: &mut Mesh, bounds: Aabb3d, spec: &ExtraVertexAttrSpec) -> [Vec3A; 4] {
    let mut span = bounds.max - bounds.min;
    let u = span.max_position();
    span[u] = -1.;
    let v = span.max_position();
    let size = (bounds.max - bounds.min).max(Vec3A::splat(f32::MIN_POSITIVE));
    let mut sums = [Vec3A::ZERO; 4];
    let mut counts = [0u32; 4];
    let vertices = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(VertexAttributeValues::as_float3)
        .unwrap_or_else(|| unreachable!("triangle positions were validated above"));
    let coords: Vec<_> = vertices
        .iter()
        .map(|&position| {
            let p = Vec3A::from(position);
            let unit = (p - bounds.min) / size;
            let cell = usize::from(unit[u] >= 0.5) + 2 * usize::from(unit[v] >= 0.5);
            counts[cell] += 1;
            sums[cell] += p;
            [u, v].map(|i| (2.0 * unit[i] - 0.5).clamp(0.0, 1.0))
        })
        .collect();
    let Some(VertexAttributeValues::Float32x3(values)) = mesh.attribute_mut(spec.attribute) else {
        panic!("generated visibility probes require a Float32x3 ambient occlusion attribute");
    };
    for (attr, [u, v]) in values.iter_mut().zip(coords) {
        attr[1] = u;
        attr[2] = v;
    }
    std::array::from_fn(|i| {
        if counts[i] == 0 {
            bounds.center()
        } else {
            sums[i] / counts[i] as f32
        }
    })
}

// Cosine-weighted Fibonacci hemisphere, oriented in Blender world coordinates.
fn hemisphere(query: DirectionalOcclusion, count: u32) -> Vec<Vec3A> {
    let rotation = Quat::from_rotation_arc(Vec3::Z, Vec3::from_array(query.direction));
    let golden_angle = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    (0..count)
        .map(|i| {
            let radius_sq = (i as f32 + 0.5) / count as f32;
            let (s, c) = (i as f32 * golden_angle).sin_cos();
            let local = Vec3::new(
                radius_sq.sqrt() * c,
                radius_sq.sqrt() * s,
                (1.0 - radius_sq).sqrt(),
            );
            Vec3A::from(blender_dir_to_bevy(rotation * local)) * query.distance
        })
        .collect()
}

/// Use the same deterministic ray sets for all instances of a material.
struct Sampling {
    small: Vec<Vec3A>,
    large: Vec<Vec3A>,
    cell_area: f32,
}

impl Sampling {
    fn new(query: DirectionalOcclusion) -> Self {
        // A probe averages a whole patch. Supersample large patches to avoid
        // spreading low-sample noise over a large part of the surface.
        let count = query.samples.clamp(64, 128);
        Self {
            small: hemisphere(query, query.samples.clamp(8, 128)),
            large: hemisphere(query, count),
            cell_area: query.distance.powi(2) / count as f32,
        }
    }

    fn rays(&self, points: [Vec3A; 4]) -> &[Vec3A] {
        let area = 4.0
            * (points[1] - points[0])
                .cross(points[2] - points[0])
                .length();
        if area < self.cell_area {
            &self.small
        } else {
            &self.large
        }
    }
}

struct Prototype {
    geometry: Hierarchy<Triangle>,
    probes: [Vec3A; 4],
}

struct Instance<'a> {
    slot: usize,
    bounds: Aabb3d,
    local_from_world: Affine3A,
    geometry: &'a Hierarchy<Triangle>,
}

impl Instance<'_> {
    fn blocks(&self, ray: &Ray) -> bool {
        let local = self.local_from_world;
        let local_ray = Ray::new(
            local.transform_point3a(ray.origin),
            local.transform_vector3a(ray.direction),
        );
        self.geometry
            .any_hit(&local_ray, |t| intersects(&local_ray, t))
    }
}

#[derive(Clone, Copy)]
struct Receiver<'a> {
    points: [Vec3A; 4],
    rays: &'a [Vec3A],
}

impl Receiver<'_> {
    fn tag(self, slot: usize, scene: &Hierarchy<Instance<'_>>) -> u32 {
        u32::from_le_bytes(self.points.map(|point| {
            let blocked = self
                .rays
                .iter()
                .filter(|&&direction| {
                    let ray = Ray::new(point, direction);
                    scene.any_hit(&ray, |i| i.slot != slot && i.blocks(&ray))
                })
                .count();
            (255.0 * blocked as f32 / self.rays.len() as f32).round() as u8
        }))
    }
}

pub(crate) struct OcclusionData {
    prototypes: BTreeMap<u32, Prototype>,
    queries: Vec<Option<Sampling>>,
    attribute: ExtraVertexAttrSpec,
}

impl OcclusionData {
    pub(crate) fn new(
        materials: &[Option<DirectionalOcclusion>],
        attrs: &[ExtraVertexAttrSpec],
    ) -> anyhow::Result<Option<Self>> {
        if !materials.iter().any(Option::is_some) {
            return Ok(None);
        }
        let attribute = *attrs
            .iter()
            .find(|spec| {
                spec.source == VertexAttrSource::CustomAttribute("_bbn_baked_ao")
                    && spec.format == AttributeFormatIr::Float32x3
            })
            .context("directional occlusion requires a Float32x3 _bbn_baked_ao attribute")?;
        let queries = materials
            .iter()
            .map(|query| query.map(Sampling::new))
            .collect();
        Ok(Some(Self {
            prototypes: BTreeMap::new(),
            queries,
            attribute,
        }))
    }

    pub(crate) fn prepare(&mut self, id: u32, mesh: &mut Mesh) {
        let geometry = triangles(mesh);
        if let Some(bounds) = geometry.bounds() {
            let probes = probes(mesh, bounds, &self.attribute);
            self.prototypes.insert(id, Prototype { geometry, probes });
        }
    }

    pub(crate) fn tags<'a>(
        &self,
        parts: &[EvaluatedPartInstance],
        root: Mat3A,
        procedural_meshes: impl Iterator<Item = Option<&'a Mesh>>,
    ) -> Vec<u32> {
        let generated: Vec<_> = procedural_meshes.map(|m| m.map(triangles)).collect();
        // Translation cancels between siblings. Keep rotation, shear and scaling so
        // direction and distance are evaluated in the authored world space.
        let world_from_root = Affine3A {
            matrix3: root,
            translation: Vec3A::ZERO,
        };
        let mut receivers = vec![None; parts.len()];
        let mut instances = Vec::new();
        for (slot, part) in parts.iter().enumerate() {
            if part.visibility == Visibility::Hidden {
                continue;
            }
            let world = world_from_root * part.transform.compute_affine();
            if world.matrix3.determinant() == 0.0 || !world.is_finite() {
                continue;
            }
            let geometry = match part.mesh_source {
                EvaluatedMeshSource::PackedMesh(id) => {
                    let Some(proto) = self.prototypes.get(&id) else {
                        continue;
                    };
                    if let Some(Some(sampling)) = self.queries.get(part.material_index as usize) {
                        let points = proto.probes.map(|p| world.transform_point3a(p));
                        receivers[slot] = Some(Receiver {
                            points,
                            rays: sampling.rays(points),
                        });
                    }
                    &proto.geometry
                }
                EvaluatedMeshSource::ProceduralMesh(i) => {
                    let Some(Some(mesh)) = generated.get(i) else {
                        continue;
                    };
                    mesh
                }
            };
            if let Some(local) = geometry.bounds() {
                let bounds = Aabb3d::new(
                    world.transform_point3a(local.center()),
                    world.matrix3.abs() * local.half_size(),
                );
                instances.push(Instance {
                    slot,
                    bounds,
                    local_from_world: world.inverse(),
                    geometry,
                });
            }
        }
        let scene = Hierarchy::new(instances, |i| i.bounds, 1);
        let mut tags = vec![0; parts.len()];
        let fill = |offset: usize, chunk: &mut [u32]| {
            for (slot, tag) in (offset..).zip(chunk) {
                if let Some(receiver) = receivers[slot] {
                    *tag = receiver.tag(slot, &scene);
                }
            }
        };
        if let Some(pool) =
            ComputeTaskPool::try_get().filter(|p| p.thread_num() > 1 && parts.len() > 8)
        {
            let batch = parts.len().div_ceil(pool.thread_num() * 4);
            tags.par_chunk_map_mut(pool, batch, |i, chunk| fill(i * batch, chunk));
        } else {
            fill(0, &mut tags);
        }
        tags
    }
}
