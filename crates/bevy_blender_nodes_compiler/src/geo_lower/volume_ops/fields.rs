//! Field outputs of grid nodes that do not produce geometry.

use super::VolumeFieldInstr;
use crate::codegen::rust_ssa::RustValKind;
use crate::geo_lower::GeoReg;
use crate::interpreter::{EvalContext, FieldVal, InterpState, eval_field};
use bevy_blender_nodes_core::grid::{
    self, GridInterpolation, GridPruneMode, GridScalar, GridValueType,
};
use bevy_math::Vec3;

/// Grid carried by a geometry register, cloned so evaluation needs no borrow conflict.
pub(super) fn grid_reg(
    state: &InterpState<'_>,
    reg: GeoReg,
) -> Option<std::sync::Arc<grid::VolumeGrid>> {
    state
        .geo_cache
        .get(&reg)
        .and_then(|g| grid::socket_grid(g).cloned())
}

/// Converts a grid scalar to the field value of its grid type.
pub(super) fn scalar_to_field(value: GridScalar, ty: GridValueType) -> FieldVal {
    match ty {
        GridValueType::Float => FieldVal::Float(value.as_f32()),
        GridValueType::Int => FieldVal::Int(value.as_i32()),
        GridValueType::Bool => FieldVal::Bool(value.as_bool()),
        GridValueType::Vec3 => FieldVal::Vec3(value.as_vec3()),
    }
}

pub(super) fn prune_mode(mode: &str) -> Option<GridPruneMode> {
    match mode {
        "INACTIVE" => Some(GridPruneMode::Inactive),
        "THRESHOLD" => Some(GridPruneMode::Threshold),
        "SDF" => Some(GridPruneMode::Sdf),
        _ => None,
    }
}

pub(super) fn interpolation(mode: &str) -> Option<GridInterpolation> {
    match mode {
        "NEAREST" => Some(GridInterpolation::Nearest),
        "TRILINEAR" => Some(GridInterpolation::Trilinear),
        "TRIQUADRATIC" => Some(GridInterpolation::Triquadratic),
        _ => None,
    }
}

/// Field type for a grid value type.
pub(super) fn rust_kind(ty: GridValueType) -> RustValKind {
    match ty {
        GridValueType::Float => RustValKind::Float,
        GridValueType::Int => RustValKind::Int,
        GridValueType::Bool => RustValKind::Bool,
        GridValueType::Vec3 => RustValKind::Vec3,
    }
}

/// Field type produced by a grid field instruction.
pub(crate) fn infer_kind(op: &VolumeFieldInstr) -> RustValKind {
    kind(op)
}

fn kind(op: &VolumeFieldInstr) -> RustValKind {
    match op {
        VolumeFieldInstr::GridTransform { .. } => RustValKind::Mat4,
        VolumeFieldInstr::GridBackground { value_type, .. }
        | VolumeFieldInstr::SampleGrid { value_type, .. }
        | VolumeFieldInstr::SampleGridIndex { value_type, .. } => match value_type {
            GridValueType::Float => RustValKind::Float,
            GridValueType::Int => RustValKind::Int,
            GridValueType::Bool => RustValKind::Bool,
            GridValueType::Vec3 => RustValKind::Vec3,
        },
        VolumeFieldInstr::TransformIsValid { .. } => RustValKind::Bool,
    }
}

fn sample_value(
    grid_opt: Option<&grid::VolumeGrid>,
    position: Vec3,
    ty: GridValueType,
    interpolation: GridInterpolation,
) -> GridScalar {
    match grid_opt {
        Some(grid) => grid::sample_grid(grid, position, interpolation),
        None => grid::grid_info(None, ty).1,
    }
}

/// Evaluates one field instruction per element.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    op: &VolumeFieldInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match op {
        VolumeFieldInstr::GridTransform { grid: grid_reg_id } => {
            let grid_arc = grid_reg(state, *grid_reg_id);
            let grid_opt = grid_arc.as_deref();
            FieldVal::Mat4(grid::grid_info(grid_opt, GridValueType::Float).0)
        }
        VolumeFieldInstr::GridBackground {
            grid: grid_reg_id,
            value_type,
        } => {
            let grid_arc = grid_reg(state, *grid_reg_id);
            let grid_opt = grid_arc.as_deref();
            let value = grid::grid_info(grid_opt, *value_type).1;
            scalar_to_field(value, *value_type)
        }
        VolumeFieldInstr::TransformIsValid {
            grid: grid_reg_id,
            transform,
        } => {
            let transform = eval_field(state, *transform, ectx).as_mat4();
            let valid =
                grid_reg(state, *grid_reg_id).is_some() && grid::is_valid_grid_transform(transform);
            FieldVal::Bool(valid)
        }
        VolumeFieldInstr::SampleGrid {
            grid: grid_reg_id,
            position,
            value_type,
            interpolation,
        } => {
            let pos = eval_field(state, *position, ectx).as_vec3();
            let grid_arc = grid_reg(state, *grid_reg_id);
            let value = sample_value(grid_arc.as_deref(), pos, *value_type, *interpolation);
            scalar_to_field(value, *value_type)
        }
        VolumeFieldInstr::SampleGridIndex {
            grid: grid_reg_id,
            x,
            y,
            z,
            value_type,
        } => {
            let coord = bevy_math::IVec3::new(
                eval_field(state, *x, ectx).as_i32(),
                eval_field(state, *y, ectx).as_i32(),
                eval_field(state, *z, ectx).as_i32(),
            );
            let grid_arc = grid_reg(state, *grid_reg_id);
            let value = grid_arc.map_or_else(
                || grid::grid_info(None, *value_type).1,
                |g| grid::sample_grid_index(&g, coord),
            );
            scalar_to_field(value, *value_type)
        }
    }
}

