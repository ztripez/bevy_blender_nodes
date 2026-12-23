//! `Split String` and `String to Value`: runtime string operations on dynamic values.

use super::{ZonesVolInstr, eval_dyn_mut, eval_dyn_reg_readonly};
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue, TreeScope, eval_geo_socket_in,
    has_incoming_link, node_prop_str, sockets, strings,
};
use crate::interpreter::{EvalContext, FieldVal, InterpState};
use bevy_blender_nodes_core::strings::{set_string_case, slice_string, trim_string};
use bevy_blender_nodes_core::volume::{self, DynamicVal};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    /// `Compare` where `A` or `B` is a list of strings: a list of booleans.
    CompareList {
        /// `true` for `Not Equal`.
        not_equal: bool,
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
            Self::Split | Self::CompareList { .. } => RustValKind::Dyn,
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
            op: StringOpKind::Split | StringOpKind::CompareList { .. },
            ..
        } => true,
        ZonesVolInstr::Str(s) => matches!(s.as_ref(), StrInstr::NameList { .. }),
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
pub(super) fn reject_lists(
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
pub(super) fn string_input(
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
) -> GeoReg {
    let (text, _) = string_input(node, "A", 0, scope, ctx, depth);
    let (arg, _) = string_input(node, "B", 1, scope, ctx, depth);
    let op = if is_list(ctx, text) || is_list(ctx, arg) {
        StringOpKind::CompareList { not_equal }
    } else {
        StringOpKind::Compare { not_equal }
    };
    ctx.prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::StringOp {
            op,
            text,
            arg,
        })))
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
        StringOpKind::CompareList { not_equal } => {
            volume::compare_string_lists(text, arg, not_equal)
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
        StringOpKind::CompareList { not_equal } => {
            let b = rust_ssa::call_field_as(arg, kinds, RustValKind::Dyn, "g", "dom", "i");
            format!("volume::compare_string_lists(&({t}), &({b}), {not_equal})")
        }
    };
    rust_ssa::coerce_expr(&raw, op.rust_kind(), out_kind)
}

/// Runtime string operations with more operands than [`ZonesVolInstr::StringOp`], and the
/// text nodes (see [`super::text_ops`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StrInstr {
    /// `FunctionNodeSliceString`.
    Slice {
        /// `String`.
        text: GeoReg,
        /// `Position`.
        position: GeoReg,
        /// `Length`.
        length: GeoReg,
    },
    /// `FunctionNodeSetStringCase`.
    SetCase {
        /// `String`.
        text: GeoReg,
        /// `true` for `Upper Case`.
        upper: bool,
    },
    /// `FunctionNodeStringLength`: the number of characters, as an integer.
    Length {
        /// `String`.
        text: GeoReg,
    },
    /// `FunctionNodeTrimString`.
    Trim {
        /// `String`.
        text: GeoReg,
        /// `Characters`.
        characters: GeoReg,
        /// `Whitespace`, `Start` and `End`.
        flags: [GeoReg; 3],
    },
    /// An output of `GeometryNodeCollectionChildren`: a constant list of datablock names.
    NameList {
        /// `true` for `Objects`, `false` for `Collections`.
        objects: bool,
        /// Names in Blender's order.
        names: Vec<String>,
    },
    /// `GeometryNodeImportVDB`: the volume of the grids exported from the `.vdb` file at `path`.
    ImportVdb {
        /// Absolute path the exporter read, the key of
        /// [`bevy_blender_nodes_ir::ProjectIr::volume_files`].
        path: String,
    },
    /// `Curve Instances` or `Remainder` of `GeometryNodeStringToCurves`.
    Text(Box<super::text_ops::TextInstr>),
}

impl StrInstr {
    /// `true` for the `Curve Instances` output.
    pub(super) const fn produces_geometry(&self) -> bool {
        matches!(self, Self::ImportVdb { .. })
            || matches!(self, Self::Text(t) if t.produces_geometry())
    }

