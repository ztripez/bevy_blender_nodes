//! Sparse voxel grids and the Geometry Nodes operations on them.
//!
//! Grids follow the `OpenVDB` conventions Blender relies on: integer coordinates, an
//! index-to-object transform, a background value and per-voxel active states.

mod advect;
mod convert;
mod csg;
mod dense;
mod diff;
mod edit;
mod filter;
mod function;
mod ir;
mod level_set;
pub mod mesher;
mod morph;
mod points;
mod prune;
mod resample;
mod sample;
mod sockets;
mod surface;
pub mod tree;
mod value;

pub use advect::{AdvectLimiter, AdvectScheme, advect_grid};
pub use convert::{
    mesh_to_density_grid, mesh_to_sdf_grid, mesh_to_volume, points_to_sdf_grid, points_to_volume,
    voxel_size_valid,
};
pub use csg::{CsgOperation, sdf_grid_boolean};
pub use dense::{copy_from_dense, volume_cube, volume_cube_context, volume_cube_positions};
pub use diff::{grid_curl, grid_divergence, grid_gradient, grid_laplacian};
pub use edit::{
    clip_grid, convert_grid, grid_background, grid_transform, grid_transform_valid,
    set_grid_background, set_grid_transform, set_grid_transform_valid,
};
pub use filter::{grid_mean, grid_median};
pub use function::grid_function_context;
pub use ir::{grid_from_ir, volume_from_ir};
pub use level_set::{
    sdf_grid_fillet, sdf_grid_laplacian, sdf_grid_mean, sdf_grid_mean_curvature, sdf_grid_median,
    sdf_grid_offset,
};
pub use morph::{Connectivity, TilePolicy, dilate_erode_grid, voxelize_grid};
pub use points::{
    DistributeVolumeMode, FieldGridPlan, GridToPointsAttrs, VOXEL_EXTENT_X_ATTR,
    VOXEL_EXTENT_Y_ATTR, VOXEL_EXTENT_Z_ATTR, VOXEL_IS_TILE_ATTR, VOXEL_X_ATTR, VOXEL_Y_ATTR,
    VOXEL_Z_ATTR, cube_grid_topology, distribute_points_in_grid, distribute_points_in_volume,
    field_to_grid_bool, field_to_grid_context, field_to_grid_float, field_to_grid_int,
    field_to_grid_vec3, grid_to_points,
};
pub use prune::{PruneMode, prune_grid};
pub use sample::{GridInterpolation, sample_grid, sample_grid_index};
pub use sockets::{
    grid_value, named_grid, remove_named_grid, socket_grid, socket_grid_to_mesh, store_named_grid,
};
pub use surface::{VolumeResolution, grid_to_mesh, volume_to_mesh};
pub use value::GridValue;

use bevy_math::{DMat4, Vec3};
use serde::{Deserialize, Serialize};
use tree::Tree;

/// Element storage type for a [`VolumeGrid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridValueType {
    /// Scalar `f32` voxel values.
    Float,
    /// Signed `i32` voxel values.
    Int,
    /// Boolean voxel mask values.
    Bool,
    /// 3D `Vec3` voxel values.
    Vec3,
}

/// Semantic class of a [`VolumeGrid`] matching `OpenVDB` / Blender grid conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GridClass {
    /// Unclassified generic grid.
    #[default]
    Unknown,
    /// Fog / density scalar field.
    FogVolume,
    /// Signed distance field (negative inside, positive outside).
    LevelSet,
}

/// Sparse voxel storage backing a [`VolumeGrid`].
#[derive(Debug, Clone)]
pub enum GridStorage {
    /// Scalar float voxels.
    Float(Tree<f32>),
    /// Integer voxels.
    Int(Tree<i32>),
    /// Boolean voxels.
    Bool(Tree<bool>),
    /// Vector voxels.
    Vec3(Tree<Vec3>),
}

impl Default for GridStorage {
    fn default() -> Self {
        Self::Float(Tree::default())
    }
}

/// Runs `$body` with `$tree` bound to the typed tree of a [`GridStorage`].
macro_rules! with_tree {
    ($storage:expr, $tree:ident => $body:expr) => {
        match $storage {
            $crate::grid::GridStorage::Float($tree) => $body,
            $crate::grid::GridStorage::Int($tree) => $body,
            $crate::grid::GridStorage::Bool($tree) => $body,
            $crate::grid::GridStorage::Vec3($tree) => $body,
        }
    };
}
pub(crate) use with_tree;

/// Sparse voxel grid with an index-to-object affine transform.
#[derive(Debug, Clone, Default)]
pub struct VolumeGrid {
    /// Semantic class (`FogVolume`, `LevelSet`, or `Unknown`).
    pub class: GridClass,
    /// Index-to-object transform.
    pub transform: DMat4,
    /// Voxel values, active states and background.
    pub data: GridStorage,
}

impl VolumeGrid {
    /// Float grid over an existing tree.
    #[must_use]
    pub const fn float(tree: Tree<f32>, transform: DMat4, class: GridClass) -> Self {
        Self {
            class,
            transform,
            data: GridStorage::Float(tree),
        }
    }

    /// Empty float grid with the given transform, background value, and class.
    #[must_use]
    pub const fn new_float(transform: DMat4, background: f32, class: GridClass) -> Self {
        Self::float(Tree::new(background), transform, class)
    }

    /// Returns the grid's voxel value type.
    #[must_use]
    pub const fn value_type(&self) -> GridValueType {
        match self.data {
            GridStorage::Float(..) => GridValueType::Float,
            GridStorage::Int(..) => GridValueType::Int,
            GridStorage::Bool(..) => GridValueType::Bool,
            GridStorage::Vec3(..) => GridValueType::Vec3,
        }
    }

    /// Number of active voxels.
    #[must_use]
    pub fn active_voxel_count(&self) -> usize {
        with_tree!(&self.data, tree => tree.active_voxel_count())
    }
}
