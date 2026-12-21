//! Level-set (SDF) CSG boolean and interface-tracked filtering operations.
//!
//! Algorithms follow `OpenVDB` `tools/Composite.h`, `tools/LevelSetTracker.h`, and
//! `tools/LevelSetFilter.h`.

use super::ops::{GridInterpolation, prune_sdf_float, sample_grid};
use super::tree::{LEAF_DIM, Leaf, Tile, Tree, offset_coord};
use super::{GridClass, GridStorage, VolumeGrid};
use bevy_math::{DMat4, DVec3, IVec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// CSG operation for `GeometryNodeSDFGridBoolean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SdfBooleanOp {
    /// Keep the intersection of all SDF volumes.
    Intersect,
    /// Combine all SDF volumes additively.
    Union,
    /// Subtract subsequent SDF volumes from the first.
    Difference,
}

fn empty_sdf(transform: DMat4, background: f32) -> VolumeGrid {
    VolumeGrid::float(Tree::new(background), transform, GridClass::LevelSet)
}

fn tree_block_origins(tree: &Tree<f32>) -> BTreeSet<[i32; 3]> {
    let mut origins = BTreeSet::new();
    for leaf in tree.leaves() {
        origins.insert(leaf.origin.to_array());
    }
    for tile in tree.tiles() {
        origins.insert(tile.origin.to_array());
    }
    origins
}

fn resample_sdf_to(rhs: &VolumeGrid, target_transform: DMat4) -> Tree<f32> {
    let GridStorage::Float(rhs_tree) = &rhs.data else {
        return Tree::new(0.0);
    };
    let bg = rhs_tree.background();
    let Some((lo, hi)) = rhs_tree.active_bounds() else {
        return Tree::new(bg);
    };
    let inv_target = target_transform.inverse();
    let mut min_t = DVec3::INFINITY;
    let mut max_t = DVec3::NEG_INFINITY;
    let lo_d = (lo - IVec3::ONE).as_dvec3();
    let hi_d = (hi + IVec3::ONE).as_dvec3();
    for mask in 0..8 {
        let p = DVec3::new(
            if mask & 1 == 0 { lo_d.x } else { hi_d.x },
            if mask & 2 == 0 { lo_d.y } else { hi_d.y },
            if mask & 4 == 0 { lo_d.z } else { hi_d.z },
        );
        let mapped = inv_target.transform_point3(rhs.transform.transform_point3(p));
        min_t = min_t.min(mapped);
        max_t = max_t.max(mapped);
    }
    let blo = min_t.floor().as_ivec3().div_euclid(IVec3::splat(LEAF_DIM));
    let bhi = max_t.ceil().as_ivec3().div_euclid(IVec3::splat(LEAF_DIM));
    if (bhi - blo).cmpgt(IVec3::splat(128)).any() {
        return Tree::new(bg);
    }
    let mut out = Tree::new(bg);
    for bx in blo.x..=bhi.x {
        for by in blo.y..=bhi.y {
            for bz in blo.z..=bhi.z {
                let origin = IVec3::new(bx, by, bz) * LEAF_DIM;
                let mut leaf = Leaf::filled(origin, bg, false);
                for offset in 0..leaf.values.len() {
                    let c = origin + offset_coord(offset);
                    let w = target_transform.transform_point3(c.as_dvec3());
                    let d = sample_grid(rhs, w.as_vec3(), GridInterpolation::Trilinear).as_f32();
                    if d.abs() <= bg {
                        leaf.values[offset] = d;
                        leaf.active.set(offset, true);
                    } else if d < 0.0 {
                        leaf.values[offset] = -bg;
                    }
                }
                super::convert::compact_float_leaf(&mut out, leaf);
            }
        }
    }
    prune_sdf_float(&mut out);
    out
}

fn csg_voxel(op: SdfBooleanOp, a: f32, a_on: bool, b: f32, b_on: bool) -> (f32, bool) {
    match op {
        SdfBooleanOp::Union => {
            if a > b {
                (b, b_on)
            } else {
                (a, a_on)
            }
        }
        SdfBooleanOp::Intersect => {
            if a < b {
                (b, b_on)
            } else {
                (a, a_on)
            }
        }
        SdfBooleanOp::Difference => {
            let bn = -b;
            if a < bn { (bn, b_on) } else { (a, a_on) }
        }
    }
}

