//! `Split String` and `String to Value`: runtime string operations on dynamic values.

use super::{ZonesVolInstr, eval_dyn_mut, eval_dyn_reg_readonly};
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket_in, node_prop_str,
    sockets, strings,
};
use crate::interpreter::{EvalContext, FieldVal, InterpState};
use bevy_blender_nodes_core::volume::{self, DynamicVal};
use serde::{Deserialize, Serialize};

/// Operation of a [`ZonesVolInstr::StringOp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StringOpKind {
    /// `Split String` (`List` of strings); `arg` is the separator.
    Split,
    /// `String to Value` as Float; `length` selects the `Length` output.
    Float {
        /// `true` for the `Length` output.
        length: bool,
    },
    /// `String to Value` as Integer; `arg` is the base.
    Int {
        /// `true` for the `Length` output.
        length: bool,
    },
    /// `Compare` of two strings (`Equal` or `Not Equal`); `arg` is `B`.
    Compare {
        /// `true` for `Not Equal`.
        not_equal: bool,
    },
}

impl StringOpKind {
    /// Kind of the produced value in generated Rust.
    pub(super) const fn rust_kind(self) -> RustValKind {
        match self {
            Self::Split => RustValKind::Dyn,
            Self::Float { length: false } => RustValKind::Float,
            Self::Float { length: true } | Self::Int { .. } => RustValKind::Int,
            Self::Compare { .. } => RustValKind::Bool,
        }
    }
}

/// `true` when `reg` yields a list (a list operand would need per-item broadcasting).
fn is_list(ctx: &GeoLowerCtx<'_>, reg: GeoReg) -> bool {
    use crate::geo_lower::closures_bundles::CbInstr;
    let Some(GeoInstr::ZonesVol(zv)) = ctx.prog.instructions.get(reg.0 as usize) else {
        return false;
    };
    match zv.as_ref() {
        ZonesVolInstr::StringOp {
            op: StringOpKind::Split,
            ..
        } => true,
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

/// Reports a list operand of `node`; Blender would broadcast over its items.
fn reject_lists(
    node: &GraphNodeIr,
    regs: &[GeoReg],
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> bool {
    if regs.iter().any(|r| is_list(ctx, *r)) {
        crate::geo_lower::node_error(
            "list operands of string nodes are unsupported".into(),
            node,
            scope,
            ctx,
        );
        return true;
    }
    false
}

/// A constant-folded string input, or the runtime string value of that socket.
fn string_input(
    node: &GraphNodeIr,
    id: &str,
    idx: usize,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> (GeoReg, Option<String>) {
    if let Ok(text) = strings::input(scope.tree, node, id) {
        let reg = ctx
            .prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
                text.clone(),
            ))));
        return (reg, Some(text));
    }
    (
        eval_geo_socket_in(node, id, idx, scope, ctx, depth + 1),
        None,
    )
}

/// Lowers `FunctionNodeSplitString` and `FunctionNodeStringToValue`.
pub(super) fn lower(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let (text, constant) = match node.bl_idname.as_str() {
        "FunctionNodeSplitString" | "FunctionNodeStringToValue" => {
            string_input(node, "String", 0, scope, ctx, depth)
        }
        _ => return None,
    };
    let length = out_ident == "Length";
    let (op, arg) = if node.bl_idname == "FunctionNodeSplitString" {
        let (sep, _) = string_input(node, "Separator", 1, scope, ctx, depth);
        (StringOpKind::Split, sep)
    } else if node_prop_str(node, "data_type", "FLOAT") == "INT" {
        let base = if sockets::input(node, "Base").is_some() {
            eval_geo_socket_in(node, "Base", 1, scope, ctx, depth + 1)
        } else {
            ctx.prog.push(GeoInstr::ConstInt(10))
        };
        (StringOpKind::Int { length }, base)
    } else {
        let (value, len) = constant.as_deref().map_or((None, None), |s| {
            let (v, l) = volume::string_to_float(s);
            (Some(v), Some(l))
        });
        match (length, value, len) {
            (false, Some(v), _) => return Some(ctx.prog.push(GeoInstr::ConstFloat(v))),
            (true, _, Some(l)) => return Some(ctx.prog.push(GeoInstr::ConstInt(l))),
            _ => {}
        }
        (StringOpKind::Float { length }, text)
    };
    if reject_lists(node, &[text, arg], scope, ctx) {
        return None;
    }
    Some(
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::StringOp {
                op,
                text,
                arg,
            }))),
    )
}

