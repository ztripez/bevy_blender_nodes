//! `GeometryNodeGridPrune`: `OpenVDB`'s `pruneInactive`, `prune` and `pruneLevelSet`.
//!
//! Pruning works bottom-up: `8^3` leaves, then the `16^3` blocks of a `128^3` lower node, then
//! the `4096^3` upper nodes. Constant lower nodes are stored as `8^3` tiles here.

use super::edit::edit_grid;
use super::tree::{LEAF_DIM, LEAF_SIZE, Leaf, Tile, Tree};
use super::value::{GridValue, VoxelMath};
use super::{GridStorage, with_tree};
use crate::GeoData;
use bevy_math::IVec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `Mode` of Prune Grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PruneMode {
    /// Turn inactive regions into background.
    Inactive,
    /// Merge regions that are constant within a tolerance.
    Threshold,
    /// Turn inactive regions into inside or outside level set tiles.
    Sdf,
}

/// Blocks per axis of a lower internal node.
const LOWER_DIM: i32 = 16;
/// Log2 of the voxel extents of a lower and upper internal node.
const LOWER_LOG2: i32 = 7;
const UPPER_LOG2: i32 = 12;

/// Stored blocks grouped by the internal node of `log2` voxel extent that contains them.
fn regions<T: Copy>(tree: &Tree<T>, log2: i32) -> BTreeMap<[i32; 3], Vec<IVec3>> {
    let mut out: BTreeMap<[i32; 3], Vec<IVec3>> = BTreeMap::new();
    for origin in tree.block_origins() {
        let r = origin >> log2;
        out.entry([r.x, r.y, r.z]).or_default().push(origin);
    }
    out
}

fn block_active<T: Copy>(tree: &Tree<T>, origin: IVec3) -> bool {
    tree.leaf(origin).map_or_else(
        || tree.tile(origin).is_some_and(|t| t.active),
        |leaf| leaf.active.count() > 0,
    )
}

/// Whether a stored block is a leaf whose voxels are all inactive.
fn inactive_leaf<T: Copy>(tree: &Tree<T>, origin: IVec3) -> bool {
    tree.leaf(origin).is_some_and(|l| l.active.count() == 0)
}

/// Replaces every inactive internal node of `log2` extent by a background or `value` tile.
fn collapse_inactive_regions<T: VoxelMath>(tree: &mut Tree<T>, log2: i32, level_set: bool) {
    for (key, blocks) in regions(tree, log2) {
        if blocks.iter().any(|&o| block_active(tree, o)) {
            continue;
        }
        let origin = IVec3::from_array(key) << log2;
        let value = if level_set {
            first_value_sign(tree, origin)
        } else {
            tree.background()
        };
        let is_background = value.approx_eq(tree.background());
        if !is_background && log2 != LOWER_LOG2 {
            // An inside tile of a whole upper node is not representable; keep the blocks.
            continue;
        }
        for o in blocks {
            tree.remove_block(o);
        }
        if !is_background {
            fill_lower_node(tree, origin, value, false);
        }
    }
}

/// Inside or outside value from the sign of the region's first voxel.
fn first_value_sign<T: VoxelMath>(tree: &Tree<T>, origin: IVec3) -> T {
    let outside = tree.background();
    if tree.value(origin).less(T::default()) {
        outside.negative()
    } else {
        outside
    }
}

fn fill_lower_node<T: Copy>(tree: &mut Tree<T>, origin: IVec3, value: T, active: bool) {
    for slot in 0..LOWER_DIM.pow(3) {
        tree.insert_tile(Tile {
            origin: origin + lower_slot(slot),
            value,
            active,
        });
    }
}

/// Voxel offset of block `slot` inside a lower node, in `OpenVDB` table order.
fn lower_slot(slot: i32) -> IVec3 {
    IVec3::new(slot >> 8, (slot >> 4) & 15, slot & 15) * LEAF_DIM
}

/// `pruneInactive`.
pub(super) fn prune_inactive<T: VoxelMath>(tree: &mut Tree<T>) {
    for origin in tree.block_origins() {
        if inactive_leaf(tree, origin) {
            tree.remove_block(origin);
        }
    }
    collapse_inactive_regions(tree, LOWER_LOG2, false);
    collapse_inactive_regions(tree, UPPER_LOG2, false);
}

/// `pruneLevelSet`.
pub(super) fn prune_level_set<T: VoxelMath>(tree: &mut Tree<T>) {
    for origin in tree.block_origins() {
        if inactive_leaf(tree, origin) {
            let value = first_value_sign(tree, origin);
            tree.insert_tile(Tile {
                origin,
                value,
                active: false,
            });
            if value.approx_eq(tree.background()) {
                tree.remove_block(origin);
            }
        }
    }
    collapse_inactive_regions(tree, LOWER_LOG2, true);
    collapse_inactive_regions(tree, UPPER_LOG2, true);
}

