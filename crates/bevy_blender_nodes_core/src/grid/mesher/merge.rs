//! Adaptive merging of flat voxel regions (`MergeVoxelRegions`).

use super::{
    Field,
    cells::{CellLeaf, Cells, EDGES, SIGNS, XEDGE, YEDGE, ZEDGE},
    tables::{ADAPTABLE, EDGE_GROUPS},
};
use crate::grid::tree::{BlockKey, LEAF_DIM, LEAF_SIZE, LeafMask, voxel_offset};
use bevy_math::{IVec3, Vec3};

/// Origins of the `dim` sized blocks of a leaf, `x` slowest.
fn blocks(origin: IVec3, dim: i32) -> impl Iterator<Item = IVec3> {
    let n = LEAF_DIM / dim;
    (0..n).flat_map(move |x| {
        (0..n).flat_map(move |y| (0..n).map(move |z| origin + IVec3::new(x, y, z) * dim))
    })
}

fn voxels(start: IVec3, dim: i32) -> impl Iterator<Item = IVec3> {
    (0..dim).flat_map(move |x| {
        (0..dim).flat_map(move |y| (0..dim).map(move |z| start + IVec3::new(x, y, z)))
    })
}

/// Whether collapsing the `dim` block at `start` would change the surface topology.
fn is_non_manifold(field: &Field<'_>, start: IVec3, dim: i32) -> bool {
    let half = dim >> 1;
    let at = |x: i32, y: i32, z: i32| field.inside(start + IVec3::new(x, y, z) * half);
    // Corner signs at half-block offsets 0 or 2, in cell corner order.
    let p: [bool; 8] = super::cells::CORNERS.map(|c| field.inside(start + c * dim));
    let signs = p
        .iter()
        .enumerate()
        .fold(0_usize, |s, (i, &b)| s | usize::from(b) << i);
    if ADAPTABLE[signs] == 0 {
        return true;
    }
    // Edge midpoints must agree with at least one end.
    let edges = [
        ([1, 0, 0], [0, 1]),
        ([2, 0, 1], [1, 2]),
        ([1, 0, 2], [2, 3]),
        ([0, 0, 1], [0, 3]),
        ([1, 2, 0], [4, 5]),
        ([2, 2, 1], [5, 6]),
        ([1, 2, 2], [6, 7]),
        ([0, 2, 1], [7, 4]),
        ([0, 1, 0], [0, 4]),
        ([2, 1, 0], [1, 5]),
        ([2, 1, 2], [2, 6]),
        ([0, 1, 2], [3, 7]),
    ];
    let edge_breaks = edges.iter().any(|&([x, y, z], [a, b])| {
        let m = at(x, y, z);
        p[a] != m && p[b] != m
    });
    let faces = [
        ([1, 1, 0], [0, 1, 4, 5]),
        ([2, 1, 1], [1, 2, 5, 6]),
        ([1, 1, 2], [2, 3, 6, 7]),
        ([0, 1, 1], [0, 3, 4, 7]),
        ([1, 0, 1], [0, 1, 2, 3]),
        ([1, 2, 1], [4, 5, 6, 7]),
    ];
    edge_breaks
        || faces.iter().any(|&([x, y, z], corners)| {
            let m = at(x, y, z);
            corners.iter().all(|&c| p[c] != m)
        })
        || {
            let m = at(1, 1, 1);
            p.iter().all(|&c| c != m)
        }
}

/// Whether any surface normals in the block differ by more than `adaptivity`.
fn is_mergeable(gradients: &[Option<Vec3>], start: IVec3, dim: i32, adaptivity: f32) -> bool {
    if f64::from(adaptivity) < 1.0e-6 {
        return false;
    }
    let normals: Vec<Vec3> = voxels(start, dim)
        .filter_map(|c| gradients[voxel_offset(c)])
        .collect();
    normals.iter().all(|a| {
        normals
            .iter()
            .all(|b| 1.0 - f64::from(a.dot(*b)) <= f64::from(adaptivity))
    })
}

/// Whether a cell touches a neighbour that has no point.
fn borders_missing_cell(cells: &Cells, c: IVec3, flags: u16) -> bool {
    let missing = |c: IVec3| super::cells::flags_at(cells, c) == 0;
    let ring = |a: IVec3, b: IVec3| missing(c - a) || missing(c - a - b) || missing(c - b);
    missing(c)
        || (flags & XEDGE != 0 && ring(IVec3::Y, IVec3::Z))
        || (flags & YEDGE != 0 && ring(IVec3::Z, IVec3::X))
        || (flags & ZEDGE != 0 && ring(IVec3::Y, IVec3::X))
}

fn even(c: IVec3) -> usize {
    voxel_offset(IVec3::new(c.x & !1, c.y & !1, c.z & !1))
}

/// Blocks that may not merge, before looking at their topology.
fn ambiguous_blocks(cells: &Cells, leaf: &CellLeaf) -> LeafMask {
    let mut mask = LeafMask::default();
    for offset in leaf.active() {
        let flags = leaf.flags[offset];
        let signs = usize::from(flags & SIGNS);
        let coord = leaf.coord(offset);
        if ADAPTABLE[signs] == 0
            || EDGE_GROUPS[signs][0] > 1
            || (flags & EDGES != 0 && borders_missing_cell(cells, coord, flags))
        {
            mask.set(even(coord), true);
        }
    }
    mask
}

/// Region ids for one leaf.
fn leaf_regions(field: &Field<'_>, cells: &Cells, leaf: &CellLeaf, adaptivity: f32) -> Vec<u32> {
    let mut mask = ambiguous_blocks(cells, leaf);
    for start in blocks(leaf.origin, 2) {
        if !mask.get(voxel_offset(start)) && is_non_manifold(field, start, 2) {
            mask.set(voxel_offset(start), true);
        }
    }
    let use_gradients = adaptivity < 1.0;
    let mut gradients = vec![None; LEAF_SIZE];
    if use_gradients {
        for offset in leaf.active() {
            let coord = leaf.coord(offset);
            if !mask.get(even(coord)) {
                gradients[offset] = Some(field.gradient_direction(coord));
            }
        }
    }
    let mut ids = vec![0; LEAF_SIZE];
    let mut region = 1;
    for dim in [2, 4, 8] {
        for start in blocks(leaf.origin, dim) {
            if mask.get(voxel_offset(start))
                || is_non_manifold(field, start, dim)
                || (use_gradients && !is_mergeable(&gradients, start, dim, adaptivity))
            {
                let parent = !((dim << 1) - 1);
                let coarse = IVec3::new(start.x & parent, start.y & parent, start.z & parent);
                mask.set(voxel_offset(coarse), true);
            } else {
                for c in voxels(start, dim) {
                    ids[voxel_offset(c)] = region;
                }
                region += 1;
            }
        }
    }
    ids
}

pub(super) fn merge_regions(field: &Field<'_>, cells: &mut Cells, adaptivity: f32) {
    let regions: Vec<(BlockKey, Vec<u32>)> = cells
        .iter()
        .map(|(&key, leaf)| (key, leaf_regions(field, cells, leaf, adaptivity)))
        .collect();
    for (key, ids) in regions {
        if let Some(leaf) = cells.get_mut(&key) {
            leaf.ids = ids;
        }
    }
}
