//! SDF Grid Offset, Mean, Median, Laplacian, Mean Curvature and Fillet: `OpenVDB`'s
//! `LevelSetFilter`, each step followed by `LevelSetTracker::track` with its defaults
//! (`HJWENO5` upwinding, `TVD_RK1`, three normalization steps, trimming both sides).

use super::edit::edit_grid;
use super::filter::{median_at, pass};
use super::morph::{Connectivity, TilePolicy, dilate, offsets};
use super::prune::prune_level_set;
use super::sockets::socket_grid;
use super::tree::{LEAF_SIZE, Tree};
use super::{GridClass, GridStorage, VolumeGrid};
use crate::GeoData;
use bevy_math::{DMat3, DMat4, IVec3};

/// The voxel size of a transform with uniform voxels (`hasUniformVoxels`), if it has them.
pub(super) fn uniform_voxel_size(transform: DMat4) -> Option<f64> {
    let m = DMat3::from_mat4(transform);
    let det = m.determinant();
    if det.abs() <= 1e-15 {
        return None;
    }
    let n = m * (1.0 / det.abs().cbrt());
    let unitary = (n * n.transpose()).abs_diff_eq(DMat3::IDENTITY, 1e-8);
    unitary.then(|| m.x_axis.length())
}

/// The voxel size of a level set grid with uniform voxels, as `LevelSetTracker` requires.
fn level_set_voxel_size(grid: &VolumeGrid) -> Option<f32> {
    if grid.class != GridClass::LevelSet || !matches!(grid.data, GridStorage::Float(_)) {
        return None;
    }
    uniform_voxel_size(grid.transform).map(|dx| dx as f32)
}

/// `math::WENO5` with `scale2 = 0.01`, keeping `OpenVDB`'s mix of float and double steps.
fn weno5(v1: f32, v2: f32, v3: f32, v4: f32, v5: f32) -> f32 {
    let c = 13.0 / 12.0;
    let eps = 1.0e-6 * f64::from(0.01_f32);
    let sq = |x: f64| x * x;
    let fsq = |x: f32| f64::from(x * x);
    let a1 = 0.1
        / sq(c * fsq(v1 - 2.0 * v2 + v3)
            + 0.25 * sq(f64::from(v1 - 4.0 * v2) + 3.0 * f64::from(v3))
            + eps);
    let a2 = 0.6 / sq(c * fsq(v2 - 2.0 * v3 + v4) + 0.25 * fsq(v2 - v4) + eps);
    let a3 = 0.3
        / sq(c * fsq(v3 - 2.0 * v4 + v5)
            + 0.25 * sq(3.0 * f64::from(v3) - f64::from(4.0 * v4) + f64::from(v5))
            + eps);
    let (v1, v2, v3, v4, v5) = (
        f64::from(v1),
        f64::from(v2),
        f64::from(v3),
        f64::from(v4),
        f64::from(v5),
    );
    let numerator = (a1 * (2.0 * v1 - 7.0 * v2 + 11.0 * v3)
        + a2 * (5.0 * v3 - v2 + 2.0 * v4)
        + a3 * (2.0 * v3 + 5.0 * v4 - v5)) as f32;
    (f64::from(numerator) / (6.0 * (a1 + a2 + a3))) as f32
}

/// `D1<FD_HJWENO5>` (`forward`) or `D1<BD_HJWENO5>` along `axis`.
fn hjweno5(tree: &Tree<f32>, c: IVec3, axis: usize, forward: bool) -> f32 {
    let step = IVec3::AXES[axis] * if forward { 1 } else { -1 };
    let v = |k: i32| tree.value(c + step * k);
    let (p3, p2, p1, p0, m1, m2) = (v(3), v(2), v(1), v(0), v(-1), v(-2));
    let d = weno5(p3 - p2, p2 - p1, p1 - p0, p0 - m1, m1 - m2);
    if forward { d } else { -d }
}

/// `ISGradientNormSqrd<HJWENO5_BIAS>` with Godunov's upwinding.
fn norm_sqrd_grad(tree: &Tree<f32>, c: IVec3, phi0: f32) -> f32 {
    let outside = phi0 > 0.0;
    (0..3)
        .map(|axis| {
            let down = hjweno5(tree, c, axis, false);
            let up = hjweno5(tree, c, axis, true);
            if outside {
                (down.max(0.0).powi(2)).max(up.min(0.0).powi(2))
            } else {
                (down.min(0.0).powi(2)).max(up.max(0.0).powi(2))
            }
        })
        .fold(0.0, |sum, d| sum + d)
}