/// `isConstant(min, max, state, tolerance)`: one active state and a value range within
/// `tolerance`, tracked in table order like `OpenVDB`.
fn within_tolerance<T: VoxelMath>(values: &[T], tolerance: T) -> bool {
    let Some(&first) = values.first() else {
        return true;
    };
    let (mut min, mut max) = (first, first);
    for &v in &values[1..] {
        if v.less(min) {
            if max.exceeds(v, tolerance) {
                return false;
            }
            min = v;
        } else if max.less(v) {
            if v.exceeds(min, tolerance) {
                return false;
            }
            max = v;
        }
    }
    true
}

/// `std::nth_element` at the midpoint `(n - 1) / 2`.
fn median<T: VoxelMath>(mut values: Vec<T>) -> T {
    let mid = (values.len() - 1) / 2;
    values.select_nth_unstable_by(mid, |a, b| {
        if a.less(*b) {
            std::cmp::Ordering::Less
        } else if b.less(*a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    values[mid]
}

/// The constant value a leaf collapses to, if any. Booleans must match exactly and keep the
/// first value; other types take the median.
fn constant_leaf<T: VoxelMath>(
    leaf: &Leaf<T>,
    tolerance: T,
    exact_first: bool,
) -> Option<(T, bool)> {
    let count = leaf.active.count();
    if count != 0 && count != LEAF_SIZE {
        return None;
    }
    if !within_tolerance(&leaf.values, tolerance) {
        return None;
    }
    let value = if exact_first {
        leaf.values[0]
    } else {
        median(leaf.values.clone())
    };
    Some((value, count != 0))
}

/// `prune(tree, tolerance)` on leaves and lower internal nodes.
pub(super) fn prune_tolerance<T: VoxelMath>(tree: &mut Tree<T>, tolerance: T) {
    let exact_first = T::KEEPS_FIRST;
    for origin in tree.block_origins() {
        let constant = tree
            .leaf(origin)
            .and_then(|leaf| constant_leaf(leaf, tolerance, exact_first));
        if let Some((value, active)) = constant {
            tree.insert_tile(Tile {
                origin,
                value,
                active,
            });
        }
    }
    for (key, blocks) in regions(tree, LOWER_LOG2) {
        if blocks.iter().any(|&o| tree.leaf(o).is_some()) {
            continue;
        }
        let origin = IVec3::from_array(key) << LOWER_LOG2;
        let slots: Vec<(T, bool)> = (0..LOWER_DIM.pow(3))
            .map(|s| {
                let o = origin + lower_slot(s);
                tree.tile(o)
                    .map_or((tree.background(), false), |t| (t.value, t.active))
            })
            .collect();
        let active = slots[0].1;
        let values: Vec<T> = slots.iter().map(|s| s.0).collect();
        if slots.iter().any(|s| s.1 != active) || !within_tolerance(&values, tolerance) {
            continue;
        }
        let value = if exact_first {
            values[0]
        } else {
            median(values)
        };
        fill_lower_node(tree, origin, value, active);
        if !active && value.approx_eq(tree.background()) {
            for s in 0..LOWER_DIM.pow(3) {
                tree.remove_block(origin + lower_slot(s));
            }
        }
    }
}

/// `GeometryNodeGridPrune`. `threshold` is used in [`PruneMode::Threshold`].
#[must_use]
pub fn prune_grid(value: &GeoData, mode: PruneMode, threshold: GridValue) -> GeoData {
    edit_grid(value, |grid| match mode {
        PruneMode::Inactive => with_tree!(&mut grid.data, tree => prune_inactive(tree)),
        PruneMode::Sdf => match &mut grid.data {
            GridStorage::Float(t) => prune_level_set(t),
            GridStorage::Int(t) => prune_level_set(t),
            GridStorage::Bool(t) => prune_level_set(t),
            // Blender only prunes scalar level sets.
            GridStorage::Vec3(_) => {}
        },
        PruneMode::Threshold => match &mut grid.data {
            GridStorage::Float(t) => prune_tolerance(t, threshold.as_f32()),
            GridStorage::Int(t) => prune_tolerance(t, threshold.as_i32()),
            GridStorage::Bool(t) => prune_tolerance(t, false),
            GridStorage::Vec3(t) => prune_tolerance(t, threshold.as_vec3()),
        },
    })
}
