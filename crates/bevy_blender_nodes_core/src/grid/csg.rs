//! `GeometryNodeSDFGridBoolean`: `OpenVDB`'s `csgUnion`, `csgIntersection` and `csgDifference`
//! (`tools/Merge.h`), each followed by `pruneLevelSet`.
//!
//! The tree here stores 8³ leaves and 8³ tiles only, so a lower (128³) or upper (4096³) node
//! of `OpenVDB` exists exactly where the tree has a block inside it. The merge rules of each
//! level are applied to the blocks below it.

use super::convert::mesh_sdf_tree;
use super::prune::prune_level_set;
use super::resample::box_sample;
use super::sockets::{grid_value, socket_grid};
use super::surface::grid_to_mesh;
use super::tree::{LEAF_DIM, LEAF_SIZE, Leaf, Tile, Tree};
use super::{GridClass, GridStorage, VolumeGrid};
use crate::GeoData;
use bevy_math::{DMat3, DMat4, DVec3, IVec3};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

/// The `operation` of SDF Grid Boolean.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CsgOperation {
    /// `csgIntersection`: the largest distance.
    Intersect,
    /// `csgUnion`: the smallest distance.
    Union,
    /// `csgDifference`: `max(a, -b)`.
    Difference,
}

const LOWER_DIM: i32 = 128;
const UPPER_DIM: i32 = 4096;

fn node_origin(c: IVec3, dim: i32) -> IVec3 {
    c.div_euclid(IVec3::splat(dim)) * dim
}

/// The origins of the lower and upper nodes holding the tree's blocks.
fn nodes<T: Copy>(tree: &Tree<T>) -> (HashSet<IVec3>, HashSet<IVec3>) {
    let origins = tree.block_origins();
    (
        origins.iter().map(|&c| node_origin(c, LOWER_DIM)).collect(),
        origins.iter().map(|&c| node_origin(c, UPPER_DIM)).collect(),
    )
}

fn has_node(nodes: &(HashSet<IVec3>, HashSet<IVec3>), c: IVec3) -> bool {
    nodes.0.contains(&node_origin(c, LOWER_DIM)) && nodes.1.contains(&node_origin(c, UPPER_DIM))
}

/// `math::isApproxEqual` with the float tolerance.
fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-8
}

/// `resetBackground`: inactive values at `±from` become `±to`.
fn reset(value: f32, active: bool, from: f32, to: f32) -> f32 {
    if active {
        value
    } else if approx(value, from) {
        to
    } else if approx(value, -from) {
        -to
    } else {
        value
    }
}

/// One block of a tree: a tile value, a leaf, or nothing (the background).
enum Block<'a> {
    Missing,
    Tile(f32, bool),
    Leaf(&'a Leaf<f32>),
}

fn block(tree: &Tree<f32>, c: IVec3) -> Block<'_> {
    if let Some(leaf) = tree.leaf(c) {
        Block::Leaf(leaf)
    } else if let Some(tile) = tree.tile(c) {
        Block::Tile(tile.value, tile.active)
    } else {
        Block::Missing
    }
}

/// The value of a tile, or the background of a missing block; `None` for a leaf.
fn tile_value(tree: &Tree<f32>, c: IVec3) -> Option<f32> {
    match block(tree, c) {
        Block::Missing => Some(tree.background()),
        Block::Tile(value, _) => Some(value),
        Block::Leaf(_) => None,
    }
}

fn set_tile(tree: &mut Tree<f32>, origin: IVec3, value: f32, active: bool) {
    if !active && approx(value, tree.background()) {
        tree.remove_block(origin);
    } else {
        tree.insert_tile(Tile {
            origin,
            value,
            active,
        });
    }
}

