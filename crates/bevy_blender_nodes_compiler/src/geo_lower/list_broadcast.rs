//! Function nodes with list operands.
//!
//! Blender runs a function node, such as Math, once per list element when any input is a list
//! (`execute_multi_function_on_value_variant__list` in `list_function_eval.cc`). The output is a
//! list as long as the longest input list. Shorter lists repeat from their start, an empty list
//! reads the type's default, a single value is used for every element, and a field is evaluated
//! with the element index as its `Index` and `ID`. Get List Item with a list `Index` likewise
//! gives the list of the items at those indices.
//!
//! The lowering rewrites such a function into Field to List: `count` is the longest list, and
//! the field is the same function with each list operand read through Get List Item at
//! `Index modulo its length`. Any other node that would read a list as a single value is
//! rejected with a diagnostic.

use super::closures_bundles::CbInstr;
use super::zones_vol::ZonesVolInstr;
use super::zones_vol::string_ops::{StrInstr, StringOpKind};
use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GeoSsaProgram, GraphNodeIr, IntegerMathOp,
    TreeScope, node_error, volume_ops,
};
use bevy_blender_nodes_core::grid::GridValueType;
use bevy_blender_nodes_core::volume::DynType;

/// Whether `reg` holds a list socket value.
pub(super) fn is_list(prog: &GeoSsaProgram, reg: GeoReg) -> bool {
    let Some(GeoInstr::ZonesVol(zv)) = prog.instructions.get(reg.0 as usize) else {
        return false;
    };
    match zv.as_ref() {
        ZonesVolInstr::StringOp {
            op: StringOpKind::Split | StringOpKind::CompareList { .. },
            ..
        } => true,
        ZonesVolInstr::Str(s) => matches!(s.as_ref(), StrInstr::NameList { .. }),
        ZonesVolInstr::ZoneInputItem { dyn_type, .. }
        | ZonesVolInstr::ZoneExtractItem { dyn_type, .. } => matches!(dyn_type, DynType::List(_)),
        ZonesVolInstr::SwitchDyn {
            if_false, if_true, ..
        } => is_list(prog, *if_false) || is_list(prog, *if_true),
        ZonesVolInstr::IndexSwitchDyn { branches, .. } => {
            branches.iter().any(|b| is_list(prog, *b))
        }
        ZonesVolInstr::Cb(cb) => matches!(
            cb.as_ref(),
            CbInstr::ClosureListRun { .. }
                | CbInstr::ListSlot { .. }
                | CbInstr::FieldToList { .. }
                | CbInstr::FilterList { .. }
                | CbInstr::SortList { .. }
        ),
        _ => false,
    }
}

const fn dyn_type(ty: AttrStorageType) -> DynType {
    match ty {
        AttrStorageType::Int => DynType::Int,
        AttrStorageType::Bool => DynType::Bool,
        AttrStorageType::Vec3 => DynType::Vec3,
        AttrStorageType::Color => DynType::Color,
        AttrStorageType::Quat => DynType::Rotation,
        AttrStorageType::Mat4 => DynType::Matrix,
        AttrStorageType::Float => DynType::Float,
    }
}

const fn grid_dyn_type(ty: GridValueType) -> DynType {
    match ty {
        GridValueType::Int => DynType::Int,
        GridValueType::Bool => DynType::Bool,
        GridValueType::Vec3 => DynType::Vec3,
        GridValueType::Float => DynType::Float,
    }
}

fn push_cb(prog: &mut GeoSsaProgram, cb: CbInstr) -> GeoReg {
    prog.push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Cb(Box::new(
        cb,
    )))))
}

fn int_math(prog: &mut GeoSsaProgram, op: IntegerMathOp, a: GeoReg, b: GeoReg) -> GeoReg {
    prog.push(GeoInstr::IntegerMath { op, a, b, c: a })
}

