//! `GeometryNodeGridDilateAndErode` and `GeometryNodeGridVoxelize`: `OpenVDB`'s
//! `dilateActiveValues`, `erodeActiveValues` and `voxelizeActiveTiles`.

use super::edit::edit_grid;
use super::prune::prune_tolerance;
use super::tree::{LEAF_DIM, Leaf, Tree, voxel_offset};
use super::value::VoxelMath;
use super::{GridStorage, with_tree};
use crate::GeoData;
use bevy_math::IVec3;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// `Connectivity` of Dilate & Erode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Connectivity {
    /// 6 face neighbours.
    Face,
    /// 18 face and edge neighbours.
    FaceEdge,
    /// 26 face, edge and vertex neighbours.
    FaceEdgeVertex,
}

/// `Tiles` policy of Dilate & Erode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TilePolicy {
    /// Active tiles are neither changed nor dilate their neighbours.
    Ignore,
    /// Active tiles are voxelized first.
    Expand,
    /// Active tiles stay tiles where possible.
    Preserve,
}

pub(super) fn offsets(connectivity: Connectivity) -> Vec<IVec3> {
    let max = match connectivity {
        Connectivity::Face => 1,
        Connectivity::FaceEdge => 2,
        Connectivity::FaceEdgeVertex => 3,
    };
    let mut out = Vec::new();
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                let o = IVec3::new(x, y, z);
                let n = o.abs().element_sum();
                if n > 0 && n <= max {
                    out.push(o);
                }
            }
        }
    }
    out
}

/// `Tree::voxelizeActiveTiles`.
fn voxelize<T: Copy>(tree: &mut Tree<T>) {
    let tiles: Vec<_> = tree.tiles().filter(|t| t.active).copied().collect();
    for tile in tiles {
        tree.insert_leaf(Leaf::filled(tile.origin, tile.value, true));
    }
}

fn leaf_voxels<T: Copy>(tree: &Tree<T>) -> HashSet<IVec3> {
    tree.leaves()
        .flat_map(|leaf| leaf.active.iter().map(|o| leaf.coord(o)))
        .collect()
}

fn tile_voxels<T: Copy>(tree: &Tree<T>) -> HashSet<IVec3> {
    let mut out = HashSet::new();
    for tile in tree.tiles().filter(|t| t.active) {
        for x in 0..LEAF_DIM {
            for y in 0..LEAF_DIM {
                for z in 0..LEAF_DIM {
                    out.insert(tile.origin + IVec3::new(x, y, z));
                }
            }
        }
    }
    out
}

fn in_active_tile<T: Copy>(tree: &Tree<T>, c: IVec3) -> bool {
    tree.tile(c).is_some_and(|t| t.active)
}

fn set_active<T: Copy>(tree: &mut Tree<T>, c: IVec3, on: bool) {
    tree.leaf_mut(c).active.set(voxel_offset(c), on);
}

pub(super) fn dilate<T: VoxelMath>(
    tree: &mut Tree<T>,
    steps: usize,
    nn: &[IVec3],
    policy: TilePolicy,
) {
    if policy == TilePolicy::Expand {
        voxelize(tree);
    }
    let mut set = leaf_voxels(tree);
    if policy == TilePolicy::Preserve {
        set.extend(tile_voxels(tree));
    }
    let mut frontier: Vec<IVec3> = set.iter().copied().collect();
    let mut added = Vec::new();
    for _ in 0..steps {
        let mut next = Vec::new();
        for &v in &frontier {
            for &o in nn {
                let n = v + o;
                if !in_active_tile(tree, n) && set.insert(n) {
                    next.push(n);
                }
            }
        }
        added.extend_from_slice(&next);
        frontier = next;
    }
    for c in added {
        set_active(tree, c, true);
    }
    if policy == TilePolicy::Preserve {
        prune_tolerance(tree, T::default());
    }
}

fn erode<T: Copy>(tree: &mut Tree<T>, steps: usize, nn: &[IVec3], policy: TilePolicy) {
    if policy == TilePolicy::Expand {
        voxelize(tree);
    }
    let tiles = tile_voxels(tree);
    let mut erodable = leaf_voxels(tree);
    if policy == TilePolicy::Preserve {
        erodable.extend(tiles.iter().copied());
    }
    let mut on: HashSet<IVec3> = erodable.union(&tiles).copied().collect();
    let mut candidates: Vec<IVec3> = erodable.iter().copied().collect();
    let mut removed = Vec::new();
    for _ in 0..steps {
        let eroded: Vec<IVec3> = candidates
            .iter()
            .copied()
            .filter(|v| on.contains(v) && nn.iter().any(|o| !on.contains(&(*v + *o))))
            .collect();
        if eroded.is_empty() {
            break;
        }
        for v in &eroded {
            on.remove(v);
        }
        let mut next: HashSet<IVec3> = HashSet::new();
        for v in &eroded {
            next.extend(
                nn.iter()
                    .map(|o| *v + *o)
                    .filter(|n| on.contains(n) && erodable.contains(n)),
            );
        }
        removed.extend(eroded);
        candidates = next.into_iter().collect();
    }
    for c in removed {
        set_active(tree, c, false);
    }
}

fn dilate_erode_tree<T: VoxelMath>(
    tree: &mut Tree<T>,
    steps: i32,
    nn: &[IVec3],
    policy: TilePolicy,
) {
    let count = steps.unsigned_abs() as usize;
    if steps > 0 {
        dilate(tree, count, nn, policy);
    } else {
        erode(tree, count, nn, policy);
    }
}

/// `GeometryNodeGridDilateAndErode`: positive `steps` dilate, negative ones erode.
#[must_use]
pub fn dilate_erode_grid(
    value: &GeoData,
    connectivity: Connectivity,
    policy: TilePolicy,
    steps: i32,
) -> GeoData {
    if steps == 0 {
        return edit_grid(value, |_| {});
    }
    let nn = offsets(connectivity);
    edit_grid(value, |grid| match &mut grid.data {
        GridStorage::Float(t) => dilate_erode_tree(t, steps, &nn, policy),
        GridStorage::Int(t) => dilate_erode_tree(t, steps, &nn, policy),
        GridStorage::Bool(t) => dilate_erode_tree(t, steps, &nn, policy),
        GridStorage::Vec3(t) => dilate_erode_tree(t, steps, &nn, policy),
    })
}

/// `GeometryNodeGridVoxelize`: active tiles become leaves of active voxels.
#[must_use]
pub fn voxelize_grid(value: &GeoData) -> GeoData {
    edit_grid(
        value,
        |grid| with_tree!(&mut grid.data, tree => voxelize(tree)),
    )
}
