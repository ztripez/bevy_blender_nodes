//! Function nodes with grid inputs, such as Math on a grid.
//!
//! Blender evaluates the node on every active voxel and tile of the union of the input grids'
//! topologies (`volume_grid_multi_function_eval.cc`). Here the node becomes a field evaluated on
//! a [`FieldGridPlan`] over that union, where each input grid is a hidden column of its values.

use super::points::{FieldGridPlan, VOXEL_IS_TILE_ATTR, VOXEL_X_ATTR, VOXEL_Y_ATTR, VOXEL_Z_ATTR};
use super::tree::{Leaf, LeafMask, Tile, Tree, voxel_offset};
use super::{GridClass, GridStorage, VolumeGrid, field_to_grid_context, grid_value, socket_grid};
use crate::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::IVec3;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Leaf masks and active tiles of a topology union, keyed by block origin.
#[derive(Default)]
struct Union {
    leaves: BTreeMap<[i32; 3], LeafMask>,
    tiles: BTreeSet<[i32; 3]>,
}

impl Union {
    fn add<T: Copy>(&mut self, tree: &Tree<T>) {
        for leaf in tree.leaves() {
            let mask = self.leaves.entry(leaf.origin.to_array()).or_default();
            for offset in leaf.active.iter() {
                mask.set(offset, true);
            }
        }
        for tile in tree.tiles().filter(|t| t.active) {
            self.tiles.insert(tile.origin.to_array());
        }
    }

    /// The union as a topology-only boolean tree. An active tile covers any leaf in its block.
    fn into_tree(self) -> Tree<bool> {
        let mut tree = Tree::new(false);
        for (origin, active) in self.leaves {
            if !self.tiles.contains(&origin) && active.count() > 0 {
                let mut leaf = Leaf::filled(IVec3::from_array(origin), true, false);
                leaf.active = active;
                tree.insert_leaf(leaf);
            }
        }
        for origin in self.tiles {
            tree.insert_tile(Tile {
                origin: IVec3::from_array(origin),
                value: true,
                active: true,
            });
        }
        tree
    }
}

/// Values of `tree` at each sample, as Blender reads a grid input of a function node.
///
/// An active voxel gives its value and an inactive voxel of a leaf the background. A block with
/// no leaf gives its tile value, or the background, and the final sample is the background.
fn sample<T: Copy>(tree: &Tree<T>, coords: &[IVec3], is_tile: &[bool]) -> Vec<T> {
    let last = coords.len().saturating_sub(1);
    coords
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            if i == last {
                return tree.background();
            }
            match tree.leaf(c).filter(|_| !is_tile[i]) {
                Some(leaf) if leaf.active.get(voxel_offset(c)) => leaf.values[voxel_offset(c)],
                Some(_) => tree.background(),
                None => tree.value(c),
            }
        })
        .collect()
}

fn int_column(context: &GeoData, name: &str) -> Vec<i32> {
    match context
        .points
        .attributes
        .get(&(AttrDomainIr::Point, name.to_string()))
    {
        Some(AttrColumn::Int(values)) => values.clone(),
        _ => Vec::new(),
    }
}

/// Plan for a function node whose `inputs` are grid socket values, by hidden column name.
///
/// Its samples are the active voxels and tiles of the union of the inputs' topologies, then the
/// background. Each input adds a point column, named as given, with its value at every sample.
/// A null grid adds no column. The plan is null when no input holds a grid, or when the grids'
/// transforms differ, which Blender reports as an error.
#[must_use]
pub fn grid_function_context(inputs: &[(&str, &GeoData)]) -> FieldGridPlan {
    let grids: Vec<(&str, &Arc<VolumeGrid>)> = inputs
        .iter()
        .filter_map(|&(name, value)| socket_grid(value).map(|grid| (name, grid)))
        .collect();
    let Some(&(_, first)) = grids.first() else {
        return field_to_grid_context(&GeoData::default());
    };
    if grids
        .iter()
        .any(|(_, grid)| grid.transform != first.transform)
    {
        return field_to_grid_context(&GeoData::default());
    }
    let mut union = Union::default();
    for (_, grid) in &grids {
        super::with_tree!(&grid.data, tree => union.add(tree));
    }
    let topology = grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: first.transform,
        data: GridStorage::Bool(union.into_tree()),
    }));
    let mut plan = field_to_grid_context(&topology);
    let [x, y, z] =
        [VOXEL_X_ATTR, VOXEL_Y_ATTR, VOXEL_Z_ATTR].map(|n| int_column(&plan.context, n));
    let coords: Vec<IVec3> = (0..x.len()).map(|i| IVec3::new(x[i], y[i], z[i])).collect();
    let is_tile = match plan
        .context
        .points
        .attributes
        .get(&(AttrDomainIr::Point, VOXEL_IS_TILE_ATTR.to_string()))
    {
        Some(AttrColumn::Bool(values)) => values.clone(),
        _ => vec![false; coords.len()],
    };
    for (name, grid) in grids {
        let column = match &grid.data {
            GridStorage::Float(tree) => AttrColumn::Float(sample(tree, &coords, &is_tile)),
            GridStorage::Int(tree) => AttrColumn::Int(sample(tree, &coords, &is_tile)),
            GridStorage::Bool(tree) => AttrColumn::Bool(sample(tree, &coords, &is_tile)),
            GridStorage::Vec3(tree) => AttrColumn::Vec3(sample(tree, &coords, &is_tile)),
        };
        plan.context
            .points
            .attributes
            .insert((AttrDomainIr::Point, name.to_string()), column);
    }
    plan
}
