//! Volume grids read from `.vdb` files at export time, for `GeometryNodeImportVDB`.

use serde::{Deserialize, Serialize};

/// One grid of a `.vdb` file, as `OpenVDB` stores it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GridIr {
    /// Grid name.
    pub name: String,
    /// Voxel type: `FLOAT`, `INT`, `BOOLEAN` or `VECTOR`.
    pub value_type: String,
    /// Grid class: `UNKNOWN`, `FOG_VOLUME` or `LEVEL_SET`.
    pub class: String,
    /// Index-to-object transform, column-major.
    pub transform: [f64; 16],
    /// Background value: one component, or three for a vector grid.
    pub background: Vec<f64>,
    /// Stored voxels and constant tiles as `[x, y, z, extent]`: the first voxel, and `1` for a
    /// voxel or the edge length of a cubic tile. Inactive voxels holding the background value
    /// are not listed.
    pub blocks: Vec<[i32; 4]>,
    /// Active state of each block.
    pub active: Vec<bool>,
    /// Values of the blocks, with the components of the background per block.
    pub values: Vec<f64>,
}
