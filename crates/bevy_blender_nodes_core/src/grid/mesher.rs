//! Isosurface extraction, ported from `OpenVDB` 13 `tools/VolumeToMesh.h` (Apache-2.0,
//! Copyright Contributors to the `OpenVDB` Project).
//!
//! The stage order and every traversal order follow the original, so vertex and face order
//! match the meshes Blender produces.

mod cells;
mod intersect;
mod merge;
mod points;
mod polygons;
mod relax;
mod tables;

use super::tree::Tree;
use bevy_math::{DMat4, IVec3, Vec3};

/// Polygons extracted from a scalar grid, with `OpenVDB` winding.
#[derive(Debug, Clone, Default)]
pub struct Surface {
    /// Object-space points.
    pub points: Vec<Vec3>,
    /// Triangles, only produced with adaptivity.
    pub triangles: Vec<[u32; 3]>,
    /// Quads.
    pub quads: Vec<[u32; 4]>,
}

/// Input of one extraction.
pub(super) struct Field<'a> {
    pub(super) tree: &'a Tree<f32>,
    pub(super) transform: DMat4,
    pub(super) isovalue: f32,
    /// Grids other than level sets face the opposite way.
    pub(super) invert: bool,
}

impl Field<'_> {
    pub(super) fn inside(&self, c: IVec3) -> bool {
        self.tree.value(c) < self.isovalue
    }

    /// Normalized central-difference gradient, flipped to agree with the face normals.
    pub(super) fn gradient_direction(&self, c: IVec3) -> Vec3 {
        let diff = |axis: IVec3| (self.tree.value(c + axis) - self.tree.value(c - axis)) * 0.5;
        let dir = normalize(Vec3::new(diff(IVec3::X), diff(IVec3::Y), diff(IVec3::Z)));
        if self.invert { -dir } else { dir }
    }
}

/// `OpenVDB` normalization, which leaves near-zero vectors unchanged.
pub(super) fn normalize(v: Vec3) -> Vec3 {
    let length = v.length();
    if length.abs() > 1.0e-7 {
        v * (1.0 / length)
    } else {
        v
    }
}

/// Extracts the `isovalue` surface of `tree`.
#[must_use]
pub fn extract(
    tree: &Tree<f32>,
    transform: DMat4,
    level_set: bool,
    isovalue: f32,
    adaptivity: f32,
) -> Surface {
    let field = Field {
        tree,
        transform,
        isovalue,
        invert: !level_set,
    };
    let mask = intersect::intersecting_cells(&field);
    let mut cells = cells::classify(&field, &mask);
    let adaptive = adaptivity > 1.0e-7;
    if adaptive {
        merge::merge_regions(&field, &mut cells, adaptivity);
    }
    let points = points::compute_points(&field, &mut cells);
    let mut surface = Surface {
        points,
        ..Surface::default()
    };
    let pools = polygons::construct(&field, &cells, adaptive);
    let mut pools = pools;
    if adaptive {
        relax::relax_disoriented(&field, &mut surface.points, &pools);
    }
    for pool in &mut pools {
        surface.quads.append(&mut pool.quads);
        surface.triangles.append(&mut pool.triangles);
    }
    surface
}
