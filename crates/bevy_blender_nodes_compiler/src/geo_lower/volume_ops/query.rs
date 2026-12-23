//! Values read from grid socket values: Grid Info, Sample Grid, Sample Grid Index and
//! `Is Valid` of Set Grid Transform.

use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as};
use crate::geo_lower::GeoReg;
use crate::interpreter::{FieldVal, InterpState, eval_field};
use bevy_blender_nodes_core::GeoData;
use bevy_blender_nodes_core::grid::{self, GridInterpolation, GridValue, GridValueType};
use bevy_math::IVec3;
use serde::{Deserialize, Serialize};

/// Path of the core grid module in generated code.
const GRID: &str = "bevy_blender_nodes::core::grid";

/// Single values and fields computed from a grid socket value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridQueryInstr {
    /// `Transform` of `GeometryNodeGridInfo`.
    Transform {
        /// `Grid`.
        grid: GeoReg,
    },
    /// `Background Value` of `GeometryNodeGridInfo`.
    Background {
        /// `Grid`, already of `value_type`.
        grid: GeoReg,
        /// Node data type.
        value_type: GridValueType,
    },
    /// `Is Valid` of `GeometryNodeSetGridTransform`.
    TransformValid {
        /// `Grid`.
        grid: GeoReg,
        /// `Transform`.
        transform: GeoReg,
    },
    /// `GeometryNodeSampleGrid`.
    Sample {
        /// `Grid`, already of `value_type`.
        grid: GeoReg,
        /// Node data type.
        value_type: GridValueType,
        /// `Position`, or the evaluated element's position when unlinked.
        position: Option<GeoReg>,
        /// `Interpolation`.
        interpolation: GridInterpolation,
    },
    /// `GeometryNodeSampleGridIndex`.
    SampleIndex {
        /// `Grid`, already of `value_type`.
        grid: GeoReg,
        /// Node data type.
        value_type: GridValueType,
        /// `X`, `Y` and `Z`.
        index: [GeoReg; 3],
    },
}

const fn kind_of(value_type: GridValueType) -> RustValKind {
    match value_type {
        GridValueType::Float => RustValKind::Float,
        GridValueType::Int => RustValKind::Int,
        GridValueType::Bool => RustValKind::Bool,
        GridValueType::Vec3 => RustValKind::Vec3,
    }
}

fn field_val(value: GridValue, value_type: GridValueType) -> FieldVal {
    match value_type {
        GridValueType::Float => FieldVal::Float(value.as_f32()),
        GridValueType::Int => FieldVal::Int(value.as_i32()),
        GridValueType::Bool => FieldVal::Bool(value.as_bool()),
        GridValueType::Vec3 => FieldVal::Vec3(value.as_vec3()),
    }
}

const fn accessor(value_type: GridValueType) -> &'static str {
    match value_type {
        GridValueType::Float => "as_f32",
        GridValueType::Int => "as_i32",
        GridValueType::Bool => "as_bool",
        GridValueType::Vec3 => "as_vec3",
    }
}

impl GridQueryInstr {
    /// Operands that must be grid socket values.
    #[must_use]
    pub fn grid_operands(&self) -> Vec<GeoReg> {
        match self {
            Self::Transform { grid }
            | Self::Background { grid, .. }
            | Self::TransformValid { grid, .. }
            | Self::Sample { grid, .. }
            | Self::SampleIndex { grid, .. } => vec![*grid],
        }
    }

    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::Transform { grid } | Self::Background { grid, .. } => vec![*grid],
            Self::TransformValid { grid, transform } => vec![*grid, *transform],
            Self::Sample { grid, position, .. } => {
                std::iter::once(*grid).chain(*position).collect()
            }
            Self::SampleIndex {
                grid,
                index: [x, y, z],
                ..
            } => vec![*grid, *x, *y, *z],
        }
    }

    /// Kind of the produced value.
    pub(crate) const fn val_kind(&self) -> RustValKind {
        match self {
            Self::Transform { .. } => RustValKind::Mat4,
            Self::Background { value_type, .. }
            | Self::Sample { value_type, .. }
            | Self::SampleIndex { value_type, .. } => kind_of(*value_type),
            Self::TransformValid { .. } => RustValKind::Bool,
        }
    }
}

/// Evaluates a [`GridQueryInstr`] inside the CPU interpreter.
pub(crate) fn eval_query(
    state: &InterpState<'_>,
    op: &GridQueryInstr,
    ectx: crate::interpreter::EvalContext<'_>,
) -> FieldVal {
    let empty = GeoData::default();
    let grid_of = |reg: &GeoReg| state.geo_cache.get(reg).map_or(&empty, |g| &**g);
    match op {
        GridQueryInstr::Transform { grid } => FieldVal::Mat4(grid::grid_transform(grid_of(grid))),
        GridQueryInstr::Background { grid, value_type } => {
            field_val(grid::grid_background(grid_of(grid)), *value_type)
        }
        GridQueryInstr::TransformValid { grid, transform } => {
            let matrix = eval_field(state, *transform, ectx).as_mat4();
            FieldVal::Bool(grid::set_grid_transform_valid(grid_of(grid), matrix))
        }
        GridQueryInstr::Sample {
            grid,
            value_type,
            position,
            interpolation,
        } => {
            let p = position.map_or_else(
                || ectx.geo.domain_position(ectx.domain, ectx.idx),
                |r| eval_field(state, r, ectx).as_vec3(),
            );
            field_val(
                grid::sample_grid(grid_of(grid), p, *interpolation),
                *value_type,
            )
        }
        GridQueryInstr::SampleIndex {
            grid,
            value_type,
            index,
        } => {
            let i = IVec3::from_array(index.map(|r| eval_field(state, r, ectx).as_i32()));
            field_val(grid::sample_grid_index(grid_of(grid), i), *value_type)
        }
    }
}

/// Emits a Rust expression for a [`GridQueryInstr`].
pub(crate) fn emit_query(kinds: &[RustValKind], op: &GridQueryInstr) -> String {
    match op {
        GridQueryInstr::Transform { grid } => format!("{GRID}::grid_transform(&reg_{})", grid.0),
        GridQueryInstr::Background { grid, value_type } => format!(
            "{GRID}::grid_background(&reg_{}).{}()",
            grid.0,
            accessor(*value_type)
        ),
        GridQueryInstr::TransformValid { grid, transform } => format!(
            "{GRID}::set_grid_transform_valid(&reg_{}, {})",
            grid.0,
            call_scalar_as(*transform, kinds, RustValKind::Mat4)
        ),
        GridQueryInstr::Sample {
            grid,
            value_type,
            position,
            interpolation,
        } => {
            let p = position.map_or_else(
                || "g.domain_position(dom, i)".to_string(),
                |r| call_field_as(r, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            format!(
                "{GRID}::sample_grid(&reg_{}, {p}, {GRID}::GridInterpolation::{interpolation:?}).{}()",
                grid.0,
                accessor(*value_type)
            )
        }
        GridQueryInstr::SampleIndex {
            grid,
            value_type,
            index,
        } => {
            let [x, y, z] =
                index.map(|r| call_field_as(r, kinds, RustValKind::Int, "g", "dom", "i"));
            format!(
                "{GRID}::sample_grid_index(&reg_{}, bevy_math::IVec3::new({x}, {y}, {z})).{}()",
                grid.0,
                accessor(*value_type)
            )
        }
    }
}
