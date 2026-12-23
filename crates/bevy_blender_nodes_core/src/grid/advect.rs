//! `GeometryNodeGridAdvect`: `OpenVDB`'s `VolumeAdvection` (`tools/VolumeAdvect.h`) with a
//! collocated velocity grid, one sub-step and `BoxSampler`s, and the `VelocityIntegrator`
//! of `tools/VelocityFields.h`.

use super::level_set::uniform_voxel_size;
use super::morph::{Connectivity, TilePolicy, dilate, offsets};
use super::prune::prune_inactive;
use super::sample::{Sampled, box_sample};
use super::sockets::{grid_value, socket_grid};
use super::tree::Tree;
use super::value::VoxelMath;
use super::{GridStorage, VolumeGrid};
use crate::GeoData;
use bevy_math::{DMat4, DVec3, IVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// `Integration Scheme` of Advect Grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdvectScheme {
    /// `SEMI`.
    SemiLagrangian,
    /// `MID`.
    Midpoint,
    /// `RK3`.
    RungeKutta3,
    /// `RK4`.
    RungeKutta4,
    /// `MAC`.
    MacCormack,
    /// `BFECC`.
    Bfecc,
}

impl AdvectScheme {
    const fn order(self) -> usize {
        match self {
            Self::SemiLagrangian | Self::MacCormack | Self::Bfecc => 1,
            Self::Midpoint => 2,
            Self::RungeKutta3 => 3,
            Self::RungeKutta4 => 4,
        }
    }

    const fn second_order(self) -> bool {
        matches!(self, Self::MacCormack | Self::Bfecc)
    }
}

/// `Limiter` of Advect Grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdvectLimiter {
    /// `NO_LIMITER`.
    None,
    /// `CLAMP`.
    Clamp,
    /// `REVERT`.
    Revert,
}

/// Voxel arithmetic of the advection, done in `float` and cast back like `OpenVDB`.
trait Advected: Sampled + VoxelMath {
    /// `out0 += 0.5 * (in0 - out1)`.
    fn mac(out0: Self, in0: Self, out1: Self) -> Self;
    /// `0.5 * (3 * in0 - out1)`.
    fn bfecc(in0: Self, out1: Self) -> Self;
    /// `isApproxEqual(value, background, Delta<ValueT>::value())`.
    fn is_background(self, background: Self) -> bool;
}

impl Advected for f32 {
    fn mac(out0: Self, in0: Self, out1: Self) -> Self {
        out0 + 0.5 * (in0 - out1)
    }
    fn bfecc(in0: Self, out1: Self) -> Self {
        0.5 * (3.0 * in0 - out1)
    }
    fn is_background(self, background: Self) -> bool {
        (self - background).abs() <= 1e-5
    }
}

impl Advected for i32 {
    fn mac(out0: Self, in0: Self, out1: Self) -> Self {
        (out0 as f32 + 0.5 * in0.wrapping_sub(out1) as f32) as Self
    }
    fn bfecc(in0: Self, out1: Self) -> Self {
        (0.5 * (3.0 * in0 as f32 - out1 as f32)) as Self
    }
    fn is_background(self, background: Self) -> bool {
        self == background
    }
}

impl Advected for Vec3 {
    fn mac(out0: Self, in0: Self, out1: Self) -> Self {
        out0 + 0.5 * (in0 - out1)
    }
    fn bfecc(in0: Self, out1: Self) -> Self {
        0.5 * (3.0 * in0 - out1)
    }
    fn is_background(self, background: Self) -> bool {
        self == background
    }
}

/// The velocity grid and the advected grid's transform.
struct Field<'a> {
    velocity: &'a Tree<Vec3>,
    velocity_to_index: DMat4,
    index_to_world: DMat4,
    world_to_index: DMat4,
}

impl Field<'_> {
    fn sample(&self, p: Vec3) -> Vec3 {
        let index = self.velocity_to_index.transform_point3(p.as_dvec3());
        box_sample(self.velocity, index)
    }

    /// `VelocityIntegrator::rungeKutta`: the world position `c` moves to after `dt`.
    fn integrate(&self, order: usize, dt: f32, c: IVec3) -> DVec3 {
        let world = self.index_to_world.transform_point3(c.as_dvec3());
        let p = world.as_vec3();
        let v0 = self.sample(p);
        let step = match order {
            1 => dt * v0,
            2 => dt * self.sample(p + 0.5 * dt * v0),
            3 => {
                let v1 = self.sample(p + 0.5 * dt * v0);
                let v2 = self.sample(p + dt * (2.0 * v1 - v0));
                dt * (v0 + 4.0 * v1 + v2) * (1.0_f64 / 6.0) as f32
            }
            _ => {
                let v1 = self.sample(p + 0.5 * dt * v0);
                let v2 = self.sample(p + 0.5 * dt * v1);
                let v3 = self.sample(p + dt * v2);
                dt * (v0 + 2.0 * (v1 + v2) + v3) * (1.0_f64 / 6.0) as f32
            }
        };
        world + step.as_dvec3()
    }

    fn index(&self, world: DVec3) -> DVec3 {
        self.world_to_index.transform_point3(world)
    }
}

/// `Advect::rk`: every active voxel of `out` sampled from `src` at its traced position.
fn rk<T: Advected>(
    out: &Tree<T>,
    src: &Tree<T>,
    field: &Field<'_>,
    order: usize,
    dt: f32,
) -> Vec<Vec<T>> {
    out.leaves()
        .map(|leaf| {
            let mut values = leaf.values.clone();
            for o in leaf.active.iter() {
                let p = field.index(field.integrate(order, dt, leaf.coord(o)));
                values[o] = box_sample(src, p);
            }
            values
        })
        .collect()
}

