//! Lowering, CPU evaluation and Rust codegen for Blender 5.2 volume and grid nodes.
//!
//! A grid socket value travels in a geometry register holding only that grid
//! (see [`bevy_blender_nodes_core::grid::socket_grid`]); [`validate`] rejects graphs that
//! connect one to anything else.

mod emit;
mod eval;
mod function;
mod lower;
mod query;
mod validate;

pub(crate) use emit::emit;
pub(crate) use eval::eval;
pub(super) use function::{grid_function, is_grid, retire, signature};
pub(super) use lower::lower;
pub use query::GridQueryInstr;
pub(crate) use query::{emit_query, eval_query};
pub(super) use validate::validate;

use super::GeoReg;
use bevy_blender_nodes_core::grid::{
    AdvectLimiter, AdvectScheme, Connectivity, CsgOperation, DistributeVolumeMode, GridValueType,
    PruneMode, TilePolicy,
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

/// Differential operator of the Grid Gradient, Divergence, Curl and Laplacian nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridDerivative {
    /// `GeometryNodeGridGradient`.
    Gradient,
    /// `GeometryNodeGridDivergence`.
    Divergence,
    /// `GeometryNodeGridCurl`.
    Curl,
    /// `GeometryNodeGridLaplacian`.
    Laplacian,
}

impl GridDerivative {
    /// Name of the core function computing the operator.
    #[must_use]
    pub const fn function(self) -> &'static str {
        match self {
            Self::Gradient => "grid_gradient",
            Self::Divergence => "grid_divergence",
            Self::Curl => "grid_curl",
            Self::Laplacian => "grid_laplacian",
        }
    }
}

/// Filter of the Grid Mean and Grid Median nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridFilter {
    /// `GeometryNodeGridMean`.
    Mean,
    /// `GeometryNodeGridMedian`.
    Median,
}

/// Level set filter of the SDF Grid nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SdfFilter {
    /// `GeometryNodeSDFGridOffset`.
    Offset,
    /// `GeometryNodeSDFGridMean`.
    Mean,
    /// `GeometryNodeSDFGridMedian`.
    Median,
    /// `GeometryNodeSDFGridLaplacian`.
    Laplacian,
    /// `GeometryNodeSDFGridMeanCurvature`.
    MeanCurvature,
    /// `GeometryNodeSDFGridFillet`.
    Fillet,
}

