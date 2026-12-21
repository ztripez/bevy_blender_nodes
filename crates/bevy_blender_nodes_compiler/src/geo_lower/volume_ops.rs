//! Lowering, CPU evaluation and Rust codegen for Blender 5.2 volume and grid nodes.
//!
//! A grid socket value travels in a geometry register holding only that grid
//! (see [`bevy_blender_nodes_core::grid::socket_grid`]); [`validate`] rejects graphs that
//! connect one to anything else.

mod emit;
mod eval;
pub(crate) mod fields;
mod filters;
mod lower;
mod validate;

pub(crate) use emit::emit;
pub(crate) use eval::eval;
pub(crate) use fields::{emit_field, infer_kind};
pub(super) use filters::{is_grid_reg, lower_grid_math, lower_grid_vec_math};
pub(super) use lower::lower;
pub(super) use validate::validate;

use super::GeoReg;
use bevy_blender_nodes_core::grid::{
    AdvectLimiter, AdvectScheme, Connectivity, DistributeVolumeMode, GridInterpolation,
    GridPruneMode, GridValueType, SdfBooleanOp, TilePolicy,
};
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
    /// `GeometryNodePointsToSDFGrid`.
    PointsToSdfGrid {
        /// `Points`.
        points: GeoReg,
        /// `Radius`.
        radius: GeoReg,
        /// `Voxel Size`.
        voxel_size: GeoReg,
    },
    /// `GeometryNodeMeshToSDFGrid`.
    MeshToSdfGrid {
        /// `Mesh`.
        mesh: GeoReg,
        /// `Voxel Size`.
        voxel_size: GeoReg,
        /// `Band Width`.
        band_width: GeoReg,
    },
    /// `GeometryNodeMeshToDensityGrid`.
    MeshToDensityGrid {
        /// `Mesh`.
        mesh: GeoReg,
        /// `Density`.
        density: GeoReg,
        /// `Voxel Size`.
        voxel_size: GeoReg,
        /// `Gradient Width`.
        gradient_width: GeoReg,
    },
    /// `GeometryNodePointsToVolume`.
    PointsToVolume {
        /// `Points`.
        points: GeoReg,
        /// `Density`.
        density: GeoReg,
        /// `Resolution Mode`.
        mode: VolumeMeshMode,
        /// `Voxel Amount` or `Voxel Size`.
        setting: GeoReg,
        /// `Radius`.
        radius: GeoReg,
    },
    /// `GeometryNodeMeshToVolume`.
    MeshToVolume {
        /// `Mesh`.
        mesh: GeoReg,
        /// `Density`.
        density: GeoReg,
        /// `Resolution Mode`.
        mode: VolumeMeshMode,
        /// `Voxel Amount` or `Voxel Size`.
        setting: GeoReg,
        /// `Interior Band Width`.
        interior_band_width: GeoReg,
    },
    /// `GeometryNodeCubeGridTopology`.
    CubeGridTopology {
        /// `Bounds Min`.
        bounds_min: GeoReg,
        /// `Bounds Max`.
        bounds_max: GeoReg,
        /// `Resolution X`, `Y` and `Z`.
        resolution: [GeoReg; 3],
        /// `Min X`, `Y` and `Z`.
        min_coord: [GeoReg; 3],
    },
    /// `GeometryNodeFieldToGrid`.
    FieldToGrid {
        /// `Topology`.
        topology: GeoReg,
        /// Field evaluated on every active voxel and tile.
        field: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
    },
    /// `GeometryNodeGridToPoints`.
    GridToPoints {
        /// `Grid`.
        grid: GeoReg,
        /// Requested grid value type.
        value_type: GridValueType,
        /// Optional output attribute for `Value`.
        attr_value: Option<String>,
        /// Optional output attribute for `X`.
        attr_x: Option<String>,
        /// Optional output attribute for `Y`.
        attr_y: Option<String>,
        /// Optional output attribute for `Z`.
        attr_z: Option<String>,
        /// Optional output attribute for `Is Tile`.
        attr_is_tile: Option<String>,
        /// Optional output attribute for `Extent`.
        attr_extent: Option<String>,
    },
    /// `GeometryNodeDistributePointsInVolume`.
    DistributePointsInVolume {
        /// `Volume`.
        volume: GeoReg,
        /// `Mode`.
        mode: DistributeVolumeMode,
        /// `Density`.
        density: GeoReg,
        /// `Seed`.
        seed: GeoReg,
        /// `Spacing`.
        spacing: GeoReg,
        /// `Threshold`.
        threshold: GeoReg,
    },
    /// `GeometryNodeDistributePointsInGrid`.
    DistributePointsInGrid {
        /// `Grid`.
        grid: GeoReg,
        /// `Mode`.
        mode: DistributeVolumeMode,
        /// `Density`.
        density: GeoReg,
        /// `Seed`.
        seed: GeoReg,
        /// `Spacing`.
        spacing: GeoReg,
        /// `Threshold`.
        threshold: GeoReg,
    },
    /// `GeometryNodeSetGridBackground`.
    SetGridBackground {
        /// `Grid`.
        grid: GeoReg,
        /// `Background`.
        background: GeoReg,
        /// `Update Inactive`.
        update_inactive: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
    },
    /// `GeometryNodeSetGridTransform`.
    SetGridTransform {
        /// `Grid`.
        grid: GeoReg,
        /// `Transform`.
        transform: GeoReg,
    },
    /// `GeometryNodeGridClip`.
    GridClip {
        /// `Grid`.
        grid: GeoReg,
        /// `Min X`, `Y` and `Z`.
        min: [GeoReg; 3],
        /// `Max X`, `Y` and `Z`.
        max: [GeoReg; 3],
    },
    /// `GeometryNodeGridVoxelize`.
    GridVoxelize {
        /// `Grid`.
        grid: GeoReg,
    },
    /// `GeometryNodeGridPrune`.
    GridPrune {
        /// `Grid`.
        grid: GeoReg,
        /// `Mode`.
        mode: GridPruneMode,
        /// `Threshold`.
        threshold: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
    },
    /// `GeometryNodeGridDilateAndErode`.
    GridDilateErode {
        /// `Grid`.
        grid: GeoReg,
        /// `Steps`.
        steps: GeoReg,
        /// `Connectivity`.
        connectivity: Connectivity,
        /// `Tiles`.
        tiles: TilePolicy,
    },
    /// `GeometryNodeGridMean`.
    GridMean {
        /// `Grid`.
        grid: GeoReg,
        /// `Width`.
        width: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeGridMedian`.
    GridMedian {
        /// `Grid`.
        grid: GeoReg,
        /// `Width`.
        width: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeGridAdvect`.
    GridAdvect {
        /// `Grid`.
        grid: GeoReg,
        /// `Velocity`.
        velocity: GeoReg,
        /// `Time Step`.
        time_step: GeoReg,
        /// `Integration Scheme`.
        scheme: AdvectScheme,
        /// `Limiter`.
        limiter: AdvectLimiter,
    },
    /// `GeometryNodeGridCurl`.
    GridCurl {
        /// `Grid`.
        grid: GeoReg,
    },
    /// `GeometryNodeGridDivergence`.
    GridDivergence {
        /// `Grid`.
        grid: GeoReg,
    },
    /// `GeometryNodeGridGradient`.
    GridGradient {
        /// `Grid`.
        grid: GeoReg,
    },
    /// `GeometryNodeGridLaplacian`.
    GridLaplacian {
        /// `Grid`.
        grid: GeoReg,
    },
    /// `GeometryNodeSDFGridBoolean`.
    SdfGridBoolean {
        /// Boolean CSG operation.
        op: SdfBooleanOp,
        /// Ordered SDF grid operands.
        grids: Vec<GeoReg>,
    },
    /// `GeometryNodeSDFGridFillet`.
    SdfGridFillet {
        /// `Grid`.
        grid: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeSDFGridLaplacian`.
    SdfGridLaplacian {
        /// `Grid`.
        grid: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeSDFGridMean`.
    SdfGridMean {
        /// `Grid`.
        grid: GeoReg,
        /// `Width`.
        width: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeSDFGridMeanCurvature`.
    SdfGridMeanCurvature {
        /// `Grid`.
        grid: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeSDFGridMedian`.
    SdfGridMedian {
        /// `Grid`.
        grid: GeoReg,
        /// `Width`.
        width: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// `GeometryNodeSDFGridOffset`.
    SdfGridOffset {
        /// `Grid`.
        grid: GeoReg,
        /// `Distance`.
        distance: GeoReg,
    },
    /// Element-wise math or field expression over a grid topology.
    GridExpr {
        /// Topology grid whose active voxels/tiles/background define output structure.
        topology: GeoReg,
        /// Input grid registers sampled into `__grid_op_*` attributes.
        grids: Vec<GeoReg>,
        /// Attribute names corresponding 1-to-1 with `grids`.
        attr_names: Vec<String>,
        /// Attribute storage types corresponding 1-to-1 with `grids`.
        attr_types: Vec<GridValueType>,
        /// Field expression using those attributes.
        expr: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
    },
}

/// Grid field instructions producing scalar, vector, boolean or matrix values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumeFieldInstr {
    /// Transform output of `GeometryNodeGridInfo`.
    GridTransform {
        /// `Grid`.
        grid: GeoReg,
    },
    /// Background value output of `GeometryNodeGridInfo`.
    GridBackground {
        /// `Grid`.
        grid: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
    },
    /// `GeometryNodeSetGridTransform` validity output.
    TransformIsValid {
        /// `Grid`.
        grid: GeoReg,
        /// `Transform`.
        transform: GeoReg,
    },
    /// `GeometryNodeSampleGrid`.
    SampleGrid {
        /// `Grid`.
        grid: GeoReg,
        /// `Position`.
        position: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
        /// `Interpolation`.
        interpolation: GridInterpolation,
    },
    /// `GeometryNodeSampleGridIndex`.
    SampleGridIndex {
        /// `Grid`.
        grid: GeoReg,
        /// `X`.
        x: GeoReg,
        /// `Y`.
        y: GeoReg,
        /// `Z`.
        z: GeoReg,
        /// Output grid value type.
        value_type: GridValueType,
    },
}

impl VolumeFieldInstr {
    /// Grid operands that must be grid socket values.
    pub fn grid_operands(&self) -> Vec<GeoReg> {
        match self {
            Self::GridTransform { grid }
            | Self::GridBackground { grid, .. }
            | Self::TransformIsValid { grid, .. }
            | Self::SampleGrid { grid, .. }
            | Self::SampleGridIndex { grid, .. } => vec![*grid],
        }
    }

    /// All SSA registers referenced as operands.
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::GridTransform { grid } | Self::GridBackground { grid, .. } => vec![*grid],
            Self::TransformIsValid { grid, transform } => vec![*grid, *transform],
            Self::SampleGrid { grid, position, .. } => vec![*grid, *position],
            Self::SampleGridIndex { grid, x, y, z, .. } => vec![*grid, *x, *y, *z],
        }
    }
}