/// `stealOrDeepCopyNode` followed by `resetBackground`, and `negate` for a difference.
fn copy_block(a: &mut Tree<f32>, b: &Tree<f32>, origin: IVec3, negate: bool) {
    let (from, to) = (b.background(), a.background());
    let sign = if negate { -1.0 } else { 1.0 };
    match block(b, origin) {
        Block::Missing => {}
        Block::Tile(value, active) => {
            set_tile(a, origin, sign * reset(value, active, from, to), active);
        }
        Block::Leaf(leaf) => {
            let mut leaf = leaf.clone();
            for o in 0..LEAF_SIZE {
                leaf.values[o] = sign * reset(leaf.values[o], leaf.active.get(o), from, to);
            }
            a.insert_leaf(leaf);
        }
    }
}

/// The leaf merge: takes `b`'s value (negated for a difference) where `better` prefers it.
fn merge_leaf(a: &mut Tree<f32>, b: &Leaf<f32>, negate: bool, better: impl Fn(f32, f32) -> bool) {
    let leaf = a.leaf_mut(b.origin);
    for o in 0..LEAF_SIZE {
        let value = if negate { -b.values[o] } else { b.values[o] };
        if better(value, leaf.values[o]) {
            leaf.values[o] = value;
            leaf.active.set(o, b.active.get(o));
        }
    }
}

/// `CsgUnionOrIntersectionOp` on one block of `b` inside nodes both trees have. `valid`
/// tells the tiles that win: inside ones for a union, outside ones for an intersection.
fn union_or_intersect_block(a: &mut Tree<f32>, b: &Tree<f32>, origin: IVec3, union: bool) {
    let valid = |v: f32| if union { v < 0.0 } else { v > 0.0 };
    let invalid = |v: f32| if union { v > 0.0 } else { v < 0.0 };
    let a_tile = tile_value(a, origin);
    if a_tile.is_some_and(valid) {
        return;
    }
    match block(b, origin) {
        Block::Leaf(leaf) => match a_tile {
            Some(v) if invalid(v) => copy_block(a, b, origin, false),
            Some(_) => {}
            None => merge_leaf(
                a,
                leaf,
                false,
                |new, old| if union { new < old } else { new > old },
            ),
        },
        Block::Tile(v, active) if valid(v) => {
            let inside = if union {
                -a.background()
            } else {
                a.background()
            };
            set_tile(a, origin, inside, active);
        }
        Block::Missing if valid(b.background()) => {
            let inside = if union {
                -a.background()
            } else {
                a.background()
            };
            set_tile(a, origin, inside, false);
        }
        _ => {}
    }
}

/// `CsgDifferenceOp` on one block of `b` inside nodes both trees have.
fn difference_block(a: &mut Tree<f32>, b: &Tree<f32>, origin: IVec3) {
    let a_tile = tile_value(a, origin);
    let a_inside = a_tile.is_some_and(|v| v < 0.0);
    match block(b, origin) {
        Block::Tile(v, active) if v < 0.0 && (a_inside || a_tile.is_none()) => {
            let outside = a.background();
            set_tile(a, origin, outside, active);
        }
        Block::Leaf(_) if a_inside => copy_block(a, b, origin, true),
        Block::Leaf(leaf) if a_tile.is_none() => merge_leaf(a, leaf, true, |new, old| old < new),
        _ => {}
    }
}

fn union(a: &mut Tree<f32>, b: &Tree<f32>) {
    let a_nodes = nodes(a);
    for origin in b.block_origins() {
        if has_node(&a_nodes, origin) {
            union_or_intersect_block(a, b, origin, true);
        } else {
            copy_block(a, b, origin, false);
        }
    }
}

fn intersection(a: &mut Tree<f32>, b: &Tree<f32>) {
    let b_nodes = nodes(b);
    for origin in a.block_origins() {
        if has_node(&b_nodes, origin) {
            union_or_intersect_block(a, b, origin, false);
        } else {
            a.remove_block(origin);
        }
    }
    // Blocks of `b` where `a` has none are outside tiles of `a`, which win.
}

