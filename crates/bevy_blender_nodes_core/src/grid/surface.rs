//! Volume to Mesh and Grid to Mesh.

use super::mesher::{Surface, extract};
use super::resample::resample;
use super::tree::Tree;
use super::{GridClass, GridStorage, VolumeGrid};
use crate::{GeoData, PointTable};
use bevy_math::{DMat4, Vec3};

/// Voxel resolution used by Volume to Mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VolumeResolution {
    /// The grid's own voxels.
    Grid,
    /// Approximate voxel count along the longest axis of the active bounds.
    Amount(f32),
    /// Object-space voxel size.
    Size(f32),
}

/// Scalar view of a grid; vector grids have no surface.
fn scalar_tree(data: &GridStorage) -> Option<std::borrow::Cow<'_, Tree<f32>>> {
    use std::borrow::Cow;
    match data {
        GridStorage::Float(tree) => Some(Cow::Borrowed(tree)),
        GridStorage::Int(tree) => Some(Cow::Owned(tree.map(|v| v as f32))),
        GridStorage::Bool(tree) => Some(Cow::Owned(tree.map(|v| f32::from(u8::from(v))))),
        GridStorage::Vec3(_) => None,
    }
}

/// Longest voxel edge of a grid transform.
fn voxel_size(transform: DMat4) -> f32 {
    let size = |axis: Vec3| transform.transform_vector3(axis.as_dvec3()).length() as f32;
    size(Vec3::X).max(size(Vec3::Y)).max(size(Vec3::Z))
}

/// Factor between the current and the requested voxel size, when the grid can be resampled.
fn resolution_factor(
    tree: &Tree<f32>,
    transform: DMat4,
    resolution: VolumeResolution,
) -> Option<f32> {
    let desired = match resolution {
        VolumeResolution::Grid => return None,
        VolumeResolution::Size(size) => size,
        VolumeResolution::Amount(amount) => {
            let (lo, hi) = tree.active_bounds()?;
            let (a, b) = (lo.as_dvec3(), hi.as_dvec3());
            let mut min = bevy_math::DVec3::MAX;
            let mut max = bevy_math::DVec3::MIN;
            for i in 0..8 {
                let pick = |bit: usize, a: f64, b: f64| if i & bit == 0 { a } else { b };
                let corner =
                    bevy_math::DVec3::new(pick(1, a.x, b.x), pick(2, a.y, b.y), pick(4, a.z, b.z));
                let p = transform.transform_point3(corner);
                min = min.min(p);
                max = max.max(p);
            }
            let extent = (max - min).max_element() as f32;
            (extent != 0.0).then_some(extent / amount)?
        }
    };
    Some(voxel_size(transform) / desired).filter(|f| f.is_finite() && *f > 0.0)
}

/// Appends the surface as faces, with the winding Blender uses.
fn append_surface(mesh: &mut PointTable, surface: &Surface) {
    let base = mesh.positions.len() as u32;
    mesh.positions.extend_from_slice(&surface.points);
    if mesh.face_offsets.is_empty() {
        mesh.face_offsets.push(0);
    }
    let faces = surface
        .triangles
        .iter()
        .map(<[u32; 3]>::as_slice)
        .chain(surface.quads.iter().map(<[u32; 4]>::as_slice));
    for face in faces {
        mesh.face_corners
            .extend(face.iter().rev().map(|&v| base + v));
        mesh.face_offsets.push(mesh.face_corners.len() as u32);
    }
}

fn surface_of(
    grid: &VolumeGrid,
    resolution: VolumeResolution,
    isovalue: f32,
    adaptivity: f32,
) -> Option<Surface> {
    let tree = scalar_tree(&grid.data)?;
    if resolution == VolumeResolution::Grid {
        let level_set = grid.class == GridClass::LevelSet;
        return Some(extract(
            &tree,
            grid.transform,
            level_set,
            isovalue,
            adaptivity,
        ));
    }
    let factor = resolution_factor(&tree, grid.transform, resolution)?;
    // Very large factors would allocate without bound.
    if f64::from(factor).powi(3) * tree.active_voxel_count() as f64
        > super::dense::MAX_DENSE_VOXELS as f64
    {
        return None;
    }
    let resampled = resample(&tree, f64::from(factor));
    let scale = bevy_math::DVec3::splat(f64::from(1.0 / factor));
    let transform = grid.transform * DMat4::from_scale(scale);
    Some(extract(&resampled, transform, false, isovalue, adaptivity))
}

/// `GeometryNodeGridToMesh`.
#[must_use]
pub fn grid_to_mesh(grid: &VolumeGrid, threshold: f32, adaptivity: f32) -> GeoData {
    let mut mesh = PointTable::default();
    if let Some(surface) = surface_of(grid, VolumeResolution::Grid, threshold, adaptivity) {
        append_surface(&mut mesh, &surface);
    }
    crate::primitives::finish_mesh_geo(mesh)
}

/// `GeometryNodeVolumeToMesh`: the mesh of every scalar grid replaces the volume.
#[must_use]
pub fn volume_to_mesh(
    geo: &GeoData,
    resolution: VolumeResolution,
    threshold: f32,
    adaptivity: f32,
) -> GeoData {
    let valid = match resolution {
        VolumeResolution::Grid => true,
        VolumeResolution::Amount(v) | VolumeResolution::Size(v) => v > 0.0,
    };
    let mut mesh = PointTable::default();
    if valid {
        for grid in geo.named_grids.values() {
            if let Some(surface) = surface_of(grid, resolution, threshold, adaptivity) {
                append_surface(&mut mesh, &surface);
            }
        }
    }
    let mut out = crate::primitives::finish_mesh_geo(mesh);
    out.instances.clone_from(&geo.instances);
    out.bundle.clone_from(&geo.bundle);
    out
}