fn csg_trees(lhs: &Tree<f32>, rhs: &Tree<f32>, op: SdfBooleanOp) -> Tree<f32> {
    let bg = lhs.background();
    let mut out = Tree::new(bg);
    let mut origins = tree_block_origins(lhs);
    origins.extend(tree_block_origins(rhs));
    for origin_arr in origins {
        let origin = IVec3::from_array(origin_arr);
        let a_leaf = lhs.leaf(origin);
        let b_leaf = rhs.leaf(origin);
        if a_leaf.is_none() && b_leaf.is_none() {
            let (a, a_on) = lhs.probe(origin);
            let (b, b_on) = rhs.probe(origin);
            let (val, on) = csg_voxel(op, a, a_on, b, b_on);
            if on {
                out.insert_tile(Tile {
                    origin,
                    value: val,
                    active: true,
                });
            } else if val < 0.0 {
                out.insert_tile(Tile {
                    origin,
                    value: -bg,
                    active: false,
                });
            }
            continue;
        }
        let mut leaf = Leaf::filled(origin, bg, false);
        for offset in 0..leaf.values.len() {
            let (a, a_on) = match a_leaf {
                Some(l) => (l.values[offset], l.active.get(offset)),
                None => lhs.probe(origin),
            };
            let (b, b_on) = match b_leaf {
                Some(l) => (l.values[offset], l.active.get(offset)),
                None => rhs.probe(origin),
            };
            let (val, on) = csg_voxel(op, a, a_on, b, b_on);
            leaf.values[offset] = if on {
                val
            } else if val < 0.0 {
                -bg
            } else {
                bg
            };
            leaf.active.set(offset, on);
        }
        out.insert_leaf(leaf);
    }
    prune_sdf_float(&mut out);
    out
}

/// `GeometryNodeSDFGridBoolean`.
#[must_use]
pub fn sdf_grid_boolean(op: SdfBooleanOp, grids: &[&VolumeGrid]) -> VolumeGrid {
    let Some(&first) = grids.first() else {
        return empty_sdf(DMat4::IDENTITY, 0.0);
    };
    let GridStorage::Float(first_tree) = &first.data else {
        return empty_sdf(first.transform, 0.0);
    };
    let mut acc = first_tree.clone();
    for &rhs in &grids[1..] {
        if rhs.transform == first.transform {
            if let GridStorage::Float(rhs_tree) = &rhs.data {
                acc = csg_trees(&acc, rhs_tree, op);
            }
        } else {
            let resampled = resample_sdf_to(rhs, first.transform);
            acc = csg_trees(&acc, &resampled, op);
        }
    }
    VolumeGrid::float(acc, first.transform, GridClass::LevelSet)
}

fn uniform_voxel_size(grid: &VolumeGrid) -> Option<f32> {
    if grid.class != GridClass::LevelSet {
        return None;
    }
    let sx = grid.transform.x_axis.truncate().length();
    let sy = grid.transform.y_axis.truncate().length();
    let sz = grid.transform.z_axis.truncate().length();
    if sx <= 0.0 || (sx - sy).abs() > 1.0e-4 * sx || (sx - sz).abs() > 1.0e-4 * sx {
        return None;
    }
    Some(sx as f32)
}

fn weno5(v1: f64, v2: f64, v3: f64, v4: f64, v5: f64) -> f64 {
    const C: f64 = 13.0 / 12.0;
    const EPS: f64 = 1.0e-6 * 0.01;
    let sq = |x: f64| x * x;
    let a1 = 0.1 / sq(C * sq(v1 - 2.0 * v2 + v3) + 0.25 * sq(v1 - 4.0 * v2 + 3.0 * v3) + EPS);
    let a2 = 0.6 / sq(C * sq(v2 - 2.0 * v3 + v4) + 0.25 * sq(v2 - v4) + EPS);
    let a3 = 0.3 / sq(C * sq(v3 - 2.0 * v4 + v5) + 0.25 * sq(3.0 * v3 - 4.0 * v4 + v5) + EPS);
    (a1 * (2.0 * v1 - 7.0 * v2 + 11.0 * v3)
        + a2 * (5.0 * v3 - v2 + 2.0 * v4)
        + a3 * (2.0 * v3 + 5.0 * v4 - v5))
        / (6.0 * (a1 + a2 + a3))
}

fn godunov_axis(is_outside: bool, dm: f64, dp: f64) -> f64 {
    let (a, b) = if is_outside {
        (dm.max(0.0), dp.min(0.0))
    } else {
        (dm.min(0.0), dp.max(0.0))
    };
    (a * a).max(b * b)
}