/// Lowers a string `Compare` whose operands are not both constant.
pub(in crate::geo_lower) fn lower_compare(
    node: &GraphNodeIr,
    not_equal: bool,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let (text, _) = string_input(node, "A", 0, scope, ctx, depth);
    let (arg, _) = string_input(node, "B", 1, scope, ctx, depth);
    if reject_lists(node, &[text, arg], scope, ctx) {
        return None;
    }
    Some(
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::StringOp {
                op: StringOpKind::Compare { not_equal },
                text,
                arg,
            }))),
    )
}

/// Applies `op` to evaluated operands.
fn apply(op: StringOpKind, text: &DynamicVal, arg: &DynamicVal) -> DynamicVal {
    let s = text.as_string();
    match op {
        StringOpKind::Split => volume::split_string(&s, &arg.as_string()),
        StringOpKind::Float { length } => {
            let (v, l) = volume::string_to_float(&s);
            if length {
                DynamicVal::Int(l)
            } else {
                DynamicVal::Float(v)
            }
        }
        StringOpKind::Int { length } => {
            let (v, l) = volume::string_to_int(&s, arg.as_i32());
            DynamicVal::Int(if length { l } else { v })
        }
        StringOpKind::Compare { not_equal } => {
            DynamicVal::Bool((s == arg.as_string()) != not_equal)
        }
    }
}

/// Read-only interpreter evaluation.
pub(super) fn eval_readonly(
    state: &InterpState<'_>,
    op: StringOpKind,
    text: GeoReg,
    arg: GeoReg,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let t = eval_dyn_reg_readonly(state, text, ectx);
    let a = eval_dyn_reg_readonly(state, arg, ectx);
    apply(op, &t, &a)
}

/// Mutable interpreter evaluation (operands may run zones).
pub(super) fn eval_mut(
    state: &mut InterpState<'_>,
    op: StringOpKind,
    text: GeoReg,
    arg: GeoReg,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let t = eval_dyn_mut(state, text, ectx);
    let a = eval_dyn_mut(state, arg, ectx);
    apply(op, &t, &a)
}

/// Field value of a numeric operation (a split list reads as `true` when it has items).
pub(super) fn eval_field(
    state: &InterpState<'_>,
    op: StringOpKind,
    text: GeoReg,
    arg: GeoReg,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match eval_readonly(state, op, text, arg, ectx) {
        DynamicVal::Float(v) => FieldVal::Float(v),
        DynamicVal::Int(v) => FieldVal::Int(v),
        DynamicVal::Bool(v) => FieldVal::Bool(v),
        other => FieldVal::Bool(!other.as_list().items.is_empty()),
    }
}

/// Generated Rust expression of `out_kind`.
pub(super) fn rust_expr(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    op: StringOpKind,
    text: GeoReg,
    arg: GeoReg,
) -> String {
    let t = rust_ssa::call_field_as(text, kinds, RustValKind::Dyn, "g", "dom", "i");
    let raw = match op {
        StringOpKind::Split => {
            let sep = rust_ssa::call_field_as(arg, kinds, RustValKind::Dyn, "g", "dom", "i");
            format!("volume::split_string(&({t}).as_string(), &({sep}).as_string())")
        }
        StringOpKind::Float { length } => {
            let field = u8::from(length);
            format!("volume::string_to_float(&({t}).as_string()).{field}")
        }
        StringOpKind::Int { length } => {
            let base = rust_ssa::call_field_as(arg, kinds, RustValKind::Int, "g", "dom", "i");
            let field = u8::from(length);
            format!("volume::string_to_int(&({t}).as_string(), {base}).{field}")
        }
        StringOpKind::Compare { not_equal } => {
            let b = rust_ssa::call_field_as(arg, kinds, RustValKind::Dyn, "g", "dom", "i");
            format!("((({t}).as_string() == ({b}).as_string()) != {not_equal})")
        }
    };
    rust_ssa::coerce_expr(&raw, op.rust_kind(), out_kind)
}
