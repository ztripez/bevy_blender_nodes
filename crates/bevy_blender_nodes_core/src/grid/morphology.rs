//! Morphological dilation and erosion of sparse voxel grids.
//!
//! Dilation and erosion follow `OpenVDB` `tools/Morphology.h`: only active
//! states change; voxel values stay as they are.

use super::tree::{LEAF_SIZE, Tree, offset_coord};
use super::{VolumeGrid, with_tree};
use bevy_math::IVec3;
use serde::{Deserialize, Serialize};

/// Neighbor connectivity for `GeometryNodeGridDilateAndErode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Connectivity {
    /// Six face-sharing neighbors (`|dx| + |dy| + |dz| == 1`).
    Face,
    /// Eighteen face- and edge-sharing neighbors (`|dx| + |dy| + |dz| <= 2`).
    FaceEdge,
    /// Twenty-six face-, edge-, and vertex-sharing neighbors (`|dx| + |dy| + |dz| <= 3`).
    FaceEdgeVertex,
}

/// How active tiles are handled during `GeometryNodeGridDilateAndErode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TilePolicy {
    /// Ignore active tiles; they are neither modified nor counted as neighbors.
    Ignore,
    /// Voxelize active tiles before applying the morphological steps.
    Expand,
    /// Preserve active tiles unless an edge voxel must be deactivated.
    Preserve,
}

fn neighbor_offsets(connectivity: Connectivity) -> Vec<IVec3> {
    let reach = match connectivity {
        Connectivity::Face => 1,
        Connectivity::FaceEdge => 2,
        Connectivity::FaceEdgeVertex => 3,
    };
    let mut offsets = Vec::new();
    for x in -1_i32..=1 {
        for y in -1_i32..=1 {
            for z in -1_i32..=1 {
                let distance = x.abs() + y.abs() + z.abs();
                if distance != 0 && distance <= reach {
                    offsets.push(IVec3::new(x, y, z));
                }
            }
        }
    }
    offsets
}

fn active_voxels<T: Copy>(tree: &Tree<T>, ignore_tiles: bool) -> Vec<IVec3> {
    let mut voxels: Vec<IVec3> = tree
        .leaves()
        .flat_map(|l| l.active.iter().map(|o| l.coord(o)))
        .collect();
    if !ignore_tiles {
        for tile in tree.tiles().filter(|t| t.active) {
            for offset in 0..LEAF_SIZE {
                voxels.push(tile.origin + offset_coord(offset));
            }
        }
    }
    voxels
}

fn counts_active<T: Copy>(tree: &Tree<T>, c: IVec3, ignore_tiles: bool) -> bool {
    tree.is_on(c) && !(ignore_tiles && tree.leaf(c).is_none())
}

fn dilate_step<T: Copy>(tree: &mut Tree<T>, offsets: &[IVec3], ignore_tiles: bool) {
    let mut added: Vec<IVec3> = Vec::new();
    for c in active_voxels(tree, ignore_tiles) {
        for &o in offsets {
            let n = c + o;
            if !tree.is_on(n) {
                added.push(n);
            }
        }
    }
    for c in added {
        let value = tree.value(c);
        tree.set_on(c, value);
    }
}

fn erode_step<T: Copy>(tree: &mut Tree<T>, offsets: &[IVec3], ignore_tiles: bool) {
    let removed: Vec<IVec3> = active_voxels(tree, ignore_tiles)
        .into_iter()
        .filter(|&c| {
            !offsets
                .iter()
                .all(|&o| counts_active(tree, c + o, ignore_tiles))
        })
        .collect();
    for c in removed {
        let value = tree.value(c);
        tree.set_off(c, value);
    }
}

fn apply_morphology<T: Copy>(
    tree: &mut Tree<T>,
    steps: i32,
    connectivity: Connectivity,
    tiles: TilePolicy,
) {
    if tiles == TilePolicy::Expand {
        tree.voxelize_active_tiles();
    }
    let offsets = neighbor_offsets(connectivity);
    let ignore_tiles = tiles == TilePolicy::Ignore;
    for _ in 0..steps.unsigned_abs() {
        if steps > 0 {
            dilate_step(tree, &offsets, ignore_tiles);
        } else {
            erode_step(tree, &offsets, ignore_tiles);
        }
    }
}

/// `GeometryNodeGridDilateAndErode`: positive `steps` dilate, negative `steps` erode.
#[must_use]
pub fn grid_dilate_erode(
    grid: &VolumeGrid,
    steps: i32,
    connectivity: Connectivity,
    tiles: TilePolicy,
) -> VolumeGrid {
    if steps == 0 {
        return grid.clone();
    }
    let mut out = grid.clone();
    with_tree!(&mut out.data, tree => apply_morphology(tree, steps, connectivity, tiles));
    out
}