fn hjweno5_norm_sq(tree: &Tree<f32>, c: IVec3) -> f64 {
    let x0 = f64::from(tree.value(c));
    let outside = x0 > 0.0;
    let mut sum = 0.0;
    for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
        let v = |k: i32| f64::from(tree.value(c + axis * k));
        let (xm3, xm2, xm1, xp1, xp2, xp3) = (v(-3), v(-2), v(-1), v(1), v(2), v(3));
        let up = weno5(xp3 - xp2, xp2 - xp1, xp1 - x0, x0 - xm1, xm1 - xm2);
        let down = -weno5(xm3 - xm2, xm2 - xm1, xm1 - x0, x0 - xp1, xp1 - xp2);
        sum += godunov_axis(outside, down, up);
    }
    sum
}

fn dilate_face_ignore_tiles(tree: &mut Tree<f32>) {
    let mut added = Vec::new();
    let dirs = [
        IVec3::X,
        -IVec3::X,
        IVec3::Y,
        -IVec3::Y,
        IVec3::Z,
        -IVec3::Z,
    ];
    for leaf in tree.leaves() {
        for offset in leaf.active.iter() {
            let c = leaf.coord(offset);
            for d in dirs {
                let n = c + d;
                if !tree.is_on(n) {
                    added.push(n);
                }
            }
        }
    }
    for c in added {
        let v = tree.value(c);
        tree.set_on(c, v);
    }
}

fn track_level_set(tree: &mut Tree<f32>, dx: f32) {
    dilate_face_ignore_tiles(tree);
    let dt = 0.3 * f64::from(dx);
    let inv_dx = 1.0 / f64::from(dx);
    for _ in 0..3 {
        let mut next = tree.clone();
        for leaf in next.leaves_mut() {
            for offset in leaf.active.iter() {
                let c = leaf.origin + offset_coord(offset);
                let norm_sq = hjweno5_norm_sq(tree, c);
                let phi0 = f64::from(tree.value(c));
                let v = phi0 / ((phi0 * phi0 + norm_sq).sqrt() + 1.0e-6);
                let phi1 = phi0 - dt * v * (norm_sq.sqrt() * inv_dx - 1.0);
                leaf.values[offset] = phi1 as f32;
            }
        }
        *tree = next;
    }
    let bg = tree.background();
    let mut trim_coords = Vec::new();
    for leaf in tree.leaves() {
        for offset in leaf.active.iter() {
            let val = leaf.values[offset];
            if val <= -bg {
                trim_coords.push((leaf.coord(offset), -bg));
            } else if val >= bg {
                trim_coords.push((leaf.coord(offset), bg));
            }
        }
    }
    for (c, v) in trim_coords {
        tree.set_off(c, v);
    }
    prune_sdf_float(tree);
}

fn box_pass_f32(tree: &Tree<f32>, axis: usize, width: i32) -> Tree<f32> {
    let frac = 1.0_f32 / (2 * width + 1) as f32;
    let mut next = tree.clone();
    for leaf in next.leaves_mut() {
        for offset in leaf.active.iter() {
            let mut c = leaf.origin + offset_coord(offset);
            let center = c[axis];
            let mut sum = 0.0_f32;
            for d in -width..=width {
                c[axis] = center + d;
                sum += tree.value(c);
            }
            leaf.values[offset] = sum * frac;
        }
    }
    next
}

/// `GeometryNodeSDFGridMean`.
#[must_use]
pub fn sdf_grid_mean(grid: &VolumeGrid, width: i32, iterations: i32) -> VolumeGrid {
    let Some(dx) = uniform_voxel_size(grid) else {
        return grid.clone();
    };
    if width <= 0 || iterations <= 0 {
        return grid.clone();
    }
    let GridStorage::Float(in_tree) = &grid.data else {
        return grid.clone();
    };
    let w = width.max(1);
    let mut tree = in_tree.clone();
    for _ in 0..iterations {
        tree = box_pass_f32(&tree, 0, w);
        tree = box_pass_f32(&tree, 2, w);
        tree = box_pass_f32(&tree, 1, w);
        track_level_set(&mut tree, dx);
    }
    VolumeGrid::float(tree, grid.transform, GridClass::LevelSet)
}

