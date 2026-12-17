//! Dense to sparse conversion (`openvdb::tools::copyFromDense`) and the Volume Cube node.

use super::tree::{LEAF_DIM, Leaf, LeafMask, Tile, Tree, offset_coord};
use super::{GridClass, VolumeGrid};
use crate::{GeoData, PointTable};
use bevy_math::{DMat4, IVec3, Vec3};
use std::sync::Arc;

/// Stores the constant leaf as a tile, or drops it when it only holds inactive background.
fn insert_compacted(tree: &mut Tree<f32>, leaf: Leaf<f32>) {
    let first = leaf.values[0];
    let on = leaf.active.get(0);
    let constant = leaf.values.iter().all(|v| v.to_bits() == first.to_bits())
        && leaf.active
            == if on {
                LeafMask::FULL
            } else {
                LeafMask::default()
            };
    if !constant {
        tree.insert_leaf(leaf);
    } else if on || first.to_bits() != tree.background().to_bits() {
        tree.insert_tile(Tile {
            origin: leaf.origin,
            value: first,
            active: on,
        });
    }
}

/// Copies the values of the box `0..dims` (`x` slowest) into `tree`.
///
/// Voxels equal to the background stay inactive, and constant blocks become tiles.
pub fn copy_from_dense(tree: &mut Tree<f32>, values: &[f32], dims: IVec3) {
    let background = tree.background();
    let last = (dims - IVec3::ONE).max(IVec3::ZERO);
    for bx in 0..=last.x / LEAF_DIM {
        for by in 0..=last.y / LEAF_DIM {
            for bz in 0..=last.z / LEAF_DIM {
                let origin = IVec3::new(bx, by, bz) * LEAF_DIM;
                let mut leaf = Leaf::filled(origin, background, false);
                for offset in 0..leaf.values.len() {
                    let c = origin + offset_coord(offset);
                    if c.cmpge(dims).any() {
                        continue;
                    }
                    let index = (c.x * dims.y + c.y) * dims.z + c.z;
                    let value = values[index as usize];
                    if value.to_bits() != background.to_bits() {
                        leaf.values[offset] = value;
                        leaf.active.set(offset, true);
                    }
                }
                insert_compacted(tree, leaf);
            }
        }
    }
}

/// Voxel positions of a Volume Cube in evaluation order (`x` slowest, `z` fastest).
///
/// Empty when the node would report an error and output nothing.
#[must_use]
pub fn volume_cube_positions(resolution: [i32; 3], min: Vec3, max: Vec3) -> Vec<Vec3> {
    let [nx, ny, nz] = resolution;
    if !cube_is_valid(resolution, min, max) {
        return Vec::new();
    }
    let map = |i: i32, n: i32, lo: f32, hi: f32| lo + i as f32 * (hi - lo) / (n - 1) as f32;
    let mut positions = Vec::with_capacity((nx * ny * nz) as usize);
    for x in 0..nx {
        for y in 0..ny {
            for z in 0..nz {
                positions.push(Vec3::new(
                    map(x, nx, min.x, max.x),
                    map(y, ny, min.y, max.y),
                    map(z, nz, min.z, max.z),
                ));
            }
        }
    }
    positions
}

/// The geometry a Volume Cube density field is evaluated on: one point per voxel.
#[must_use]
pub fn volume_cube_context(resolution: [i32; 3], min: Vec3, max: Vec3) -> GeoData {
    let positions = volume_cube_positions(resolution, min, max);
    GeoData {
        points: PointTable {
            is_point_cloud: true,
            normals: vec![Vec3::Z; positions.len()],
            radii: vec![0.0; positions.len()],
            positions,
            ..PointTable::default()
        },
        ..GeoData::default()
    }
}

/// Largest voxel count this runtime allocates for one dense node.
pub(super) const MAX_DENSE_VOXELS: i64 = 1 << 27;

fn cube_is_valid(resolution: [i32; 3], min: Vec3, max: Vec3) -> bool {
    let voxels = resolution
        .iter()
        .try_fold(1_i64, |n, &r| n.checked_mul(i64::from(r)));
    resolution.iter().all(|&r| r >= 2)
        && voxels.is_some_and(|n| n <= MAX_DENSE_VOXELS)
        && (max - min).abs().min_element() > 0.0
}

/// `GeometryNodeVolumeCube`: a fog `density` grid from values at [`volume_cube_positions`].
#[must_use]
pub fn volume_cube(
    densities: &[f32],
    resolution: [i32; 3],
    min: Vec3,
    max: Vec3,
    background: f32,
) -> GeoData {
    let dims = IVec3::from_array(resolution);
    let mut geo = GeoData::default();
    if !cube_is_valid(resolution, min, max)
        || densities.len() != (dims.x * dims.y * dims.z) as usize
    {
        return geo;
    }
    let scale = (max - min).as_dvec3() / (dims - IVec3::ONE).as_dvec3();
    let transform = DMat4::from_translation(min.as_dvec3()) * DMat4::from_scale(scale);
    let mut tree = Tree::new(background);
    copy_from_dense(&mut tree, densities, dims);
    geo.named_grids.insert(
        "density".to_string(),
        Arc::new(VolumeGrid::float(tree, transform, GridClass::FogVolume)),
    );
    geo
}
