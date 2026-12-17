//! Lowering, CPU evaluation and Rust codegen for Blender 5.2 volume and grid nodes.
//!
//! A grid socket value travels in a geometry register holding only that grid
//! (see [`bevy_blender_nodes_core::grid::socket_grid`]); [`validate`] rejects graphs that
//! connect one to anything else.

mod emit;
mod eval;
mod lower;
mod validate;

pub(crate) use emit::emit;
pub(crate) use eval::eval;
pub(super) use lower::lower;
pub(super) use validate::validate;

use super::GeoReg;
use bevy_blender_nodes_core::grid::GridValueType;
use serde::{Deserialize, Serialize};

/// Resolution mode of Volume to Mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumeMeshMode {
    /// Use the grid's voxels.
    Grid,
    /// `Voxel Amount`.
    Amount,
    /// `Voxel Size`.
    Size,
}

/// Volume and grid instructions producing geometry or grid values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumeOpInstr {
    /// An unconnected Volume input.
    EmptyVolume,
    /// An unconnected Grid input.
    EmptyGrid,
    /// `GeometryNodeVolumeCube`.
    VolumeCube {
        /// Field evaluated at every voxel.
        density: GeoReg,
        /// `Background`.
        background: GeoReg,
        /// `Resolution X`, `Y` and `Z`.
        resolution: [GeoReg; 3],
        /// `Min`.
        min: GeoReg,
        /// `Max`.
        max: GeoReg,
    },
    /// `GeometryNodeVolumeToMesh`.
    VolumeToMesh {
        /// `Volume`.
        volume: GeoReg,
        /// `Resolution Mode`.
        mode: VolumeMeshMode,
        /// `Voxel Amount` or `Voxel Size`, unused in grid mode.
        setting: GeoReg,
        /// `Threshold`.
        threshold: GeoReg,
        /// `Adaptivity`.
        adaptivity: GeoReg,
    },
    /// `GeometryNodeGridToMesh`.
    GridToMesh {
        /// `Grid`.
        grid: GeoReg,
        /// `Threshold`.
        threshold: GeoReg,
        /// `Adaptivity`.
        adaptivity: GeoReg,
    },
    /// `GeometryNodeStoreNamedGrid`.
    StoreNamedGrid {
        /// `Volume`.
        volume: GeoReg,
        /// `Name`.
        name: String,
        /// `Grid`.
        grid: GeoReg,
    },
    /// `Volume` output of `GeometryNodeGetNamedGrid`.
    RemoveNamedGrid {
        /// `Volume`.
        volume: GeoReg,
        /// `Name`.
        name: String,
        /// `Remove`.
        remove: GeoReg,
    },
    /// `Grid` output of `GeometryNodeGetNamedGrid`.
    NamedGrid {
        /// `Volume`.
        volume: GeoReg,
        /// `Name`.
        name: String,
        /// Requested grid type.
        value_type: GridValueType,
    },
}

impl VolumeOpInstr {
    /// Returns `true` for generators that require no upstream geometry.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(self, Self::VolumeCube { .. })
    }

    /// Returns `true` when the result is volume geometry holding grids of its own.
    #[must_use]
    pub const fn yields_volume(&self) -> bool {
        matches!(self, Self::VolumeCube { .. } | Self::StoreNamedGrid { .. })
    }

    /// Returns `true` when the result is a grid socket value.
    #[must_use]
    pub const fn yields_grid(&self) -> bool {
        matches!(self, Self::EmptyGrid | Self::NamedGrid { .. })
    }

    /// Operands that must be grid socket values.
    #[must_use]
    pub fn grid_operands(&self) -> Vec<GeoReg> {
        match self {
            Self::GridToMesh { grid, .. } | Self::StoreNamedGrid { grid, .. } => vec![*grid],
            _ => Vec::new(),
        }
    }

    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::EmptyVolume | Self::EmptyGrid => Vec::new(),
            Self::VolumeCube {
                density,
                background,
                resolution: [x, y, z],
                min,
                max,
            } => vec![*density, *background, *x, *y, *z, *min, *max],
            Self::VolumeToMesh {
                volume,
                setting,
                threshold,
                adaptivity,
                ..
            } => vec![*volume, *setting, *threshold, *adaptivity],
            Self::GridToMesh {
                grid,
                threshold,
                adaptivity,
            } => vec![*grid, *threshold, *adaptivity],
            Self::StoreNamedGrid { volume, grid, .. } => vec![*volume, *grid],
            Self::RemoveNamedGrid { volume, remove, .. } => vec![*volume, *remove],
            Self::NamedGrid { volume, .. } => vec![*volume],
        }
    }
}