/// Replaces each list among `operands` with its item at the element index, reading a list
/// shorter than the longest one from its start again. Returns the number of items, or `None`
/// when no operand is a list.
pub(super) fn per_item_operands(
    prog: &mut GeoSsaProgram,
    operands: &mut [(GeoReg, DynType)],
) -> Option<GeoReg> {
    let mut lists = Vec::new();
    for (operand, _) in operands.iter() {
        if is_list(prog, *operand) && !lists.contains(operand) {
            lists.push(*operand);
        }
    }
    let (&first, rest) = lists.split_first()?;
    let first_len = push_cb(prog, CbInstr::ListLength { list: first });
    let mut lens = vec![first_len];
    let mut count = first_len;
    for &list in rest {
        let len = push_cb(prog, CbInstr::ListLength { list });
        count = int_math(prog, IntegerMathOp::Maximum, count, len);
        lens.push(len);
    }
    let index = prog.push(GeoInstr::FieldIndex);
    for (operand, ty) in operands.iter_mut() {
        let Some(k) = lists.iter().position(|l| l == operand) else {
            continue;
        };
        let at = if lists.len() > 1 {
            int_math(prog, IntegerMathOp::Modulo, index, lens[k])
        } else {
            index
        };
        *operand = push_cb(
            prog,
            CbInstr::ListGetItem {
                list: lists[k],
                index: at,
                ty: ty.clone(),
            },
        );
    }
    Some(count)
}

/// The list of `field` evaluated once per item, `count` items long.
pub(super) fn per_item_list(
    prog: &mut GeoSsaProgram,
    count: GeoReg,
    field: GeoReg,
    ty: DynType,
) -> GeoReg {
    push_cb(prog, CbInstr::FieldToList { count, field, ty })
}

/// The register a node output's consumers read: `reg`, or the list it gives when one of its
/// operands is a list. Reports a list operand the node cannot take.
pub(super) fn broadcast_lists(
    node: &GraphNodeIr,
    reg: GeoReg,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let Some(instr) = ctx.prog.instructions.get(reg.0 as usize).cloned() else {
        return reg;
    };
    if let GeoInstr::ZonesVol(zv) = &instr {
        return match zv.as_ref() {
            ZonesVolInstr::Cb(cb) => get_items_at_list(node, reg, cb, scope, ctx),
            _ => reg,
        };
    }
    if matches!(instr, GeoInstr::VolumeOp(_)) {
        return reg;
    }
    let mut field = instr.clone();
    if let Some((value_type, operands)) = volume_ops::signature(&mut field) {
        let mut typed: Vec<(GeoReg, DynType)> = operands
            .iter()
            .map(|(operand, ty)| (**operand, dyn_type(*ty)))
            .collect();
        let prog = &mut *ctx.prog;
        let count = per_item_operands(prog, &mut typed);
        for ((operand, _), (item, _)) in operands.into_iter().zip(typed) {
            *operand = item;
        }
        let Some(count) = count else {
            return reg;
        };
        let field = prog.push(field);
        volume_ops::retire(prog, reg);
        return per_item_list(prog, count, field, grid_dyn_type(value_type));
    }
    if instr.operand_regs().iter().any(|r| is_list(ctx.prog, *r)) {
        node_error(
            "a list linked into this node is unsupported; Blender would evaluate the node once per list item"
                .into(),
            node,
            scope,
            ctx,
        );
    }
    reg
}

/// Get List Item with a list `Index` gives the list of the items at those indices.
fn get_items_at_list(
    node: &GraphNodeIr,
    reg: GeoReg,
    cb: &CbInstr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    match cb {
        CbInstr::ListGetItem { list, index, ty } if is_list(ctx.prog, *index) => {
            let prog = &mut *ctx.prog;
            let indices = *index;
            let count = push_cb(prog, CbInstr::ListLength { list: indices });
            let at = prog.push(GeoInstr::FieldIndex);
            let item_index = push_cb(
                prog,
                CbInstr::ListGetItem {
                    list: indices,
                    index: at,
                    ty: DynType::Int,
                },
            );
            let field = push_cb(
                prog,
                CbInstr::ListGetItem {
                    list: *list,
                    index: item_index,
                    ty: ty.clone(),
                },
            );
            volume_ops::retire(prog, reg);
            push_cb(
                prog,
                CbInstr::FieldToList {
                    count,
                    field,
                    ty: ty.clone(),
                },
            )
        }
        CbInstr::ListGetDyn { index, .. } | CbInstr::ListGetGeo { index, .. }
            if is_list(ctx.prog, *index) =>
        {
            node_error(
                "a list Index is only supported for number, vector and boolean lists".into(),
                node,
                scope,
                ctx,
            );
            reg
        }
        _ => reg,
    }
}