/// `LevelSetTracker::track`.
fn track(tree: &mut Tree<f32>, dx: f32) {
    dilate(tree, 1, &offsets(Connectivity::Face), TilePolicy::Ignore);
    let dt = dx * 0.3;
    let inv_dx = 1.0 / dx;
    for _ in 0..3 {
        pass(tree, |t, c| {
            let phi0 = t.value(c);
            let norm_sq = norm_sqrd_grad(t, c, phi0);
            let v = phi0 / ((phi0 * phi0 + norm_sq).sqrt() + 1e-8);
            phi0 - dt * v * (norm_sq.sqrt() * inv_dx - 1.0)
        });
    }
    let gamma = tree.background();
    for leaf in tree.leaves_mut() {
        for offset in 0..LEAF_SIZE {
            let v = leaf.values[offset];
            if leaf.active.get(offset) && (v <= -gamma || v >= gamma) {
                leaf.values[offset] = if v <= -gamma { -gamma } else { gamma };
                leaf.active.set(offset, false);
            }
        }
    }
    prune_level_set(tree);
}

/// Second differences of `CurvatureStencil`, unscaled by the voxel size.
struct Curvature {
    alpha_m: f64,
    alpha_g: f64,
    norm_grad: f64,
}

fn curvature(tree: &Tree<f32>, c: IVec3) -> Option<Curvature> {
    let v = |x, y, z| tree.value(c + IVec3::new(x, y, z));
    let v0 = v(0, 0, 0);
    let dx = 0.5 * f64::from(v(1, 0, 0) - v(-1, 0, 0));
    let dy = 0.5 * f64::from(v(0, 1, 0) - v(0, -1, 0));
    let dz = 0.5 * f64::from(v(0, 0, 1) - v(0, 0, -1));
    let (dx2, dy2, dz2) = (dx * dx, dy * dy, dz * dz);
    let norm_grad2 = dx2 + dy2 + dz2;
    if norm_grad2 <= 1e-15 {
        return None;
    }
    let dxx = f64::from(v(1, 0, 0) - 2.0 * v0 + v(-1, 0, 0));
    let dyy = f64::from(v(0, 1, 0) - 2.0 * v0 + v(0, -1, 0));
    let dzz = f64::from(v(0, 0, 1) - 2.0 * v0 + v(0, 0, -1));
    let cross = |a: f32, b: f32, c: f32, d: f32| 0.25 * f64::from(a - b + c - d);
    let dxy = cross(v(1, 1, 0), v(1, -1, 0), v(-1, -1, 0), v(-1, 1, 0));
    let dxz = cross(v(1, 0, 1), v(1, 0, -1), v(-1, 0, -1), v(-1, 0, 1));
    let dyz = cross(v(0, 1, 1), v(0, 1, -1), v(0, -1, -1), v(0, -1, 1));
    let alpha_m = dx2 * (dyy + dzz) + dy2 * (dxx + dzz) + dz2 * (dxx + dyy)
        - 2.0 * (dx * (dy * dxy + dz * dxz) + dy * dz * dyz);
    let alpha_g = dx2 * (dyy * dzz - dyz * dyz)
        + dy2 * (dxx * dzz - dxz * dxz)
        + dz2 * (dxx * dyy - dxy * dxy)
        + 2.0
            * (dy * dz * (dxy * dxz - dyz * dxx)
                + dx * dz * (dxy * dyz - dxz * dyy)
                + dx * dy * (dxz * dyz - dxy * dzz));
    Some(Curvature {
        alpha_m,
        alpha_g,
        norm_grad: norm_grad2.sqrt(),
    })
}

/// `mInv2Dx` and `mInvDx2` of the stencils.
fn stencil_scales(dx: f32) -> (f32, f32) {
    let inv_2dx = (0.5 / f64::from(dx)) as f32;
    let inv_dx2 = (4.0 * f64::from(inv_2dx) * f64::from(inv_2dx)) as f32;
    (inv_2dx, inv_dx2)
}

/// One `LevelSetFilter` step on a float level set, or `None` when the grid is not one.
fn filter_steps(value: &GeoData, steps: usize, step: impl Fn(&mut Tree<f32>, f32)) -> GeoData {
    let Some(dx) = socket_grid(value).and_then(|g| level_set_voxel_size(g)) else {
        return GeoData::default();
    };
    edit_grid(value, |grid| {
        if let GridStorage::Float(tree) = &mut grid.data {
            for _ in 0..steps {
                step(tree, dx);
                track(tree, dx);
            }
        }
    })
}

fn count(iterations: i32) -> usize {
    usize::try_from(iterations).unwrap_or(0)
}