impl VolumeOpInstr {
    /// Returns `true` for generators that require no upstream geometry.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(
            self,
            Self::VolumeCube { .. }
                | Self::PointsToSdfGrid { .. }
                | Self::MeshToSdfGrid { .. }
                | Self::MeshToDensityGrid { .. }
                | Self::PointsToVolume { .. }
                | Self::MeshToVolume { .. }
                | Self::CubeGridTopology { .. }
                | Self::FieldToGrid { .. }
                | Self::GridToPoints { .. }
                | Self::DistributePointsInVolume { .. }
                | Self::DistributePointsInGrid { .. }
        )
    }

    /// Returns `true` when the result is volume geometry holding grids of its own.
    #[must_use]
    pub const fn yields_volume(&self) -> bool {
        matches!(
            self,
            Self::VolumeCube { .. }
                | Self::StoreNamedGrid { .. }
                | Self::PointsToVolume { .. }
                | Self::MeshToVolume { .. }
        )
    }

    /// Returns `true` when the result is a grid socket value.
    #[must_use]
    pub const fn yields_grid(&self) -> bool {
        matches!(
            self,
            Self::EmptyGrid
                | Self::NamedGrid { .. }
                | Self::PointsToSdfGrid { .. }
                | Self::MeshToSdfGrid { .. }
                | Self::MeshToDensityGrid { .. }
                | Self::CubeGridTopology { .. }
                | Self::FieldToGrid { .. }
                | Self::SetGridBackground { .. }
                | Self::SetGridTransform { .. }
                | Self::GridClip { .. }
                | Self::GridVoxelize { .. }
                | Self::GridPrune { .. }
                | Self::GridDilateErode { .. }
                | Self::GridMean { .. }
                | Self::GridMedian { .. }
                | Self::GridAdvect { .. }
                | Self::GridCurl { .. }
                | Self::GridDivergence { .. }
                | Self::GridGradient { .. }
                | Self::GridLaplacian { .. }
                | Self::SdfGridBoolean { .. }
                | Self::SdfGridFillet { .. }
                | Self::SdfGridLaplacian { .. }
                | Self::SdfGridMean { .. }
                | Self::SdfGridMeanCurvature { .. }
                | Self::SdfGridMedian { .. }
                | Self::SdfGridOffset { .. }
                | Self::GridExpr { .. }
        )
    }

    /// Operands that must be grid socket values.
    #[must_use]
    pub fn grid_operands(&self) -> Vec<GeoReg> {
        match self {
            Self::GridToMesh { grid, .. }
            | Self::StoreNamedGrid { grid, .. }
            | Self::GridToPoints { grid, .. }
            | Self::DistributePointsInGrid { grid, .. }
            | Self::SetGridBackground { grid, .. }
            | Self::SetGridTransform { grid, .. }
            | Self::GridClip { grid, .. }
            | Self::GridVoxelize { grid }
            | Self::GridPrune { grid, .. }
            | Self::GridDilateErode { grid, .. }
            | Self::GridMean { grid, .. }
            | Self::GridMedian { grid, .. }
            | Self::GridCurl { grid }
            | Self::GridDivergence { grid }
            | Self::GridGradient { grid }
            | Self::GridLaplacian { grid }
            | Self::SdfGridFillet { grid, .. }
            | Self::SdfGridLaplacian { grid, .. }
            | Self::SdfGridMean { grid, .. }
            | Self::SdfGridMeanCurvature { grid, .. }
            | Self::SdfGridMedian { grid, .. }
            | Self::SdfGridOffset { grid, .. } => vec![*grid],
            Self::GridAdvect { grid, velocity, .. } => vec![*grid, *velocity],
            Self::SdfGridBoolean { grids, .. } | Self::GridExpr { grids, .. } => grids.clone(),
            Self::FieldToGrid { topology, .. } => vec![*topology],
            _ => Vec::new(),
        }
    }

    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        if let Some(regs) = filters::filter_operand_regs(self) {
            return regs;
        }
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
            Self::PointsToSdfGrid {
                points,
                radius,
                voxel_size,
            } => vec![*points, *radius, *voxel_size],
            Self::MeshToSdfGrid {
                mesh,
                voxel_size,
                band_width,
            } => vec![*mesh, *voxel_size, *band_width],
            Self::MeshToDensityGrid {
                mesh,
                density,
                voxel_size,
                gradient_width,
            } => vec![*mesh, *density, *voxel_size, *gradient_width],
            Self::PointsToVolume {
                points,
                density,
                setting,
                radius,
                ..
            } => vec![*points, *density, *setting, *radius],
            Self::MeshToVolume {
                mesh,
                density,
                setting,
                interior_band_width,
                ..
            } => vec![*mesh, *density, *setting, *interior_band_width],
            Self::CubeGridTopology {
                bounds_min,
                bounds_max,
                resolution: [rx, ry, rz],
                min_coord: [mx, my, mz],
            } => vec![*bounds_min, *bounds_max, *rx, *ry, *rz, *mx, *my, *mz],
            Self::FieldToGrid {
                topology, field, ..
            } => vec![*topology, *field],
            Self::GridToPoints { grid, .. } => vec![*grid],
            Self::DistributePointsInVolume {
                volume,
                density,
                seed,
                spacing,
                threshold,
                ..
            } => vec![*volume, *density, *seed, *spacing, *threshold],
            Self::DistributePointsInGrid {
                grid,
                density,
                seed,
                spacing,
                threshold,
                ..
            } => vec![*grid, *density, *seed, *spacing, *threshold],
            _ => unreachable!("filter operand_regs handled above"),
        }
    }
}