/// `GeometryNodeSDFGridMedian`.
#[must_use]
pub fn sdf_grid_median(grid: &VolumeGrid, width: i32, iterations: i32) -> VolumeGrid {
    let Some(dx) = uniform_voxel_size(grid) else {
        return grid.clone();
    };
    if width <= 0 || iterations <= 0 {
        return grid.clone();
    }
    let GridStorage::Float(in_tree) = &grid.data else {
        return grid.clone();
    };
    let w = width.max(1);
    let side = (2 * w + 1) as usize;
    let mut stencil = Vec::with_capacity(side * side * side);
    let mut tree = in_tree.clone();
    for _ in 0..iterations {
        let mut next = tree.clone();
        for leaf in next.leaves_mut() {
            for offset in leaf.active.iter() {
                let c = leaf.origin + offset_coord(offset);
                stencil.clear();
                for dx_i in -w..=w {
                    for dy_i in -w..=w {
                        for dz_i in -w..=w {
                            stencil.push(tree.value(c + IVec3::new(dx_i, dy_i, dz_i)));
                        }
                    }
                }
                let mid = (stencil.len() - 1) >> 1;
                let (_, med, _) = stencil.select_nth_unstable_by(mid, f32::total_cmp);
                leaf.values[offset] = *med;
            }
        }
        tree = next;
        track_level_set(&mut tree, dx);
    }
    VolumeGrid::float(tree, grid.transform, GridClass::LevelSet)
}

/// `GeometryNodeSDFGridLaplacian`.
#[must_use]
pub fn sdf_grid_laplacian(grid: &VolumeGrid, iterations: i32) -> VolumeGrid {
    let Some(dx) = uniform_voxel_size(grid) else {
        return grid.clone();
    };
    if iterations <= 0 {
        return grid.clone();
    }
    let GridStorage::Float(in_tree) = &grid.data else {
        return grid.clone();
    };
    let mut tree = in_tree.clone();
    for _ in 0..iterations {
        let mut next = tree.clone();
        for leaf in next.leaves_mut() {
            for offset in leaf.active.iter() {
                let c = leaf.origin + offset_coord(offset);
                let sum = f64::from(tree.value(c + IVec3::X))
                    + f64::from(tree.value(c - IVec3::X))
                    + f64::from(tree.value(c + IVec3::Y))
                    + f64::from(tree.value(c - IVec3::Y))
                    + f64::from(tree.value(c + IVec3::Z))
                    + f64::from(tree.value(c - IVec3::Z));
                leaf.values[offset] = (sum / 6.0) as f32;
            }
        }
        tree = next;
        track_level_set(&mut tree, dx);
    }
    VolumeGrid::float(tree, grid.transform, GridClass::LevelSet)
}

struct CurvatureSample {
    mean: f64,
    gauss: f64,
    norm_grad: f64,
    valid: bool,
}

fn sample_curvature(tree: &Tree<f32>, c: IVec3) -> CurvatureSample {
    let v = |dx: i32, dy: i32, dz: i32| f64::from(tree.value(c + IVec3::new(dx, dy, dz)));
    let v0 = v(0, 0, 0);
    let (xm, xp, ym, yp, zm, zp) = (
        v(-1, 0, 0),
        v(1, 0, 0),
        v(0, -1, 0),
        v(0, 1, 0),
        v(0, 0, -1),
        v(0, 0, 1),
    );
    let dx = 0.5 * (xp - xm);
    let dy = 0.5 * (yp - ym);
    let dz = 0.5 * (zp - zm);
    let (dx2, dy2, dz2) = (dx * dx, dy * dy, dz * dz);
    let norm_grad2 = dx2 + dy2 + dz2;
    if norm_grad2 <= 1.0e-12 {
        return CurvatureSample {
            mean: 0.0,
            gauss: 0.0,
            norm_grad: 0.0,
            valid: false,
        };
    }
    let dxx = xp - 2.0 * v0 + xm;
    let dyy = yp - 2.0 * v0 + ym;
    let dzz = zp - 2.0 * v0 + zm;
    let dxy = 0.25 * (v(1, 1, 0) - v(1, -1, 0) + v(-1, -1, 0) - v(-1, 1, 0));
    let dxz = 0.25 * (v(1, 0, 1) - v(1, 0, -1) + v(-1, 0, -1) - v(-1, 0, 1));
    let dyz = 0.25 * (v(0, 1, 1) - v(0, 1, -1) + v(0, -1, -1) - v(0, -1, 1));
    let alpha_m = dx2 * (dyy + dzz) + dy2 * (dxx + dzz) + dz2 * (dxx + dyy)
        - 2.0 * (dx * (dy * dxy + dz * dxz) + dy * dz * dyz);
    let alpha_g = dx2 * (dyy * dzz - dyz * dyz)
        + dy2 * (dxx * dzz - dxz * dxz)
        + dz2 * (dxx * dyy - dxy * dxy)
        + 2.0
            * (dy * dz * (dxy * dxz - dyz * dxx)
                + dx * dz * (dxy * dyz - dxz * dyy)
                + dx * dy * (dxz * dyz - dxy * dzz));
    CurvatureSample {
        mean: alpha_m,
        gauss: alpha_g,
        norm_grad: norm_grad2.sqrt(),
        valid: true,
    }
}