/// `GeometryNodeSDFGridOffset`: moves the surface outwards by `distance` in steps of at most
/// half a voxel. A grid that is not a level set gives a null grid.
#[must_use]
pub fn sdf_grid_offset(value: &GeoData, distance: f32) -> GeoData {
    let Some(dx) = socket_grid(value).and_then(|g| level_set_voxel_size(g)) else {
        return GeoData::default();
    };
    let value_offset = -distance;
    let cfl = 0.5 * dx;
    let offset = value_offset.abs();
    edit_grid(value, |grid| {
        let GridStorage::Float(tree) = &mut grid.data else {
            return;
        };
        let mut dist = 0.0_f32;
        while offset - dist > 0.001 * cfl {
            let delta = (offset - dist).min(cfl);
            dist += delta;
            let shift = delta.copysign(value_offset);
            for leaf in tree.leaves_mut() {
                for o in 0..LEAF_SIZE {
                    if leaf.active.get(o) {
                        leaf.values[o] += shift;
                    }
                }
            }
            track(tree, dx);
        }
    })
}

/// `GeometryNodeSDFGridMean`: `iterations` box filters of half-width `width`.
#[must_use]
pub fn sdf_grid_mean(value: &GeoData, width: i32, iterations: i32) -> GeoData {
    if width <= 0 || iterations <= 0 {
        return edit_grid(value, |_| {});
    }
    filter_steps(value, count(iterations), |tree, _| {
        let frac = 1.0 / (2 * width + 1) as f32;
        for axis in 0..3 {
            let step = IVec3::AXES[axis];
            pass(tree, |t, c| {
                let sum = (-width..=width).fold(0.0_f32, |s, i| s + t.value(c + step * i));
                sum * frac
            });
        }
    })
}

/// `GeometryNodeSDFGridMedian`.
#[must_use]
pub fn sdf_grid_median(value: &GeoData, width: i32, iterations: i32) -> GeoData {
    if width <= 0 || iterations <= 0 {
        return edit_grid(value, |_| {});
    }
    filter_steps(value, count(iterations), |tree, _| {
        pass(tree, |t, c| median_at(t, c, width));
    })
}

/// `GeometryNodeSDFGridLaplacian`: Laplacian flow with `dt = dx^2 / 6`.
#[must_use]
pub fn sdf_grid_laplacian(value: &GeoData, iterations: i32) -> GeoData {
    if iterations <= 0 {
        return edit_grid(value, |_| {});
    }
    filter_steps(value, count(iterations), |tree, dx| {
        let dt = dx * dx / 6.0;
        let (_, inv_dx2) = stencil_scales(dx);
        pass(tree, |t, c| {
            let v = |o: IVec3| t.value(c + o);
            let sum = v(-IVec3::X)
                + v(IVec3::X)
                + v(-IVec3::Y)
                + v(IVec3::Y)
                + v(-IVec3::Z)
                + v(IVec3::Z)
                - 6.0 * v(IVec3::ZERO);
            v(IVec3::ZERO) + dt * (inv_dx2 * sum)
        });
    })
}

/// `GeometryNodeSDFGridMeanCurvature`: mean curvature flow with `dt = dx^2 / 3`.
#[must_use]
pub fn sdf_grid_mean_curvature(value: &GeoData, iterations: i32) -> GeoData {
    if iterations <= 0 {
        return edit_grid(value, |_| {});
    }
    filter_steps(value, count(iterations), |tree, dx| {
        let dt = dx * dx / 3.0;
        let (_, inv_dx2) = stencil_scales(dx);
        pass(tree, |t, c| {
            let flow = curvature(t, c).map_or(0.0, |k| {
                (k.alpha_m * f64::from(inv_dx2) / (2.0 * k.norm_grad * k.norm_grad)) as f32
            });
            t.value(c) + dt * flow
        });
    })
}

/// `GeometryNodeSDFGridFillet`: flows only where the smaller principal curvature is negative.
#[must_use]
pub fn sdf_grid_fillet(value: &GeoData, iterations: i32) -> GeoData {
    if iterations <= 0 {
        return edit_grid(value, |_| {});
    }
    filter_steps(value, count(iterations), |tree, dx| {
        let dt = dx * dx / 3.0;
        let (inv_2dx, inv_dx2) = stencil_scales(dx);
        pass(tree, |t, c| {
            let phi = t.value(c);
            let kappa = curvature(t, c).map_or(0.0, |k| {
                let mean = k.alpha_m * f64::from(inv_2dx) / k.norm_grad.powi(3);
                let tmp =
                    (mean * mean - k.alpha_g * f64::from(inv_dx2) / k.norm_grad.powi(4)).sqrt();
                (mean - tmp) as f32
            });
            if kappa < 0.0 { phi + dt * kappa } else { phi }
        });
    })
}
