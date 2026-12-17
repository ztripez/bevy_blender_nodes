//! Selects the cells whose edges cross the isovalue (`identifySurfaceIntersectingVoxels`).

use super::Field;
use crate::grid::tree::{BlockKey, LEAF_DIM, LEAF_SIZE, Leaf, LeafMask, Tile, offset_coord};
use bevy_math::IVec3;
use std::collections::BTreeMap;

/// Cells to classify, per block.
pub(super) type CellMask = BTreeMap<BlockKey, LeafMask>;

const AXES: [IVec3; 3] = [IVec3::X, IVec3::Y, IVec3::Z];

fn mark(mask: &mut CellMask, c: IVec3) {
    mask.entry(BlockKey::of(c))
        .or_default()
        .set(crate::grid::tree::voxel_offset(c), true);
}

/// Marks the four cells sharing the edge that starts at `c` along `axis`.
fn mark_edge(mask: &mut CellMask, c: IVec3, axis: usize) {
    let (a, b) = match axis {
        0 => (IVec3::Y, IVec3::Z),
        1 => (IVec3::Z, IVec3::X),
        _ => (IVec3::Y, IVec3::X),
    };
    for cell in [c, c - a, c - a - b, c - b] {
        mark(mask, cell);
    }
}

/// Edges with both ends inside one leaf.
fn internal_edges(field: &Field<'_>, leaf: &Leaf<f32>, axis: usize, mask: &mut CellMask) {
    let stride = [64, 8, 1][axis];
    for offset in 0..LEAF_SIZE {
        if offset_coord(offset)[axis] >= LEAF_DIM - 1 {
            continue;
        }
        let next = offset + stride;
        let on = leaf.active.get(offset) || leaf.active.get(next);
        if on && (leaf.values[offset] < field.isovalue) != (leaf.values[next] < field.isovalue) {
            mark_edge(mask, leaf.coord(offset), axis);
        }
    }
}

/// Edges leaving a leaf through its positive face.
fn positive_face_edges(field: &Field<'_>, leaf: &Leaf<f32>, axis: usize, mask: &mut CellMask) {
    let beyond = leaf.origin + AXES[axis] * LEAF_DIM;
    let face = (0..LEAF_SIZE).filter(|&o| offset_coord(o)[axis] == LEAF_DIM - 1);
    let iso = field.isovalue;
    if let Some(neighbor) = field.tree.leaf(beyond) {
        for offset in face {
            let other = offset - [64, 8, 1][axis] * 7;
            let on = leaf.active.get(offset) || neighbor.active.get(other);
            if on && (leaf.values[offset] < iso) != (neighbor.values[other] < iso) {
                mark_edge(mask, leaf.coord(offset), axis);
            }
        }
        return;
    }
    let (value, on) = field.tree.probe(beyond);
    if on {
        return;
    }
    for offset in face {
        if leaf.active.get(offset) && (value < iso) != (leaf.values[offset] < iso) {
            mark_edge(mask, leaf.coord(offset), axis);
        }
    }
}

/// Edges against an inactive block on the negative side.
///
/// `OpenVDB` visits every voxel with a positive neighbour here, not only the face voxels; the
/// extra cells are kept so the point set matches.
fn negative_face_edges(field: &Field<'_>, leaf: &Leaf<f32>, axis: usize, mask: &mut CellMask) {
    let before = leaf.origin - AXES[axis];
    if field.tree.leaf(before).is_some() {
        return;
    }
    let (value, on) = field.tree.probe(before);
    if on {
        return;
    }
    let inside = value < field.isovalue;
    for offset in 0..LEAF_SIZE {
        if offset_coord(offset)[axis] < LEAF_DIM - 1
            && leaf.active.get(offset)
            && inside != (leaf.values[offset] < field.isovalue)
        {
            mark_edge(mask, leaf.coord(offset) - AXES[axis], axis);
        }
    }
}

/// Marks a whole face layer around a tile.
fn fill_plane(mask: &mut CellMask, lo: IVec3, hi: IVec3, axis: usize, at: i32) {
    let (mut lo, mut hi) = (lo - IVec3::ONE, hi + IVec3::ONE);
    lo[axis] = at;
    hi[axis] = at;
    for x in lo.x..=hi.x {
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                mark(mask, IVec3::new(x, y, z));
            }
        }
    }
}

/// `MaskTileBorders` for one active tile.
fn tile_borders(field: &Field<'_>, tile: &Tile<f32>, mask: &mut CellMask) {
    let (lo, hi) = (tile.origin, tile.origin + IVec3::splat(LEAF_DIM - 1));
    let inside = field.inside(lo);
    for (axis, step) in AXES.into_iter().enumerate() {
        let beyond = hi + step;
        if field.tree.leaf(beyond).is_some() || inside != field.inside(beyond) {
            fill_plane(mask, lo, hi, axis, hi[axis]);
        }
        let before = lo - step;
        let crosses = field.tree.leaf(before).is_some() || {
            let (value, on) = field.tree.probe(before);
            !on && inside != (value < field.isovalue)
        };
        if crosses {
            fill_plane(mask, lo, hi, axis, before[axis]);
        }
    }
}

pub(super) fn intersecting_cells(field: &Field<'_>) -> CellMask {
    let mut mask = CellMask::new();
    for leaf in field.tree.leaves() {
        for axis in 0..3 {
            internal_edges(field, leaf, axis, &mut mask);
            positive_face_edges(field, leaf, axis, &mut mask);
            negative_face_edges(field, leaf, axis, &mut mask);
        }
    }
    for tile in field.tree.tiles().filter(|t| t.active) {
        tile_borders(field, tile, &mut mask);
    }
    mask
}
