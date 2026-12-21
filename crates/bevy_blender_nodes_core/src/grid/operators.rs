//! Differential grid operators: `Gradient`, `Laplacian`, `Divergence`, and `Curl`.
//!
//! Finite differences and affine transform pushforwards match `OpenVDB` `tools/GridOperators.h`.

use super::tree::{Leaf, Tree, offset_coord};
use super::{GridClass, GridStorage, VolumeGrid};
use bevy_math::{DMat3, DMat4, DVec3, IVec3, Vec3};

fn linear_inv_transpose(transform: DMat4) -> DMat3 {
    let m = DMat3::from_cols(
        transform.x_axis.truncate(),
        transform.y_axis.truncate(),
        transform.z_axis.truncate(),
    );
    if m.determinant().abs() <= 1.0e-18 {
        return DMat3::ZERO;
    }
    m.inverse().transpose()
}

fn index_gradient_f32(tree: &Tree<f32>, c: IVec3) -> DVec3 {
    let dx = 0.5 * f64::from(tree.value(c + IVec3::X) - tree.value(c - IVec3::X));
    let dy = 0.5 * f64::from(tree.value(c + IVec3::Y) - tree.value(c - IVec3::Y));
    let dz = 0.5 * f64::from(tree.value(c + IVec3::Z) - tree.value(c - IVec3::Z));
    DVec3::new(dx, dy, dz)
}

fn index_gradient_vec3_comp(tree: &Tree<Vec3>, c: IVec3, comp: usize) -> DVec3 {
    let dx = 0.5 * f64::from(tree.value(c + IVec3::X)[comp] - tree.value(c - IVec3::X)[comp]);
    let dy = 0.5 * f64::from(tree.value(c + IVec3::Y)[comp] - tree.value(c - IVec3::Y)[comp]);
    let dz = 0.5 * f64::from(tree.value(c + IVec3::Z)[comp] - tree.value(c - IVec3::Z)[comp]);
    DVec3::new(dx, dy, dz)
}

/// `GeometryNodeGridGradient` (`Float` -> `Vec3`).
#[must_use]
pub fn grid_gradient(grid: &VolumeGrid) -> VolumeGrid {
    let GridStorage::Float(in_tree) = &grid.data else {
        return VolumeGrid {
            class: GridClass::Unknown,
            transform: grid.transform,
            data: GridStorage::Vec3(Tree::new(Vec3::ZERO)),
        };
    };
    let mut dense = in_tree.clone();
    dense.voxelize_active_tiles();
    let ijt = linear_inv_transpose(grid.transform);
    let mut out = Tree::new(Vec3::ZERO);
    for leaf in dense.leaves() {
        let mut out_leaf = Leaf::filled(leaf.origin, Vec3::ZERO, false);
        for offset in leaf.active.iter() {
            let c = leaf.origin + offset_coord(offset);
            let g = ijt * index_gradient_f32(&dense, c);
            out_leaf.values[offset] = Vec3::new(g.x as f32, g.y as f32, g.z as f32);
            out_leaf.active.set(offset, true);
        }
        if !out_leaf.active.is_empty() {
            out.insert_leaf(out_leaf);
        }
    }
    VolumeGrid {
        class: GridClass::Unknown,
        transform: grid.transform,
        data: GridStorage::Vec3(out),
    }
}