fn difference(a: &mut Tree<f32>, b: &Tree<f32>) {
    let a_nodes = nodes(a);
    for origin in b.block_origins() {
        if has_node(&a_nodes, origin) {
            difference_block(a, b, origin);
        }
    }
}

/// `levelSetRebuild` of `grid` into `transform`, through its zero surface.
fn rebuild_level_set(grid: &VolumeGrid, transform: DMat4, half_width: f32) -> Option<Tree<f32>> {
    let mesh = grid_to_mesh(grid, 0.0, 0.0);
    let mut mesh = mesh.mesh_points()?.clone();
    let dx = DMat3::from_mat4(transform).x_axis.length();
    let to_index = DMat4::from_scale(DVec3::splat(dx)) * transform.inverse();
    for p in &mut mesh.positions {
        *p = to_index.transform_point3(p.as_dvec3()).as_vec3();
    }
    mesh_sdf_tree(&mesh, dx as f32, half_width)
}

/// `GridTransformer` with a `BoxSampler`: samples every output voxel around the image of each
/// input block.
fn box_resample(input: &Tree<f32>, in_to_out: DMat4) -> Tree<f32> {
    let out_to_in = in_to_out.inverse();
    let mut out = Tree::new(input.background());
    for origin in input.block_origins() {
        let (mut min, mut max) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        for i in 0..8 {
            let corner = IVec3::new(i >> 2, (i >> 1) & 1, i & 1) * LEAF_DIM;
            let p = in_to_out.transform_point3((origin + corner).as_dvec3());
            (min, max) = (min.min(p), max.max(p));
        }
        let (min, max) = (min.floor().as_ivec3() - 1, max.ceil().as_ivec3() + 1);
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let c = IVec3::new(x, y, z);
                    let (value, active) =
                        box_sample(input, out_to_in.transform_point3(c.as_dvec3()));
                    if active {
                        out.set_on(c, value);
                    } else if !out.is_on(c) {
                        out.set_off(c, value);
                    }
                }
            }
        }
    }
    out
}

/// `resample_sdf_grid_if_necessary`: `b`'s tree in `transform`'s index space.
fn matched_tree(b: &VolumeGrid, transform: DMat4) -> Option<Tree<f32>> {
    let GridStorage::Float(tree) = &b.data else {
        return None;
    };
    if b.transform.abs_diff_eq(transform, 1e-8) {
        return Some(tree.clone());
    }
    let mut out = if b.class == GridClass::LevelSet {
        let dx = DMat3::from_mat4(transform).x_axis.length() as f32;
        rebuild_level_set(b, transform, tree.background() / dx)?
    } else {
        box_resample(tree, transform.inverse() * b.transform)
    };
    prune_level_set(&mut out);
    Some(out)
}

/// `GeometryNodeSDFGridBoolean` over float grids: the first non-null grid combined with each
/// later one. Any grid whose background is not positive, as `OpenVDB` requires of level sets,
/// gives a null grid.
#[must_use]
pub fn sdf_grid_boolean(grids: &[GeoData], operation: CsgOperation) -> GeoData {
    let mut operands = grids.iter().filter_map(|g| socket_grid(g));
    let Some(first) = operands.next() else {
        return GeoData::default();
    };
    let mut result = VolumeGrid::clone(first);
    let transform = result.transform;
    let GridStorage::Float(a) = &mut result.data else {
        return GeoData::default();
    };
    for grid in operands {
        let positive = |tree: &Tree<f32>| tree.background() > 0.0;
        let GridStorage::Float(b) = &grid.data else {
            return GeoData::default();
        };
        if !positive(a) || !positive(b) {
            return GeoData::default();
        }
        let Some(b) = matched_tree(grid, transform).filter(positive) else {
            return GeoData::default();
        };
        match operation {
            CsgOperation::Union => union(a, &b),
            CsgOperation::Intersect => intersection(a, &b),
            CsgOperation::Difference => difference(a, &b),
        }
        prune_level_set(a);
    }
    grid_value(Arc::new(result))
}
