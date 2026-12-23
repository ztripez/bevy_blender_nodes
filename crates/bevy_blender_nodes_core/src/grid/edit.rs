//! Grid nodes that change a grid's metadata or crop its voxels: Set Grid Background,
//! Set Grid Transform, Grid Info and Clip Grid, plus Blender's implicit grid conversion.

use super::sockets::{convert_storage, grid_value, socket_grid};
use super::tree::{LEAF_DIM, LEAF_SIZE, Leaf, Tree};
use super::value::{GridValue, VoxelMath};
use super::{GridStorage, GridValueType, VolumeGrid, with_tree};
use crate::GeoData;
use bevy_math::{DMat3, IVec3, Mat4};
use std::sync::Arc;

/// A grid socket value converted to `value_type`, as Blender converts grids on a link
/// between sockets of different types. A null grid stays null.
#[must_use]
pub fn convert_grid(value: &GeoData, value_type: GridValueType) -> GeoData {
    let Some(grid) = socket_grid(value) else {
        return GeoData::default();
    };
    if grid.value_type() == value_type {
        return grid_value(Arc::clone(grid));
    }
    grid_value(Arc::new(VolumeGrid {
        class: grid.class,
        transform: grid.transform,
        data: convert_storage(&grid.data, value_type),
    }))
}

/// Applies `edit` to a copy of the socket's grid. A null grid stays null.
pub(super) fn edit_grid(value: &GeoData, edit: impl FnOnce(&mut VolumeGrid)) -> GeoData {
    let Some(grid) = socket_grid(value) else {
        return GeoData::default();
    };
    let mut grid = (**grid).clone();
    edit(&mut grid);
    grid_value(Arc::new(grid))
}

/// `RootNode::setBackground` with child updates: inactive values equal to the old background
/// take the new one, and those equal to its negation take the new negation.
fn set_background<T: VoxelMath>(tree: &mut Tree<T>, background: T, update_inactive: bool) {
    let old = tree.background();
    let replace = |v: &mut T| {
        if update_inactive || v.approx_eq(old) {
            *v = background;
        } else if v.approx_eq(old.negative()) {
            *v = background.negative();
        }
    };
    if update_inactive || old != background {
        for leaf in tree.leaves_mut() {
            for offset in 0..LEAF_SIZE {
                if !leaf.active.get(offset) {
                    replace(&mut leaf.values[offset]);
                }
            }
        }
        for tile in tree.tiles_mut().filter(|t| !t.active) {
            replace(&mut tile.value);
        }
    }
    tree.set_background_value(background);
}

/// `GeometryNodeSetGridBackground`.
#[must_use]
pub fn set_grid_background(
    value: &GeoData,
    background: GridValue,
    update_inactive: bool,
) -> GeoData {
    edit_grid(value, |grid| match &mut grid.data {
        GridStorage::Float(t) => set_background(t, f32::from_value(background), update_inactive),
        GridStorage::Int(t) => set_background(t, i32::from_value(background), update_inactive),
        GridStorage::Bool(t) => set_background(t, bool::from_value(background), update_inactive),
        GridStorage::Vec3(t) => {
            set_background(t, VoxelMath::from_value(background), update_inactive);
        }
    })
}

/// Whether `OpenVDB` accepts `matrix` as an affine map: the bottom row must be `0 0 0 1`
/// and the linear part must not be nearly singular.
#[must_use]
pub fn grid_transform_valid(matrix: Mat4) -> bool {
    let bottom = [
        matrix.x_axis.w,
        matrix.y_axis.w,
        matrix.z_axis.w,
        matrix.w_axis.w,
    ];
    #[allow(clippy::float_cmp)] // `OpenVDB`'s `isAffine` compares exactly.
    if bottom != [0.0, 0.0, 0.0, 1.0] {
        return false;
    }
    let det = DMat3::from_mat4(matrix.as_dmat4()).determinant();
    det.abs() >= 3.0 * 1e-15
}

/// The `Grid` output of `GeometryNodeSetGridTransform`; an invalid matrix keeps the grid's
/// transform.
#[must_use]
pub fn set_grid_transform(value: &GeoData, matrix: Mat4) -> GeoData {
    edit_grid(value, |grid| {
        if grid_transform_valid(matrix) {
            grid.transform = matrix.as_dmat4();
        }
    })
}

/// The `Is Valid` output of `GeometryNodeSetGridTransform`.
#[must_use]
pub fn set_grid_transform_valid(value: &GeoData, matrix: Mat4) -> bool {
    socket_grid(value).is_some() && grid_transform_valid(matrix)
}

/// The `Transform` output of `GeometryNodeGridInfo`; identity for a null grid.
#[must_use]
pub fn grid_transform(value: &GeoData) -> Mat4 {
    socket_grid(value).map_or(Mat4::IDENTITY, |grid| grid.transform.as_mat4())
}

/// The `Background Value` output of `GeometryNodeGridInfo`; zero for a null grid.
#[must_use]
pub fn grid_background(value: &GeoData) -> GridValue {
    socket_grid(value).map_or(GridValue::Float(0.0), |grid| match &grid.data {
        GridStorage::Float(t) => GridValue::Float(t.background()),
        GridStorage::Int(t) => GridValue::Int(t.background()),
        GridStorage::Bool(t) => GridValue::Bool(t.background()),
        GridStorage::Vec3(t) => GridValue::Vec3(t.background()),
    })
}

/// `Tree::clip`: every voxel outside the inclusive box `[lo, hi]` becomes inactive background.
fn clip_tree<T: Copy>(tree: &mut Tree<T>, lo: IVec3, hi: IVec3) {
    let background = tree.background();
    for origin in tree.block_origins() {
        let block_hi = origin + IVec3::splat(LEAF_DIM - 1);
        if origin.cmpge(lo).all() && block_hi.cmple(hi).all() {
            continue;
        }
        if block_hi.cmplt(lo).any() || origin.cmpgt(hi).any() {
            tree.remove_block(origin);
            continue;
        }
        let leaf: &mut Leaf<T> = tree.leaf_mut(origin);
        for offset in 0..LEAF_SIZE {
            let c = leaf.coord(offset);
            if c.cmplt(lo).any() || c.cmpgt(hi).any() {
                leaf.values[offset] = background;
                leaf.active.set(offset, false);
            }
        }
    }
}

/// `GeometryNodeGridClip`: clips to the active bounds intersected with `[min, max]`.
#[must_use]
pub fn clip_grid(value: &GeoData, min: IVec3, max: IVec3) -> GeoData {
    edit_grid(value, |grid| {
        with_tree!(&mut grid.data, tree => {
            if let Some((lo, hi)) = tree.active_bounds() {
                clip_tree(tree, lo.max(min), hi.min(max));
            }
        });
    })
}
