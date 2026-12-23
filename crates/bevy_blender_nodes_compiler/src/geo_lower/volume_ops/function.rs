//! Function nodes and switches with grid operands.
//!
//! Blender runs a function node, such as Math, on every voxel of its grid inputs and outputs a
//! grid. A switch between grids passes the selected grid through.

use super::{VolumeOpInstr, grid_function_column};
use crate::geo_lower::{AttrStorageType, GeoInstr, GeoReg, GeoSsaProgram};
use bevy_blender_nodes_core::grid::GridValueType;
use bevy_blender_nodes_ir::AttrDomainIr;

/// Whether `reg` holds a grid socket value.
pub(in crate::geo_lower) fn is_grid(prog: &GeoSsaProgram, reg: GeoReg) -> bool {
    if prog.grid_regs.contains(&reg) {
        return true;
    }
    match prog.instructions.get(reg.0 as usize) {
        Some(GeoInstr::VolumeOp(op)) => op.yields_grid(),
        Some(GeoInstr::SwitchGeometry {
            if_false, if_true, ..
        }) => is_grid(prog, *if_false) && is_grid(prog, *if_true),
        Some(GeoInstr::IndexSwitchGeometry { branches, .. }) => {
            !branches.is_empty() && branches.iter().all(|b| is_grid(prog, *b))
        }
        _ => false,
    }
}

/// Pairs every operand in `regs` with the type `ty`.
fn all(ty: AttrStorageType, regs: Vec<&mut GeoReg>) -> Vec<(&mut GeoReg, AttrStorageType)> {
    regs.into_iter().map(|r| (r, ty)).collect()
}

/// Result type and operands, with the type each reads, of a function instruction that can run
/// on grids. Other instructions give `None`.
pub(in crate::geo_lower) fn signature(
    instr: &mut GeoInstr,
) -> Option<(GridValueType, Vec<(&mut GeoReg, AttrStorageType)>)> {
    use AttrStorageType::{Bool, Float, Int, Vec3};
    Some(match instr {
        GeoInstr::FloatToInt(a, _) => (GridValueType::Int, vec![(a, Float)]),
        GeoInstr::Math { a, b, c, .. } => (GridValueType::Float, all(Float, vec![a, b, c])),
        GeoInstr::MixFloat { factor, a, b, .. } => {
            (GridValueType::Float, all(Float, vec![factor, a, b]))
        }
        GeoInstr::ClampScalar {
            value, min, max, ..
        } => (GridValueType::Float, all(Float, vec![value, min, max])),
        GeoInstr::MapRangeScalar {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            ..
        } => (
            GridValueType::Float,
            all(
                Float,
                vec![value, from_min, from_max, to_min, to_max, steps],
            ),
        ),
        GeoInstr::IntegerMath { a, b, c, .. } => (GridValueType::Int, all(Int, vec![a, b, c])),
        GeoInstr::BooleanMath { a, b, .. } => (GridValueType::Bool, all(Bool, vec![a, b])),
        GeoInstr::CompareInt { a, b, .. } => (GridValueType::Bool, all(Int, vec![a, b])),
        GeoInstr::CompareScalar { a, b, epsilon, .. } => {
            (GridValueType::Bool, all(Float, vec![a, b, epsilon]))
        }
        GeoInstr::CompareVector {
            a,
            b,
            threshold,
            epsilon,
            ..
        } => (
            GridValueType::Bool,
            vec![(a, Vec3), (b, Vec3), (threshold, Float), (epsilon, Float)],
        ),
        GeoInstr::VecMathVector { a, b, c, scale, .. } => (
            GridValueType::Vec3,
            vec![(a, Vec3), (b, Vec3), (c, Vec3), (scale, Float)],
        ),
        GeoInstr::VecMathValue { a, b, c, scale, .. } => (
            GridValueType::Float,
            vec![(a, Vec3), (b, Vec3), (c, Vec3), (scale, Float)],
        ),
        GeoInstr::CombineXyz {
            x,
            y,
            z,
            alpha: None,
        } => (GridValueType::Vec3, all(Float, vec![x, y, z])),
        GeoInstr::SeparateXyz { vec, .. } => (GridValueType::Float, vec![(vec, Vec3)]),
        _ => return None,
    })
}

/// A switch between grids as the geometry switch that passes the selected grid through.
fn grid_switch(prog: &GeoSsaProgram, instr: &GeoInstr) -> Option<GeoInstr> {
    match instr {
        GeoInstr::SwitchValue {
            cond,
            if_false,
            if_true,
            ..
        } if is_grid(prog, *if_false) && is_grid(prog, *if_true) => {
            Some(GeoInstr::SwitchGeometry {
                cond: *cond,
                if_false: *if_false,
                if_true: *if_true,
            })
        }
        GeoInstr::IndexSwitchValue {
            index, branches, ..
        } if !branches.is_empty() && branches.iter().all(|b| is_grid(prog, *b)) => {
            Some(GeoInstr::IndexSwitchGeometry {
                index: *index,
                branches: branches.clone(),
            })
        }
        _ => None,
    }
}

/// Retires `reg`, replaced by a grid version, when nothing reads it yet.
pub(in crate::geo_lower) fn retire(prog: &mut GeoSsaProgram, reg: GeoReg) {
    let unread = !prog
        .instructions
        .iter()
        .any(|instr| instr.operand_regs().contains(&reg));
    if unread && let Some(slot) = prog.instructions.get_mut(reg.0 as usize) {
        *slot = GeoInstr::ConstFloat(0.0);
    }
}

/// The register a node output's consumers read: `reg`, or its grid version when `reg` is a
/// function or a switch of grid values.
///
/// A function becomes [`VolumeOpInstr::GridFunction`]: the same instruction evaluated per voxel,
/// with each grid operand read from its hidden column.
pub(in crate::geo_lower) fn grid_function(prog: &mut GeoSsaProgram, reg: GeoReg) -> GeoReg {
    let Some(instr) = prog.instructions.get(reg.0 as usize).cloned() else {
        return reg;
    };
    if let Some(switch) = grid_switch(prog, &instr) {
        retire(prog, reg);
        return prog.push(switch);
    }
    let mut field = instr;
    let Some((value_type, operands)) = signature(&mut field) else {
        return reg;
    };
    let mut inputs = Vec::new();
    for (operand, ty) in operands {
        if !is_grid(prog, *operand) {
            continue;
        }
        if !inputs.contains(operand) {
            inputs.push(*operand);
        }
        *operand = prog.push(GeoInstr::FieldNamedAttribute {
            name: grid_function_column(*operand),
            domain: Some(AttrDomainIr::Point),
            ty,
        });
    }
    if inputs.is_empty() {
        return reg;
    }
    let field = prog.push(field);
    retire(prog, reg);
    prog.push(GeoInstr::VolumeOp(VolumeOpInstr::GridFunction {
        inputs,
        field,
        value_type,
    }))
}
