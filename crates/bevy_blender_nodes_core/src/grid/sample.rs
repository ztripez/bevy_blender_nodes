//! `GeometryNodeSampleGrid` and `GeometryNodeSampleGridIndex`, with `OpenVDB`'s
//! `PointSampler`, `BoxSampler` and `QuadraticSampler` arithmetic.

use super::sockets::socket_grid;
use super::tree::Tree;
use super::value::GridValue;
use super::{GridStorage, VolumeGrid};
use crate::GeoData;
use bevy_math::{DVec3, IVec3, Vec3};
use serde::{Deserialize, Serialize};

/// `Interpolation` of Sample Grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridInterpolation {
    /// `PointSampler`.
    Nearest,
    /// `BoxSampler`.
    TriLinear,
    /// `QuadraticSampler`.
    TriQuadratic,
}

/// Voxel arithmetic of the samplers, which compute in double precision and cast back.
pub(super) trait Sampled: Copy {
    /// `a + ValueT((b - a) * w)`.
    fn lerp(a: Self, b: Self, w: f64) -> Self;
    /// One parabola fit through `v[0..3]` evaluated at `w`.
    fn quadratic(v: [Self; 3], w: f64) -> Self;
}

impl Sampled for f32 {
    fn lerp(a: Self, b: Self, w: f64) -> Self {
        a + (f64::from(b - a) * w) as Self
    }
    fn quadratic(v: [Self; 3], w: f64) -> Self {
        let qa = (0.5 * f64::from(v[0] + v[2]) - f64::from(v[1])) as Self;
        let qb = (0.5 * f64::from(v[2] - v[0])) as Self;
        let qc = v[1];
        (w * (w * f64::from(qa) + f64::from(qb)) + f64::from(qc)) as Self
    }
}

impl Sampled for i32 {
    fn lerp(a: Self, b: Self, w: f64) -> Self {
        a.wrapping_add((f64::from(b.wrapping_sub(a)) * w) as Self)
    }
    fn quadratic(v: [Self; 3], w: f64) -> Self {
        let qa = (0.5 * f64::from(v[0].wrapping_add(v[2])) - f64::from(v[1])) as Self;
        let qb = (0.5 * f64::from(v[2].wrapping_sub(v[0]))) as Self;
        let qc = v[1];
        (w * (w * f64::from(qa) + f64::from(qb)) + f64::from(qc)) as Self
    }
}

impl Sampled for Vec3 {
    fn lerp(a: Self, b: Self, w: f64) -> Self {
        Self::from_array([0, 1, 2].map(|i| f32::lerp(a[i], b[i], w)))
    }
    fn quadratic(v: [Self; 3], w: f64) -> Self {
        Self::from_array([0, 1, 2].map(|i| f32::quadratic([v[0][i], v[1][i], v[2][i]], w)))
    }
}

fn floor(p: DVec3) -> IVec3 {
    p.floor().as_ivec3()
}

pub(super) fn box_sample<T: Sampled>(tree: &Tree<T>, p: DVec3) -> T {
    let i = floor(p);
    let uvw = p - i.as_dvec3();
    let v = |dx, dy, dz| tree.value(i + IVec3::new(dx, dy, dz));
    let z = |dx, dy| T::lerp(v(dx, dy, 0), v(dx, dy, 1), uvw.z);
    let y = |dx| T::lerp(z(dx, 0), z(dx, 1), uvw.y);
    T::lerp(y(0), y(1), uvw.x)
}

fn quadratic_sample<T: Sampled>(tree: &Tree<T>, p: DVec3) -> T {
    let i = floor(p);
    let uvw = p - i.as_dvec3();
    let lo = i - IVec3::ONE;
    let vx = [0, 1, 2].map(|dx| {
        let vy = [0, 1, 2].map(|dy| {
            let vz = [0, 1, 2].map(|dz| tree.value(lo + IVec3::new(dx, dy, dz)));
            T::quadratic(vz, uvw.z)
        });
        T::quadratic(vy, uvw.y)
    });
    T::quadratic(vx, uvw.x)
}

/// `Round` of each component: `floor(x + 0.5)`.
fn nearest<T: Copy>(tree: &Tree<T>, p: DVec3) -> T {
    tree.value((p + 0.5).floor().as_ivec3())
}

fn sample_typed<T: Sampled>(tree: &Tree<T>, p: DVec3, mode: GridInterpolation) -> T {
    match mode {
        GridInterpolation::Nearest => nearest(tree, p),
        GridInterpolation::TriLinear => box_sample(tree, p),
        GridInterpolation::TriQuadratic => quadratic_sample(tree, p),
    }
}

/// Index-space position of an object-space position.
fn world_to_index(grid: &VolumeGrid, position: Vec3) -> DVec3 {
    grid.transform
        .inverse()
        .transform_point3(position.as_dvec3())
}

/// `GeometryNodeSampleGrid` at one position; zero for a null grid. Boolean grids are always
/// sampled at the nearest voxel.
#[must_use]
pub fn sample_grid(value: &GeoData, position: Vec3, mode: GridInterpolation) -> GridValue {
    let Some(grid) = socket_grid(value) else {
        return GridValue::Float(0.0);
    };
    let p = world_to_index(grid, position);
    match &grid.data {
        GridStorage::Float(t) => GridValue::Float(sample_typed(t, p, mode)),
        GridStorage::Int(t) => GridValue::Int(sample_typed(t, p, mode)),
        GridStorage::Bool(t) => GridValue::Bool(nearest(t, p)),
        GridStorage::Vec3(t) => GridValue::Vec3(sample_typed(t, p, mode)),
    }
}

/// `GeometryNodeSampleGridIndex`: the value stored at voxel `index`; zero for a null grid.
#[must_use]
pub fn sample_grid_index(value: &GeoData, index: IVec3) -> GridValue {
    let Some(grid) = socket_grid(value) else {
        return GridValue::Float(0.0);
    };
    match &grid.data {
        GridStorage::Float(t) => GridValue::Float(t.value(index)),
        GridStorage::Int(t) => GridValue::Int(t.value(index)),
        GridStorage::Bool(t) => GridValue::Bool(t.value(index)),
        GridStorage::Vec3(t) => GridValue::Vec3(t.value(index)),
    }
}