/// `GeometryNodeGridLaplacian` (`Float` -> `Float`).
#[must_use]
pub fn grid_laplacian(grid: &VolumeGrid) -> VolumeGrid {
    let GridStorage::Float(in_tree) = &grid.data else {
        return VolumeGrid {
            class: GridClass::Unknown,
            transform: grid.transform,
            data: GridStorage::Float(Tree::new(0.0)),
        };
    };
    let mut dense = in_tree.clone();
    dense.voxelize_active_tiles();
    let ijt = linear_inv_transpose(grid.transform);
    // trace(J^{-T} H J^{-1}) = sum_{i,j} H_{i,j} * (J^{-T} * J^{-1})_{i,j} = sum_{i,j} H_{i,j} * dot(col_i(ijt), col_j(ijt))
    let m_inv_t = ijt;
    let metric = m_inv_t.transpose() * m_inv_t;
    let mut out = Tree::new(0.0_f32);
    for leaf in dense.leaves() {
        let mut out_leaf = Leaf::filled(leaf.origin, 0.0_f32, false);
        for offset in leaf.active.iter() {
            let c = leaf.origin + offset_coord(offset);
            let v0 = f64::from(dense.value(c));
            let dxx = f64::from(dense.value(c + IVec3::X)) + f64::from(dense.value(c - IVec3::X))
                - 2.0 * v0;
            let dyy = f64::from(dense.value(c + IVec3::Y)) + f64::from(dense.value(c - IVec3::Y))
                - 2.0 * v0;
            let dzz = f64::from(dense.value(c + IVec3::Z)) + f64::from(dense.value(c - IVec3::Z))
                - 2.0 * v0;
            let dxy = 0.25
                * (f64::from(dense.value(c + IVec3::new(1, 1, 0)))
                    - f64::from(dense.value(c + IVec3::new(1, -1, 0)))
                    - f64::from(dense.value(c + IVec3::new(-1, 1, 0)))
                    + f64::from(dense.value(c + IVec3::new(-1, -1, 0))));
            let dxz = 0.25
                * (f64::from(dense.value(c + IVec3::new(1, 0, 1)))
                    - f64::from(dense.value(c + IVec3::new(1, 0, -1)))
                    - f64::from(dense.value(c + IVec3::new(-1, 0, 1)))
                    + f64::from(dense.value(c + IVec3::new(-1, 0, -1))));
            let dyz = 0.25
                * (f64::from(dense.value(c + IVec3::new(0, 1, 1)))
                    - f64::from(dense.value(c + IVec3::new(0, 1, -1)))
                    - f64::from(dense.value(c + IVec3::new(0, -1, 1)))
                    + f64::from(dense.value(c + IVec3::new(0, -1, -1))));
            let lap = metric.x_axis.x * dxx
                + metric.y_axis.y * dyy
                + metric.z_axis.z * dzz
                + 2.0 * (metric.x_axis.y * dxy + metric.x_axis.z * dxz + metric.y_axis.z * dyz);
            out_leaf.values[offset] = lap as f32;
            out_leaf.active.set(offset, true);
        }
        if !out_leaf.active.is_empty() {
            out.insert_leaf(out_leaf);
        }
    }
    VolumeGrid {
        class: GridClass::Unknown,
        transform: grid.transform,
        data: GridStorage::Float(out),
    }
}

/// `GeometryNodeGridDivergence` (`Vec3` -> `Float`).
#[must_use]
pub fn grid_divergence(grid: &VolumeGrid) -> VolumeGrid {
    let GridStorage::Vec3(in_tree) = &grid.data else {
        return VolumeGrid {
            class: GridClass::Unknown,
            transform: grid.transform,
            data: GridStorage::Float(Tree::new(0.0)),
        };
    };
    let mut dense = in_tree.clone();
    dense.voxelize_active_tiles();
    let ijt = linear_inv_transpose(grid.transform);
    let mut out = Tree::new(0.0_f32);
    for leaf in dense.leaves() {
        let mut out_leaf = Leaf::filled(leaf.origin, 0.0_f32, false);
        for offset in leaf.active.iter() {
            let c = leaf.origin + offset_coord(offset);
            let gx = ijt * index_gradient_vec3_comp(&dense, c, 0);
            let gy = ijt * index_gradient_vec3_comp(&dense, c, 1);
            let gz = ijt * index_gradient_vec3_comp(&dense, c, 2);
            out_leaf.values[offset] = (gx.x + gy.y + gz.z) as f32;
            out_leaf.active.set(offset, true);
        }
        if !out_leaf.active.is_empty() {
            out.insert_leaf(out_leaf);
        }
    }
    VolumeGrid {
        class: GridClass::Unknown,
        transform: grid.transform,
        data: GridStorage::Float(out),
    }
}

/// `GeometryNodeGridCurl` (`Vec3` -> `Vec3`).
#[must_use]
pub fn grid_curl(grid: &VolumeGrid) -> VolumeGrid {
    let GridStorage::Vec3(in_tree) = &grid.data else {
        return VolumeGrid {
            class: GridClass::Unknown,
            transform: grid.transform,
            data: GridStorage::Vec3(Tree::new(Vec3::ZERO)),
        };
    };
    let mut dense = in_tree.clone();
    dense.voxelize_active_tiles();
    let ijt = linear_inv_transpose(grid.transform);
    let mut out = Tree::new(Vec3::ZERO);
    for leaf in dense.leaves() {
        let mut out_leaf = Leaf::filled(leaf.origin, Vec3::ZERO, false);
        for offset in leaf.active.iter() {
            let c = leaf.origin + offset_coord(offset);
            let r0 = ijt * index_gradient_vec3_comp(&dense, c, 0);
            let r1 = ijt * index_gradient_vec3_comp(&dense, c, 1);
            let r2 = ijt * index_gradient_vec3_comp(&dense, c, 2);
            out_leaf.values[offset] = Vec3::new(
                (r2.y - r1.z) as f32,
                (r0.z - r2.x) as f32,
                (r1.x - r0.y) as f32,
            );
            out_leaf.active.set(offset, true);
        }
        if !out_leaf.active.is_empty() {
            out.insert_leaf(out_leaf);
        }
    }
    VolumeGrid {
        class: GridClass::Unknown,
        transform: grid.transform,
        data: GridStorage::Vec3(out),
    }
}