/// `GeometryNodeSDFGridMeanCurvature`.
#[must_use]
pub fn sdf_grid_mean_curvature(grid: &VolumeGrid, iterations: i32) -> VolumeGrid {
    let Some(dx) = uniform_voxel_size(grid) else {
        return grid.clone();
    };
    if iterations <= 0 {
        return grid.clone();
    }
    let GridStorage::Float(in_tree) = &grid.data else {
        return grid.clone();
    };
    // dt * mInvDx2 / 2 = (dx^2 / 3) * (1 / dx^2) / 2 = 1 / 6.
    let mut tree = in_tree.clone();
    for _ in 0..iterations {
        let mut next = tree.clone();
        for leaf in next.leaves_mut() {
            for offset in leaf.active.iter() {
                let c = leaf.origin + offset_coord(offset);
                let s = sample_curvature(&tree, c);
                if s.valid {
                    let delta = s.mean / (6.0 * s.norm_grad * s.norm_grad);
                    leaf.values[offset] = (f64::from(tree.value(c)) + delta) as f32;
                }
            }
        }
        tree = next;
        track_level_set(&mut tree, dx);
    }
    VolumeGrid::float(tree, grid.transform, GridClass::LevelSet)
}

/// `GeometryNodeSDFGridFillet`.
#[must_use]
pub fn sdf_grid_fillet(grid: &VolumeGrid, iterations: i32) -> VolumeGrid {
    let Some(dx) = uniform_voxel_size(grid) else {
        return grid.clone();
    };
    if iterations <= 0 {
        return grid.clone();
    }
    let GridStorage::Float(in_tree) = &grid.data else {
        return grid.clone();
    };
    let dx64 = f64::from(dx);
    let dt = dx64 * dx64 / 3.0;
    let inv_2dx = 0.5 / dx64;
    let inv_dx2 = 1.0 / (dx64 * dx64);
    let mut tree = in_tree.clone();
    for _ in 0..iterations {
        let mut next = tree.clone();
        for leaf in next.leaves_mut() {
            for offset in leaf.active.iter() {
                let c = leaf.origin + offset_coord(offset);
                let s = sample_curvature(&tree, c);
                if s.valid {
                    let ng3 = s.norm_grad * s.norm_grad * s.norm_grad;
                    let ng4 = ng3 * s.norm_grad;
                    let mean_k = s.mean * inv_2dx / ng3;
                    let gauss_k = s.gauss * inv_dx2 / ng4;
                    let disc = (mean_k * mean_k - gauss_k).max(0.0);
                    let kappa_min = mean_k - disc.sqrt();
                    if kappa_min < 0.0 {
                        leaf.values[offset] = (f64::from(tree.value(c)) + dt * kappa_min) as f32;
                    }
                }
            }
        }
        tree = next;
        track_level_set(&mut tree, dx);
    }
    VolumeGrid::float(tree, grid.transform, GridClass::LevelSet)
}

/// `GeometryNodeSDFGridOffset`: positive `distance` expands outward (`-distance` in SDF).
#[must_use]
pub fn sdf_grid_offset(grid: &VolumeGrid, distance: f32) -> VolumeGrid {
    let Some(dx) = uniform_voxel_size(grid) else {
        return grid.clone();
    };
    let GridStorage::Float(in_tree) = &grid.data else {
        return grid.clone();
    };
    let value = -distance;
    let cfl = 0.5 * dx;
    let total = value.abs();
    let mut dist = 0.0_f32;
    let mut tree = in_tree.clone();
    while total - dist > 0.001 * cfl {
        let delta = (total - dist).min(cfl);
        dist += delta;
        let signed_delta = delta.copysign(value);
        for leaf in tree.leaves_mut() {
            for offset in leaf.active.iter() {
                leaf.values[offset] += signed_delta;
            }
        }
        track_level_set(&mut tree, dx);
    }
    VolumeGrid::float(tree, grid.transform, GridClass::LevelSet)
}