fn store<T: Copy>(out: &mut Tree<T>, buffers: Vec<Vec<T>>) {
    for (leaf, values) in out.leaves_mut().zip(buffers) {
        leaf.values = values;
    }
}

/// `MAC` and `BFECC` corrections of the forward values against `input`.
fn correct<T: Advected>(out: &mut Tree<T>, input: &Tree<T>, backward: &[Vec<T>], mac: bool) {
    for (leaf, back) in out.leaves_mut().zip(backward) {
        for o in leaf.active.iter() {
            let original = input.value(leaf.coord(o));
            leaf.values[o] = if mac {
                T::mac(leaf.values[o], original, back[o])
            } else {
                T::bfecc(original, back[o])
            };
        }
    }
}

/// `Advect::limiter`: clamps or reverts second order values, then turns voxels at the
/// background off.
fn limit<T: Advected>(
    out: &mut Tree<T>,
    input: &Tree<T>,
    field: &Field<'_>,
    dt: f32,
    limiter: Option<AdvectLimiter>,
) {
    let background = input.background();
    for leaf in out.leaves_mut() {
        for o in leaf.active.iter() {
            let mut value = leaf.values[o];
            if let Some(limiter) = limiter {
                let p = field.index(field.integrate(1, dt, leaf.coord(o)));
                let base = p.floor().as_ivec3();
                let data: [T; 8] = std::array::from_fn(|i| {
                    let i = i as i32;
                    input.value(base + IVec3::new(i >> 2, (i >> 1) & 1, i & 1))
                });
                let (lo, hi) = data[1..].iter().fold((data[0], data[0]), |(lo, hi), &v| {
                    (
                        if v.less(lo) { v } else { lo },
                        if hi.less(v) { v } else { hi },
                    )
                });
                if limiter == AdvectLimiter::Clamp {
                    value = if lo.less(value) {
                        if value.less(hi) { value } else { hi }
                    } else {
                        lo
                    };
                } else if value.less(lo) || hi.less(value) {
                    value = box_sample(input, p);
                }
            }
            if value.is_background(background) {
                value = background;
                leaf.active.set(o, false);
            }
            leaf.values[o] = value;
        }
    }
}

fn cook<T: Advected>(
    out: &mut Tree<T>,
    input: &Tree<T>,
    field: &Field<'_>,
    dt: f32,
    scheme: AdvectScheme,
    limiter: AdvectLimiter,
) {
    let forward = rk(out, input, field, scheme.order(), dt);
    store(out, forward);
    if scheme.second_order() {
        let backward = rk(out, out, field, 1, -dt);
        correct(out, input, &backward, scheme == AdvectScheme::MacCormack);
        if scheme == AdvectScheme::Bfecc {
            let again = rk(out, out, field, 1, dt);
            store(out, again);
        }
    }
    let limiter = (scheme.second_order() && limiter != AdvectLimiter::None).then_some(limiter);
    limit(out, input, field, dt, limiter);
    prune_inactive(out);
}

/// `mMaxVelocity`: the largest speed of any stored velocity or the background.
fn max_speed(velocity: &Tree<Vec3>) -> f64 {
    let leaves = velocity.leaves().flat_map(|l| l.values.iter().copied());
    let tiles = velocity.tiles().map(|t| t.value);
    leaves
        .chain(tiles)
        .chain([velocity.background()])
        .map(|v| f64::from(v.length()))
        .fold(f64::NEG_INFINITY, f64::max)
}

fn advect_tree<T: Advected>(
    input: &Tree<T>,
    field: &Field<'_>,
    dx: f64,
    time_step: f64,
    scheme: AdvectScheme,
    limiter: AdvectLimiter,
) -> Tree<T> {
    let mut out = input.clone();
    let distance = (max_speed(field.velocity) * time_step.abs() / dx).ceil();
    let steps = distance.max(0.0) as usize;
    if steps > 0 {
        dilate(
            &mut out,
            steps,
            &offsets(Connectivity::Face),
            TilePolicy::Expand,
        );
    }
    // The method of characteristics traces backwards.
    cook(&mut out, input, field, (-time_step) as f32, scheme, limiter);
    out
}

/// `GeometryNodeGridAdvect`. A null velocity grid or a grid without uniform voxels leaves
/// the grid unchanged; a boolean grid gives a null grid, as Blender cannot advect it.
#[must_use]
pub fn advect_grid(
    value: &GeoData,
    velocity: &GeoData,
    time_step: f32,
    scheme: AdvectScheme,
    limiter: AdvectLimiter,
) -> GeoData {
    let Some(grid) = socket_grid(value) else {
        return GeoData::default();
    };
    let Some(velocity_grid) = socket_grid(velocity) else {
        return value.clone();
    };
    let GridStorage::Vec3(velocity_tree) = &velocity_grid.data else {
        return value.clone();
    };
    let Some(dx) = uniform_voxel_size(grid.transform) else {
        return value.clone();
    };
    let field = Field {
        velocity: velocity_tree,
        velocity_to_index: velocity_grid.transform.inverse(),
        index_to_world: grid.transform,
        world_to_index: grid.transform.inverse(),
    };
    let dt = f64::from(time_step);
    let data = match &grid.data {
        GridStorage::Float(t) => {
            GridStorage::Float(advect_tree(t, &field, dx, dt, scheme, limiter))
        }
        GridStorage::Int(t) => GridStorage::Int(advect_tree(t, &field, dx, dt, scheme, limiter)),
        GridStorage::Vec3(t) => GridStorage::Vec3(advect_tree(t, &field, dx, dt, scheme, limiter)),
        GridStorage::Bool(_) => return GeoData::default(),
    };
    grid_value(Arc::new(VolumeGrid {
        class: grid.class,
        transform: grid.transform,
        data,
    }))
}