/// Hidden point attribute holding the values of grid operand `reg` inside a
/// [`VolumeOpInstr::GridFunction`].
#[must_use]
pub fn grid_function_column(reg: GeoReg) -> String {
    format!("\0grid_fn_{}", reg.0)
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
    /// A function node, such as Math, with grid inputs: `field` evaluated on every voxel of
    /// the union of the `inputs` grids' topologies. In `field`, each input is read as the
    /// hidden point attribute [`grid_function_column`] of its register.
    GridFunction {
        /// Grid operands of the node.
        inputs: Vec<GeoReg>,
        /// The node's value, with its grid operands replaced by reads of their columns.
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
    /// Blender's implicit conversion of a grid linked to a socket of another type.
    ConvertGrid {
        /// Grid value.
        grid: GeoReg,
        /// Type of the receiving socket.
        value_type: GridValueType,
    },
    /// `GeometryNodeSetGridBackground`.
    SetGridBackground {
        /// `Grid`, already of `value_type`.
        grid: GeoReg,
        /// Node data type.
        value_type: GridValueType,
        /// `Background`.
        background: GeoReg,
        /// `Update Inactive`.
        update_inactive: GeoReg,
    },
    /// `Grid` output of `GeometryNodeSetGridTransform`.
    SetGridTransform {
        /// `Grid`.
        grid: GeoReg,
        /// `Transform`.
        transform: GeoReg,
    },
    /// `GeometryNodeGridPrune`.
    PruneGrid {
        /// `Grid`, already of `value_type`.
        grid: GeoReg,
        /// Node data type.
        value_type: GridValueType,
        /// `Mode`.
        mode: PruneMode,
        /// `Threshold`.
        threshold: GeoReg,
    },
    /// `GeometryNodeGridClip`.
    ClipGrid {
        /// `Grid`.
        grid: GeoReg,
        /// `Min X`, `Y` and `Z`.
        min: [GeoReg; 3],
        /// `Max X`, `Y` and `Z`.
        max: [GeoReg; 3],
    },
    /// `GeometryNodeGridDilateAndErode`.
    DilateErode {
        /// `Grid`.
        grid: GeoReg,
        /// `Connectivity`.
        connectivity: Connectivity,
        /// `Tiles`.
        policy: TilePolicy,
        /// `Steps`.
        steps: GeoReg,
    },
    /// `GeometryNodeGridVoxelize`.
    Voxelize {
        /// `Grid`.
        grid: GeoReg,
    },
    /// Advect Grid.
    Advect {
        /// `Grid`, already of the node's type.
        grid: GeoReg,
        /// `Velocity`, already a vector grid.
        velocity: GeoReg,
        /// `Time Step`.
        time_step: GeoReg,
        /// `Integration Scheme`.
        scheme: AdvectScheme,
        /// `Limiter`.
        limiter: AdvectLimiter,
    },
    /// SDF Grid Boolean over float grids, in link order.
    SdfBoolean {
        /// The operands: `Grid 1` (for a difference) then the `Grid 2` links.
        grids: Vec<GeoReg>,
        /// The `operation`.
        operation: CsgOperation,
    },
    /// One of the SDF Grid filter nodes.
    SdfFilter {
        /// `Grid`, already a float grid.
        grid: GeoReg,
        /// The filter.
        filter: SdfFilter,
        /// `Distance` of Offset or `Width` of Mean and Median; unused otherwise.
        amount: GeoReg,
        /// `Iterations`; unused by Offset.
        iterations: GeoReg,
    },
    /// Grid Mean or Grid Median.
    Filter {
        /// `Grid`, already of the node's data type.
        grid: GeoReg,
        /// The filter.
        filter: GridFilter,
        /// `Width`.
        width: GeoReg,
        /// `Iterations`.
        iterations: GeoReg,
    },
    /// Grid Gradient, Divergence, Curl or Laplacian.
    Derivative {
        /// `Grid`, already of the operator's input type.
        grid: GeoReg,
        /// The operator.
        op: GridDerivative,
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
                | Self::GridFunction { .. }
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
                | Self::GridFunction { .. }
                | Self::ConvertGrid { .. }
                | Self::SetGridBackground { .. }
                | Self::SetGridTransform { .. }
                | Self::PruneGrid { .. }
                | Self::ClipGrid { .. }
                | Self::DilateErode { .. }
                | Self::Voxelize { .. }
                | Self::Derivative { .. }
                | Self::Filter { .. }
                | Self::SdfFilter { .. }
                | Self::SdfBoolean { .. }
                | Self::Advect { .. }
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
            | Self::ConvertGrid { grid, .. }
            | Self::SetGridBackground { grid, .. }
            | Self::SetGridTransform { grid, .. }
            | Self::PruneGrid { grid, .. }
            | Self::ClipGrid { grid, .. }
            | Self::DilateErode { grid, .. }
            | Self::Voxelize { grid }
            | Self::Derivative { grid, .. }
            | Self::Filter { grid, .. }
            | Self::SdfFilter { grid, .. } => vec![*grid],
            Self::FieldToGrid { topology, .. } => vec![*topology],
            Self::SdfBoolean { grids, .. } | Self::GridFunction { inputs: grids, .. } => {
                grids.clone()
            }
            Self::Advect { grid, velocity, .. } => vec![*grid, *velocity],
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
            Self::GridFunction { inputs, field, .. } => {
                inputs.iter().copied().chain([*field]).collect()
            }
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
            _ => self.grid_edit_operands(),
        }
    }

    /// Operands of the grid editing instructions.
    fn grid_edit_operands(&self) -> Vec<GeoReg> {
        match self {
            Self::ConvertGrid { grid, .. }
            | Self::Voxelize { grid }
            | Self::Derivative { grid, .. } => vec![*grid],
            Self::DilateErode { grid, steps, .. } => vec![*grid, *steps],
            Self::Filter {
                grid,
                width,
                iterations,
                ..
            } => vec![*grid, *width, *iterations],
            Self::SdfFilter {
                grid,
                amount,
                iterations,
                ..
            } => vec![*grid, *amount, *iterations],
            Self::SetGridBackground {
                grid,
                background,
                update_inactive,
                ..
            } => vec![*grid, *background, *update_inactive],
            Self::SetGridTransform { grid, transform } => vec![*grid, *transform],
            Self::SdfBoolean { grids, .. } => grids.clone(),
            Self::Advect {
                grid,
                velocity,
                time_step,
                ..
            } => vec![*grid, *velocity, *time_step],
            Self::PruneGrid {
                grid, threshold, ..
            } => vec![*grid, *threshold],
            Self::ClipGrid {
                grid,
                min: [a, b, c],
                max: [d, e, f],
            } => vec![*grid, *a, *b, *c, *d, *e, *f],
            _ => Vec::new(),
        }
    }
}
