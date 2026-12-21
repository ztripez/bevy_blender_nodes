//! Grid smoothing (`Mean`, `Median`) and hyperbolic `Advect` filters.
//!
//! Algorithms follow `OpenVDB` `tools/Filter.h` and `tools/VolumeAdvect.h`.

use super::morphology::{Connectivity, TilePolicy, grid_dilate_erode};
use super::tree::Tree;
use super::{GridStorage, VolumeGrid};
use bevy_math::{DMat4, DVec3, IVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Numerical integration scheme for `GeometryNodeGridAdvect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AdvectScheme {
    /// 1st-order semi-Lagrangian.
    SemiLagrangian,
    /// 2nd-order midpoint Runge-Kutta.
    Midpoint,
    /// 3rd-order Runge-Kutta.
    RungeKutta3,
    /// 4th-order Runge-Kutta.
    RungeKutta4,
    /// `MacCormack` 2nd-order scheme.
    MacCormack,
    /// Back and Forth Error Compensation and Correction.
    Bfecc,
}

/// Flux limiter for `MacCormack` and BFECC advection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AdvectLimiter {
    /// No flux limiting.
    None,
    /// Clamp to local neighborhood extrema.
    Clamp,
    /// Revert to 1st-order trilinear semi-Lagrangian when out of bounds.
    Revert,
}

trait FilterValue: Copy {
    fn zero() -> Self;
    fn add(self, other: Self) -> Self;
    fn scale_frac(self, frac: f32) -> Self;
    fn cmp_total(a: &Self, b: &Self) -> Ordering;
    fn to_dvec3(self) -> [f64; 3];
    fn from_dvec3(v: [f64; 3]) -> Self;
    fn sub(self, other: Self) -> Self;
    fn mul_f32(self, k: f32) -> Self;
    fn approx_eq(self, other: Self, eps: f32) -> bool;
    fn box_extrema(corners: &[Self; 8]) -> (Self, Self);
    fn clamp_bounds(self, lo: Self, hi: Self) -> Self;
    fn inside_bounds(self, lo: Self, hi: Self) -> bool;
}

impl FilterValue for f32 {
    fn zero() -> Self {
        0.0
    }
    fn add(self, other: Self) -> Self {
        self + other
    }
    fn scale_frac(self, frac: f32) -> Self {
        self * frac
    }
    fn cmp_total(a: &Self, b: &Self) -> Ordering {
        a.total_cmp(b)
    }
    fn to_dvec3(self) -> [f64; 3] {
        [f64::from(self), 0.0, 0.0]
    }
    fn from_dvec3(v: [f64; 3]) -> Self {
        v[0] as Self
    }
    fn sub(self, other: Self) -> Self {
        self - other
    }
    fn mul_f32(self, k: f32) -> Self {
        self * k
    }
    fn approx_eq(self, other: Self, eps: f32) -> bool {
        (self - other).abs() <= eps
    }
    fn box_extrema(corners: &[Self; 8]) -> (Self, Self) {
        let (mut lo, mut hi) = (corners[0], corners[0]);
        for &v in &corners[1..] {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        (lo, hi)
    }
    fn clamp_bounds(self, lo: Self, hi: Self) -> Self {
        self.clamp(lo, hi)
    }
    fn inside_bounds(self, lo: Self, hi: Self) -> bool {
        self >= lo && self <= hi
    }
}

impl FilterValue for i32 {
    fn zero() -> Self {
        0
    }
    fn add(self, other: Self) -> Self {
        self.wrapping_add(other)
    }
    fn scale_frac(self, frac: f32) -> Self {
        (self as f32 * frac) as Self
    }
    fn cmp_total(a: &Self, b: &Self) -> Ordering {
        a.cmp(b)
    }
    fn to_dvec3(self) -> [f64; 3] {
        [f64::from(self), 0.0, 0.0]
    }
    fn from_dvec3(v: [f64; 3]) -> Self {
        v[0].round() as Self
    }
    fn sub(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }
    fn mul_f32(self, k: f32) -> Self {
        (self as f32 * k).round() as Self
    }
    fn approx_eq(self, other: Self, _eps: f32) -> bool {
        self == other
    }
    fn box_extrema(corners: &[Self; 8]) -> (Self, Self) {
        let (mut lo, mut hi) = (corners[0], corners[0]);
        for &v in &corners[1..] {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        (lo, hi)
    }
    fn clamp_bounds(self, lo: Self, hi: Self) -> Self {
        self.clamp(lo, hi)
    }
    fn inside_bounds(self, lo: Self, hi: Self) -> bool {
        self >= lo && self <= hi
    }
}

impl FilterValue for Vec3 {
    fn zero() -> Self {
        Self::ZERO
    }
    fn add(self, other: Self) -> Self {
        self + other
    }
    fn scale_frac(self, frac: f32) -> Self {
        self * frac
    }
    fn cmp_total(a: &Self, b: &Self) -> Ordering {
        a.x.total_cmp(&b.x)
            .then_with(|| a.y.total_cmp(&b.y))
            .then_with(|| a.z.total_cmp(&b.z))
    }
    fn to_dvec3(self) -> [f64; 3] {
        [f64::from(self.x), f64::from(self.y), f64::from(self.z)]
    }
    fn from_dvec3(v: [f64; 3]) -> Self {
        Self::new(v[0] as f32, v[1] as f32, v[2] as f32)
    }
    fn sub(self, other: Self) -> Self {
        self - other
    }
    fn mul_f32(self, k: f32) -> Self {
        self * k
    }
    fn approx_eq(self, other: Self, eps: f32) -> bool {
        (self - other).abs().max_element() <= eps
    }
    fn box_extrema(corners: &[Self; 8]) -> (Self, Self) {
        let (mut lo, mut hi) = (corners[0], corners[0]);
        for &v in &corners[1..] {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        (lo, hi)
    }
    fn clamp_bounds(self, lo: Self, hi: Self) -> Self {
        self.clamp(lo, hi)
    }
    fn inside_bounds(self, lo: Self, hi: Self) -> bool {
        self.cmpge(lo).all() && self.cmple(hi).all()
    }
}

fn mean_axis_pass<T: FilterValue>(tree: &Tree<T>, axis: usize, width: i32) -> Tree<T> {
    let frac = 1.0_f32 / (2 * width + 1) as f32;
    let mut next = tree.clone();
    for leaf in next.leaves_mut() {
        for offset in leaf.active.iter() {
            let mut c = leaf.origin + super::tree::offset_coord(offset);
            let center = c[axis];
            let mut sum = T::zero();
            for d in -width..=width {
                c[axis] = center + d;
                sum = sum.add(tree.value(c));
            }
            leaf.values[offset] = sum.scale_frac(frac);
        }
    }
    next
}

fn apply_mean_tree<T: FilterValue>(tree: &Tree<T>, width: i32, iterations: i32) -> Tree<T> {
    let w = width.max(1);
    let mut cur = tree.clone();
    for _ in 0..iterations {
        // X -> Z -> Y order matches OpenVDB Filter::mean backwards-compatible pass order.
        cur = mean_axis_pass(&cur, 0, w);
        cur = mean_axis_pass(&cur, 2, w);
        cur = mean_axis_pass(&cur, 1, w);
    }
    cur
}

/// `GeometryNodeGridMean`: separable box filter over active voxels in leaves.
#[must_use]
pub fn grid_mean(grid: &VolumeGrid, width: i32, iterations: i32) -> VolumeGrid {
    if width <= 0 || iterations <= 0 {
        return grid.clone();
    }
    let data = match &grid.data {
        GridStorage::Float(t) => GridStorage::Float(apply_mean_tree(t, width, iterations)),
        GridStorage::Int(t) => GridStorage::Int(apply_mean_tree(t, width, iterations)),
        GridStorage::Vec3(t) => GridStorage::Vec3(apply_mean_tree(t, width, iterations)),
        GridStorage::Bool(t) => GridStorage::Bool(t.clone()),
    };
    VolumeGrid {
        class: grid.class,
        transform: grid.transform,
        data,
    }
}

fn apply_median_tree<T: FilterValue>(tree: &Tree<T>, width: i32, iterations: i32) -> Tree<T> {
    let w = width.max(1);
    let side = (2 * w + 1) as usize;
    let mut stencil = Vec::with_capacity(side * side * side);
    let mut cur = tree.clone();
    for _ in 0..iterations {
        let mut next = cur.clone();
        for leaf in next.leaves_mut() {
            for offset in leaf.active.iter() {
                let c = leaf.origin + super::tree::offset_coord(offset);
                stencil.clear();
                for dx in -w..=w {
                    for dy in -w..=w {
                        for dz in -w..=w {
                            stencil.push(cur.value(c + IVec3::new(dx, dy, dz)));
                        }
                    }
                }
                let mid = (stencil.len() - 1) >> 1;
                let (_, med, _) = stencil.select_nth_unstable_by(mid, T::cmp_total);
                leaf.values[offset] = *med;
            }
        }
        cur = next;
    }
    cur
}

/// `GeometryNodeGridMedian`: dense box median filter over active voxels in leaves.
#[must_use]
pub fn grid_median(grid: &VolumeGrid, width: i32, iterations: i32) -> VolumeGrid {
    if width <= 0 || iterations <= 0 {
        return grid.clone();
    }
    let data = match &grid.data {
        GridStorage::Float(t) => GridStorage::Float(apply_median_tree(t, width, iterations)),
        GridStorage::Int(t) => GridStorage::Int(apply_median_tree(t, width, iterations)),
        GridStorage::Vec3(t) => GridStorage::Vec3(apply_median_tree(t, width, iterations)),
        GridStorage::Bool(t) => GridStorage::Bool(t.clone()),
    };
    VolumeGrid {
        class: grid.class,
        transform: grid.transform,
        data,
    }
}

fn sample_box<T: FilterValue>(tree: &Tree<T>, index_pos: DVec3) -> ([T; 8], DVec3) {
    let base = index_pos.floor();
    let uvw = index_pos - base;
    let b = base.as_ivec3();
    let corners = std::array::from_fn(|i| {
        let step = IVec3::new((i >> 2) as i32, ((i >> 1) & 1) as i32, (i & 1) as i32);
        tree.value(b + step)
    });
    (corners, uvw)
}

fn trilinear_from_corners<T: FilterValue>(corners: &[T; 8], uvw: DVec3) -> T {
    let lerp = |a: [f64; 3], b: [f64; 3], t: f64| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    let c: [[f64; 3]; 8] = std::array::from_fn(|i| corners[i].to_dvec3());
    let z0 = lerp(c[0], c[1], uvw.z);
    let z1 = lerp(c[2], c[3], uvw.z);
    let z2 = lerp(c[4], c[5], uvw.z);
    let z3 = lerp(c[6], c[7], uvw.z);
    let y0 = lerp(z0, z1, uvw.y);
    let y1 = lerp(z2, z3, uvw.y);
    T::from_dvec3(lerp(y0, y1, uvw.x))
}

fn sample_trilinear<T: FilterValue>(tree: &Tree<T>, index_pos: DVec3) -> T {
    let (corners, uvw) = sample_box(tree, index_pos);
    trilinear_from_corners(&corners, uvw)
}

fn sample_vel(vel: &Tree<Vec3>, vel_inv: DMat4, world_pos: DVec3) -> DVec3 {
    let idx = vel_inv.transform_point3(world_pos);
    let v = sample_trilinear(vel, idx);
    v.as_dvec3()
}

fn integrate_pos(vel: &Tree<Vec3>, vel_inv: DMat4, start: DVec3, dt: f64, order: usize) -> DVec3 {
    let k1 = sample_vel(vel, vel_inv, start);
    match order {
        1 => start + k1 * dt,
        2 => {
            let k2 = sample_vel(vel, vel_inv, start + k1 * (0.5 * dt));
            start + k2 * dt
        }
        3 => {
            let k2 = sample_vel(vel, vel_inv, start + k1 * (0.5 * dt));
            let k3 = sample_vel(vel, vel_inv, start + (k2 * 2.0 - k1) * dt);
            start + (k1 + k2 * 4.0 + k3) * (dt / 6.0)
        }
        _ => {
            let k2 = sample_vel(vel, vel_inv, start + k1 * (0.5 * dt));
            let k3 = sample_vel(vel, vel_inv, start + k2 * (0.5 * dt));
            let k4 = sample_vel(vel, vel_inv, start + k3 * dt);
            start + (k1 + k2 * 2.0 + k3 * 2.0 + k4) * (dt / 6.0)
        }
    }
}

#[derive(Clone, Copy)]
struct AdvectCtx<'a> {
    xform: DMat4,
    xform_inv: DMat4,
    vel: &'a Tree<Vec3>,
    vel_inv: DMat4,
    dt: f64,
}

fn rk_pass<T: FilterValue>(
    topology_and_out: &mut Tree<T>,
    sample_src: &Tree<T>,
    ctx: &AdvectCtx<'_>,
    order: usize,
) {
    for leaf in topology_and_out.leaves_mut() {
        for offset in leaf.active.iter() {
            let c = leaf.origin + super::tree::offset_coord(offset);
            let w_pos = ctx.xform.transform_point3(c.as_dvec3());
            let back_w = integrate_pos(ctx.vel, ctx.vel_inv, w_pos, ctx.dt, order);
            let back_i = ctx.xform_inv.transform_point3(back_w);
            leaf.values[offset] = sample_trilinear(sample_src, back_i);
        }
    }
}

fn apply_limiter<T: FilterValue>(
    out_tree: &mut Tree<T>,
    in_tree: &Tree<T>,
    ctx: &AdvectCtx<'_>,
    limiter: AdvectLimiter,
) {
    if limiter == AdvectLimiter::None {
        return;
    }
    for leaf in out_tree.leaves_mut() {
        for offset in leaf.active.iter() {
            let c = leaf.origin + super::tree::offset_coord(offset);
            let w_pos = ctx.xform.transform_point3(c.as_dvec3());
            let back_w = integrate_pos(ctx.vel, ctx.vel_inv, w_pos, ctx.dt, 1);
            let back_i = ctx.xform_inv.transform_point3(back_w);
            let (corners, uvw) = sample_box(in_tree, back_i);
            let (lo, hi) = T::box_extrema(&corners);
            let val = leaf.values[offset];
            leaf.values[offset] = match limiter {
                AdvectLimiter::None => val,
                AdvectLimiter::Clamp => val.clamp_bounds(lo, hi),
                AdvectLimiter::Revert => {
                    if val.inside_bounds(lo, hi) {
                        val
                    } else {
                        trilinear_from_corners(&corners, uvw)
                    }
                }
            };
        }
    }
}

fn advect_tree<T: FilterValue>(
    in_tree: &Tree<T>,
    out_tree: &mut Tree<T>,
    ctx: &AdvectCtx<'_>,
    scheme: AdvectScheme,
    limiter: AdvectLimiter,
) {
    let rev_ctx = AdvectCtx {
        dt: -ctx.dt,
        ..*ctx
    };
    match scheme {
        AdvectScheme::SemiLagrangian => rk_pass(out_tree, in_tree, ctx, 1),
        AdvectScheme::Midpoint => rk_pass(out_tree, in_tree, ctx, 2),
        AdvectScheme::RungeKutta3 => rk_pass(out_tree, in_tree, ctx, 3),
        AdvectScheme::RungeKutta4 => rk_pass(out_tree, in_tree, ctx, 4),
        AdvectScheme::MacCormack => {
            rk_pass(out_tree, in_tree, ctx, 1);
            let mut back = out_tree.clone();
            rk_pass(&mut back, out_tree, &rev_ctx, 1);
            for (leaf_o, leaf_b) in out_tree.leaves_mut().zip(back.leaves()) {
                for offset in leaf_o.active.iter() {
                    let c = leaf_o.origin + super::tree::offset_coord(offset);
                    let corr = in_tree.value(c).sub(leaf_b.values[offset]).mul_f32(0.5);
                    leaf_o.values[offset] = leaf_o.values[offset].add(corr);
                }
            }
            apply_limiter(out_tree, in_tree, ctx, limiter);
        }
        AdvectScheme::Bfecc => {
            rk_pass(out_tree, in_tree, ctx, 1);
            let mut back = out_tree.clone();
            rk_pass(&mut back, out_tree, &rev_ctx, 1);
            let mut comp = out_tree.clone();
            for (leaf_c, leaf_b) in comp.leaves_mut().zip(back.leaves()) {
                for offset in leaf_c.active.iter() {
                    let c = leaf_c.origin + super::tree::offset_coord(offset);
                    let v = in_tree
                        .value(c)
                        .mul_f32(3.0)
                        .sub(leaf_b.values[offset])
                        .mul_f32(0.5);
                    leaf_c.values[offset] = v;
                }
            }
            rk_pass(out_tree, &comp, ctx, 1);
            apply_limiter(out_tree, in_tree, ctx, limiter);
        }
    }
    let bg = in_tree.background();
    for leaf in out_tree.leaves_mut() {
        let mut drop_offsets = Vec::new();
        for offset in leaf.active.iter() {
            if leaf.values[offset].approx_eq(bg, 1.0e-6) {
                leaf.values[offset] = bg;
                drop_offsets.push(offset);
            }
        }
        for offset in drop_offsets {
            leaf.active.set(offset, false);
        }
    }
    out_tree.prune_inactive();
}

fn max_velocity_magnitude(vel: &Tree<Vec3>) -> f64 {
    let mut max_v = f64::from(vel.background().length());
    for tile in vel.tiles() {
        max_v = max_v.max(f64::from(tile.value.length()));
    }
    for leaf in vel.leaves() {
        for &v in &leaf.values {
            max_v = max_v.max(f64::from(v.length()));
        }
    }
    max_v
}

/// `GeometryNodeGridAdvect`.
#[must_use]
pub fn grid_advect(
    grid: &VolumeGrid,
    velocity: &VolumeGrid,
    time_step: f32,
    scheme: AdvectScheme,
    limiter: AdvectLimiter,
) -> VolumeGrid {
    let GridStorage::Vec3(vel_tree) = &velocity.data else {
        return grid.clone();
    };
    let sx = grid.transform.x_axis.truncate().length();
    let sy = grid.transform.y_axis.truncate().length();
    let sz = grid.transform.z_axis.truncate().length();
    if sx <= 0.0 || (sx - sy).abs() > 1.0e-4 * sx || (sx - sz).abs() > 1.0e-4 * sx {
        return grid.clone();
    }
    let max_vel = max_velocity_magnitude(vel_tree);
    let steps = ((max_vel * f64::from(time_step).abs()) / sx)
        .ceil()
        .clamp(0.0, 128.0) as i32;
    let mut dilated = grid_dilate_erode(grid, steps, Connectivity::Face, TilePolicy::Expand);
    let ctx = AdvectCtx {
        xform: grid.transform,
        xform_inv: grid.transform.inverse(),
        vel: vel_tree,
        vel_inv: velocity.transform.inverse(),
        dt: -f64::from(time_step),
    };
    match (&grid.data, &mut dilated.data) {
        (GridStorage::Float(in_t), GridStorage::Float(out_t)) => {
            out_t.voxelize_active_tiles();
            advect_tree(in_t, out_t, &ctx, scheme, limiter);
        }
        (GridStorage::Int(in_t), GridStorage::Int(out_t)) => {
            out_t.voxelize_active_tiles();
            advect_tree(in_t, out_t, &ctx, scheme, limiter);
        }
        (GridStorage::Vec3(in_t), GridStorage::Vec3(out_t)) => {
            out_t.voxelize_active_tiles();
            advect_tree(in_t, out_t, &ctx, scheme, limiter);
        }
        _ => return grid.clone(),
    }
    dilated
}
