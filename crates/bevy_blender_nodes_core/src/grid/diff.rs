//! Differential operators on grids: `OpenVDB`'s `tools::gradient`, `divergence`, `curl` and
//! `laplacian` with second-order central differences.
//!
//! The result copies the input topology with zero values, voxelizes active tiles, evaluates the
//! operator at every active voxel and prunes constant leaves, like `gridop::GridOperator`.

use super::prune::prune_tolerance;
use super::sockets::{grid_value, socket_grid};
use super::tree::{LEAF_SIZE, Leaf, Tree};
use super::value::VoxelMath;
use super::{GridClass, GridStorage, VolumeGrid};
use crate::GeoData;
use bevy_math::{DMat3, DVec3, IVec3, Vec3};
use std::sync::Arc;

/// Index-to-world mapping of derivatives: the inverse linear part of the transform.
struct Map {
    /// `J^-1`.
    inv: DMat3,
    /// `J^-T`, mapping index-space gradients to world space.
    inv_t: DMat3,
}

impl Map {
    fn of(grid: &VolumeGrid) -> Self {
        let inv = DMat3::from_mat4(grid.transform).inverse();
        Self {
            inv,
            inv_t: inv.transpose(),
        }
    }
}

/// `D1<CD_2ND>` along `axis`: `(v(+1) - v(-1)) * 0.5`.
fn d1<T: Copy>(tree: &Tree<T>, c: IVec3, axis: usize, sub: impl Fn(T, T) -> f32) -> f32 {
    let step = IVec3::AXES[axis];
    sub(tree.value(c + step), tree.value(c - step)) * 0.5
}

fn index_gradient(tree: &Tree<f32>, c: IVec3) -> DVec3 {
    Vec3::from_array([0, 1, 2].map(|a| d1(tree, c, a, |p, m| p - m))).as_dvec3()
}

/// `∂F_i/∂x_j` in world space: row `i` is the world gradient of component `i`.
fn vector_jacobian(tree: &Tree<Vec3>, c: IVec3, map: &Map) -> [DVec3; 3] {
    [0, 1, 2].map(|i| {
        let g = Vec3::from_array([0, 1, 2].map(|a| d1(tree, c, a, |p, m| p[i] - m[i])));
        map.inv_t * g.as_dvec3()
    })
}

/// `Laplacian<MapT, CD_SECOND>`: trace of the world-space Hessian.
fn laplacian_at(tree: &Tree<f32>, c: IVec3, map: &Map) -> f32 {
    let v = |o: IVec3| tree.value(c + o);
    let center = v(IVec3::ZERO);
    let entry = |a: usize, b: usize| {
        let (ea, eb) = (IVec3::AXES[a], IVec3::AXES[b]);
        let d2 = if a == b {
            v(ea) + v(-ea) - 2.0 * center
        } else {
            0.25 * (v(ea + eb) + v(-ea - eb) - v(ea - eb) - v(eb - ea))
        };
        f64::from(d2)
    };
    let h = DMat3::from_cols_array_2d(&[0, 1, 2].map(|a| [0, 1, 2].map(|b| entry(a, b))));
    let world = map.inv_t * h * map.inv;
    (world.x_axis.x + world.y_axis.y + world.z_axis.z) as f32
}

/// Applies `op` at every active voxel of a zero-valued copy of `input`'s topology.
fn operate<T: Copy, U: VoxelMath>(input: &Tree<T>, op: impl Fn(IVec3) -> U) -> Tree<U> {
    let mut out = input.map(|_| U::default());
    let tiles: Vec<_> = out.tiles().filter(|t| t.active).copied().collect();
    for tile in tiles {
        out.insert_leaf(Leaf::filled(tile.origin, tile.value, true));
    }
    for leaf in out.leaves_mut() {
        for offset in 0..LEAF_SIZE {
            if leaf.active.get(offset) {
                leaf.values[offset] = op(leaf.coord(offset));
            }
        }
    }
    prune_tolerance(&mut out, U::default());
    out
}

fn result(grid: &VolumeGrid, data: GridStorage) -> GeoData {
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: grid.transform,
        data,
    }))
}

/// A float or vector grid, converted on the link like Blender.
fn float_input(value: &GeoData) -> Option<(&VolumeGrid, Tree<f32>)> {
    let grid = socket_grid(value)?;
    let tree = match &grid.data {
        GridStorage::Float(t) => t.clone(),
        other => match super::sockets::convert_storage(other, super::GridValueType::Float) {
            GridStorage::Float(t) => t,
            _ => return None,
        },
    };
    Some((grid, tree))
}

fn vector_input(value: &GeoData) -> Option<(&VolumeGrid, Tree<Vec3>)> {
    let grid = socket_grid(value)?;
    match super::sockets::convert_storage(&grid.data, super::GridValueType::Vec3) {
        GridStorage::Vec3(t) => Some((grid, t)),
        _ => None,
    }
}

/// `GeometryNodeGridGradient`.
#[must_use]
pub fn grid_gradient(value: &GeoData) -> GeoData {
    float_input(value).map_or_else(GeoData::default, |(grid, tree)| {
        let map = Map::of(grid);
        let out = operate(&tree, |c| (map.inv_t * index_gradient(&tree, c)).as_vec3());
        result(grid, GridStorage::Vec3(out))
    })
}

/// `GeometryNodeGridLaplacian`.
#[must_use]
pub fn grid_laplacian(value: &GeoData) -> GeoData {
    float_input(value).map_or_else(GeoData::default, |(grid, tree)| {
        let map = Map::of(grid);
        let out = operate(&tree, |c| laplacian_at(&tree, c, &map));
        result(grid, GridStorage::Float(out))
    })
}

/// `GeometryNodeGridDivergence`.
#[must_use]
pub fn grid_divergence(value: &GeoData) -> GeoData {
    vector_input(value).map_or_else(GeoData::default, |(grid, tree)| {
        let map = Map::of(grid);
        let out = operate(&tree, |c| {
            let j = vector_jacobian(&tree, c, &map);
            (0..3).map(|i| j[i][i] as f32).sum::<f32>()
        });
        result(grid, GridStorage::Float(out))
    })
}

/// `GeometryNodeGridCurl`.
#[must_use]
pub fn grid_curl(value: &GeoData) -> GeoData {
    vector_input(value).map_or_else(GeoData::default, |(grid, tree)| {
        let map = Map::of(grid);
        let out = operate(&tree, |c| {
            let m = vector_jacobian(&tree, c, &map).map(DVec3::as_vec3);
            Vec3::new(m[2].y - m[1].z, m[0].z - m[2].x, m[1].x - m[0].y)
        });
        result(grid, GridStorage::Vec3(out))
    })
}