    /// Operand registers.
    pub(super) fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::Slice {
                text,
                position,
                length,
            } => vec![*text, *position, *length],
            Self::SetCase { text, .. } | Self::Length { text } => vec![*text],
            Self::Trim {
                text,
                characters,
                flags,
            } => [*text, *characters].into_iter().chain(*flags).collect(),
            Self::NameList { .. } | Self::ImportVdb { .. } => Vec::new(),
            Self::Text(t) => t.operand_regs(),
        }
    }

    /// Kind of the produced value in generated Rust.
    pub(super) const fn rust_kind(&self) -> RustValKind {
        if self.produces_geometry() {
            RustValKind::Geo
        } else {
            RustValKind::Dyn
        }
    }

    /// String value, reading operands with `dyn_at` and `field_at`.
    fn eval_with(
        &self,
        dyn_at: &mut dyn FnMut(GeoReg) -> DynamicVal,
        field_at: &mut dyn FnMut(GeoReg) -> FieldVal,
        fonts: &BTreeMap<String, bevy_blender_nodes_ir::FontIr>,
    ) -> DynamicVal {
        match self {
            Self::Slice {
                text,
                position,
                length,
            } => {
                let s = dyn_at(*text).as_string();
                let position = field_at(*position).as_i32();
                DynamicVal::String(slice_string(&s, position, field_at(*length).as_i32()))
            }
            Self::SetCase { text, upper } => {
                DynamicVal::String(set_string_case(&dyn_at(*text).as_string(), *upper))
            }
            Self::Length { text } => {
                let count = dyn_at(*text).as_string().chars().count();
                DynamicVal::Int(i32::try_from(count).unwrap_or(i32::MAX))
            }
            Self::Trim {
                text,
                characters,
                flags,
            } => {
                let s = dyn_at(*text).as_string();
                let chars = dyn_at(*characters).as_string();
                let [whitespace, start, end] = flags.map(|f| field_at(f).as_bool());
                DynamicVal::String(trim_string(&s, &chars, whitespace, start, end))
            }
            Self::NameList { objects, names } => {
                let (elem_type, item): (_, fn(Option<String>) -> DynamicVal) = if *objects {
                    (volume::DynType::Object, DynamicVal::Object)
                } else {
                    (volume::DynType::Collection, DynamicVal::Collection)
                };
                DynamicVal::List(std::sync::Arc::new(volume::GeoList {
                    elem_type,
                    items: names.iter().map(|n| item(Some(n.clone()))).collect(),
                }))
            }
            Self::ImportVdb { .. } => DynamicVal::Empty,
            Self::Text(t) => t.eval_remainder(dyn_at, field_at, fonts),
        }
    }
}

/// Read-only interpreter evaluation of a string-valued [`StrInstr`].
pub(super) fn eval_str_readonly(
    state: &InterpState<'_>,
    instr: &StrInstr,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    instr.eval_with(
        &mut |r| eval_dyn_reg_readonly(state, r, ectx),
        &mut |r| crate::interpreter::eval_field(state, r, ectx),
        &state.project.fonts,
    )
}

/// Mutable interpreter evaluation of a string-valued [`StrInstr`] (operands may run zones).
pub(super) fn eval_str_mut(
    state: &mut InterpState<'_>,
    instr: &StrInstr,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let mut operands = BTreeMap::new();
    for reg in instr.operand_regs() {
        operands.insert(reg, eval_dyn_mut(state, reg, ectx));
    }
    let state = &*state;
    instr.eval_with(
        &mut |r| operands.get(&r).cloned().unwrap_or(DynamicVal::Empty),
        &mut |r| crate::interpreter::eval_field(state, r, ectx),
        &state.project.fonts,
    )
}

/// Field value of a non-geometry [`StrInstr`]: a string reads as whether it is non-empty.
pub(super) fn eval_str_field(
    state: &InterpState<'_>,
    instr: &StrInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match eval_str_readonly(state, instr, ectx) {
        DynamicVal::String(s) => FieldVal::Bool(!s.is_empty()),
        other => super::dyn_to_field(&other),
    }
}