fn grid_opt_expr(reg: GeoReg) -> String {
    format!("{GRID}::socket_grid(&reg_{}).map(|g| &**g)", reg.0)
}

const GRID: &str = "bevy_blender_nodes::core::grid";

fn interpolation_tokens(mode: GridInterpolation) -> &'static str {
    match mode {
        GridInterpolation::Nearest => "Nearest",
        GridInterpolation::Trilinear => "Trilinear",
        GridInterpolation::Triquadratic => "Triquadratic",
    }
}

pub(super) fn value_type_tokens(ty: GridValueType) -> &'static str {
    match ty {
        GridValueType::Float => "Float",
        GridValueType::Int => "Int",
        GridValueType::Bool => "Bool",
        GridValueType::Vec3 => "Vec3",
    }
}

fn scalar_to_rust(value: &str, ty: GridValueType) -> String {
    match ty {
        GridValueType::Float => format!("({value}).as_f32()"),
        GridValueType::Int => format!("({value}).as_i32()"),
        GridValueType::Bool => format!("({value}).as_bool()"),
        GridValueType::Vec3 => format!("({value}).as_vec3()"),
    }
}

/// Rust closure body for a grid field instruction.
pub(super) fn emit_body(kinds: &[RustValKind], instr: &VolumeFieldInstr) -> String {
    let field = |reg: GeoReg, kind: RustValKind| {
        crate::codegen::rust_ssa::call_field_as(reg, kinds, kind, "g", "dom", "i")
    };
    match instr {
        VolumeFieldInstr::GridTransform { grid } => format!(
            "{GRID}::grid_info({}, {GRID}::GridValueType::Float).0",
            grid_opt_expr(*grid)
        ),
        VolumeFieldInstr::GridBackground { grid, value_type } => {
            let v = format!(
                "{GRID}::grid_info({}, {GRID}::GridValueType::{}).1",
                grid_opt_expr(*grid),
                value_type_tokens(*value_type)
            );
            scalar_to_rust(&v, *value_type)
        }
        VolumeFieldInstr::TransformIsValid { grid, transform } => {
            let t = field(*transform, RustValKind::Mat4);
            format!(
                "{{ let grid_present = {GRID}::socket_grid(&reg_{}).is_some(); let m = {t}; grid_present && {GRID}::is_valid_grid_transform(m) }}",
                grid.0
            )
        }
        VolumeFieldInstr::SampleGrid {
            grid,
            position,
            value_type,
            interpolation,
        } => {
            let p = field(*position, RustValKind::Vec3);
            let v = format!(
                "{GRID}::sample_grid(grid, pos, {GRID}::GridInterpolation::{})",
                interpolation_tokens(*interpolation)
            );
            format!(
                "{{ let pos = {p}; let v = match {} {{ Some(grid) => {v}, None => {GRID}::grid_info(None, {GRID}::GridValueType::{}).1 }}; {} }}",
                grid_opt_expr(*grid),
                value_type_tokens(*value_type),
                scalar_to_rust("v", *value_type),
            )
        }
        VolumeFieldInstr::SampleGridIndex {
            grid,
            x,
            y,
            z,
            value_type,
        } => {
            let x = field(*x, RustValKind::Int);
            let y = field(*y, RustValKind::Int);
            let z = field(*z, RustValKind::Int);
            format!(
                "{{ let coord = bevy_math::IVec3::new({x}, {y}, {z}); let v = match {} {{ Some(grid) => {GRID}::sample_grid_index(grid, coord), None => {GRID}::grid_info(None, {GRID}::GridValueType::{}).1 }}; {} }}",
                grid_opt_expr(*grid),
                value_type_tokens(*value_type),
                scalar_to_rust("v", *value_type),
            )
        }
    }
}

/// Emits the Rust closure body for a grid field instruction.
pub(crate) fn emit_field(kinds: &[RustValKind], instr: &VolumeFieldInstr) -> String {
    emit_body(kinds, instr)
}

/// Evaluates a grid field instruction for `interpreter.rs`.
pub(crate) fn eval_field_val_pub(
    state: &InterpState<'_>,
    op: &VolumeFieldInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    eval_field_val(state, op, ectx)
}