/// Generated Rust expression of a string-valued [`StrInstr`], coerced to `out_kind`.
pub(super) fn rust_str_expr(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &StrInstr,
) -> String {
    let dyn_at = |r: GeoReg| rust_ssa::call_field_as(r, kinds, RustValKind::Dyn, "g", "dom", "i");
    let int_at = |r: GeoReg| rust_ssa::call_field_as(r, kinds, RustValKind::Int, "g", "dom", "i");
    let raw = match instr {
        StrInstr::Slice {
            text,
            position,
            length,
        } => format!(
            "DynamicVal::String(bevy_blender_nodes::core::strings::slice_string(&({}).as_string(), {}, {}))",
            dyn_at(*text),
            int_at(*position),
            int_at(*length)
        ),
        StrInstr::SetCase { text, upper } => format!(
            "DynamicVal::String(bevy_blender_nodes::core::strings::set_string_case(&({}).as_string(), {upper}))",
            dyn_at(*text)
        ),
        StrInstr::Length { text } => format!(
            "DynamicVal::Int(i32::try_from(({}).as_string().chars().count()).unwrap_or(i32::MAX))",
            dyn_at(*text)
        ),
        StrInstr::Trim {
            text,
            characters,
            flags,
        } => {
            let [whitespace, start, end] = flags
                .map(|f| rust_ssa::call_field_as(f, kinds, RustValKind::Bool, "g", "dom", "i"));
            format!(
                "DynamicVal::String(bevy_blender_nodes::core::strings::trim_string(&({}).as_string(), &({}).as_string(), {whitespace}, {start}, {end}))",
                dyn_at(*text),
                dyn_at(*characters),
            )
        }
        StrInstr::NameList { objects, names } => {
            let (ty, item) = if *objects {
                ("Object", "Object")
            } else {
                ("Collection", "Collection")
            };
            let items: Vec<String> = names
                .iter()
                .map(|n| format!("DynamicVal::{item}(Some({n:?}.to_owned()))"))
                .collect();
            format!(
                "DynamicVal::List(std::sync::Arc::new(bevy_blender_nodes::core::volume::GeoList {{ elem_type: bevy_blender_nodes::core::volume::DynType::{ty}, items: vec![{}] }}))",
                items.join(", ")
            )
        }
        StrInstr::ImportVdb { .. } => "DynamicVal::Empty".to_owned(),
        StrInstr::Text(t) => t.rust_remainder_expr(kinds),
    };
    rust_ssa::coerce_expr(&raw, RustValKind::Dyn, out_kind)
}

/// Lowers `FunctionNodeSliceString`, `FunctionNodeSetStringCase`, `FunctionNodeStringLength` and
/// `FunctionNodeTrimString` on runtime strings.
pub(super) fn lower_str(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let instr = match node.bl_idname.as_str() {
        "FunctionNodeSliceString" => {
            let (text, _) = string_input(node, "String", 0, scope, ctx, depth);
            let position = eval_geo_socket_in(node, "Position", 1, scope, ctx, depth + 1);
            let length = eval_geo_socket_in(node, "Length", 2, scope, ctx, depth + 1);
            if reject_lists(node, &[text, position, length], scope, ctx) {
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            }
            StrInstr::Slice {
                text,
                position,
                length,
            }
        }
        "FunctionNodeSetStringCase" => {
            let (text, _) = string_input(node, "String", 0, scope, ctx, depth);
            let case = sockets::input(node, "Case");
            if case.is_some_and(|s| has_incoming_link(scope.tree, &node.name, &s.identifier)) {
                crate::geo_lower::node_error(
                    "linked `Case` input is unsupported".into(),
                    node,
                    scope,
                    ctx,
                );
                return None;
            }
            let mode = case
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or("UPPERCASE")
                .to_ascii_uppercase()
                .replace(' ', "");
            if reject_lists(node, &[text], scope, ctx) {
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            }
            StrInstr::SetCase {
                text,
                upper: mode != "LOWERCASE",
            }
        }
        "FunctionNodeStringLength" => {
            let (text, constant) = string_input(node, "String", 0, scope, ctx, depth);
            if let Some(constant) = constant {
                let count = i32::try_from(constant.chars().count()).unwrap_or(i32::MAX);
                return Some(ctx.prog.push(GeoInstr::ConstInt(count)));
            }
            if reject_lists(node, &[text], scope, ctx) {
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            }
            StrInstr::Length { text }
        }
        "FunctionNodeTrimString" => {
            let (text, _) = string_input(node, "String", 0, scope, ctx, depth);
            let (characters, _) = string_input(node, "Characters", 1, scope, ctx, depth);
            let flags = [("Whitespace", 2), ("Start", 3), ("End", 4)]
                .map(|(id, idx)| eval_geo_socket_in(node, id, idx, scope, ctx, depth + 1));
            if reject_lists(node, &[text, characters], scope, ctx) {
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            }
            StrInstr::Trim {
                text,
                characters,
                flags,
            }
        }
        _ => return None,
    };
    Some(
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Str(Box::new(
                instr,
            ))))),
    )
}

/// Lowers `GeometryNodeCollectionChildren` to the constant list of its `out_ident` output.
///
/// The collection and `Recursive` must be known at compile time; the hierarchy comes from
/// [`bevy_blender_nodes_ir::ProjectIr::collection_children`].
pub(super) fn lower_collection_children(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    if node.bl_idname != "GeometryNodeCollectionChildren" {
        return None;
    }
    let collection = eval_geo_socket_in(node, "Collection", 0, scope, ctx, depth + 1);
    let recursive = eval_geo_socket_in(node, "Recursive", 1, scope, ctx, depth + 1);
    let instr = |r: GeoReg| ctx.prog.instructions.get(r.0 as usize);
    let recursive = match instr(recursive) {
        Some(GeoInstr::ConstBool(b)) => Some(*b),
        Some(GeoInstr::ConstInt(i)) => Some(*i != 0),
        _ => None,
    };
    let result = match (instr(collection), recursive) {
        (Some(GeoInstr::ConstCollection(None)), _) => Ok(Vec::new()),
        (Some(GeoInstr::ConstCollection(Some(name))), Some(recursive)) => {
            if ctx.project.collection_children.contains_key(name) {
                let (collections, objects) = bevy_blender_nodes_core::names::collection_children(
                    &ctx.project.collection_children,
                    name,
                    recursive,
                );
                Ok(if out_ident == "Objects" {
                    objects
                } else {
                    collections
                })
            } else {
                Err(format!(
                    "the children of collection `{name}` were not exported; re-export with the current exporter"
                ))
            }
        }
        (Some(GeoInstr::ConstCollection(_)), None) => {
            Err("`Recursive` must be known at compile time".to_owned())
        }
        _ => Err("the `Collection` must be a fixed collection".to_owned()),
    };
    let names = match result {
        Ok(names) => names,
        Err(message) => {
            crate::geo_lower::node_error(message, node, scope, ctx);
            Vec::new()
        }
    };
    let list = StrInstr::NameList {
        objects: out_ident == "Objects",
        names,
    };
    Some(
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Str(Box::new(
                list,
            ))))),
    )
}

/// Lowers `GeometryNodeImportVDB` to the grids the exporter read from its literal `Path`.
pub(super) fn lower_import_vdb(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<GeoReg> {
    if node.bl_idname != "GeometryNodeImportVDB" {
        return None;
    }
    let linked = sockets::input(node, "Path")
        .is_some_and(|s| has_incoming_link(scope.tree, &node.name, &s.identifier));
    let path = node_prop_str(node, "bbn_resolved_path", "").to_owned();
    let error = if linked {
        Some("the `Path` must be a literal, so the exporter can read the file".to_owned())
    } else if let Some(grids) = ctx.project.volume_files.get(&path) {
        grids
            .iter()
            .find_map(|g| bevy_blender_nodes_core::grid::grid_from_ir(g).err())
    } else {
        Some(format!(
            "the grids of `{path}` were not exported; re-export with the current exporter"
        ))
    };
    if let Some(message) = error {
        crate::geo_lower::node_error(message, node, scope, ctx);
    }
    let instr = StrInstr::ImportVdb { path };
    Some(
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Str(Box::new(
                instr,
            ))))),
    )
}

/// Interpreter volume of a [`StrInstr::ImportVdb`].
pub(super) fn eval_import_vdb(
    state: &InterpState<'_>,
    path: &str,
) -> bevy_blender_nodes_core::GeoData {
    state
        .project
        .volume_files
        .get(path)
        .and_then(|grids| bevy_blender_nodes_core::grid::volume_from_ir(grids).ok())
        .unwrap_or_default()
}

/// The names and index of a `Get List Item` reading a `Collection Children` list.
pub(in crate::geo_lower) fn name_list_item(
    prog: &crate::geo_lower::GeoSsaProgram,
    reg: GeoReg,
) -> Option<(Vec<String>, GeoReg)> {
    use crate::geo_lower::closures_bundles::CbInstr;
    let zones = |r: GeoReg| match prog.instructions.get(r.0 as usize) {
        Some(GeoInstr::ZonesVol(zv)) => Some(zv.as_ref()),
        _ => None,
    };
    let ZonesVolInstr::Cb(cb) = zones(reg)? else {
        return None;
    };
    let CbInstr::ListGetDyn { list, index } = cb.as_ref() else {
        return None;
    };
    let ZonesVolInstr::Str(s) = zones(*list)? else {
        return None;
    };
    let StrInstr::NameList { names, .. } = s.as_ref() else {
        return None;
    };
    Some((names.clone(), *index))
}

/// Emits the `Curve Instances` statement of a geometry-valued [`StrInstr`].
pub(super) fn emit_rust_geo(out: &mut String, kinds: &[RustValKind], id: u32, instr: &StrInstr) {
    use std::fmt::Write as _;
    let expr = match instr {
        StrInstr::Text(t) if t.produces_geometry() => t.rust_curves_expr(kinds),
        StrInstr::ImportVdb { path } => format!("ctx.volume_file({path:?})"),
        _ => "Arc::new(GeoData::default())".to_owned(),
    };
    let _ = writeln!(out, "        let reg_{id}: Arc<GeoData> = {expr};");
}
