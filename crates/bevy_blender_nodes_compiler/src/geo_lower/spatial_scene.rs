//! Lowering, CPU interpreter evaluation, and Rust SSA codegen for Wave 4 Track 4:
//! `NodeEnableOutput`, dynamic string/list operations, color conversions, instance pivot
//! transforms, scene/image/bone inputs, and `GeometryNodeStringToCurves`.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GeoSsaProgram, GraphNodeIr, SocketValue, SwitchValueType,
    TreeScope, eval_geo_socket, eval_geo_socket_in, eval_geo_socket_optional, has_incoming_link,
    node_prop_str, parse_domain, sockets,
    zones_vol::{ZonesVolInstr, eval_dyn_mut, eval_dyn_reg_readonly},
};
use crate::codegen::rust_ssa::{self, RustValKind, call_field_as, coerce_expr, domain_tokens};
use crate::interpreter::{EvalContext, FieldVal, InterpState, eval_field, eval_geo_reg};
use bevy_blender_nodes_core::domain::scene_inputs::{self, ColorMode, StringMatchOp};
use bevy_blender_nodes_core::volume::{self, DynType, DynamicVal, GeoList};
use bevy_blender_nodes_core::{AttributeFilterSpec, GeoData, menu_tag};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// SSA instructions for text/string ops, dynamic attribute name lists, color models,
/// scene/image/bone inputs, and text-to-curves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SpatialSceneInstr {
    /// `FunctionNodeSplitString`: splits a string into a `List<String>`.
    SplitString {
        /// Input string register.
        string: GeoReg,
        /// Separator string register.
        separator: GeoReg,
    },
    /// `FunctionNodeStringToValue`: parses a float or int prefix and its UTF-8 char length.
    StringToValue {
        /// Input string register.
        string: GeoReg,
        /// Optional integer base (`2..=36`) for `INT` mode.
        base: Option<GeoReg>,
        /// `true` for `INT` mode, `false` for `FLOAT` mode.
        is_int: bool,
        /// `true` for the `Length` output, `false` for `Value`.
        want_length: bool,
    },
    /// Runtime string equality / inequality (`FunctionNodeCompare` with `STRING`).
    StringCompare {
        /// First string (or `List<String>`) register.
        a: GeoReg,
        /// Second string (or `List<String>`) register.
        b: GeoReg,
        /// `true` for `NOT_EQUAL`, `false` for `EQUAL`.
        not_equal: bool,
        /// `true` when either operand is a `List<String>`, producing `List<Bool>`.
        is_list: bool,
    },
    /// Runtime UTF-8 character length (`FunctionNodeStringLength`).
    StringLength {
        /// Input string register.
        string: GeoReg,
    },
    /// Runtime substring/prefix/suffix test (`FunctionNodeMatchString`).
    MatchString {
        /// Input string register.
        string: GeoReg,
        /// Search key string register.
        key: GeoReg,
        /// Literal match op, or `None` when driven by `op_reg`.
        op: Option<StringMatchOp>,
        /// Optional menu register for `Operation`.
        op_reg: Option<GeoReg>,
    },
    /// Runtime substring search (`FunctionNodeFindInString`).
    FindInString {
        /// Input string register.
        string: GeoReg,
        /// Substring to find.
        search: GeoReg,
        /// Literal `from_end` flag, or `None` when driven by `mode_reg`.
        from_end: Option<bool>,
        /// Optional menu register for `Mode`.
        mode_reg: Option<GeoReg>,
        /// `true` for `Count`, `false` for `First Found`.
        want_count: bool,
    },
    /// Runtime case conversion (`FunctionNodeSetStringCase`).
    SetStringCase {
        /// Input string register.
        string: GeoReg,
        /// Literal uppercase flag, or `None` when driven by `case_reg`.
        uppercase: Option<bool>,
        /// Optional menu register for `Case`.
        case_reg: Option<GeoReg>,
    },
    /// Runtime UTF-8 character slice (`FunctionNodeSliceString`).
    SliceString {
        /// Input string register.
        string: GeoReg,
        /// Start character index (`Int`).
        position: GeoReg,
        /// Slice length (`Int`).
        length: GeoReg,
    },
    /// Runtime trim (`FunctionNodeTrimString`).
    TrimString {
        /// Input string register.
        string: GeoReg,
        /// Extra characters to trim.
        characters: GeoReg,
        /// Trim ASCII whitespace flag.
        whitespace: GeoReg,
        /// Trim start flag.
        start: GeoReg,
        /// Trim end flag.
        end: GeoReg,
    },
    /// Runtime string reversal (`FunctionNodeReverseString`).
    ReverseString {
        /// Input string register.
        string: GeoReg,
    },
    /// Runtime substring replacement (`FunctionNodeReplaceString`).
    ReplaceString {
        /// Input string register.
        string: GeoReg,
        /// Substring to replace.
        find: GeoReg,
        /// Replacement text.
        replace: GeoReg,
    },
    /// `GeometryNodeGetAttributeNames` returning a `List<String>`.
    GetAttributeNames {
        /// Source geometry register.
        geo: GeoReg,
        /// Whether to filter by data type.
        filter_data_type: GeoReg,
        /// Normalized Blender attribute data type name (e.g. `"FLOAT"`).
        data_type: String,
        /// Whether to filter by domain.
        filter_domain: GeoReg,
        /// Attribute domain to filter by.
        domain: AttrDomainIr,
    },
    /// Constant 4-channel linear RGBA color literal.
    ConstColor([f32; 4]),
    /// `FunctionNodeCombineColor` (`RGB`, `HSV`, `HSL` + `Alpha`).
    CombineColor {
        /// Color model.
        mode: ColorMode,
        /// Red / Hue channel.
        c0: GeoReg,
        /// Green / Saturation channel.
        c1: GeoReg,
        /// Blue / Value / Lightness channel.
        c2: GeoReg,
        /// Alpha channel.
        alpha: GeoReg,
    },
    /// `FunctionNodeSeparateColor` (`RGB`, `HSV`, `HSL` + `Alpha`).
    SeparateColor {
        /// Color model.
        mode: ColorMode,
        /// Source color register.
        color: GeoReg,
        /// Output channel index (`0..=3`, where `3` is `Alpha`).
        channel: u8,
    },
}

impl SpatialSceneInstr {
    /// Returns `true` when this instruction produces a [`GeoData`] stream.
    #[must_use]
    pub const fn produces_geometry(&self) -> bool {
        let _ = self;
        false
    }

    /// Returns `true` when this instruction anchors upstream params into CPU creation stage.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(self, Self::GetAttributeNames { .. })
    }

    /// Returns `true` when this instruction produces a [`DynamicVal`] (String, List, etc.).
    #[must_use]
    pub const fn is_dyn(&self) -> bool {
        matches!(
            self,
            Self::SplitString { .. }
                | Self::StringCompare { is_list: true, .. }
                | Self::SetStringCase { .. }
                | Self::SliceString { .. }
                | Self::TrimString { .. }
                | Self::ReverseString { .. }
                | Self::ReplaceString { .. }
                | Self::GetAttributeNames { .. }
                | Self::ConstColor(_)
                | Self::CombineColor { .. }
        )
    }

    /// Returns all direct SSA operand registers read by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::SplitString { string, separator } => vec![*string, *separator],
            Self::StringToValue { string, base, .. } => {
                let mut v = vec![*string];
                v.extend(base);
                v
            }
            Self::StringCompare { a, b, .. } => vec![*a, *b],
            Self::StringLength { string } | Self::ReverseString { string } => vec![*string],
            Self::MatchString {
                string,
                key,
                op_reg,
                ..
            } => {
                let mut v = vec![*string, *key];
                v.extend(op_reg);
                v
            }
            Self::FindInString {
                string,
                search,
                mode_reg,
                ..
            } => {
                let mut v = vec![*string, *search];
                v.extend(mode_reg);
                v
            }
            Self::SetStringCase {
                string, case_reg, ..
            } => {
                let mut v = vec![*string];
                v.extend(case_reg);
                v
            }
            Self::SliceString {
                string,
                position,
                length,
            } => vec![*string, *position, *length],
            Self::TrimString {
                string,
                characters,
                whitespace,
                start,
                end,
            } => vec![*string, *characters, *whitespace, *start, *end],
            Self::ReplaceString {
                string,
                find,
                replace,
            } => vec![*string, *find, *replace],
            Self::GetAttributeNames {
                geo,
                filter_data_type,
                filter_domain,
                ..
            } => vec![*geo, *filter_data_type, *filter_domain],
            Self::ConstColor(_) => Vec::new(),
            Self::CombineColor {
                c0, c1, c2, alpha, ..
            } => vec![*c0, *c1, *c2, *alpha],
            Self::SeparateColor { color, .. } => vec![*color],
        }
    }

    /// Inferred Rust SSA value kind for code generation.
    #[must_use]
    pub(crate) const fn val_kind(&self) -> RustValKind {
        match self {
            Self::SplitString { .. }
            | Self::StringCompare { is_list: true, .. }
            | Self::SetStringCase { .. }
            | Self::SliceString { .. }
            | Self::TrimString { .. }
            | Self::ReverseString { .. }
            | Self::ReplaceString { .. }
            | Self::GetAttributeNames { .. }
            | Self::ConstColor(_)
            | Self::CombineColor { .. } => RustValKind::Dyn,
            Self::SeparateColor { .. } => RustValKind::Float,
            Self::StringToValue {
                is_int,
                want_length,
                ..
            } => {
                if *is_int || *want_length {
                    RustValKind::Int
                } else {
                    RustValKind::Float
                }
            }
            Self::StringCompare { is_list: false, .. } | Self::MatchString { .. } => {
                RustValKind::Bool
            }
            Self::StringLength { .. } | Self::FindInString { .. } => RustValKind::Int,
        }
    }
}

/// Intercepts Track 4 nodes before `strings::query` so both constant and dynamic inputs work.
pub(super) fn intercept_node(
    node: &GraphNodeIr,
    out_ident: &str,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "NodeEnableOutput" => Some(lower_enable_output(node, scope, ctx, depth)),
        "FunctionNodeInputSpecialCharacters" => Some(ctx.prog.push(GeoInstr::ZonesVol(Box::new(
            ZonesVolInstr::ConstString(if out_ident == "Tab" || out_name == "Tab" {
                "\t".to_owned()
            } else {
                "\n".to_owned()
            }),
        )))),
        "FunctionNodeSplitString" => Some(lower_split_string(node, scope, ctx, depth)),
        "FunctionNodeStringToValue" => {
            Some(lower_string_to_value(node, out_ident, scope, ctx, depth))
        }
        "FunctionNodeStringLength" => Some(lower_string_length(node, scope, ctx, depth)),
        "FunctionNodeMatchString" => Some(lower_match_string(node, scope, ctx, depth)),
        "FunctionNodeFindInString" => {
            Some(lower_find_in_string(node, out_ident, scope, ctx, depth))
        }
        "FunctionNodeSetStringCase" => Some(lower_set_string_case(node, scope, ctx, depth)),
        "FunctionNodeSliceString" => Some(lower_slice_string(node, scope, ctx, depth)),
        "FunctionNodeTrimString" => Some(lower_trim_string(node, scope, ctx, depth)),
        "FunctionNodeReverseString" => Some(lower_reverse_string(node, scope, ctx, depth)),
        "FunctionNodeReplaceString" => Some(lower_replace_string(node, scope, ctx, depth)),
        "GeometryNodeGetAttributeNames" => Some(lower_get_attribute_names(node, scope, ctx, depth)),
        "FunctionNodeCombineColor" => Some(lower_combine_color(node, scope, ctx, depth)),
        "FunctionNodeSeparateColor" => {
            Some(lower_separate_color(node, out_ident, out_name, scope, ctx, depth))
        }
        _ => None,
    }
}

fn push(ctx: &mut GeoLowerCtx<'_>, instr: SpatialSceneInstr) -> GeoReg {
    ctx.prog.push(GeoInstr::SpatialScene(Box::new(instr)))
}

fn default_fallback_for_type(data_type: &str, ctx: &mut GeoLowerCtx<'_>) -> GeoReg {
    match data_type {
        "GEOMETRY" => ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] }),
        "INT" | "MENU" => ctx.prog.push(GeoInstr::ConstInt(0)),
        "BOOLEAN" => ctx.prog.push(GeoInstr::ConstBool(false)),
        "VECTOR" | "RGBA" | "INT_VECTOR" => ctx.prog.push(GeoInstr::ConstVec3([0.0; 3])),
        "ROTATION" => {
            let one = ctx.prog.push(GeoInstr::ConstFloat(1.0));
            let zero = ctx.prog.push(GeoInstr::ConstFloat(0.0));
            ctx.prog.push(GeoInstr::QuaternionToRotation {
                w: one,
                x: zero,
                y: zero,
                z: zero,
            })
        }
        "MATRIX" => ctx.prog.push(GeoInstr::ConstMat4([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ])),
        "STRING" => ctx
            .prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
                String::new(),
            )))),
        "OBJECT" => ctx.prog.push(GeoInstr::ConstObject(None)),
        "COLLECTION" => ctx.prog.push(GeoInstr::ConstCollection(None)),
        "BUNDLE" => ctx.prog.push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Cb(
            Box::new(super::closures_bundles::CbInstr::CombineBundle {
                names: Vec::new(),
                regs: Vec::new(),
                tys: Vec::new(),
            }),
        )))),
        _ => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
    }
}

fn lower_enable_output(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let data_type = node_prop_str(node, "data_type", "FLOAT");
    let enable = eval_geo_socket_in(node, "Enable", 0, scope, ctx, depth + 1);
    if let GeoInstr::ConstBool(flag) = ctx.prog.instructions[enable.0 as usize] {
        return if flag {
            eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1)
        } else {
            default_fallback_for_type(data_type, ctx)
        };
    }
    let fallback = default_fallback_for_type(data_type, ctx);
    let value = eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1);
    if data_type == "GEOMETRY" {
        ctx.prog.push(GeoInstr::SwitchGeometry {
            cond: enable,
            if_false: fallback,
            if_true: value,
        })
    } else if matches!(
        data_type,
        "STRING" | "BUNDLE" | "CLOSURE" | "IMAGE" | "MATERIAL" | "FONT"
    ) {
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::SwitchDyn {
                cond: enable,
                if_false: fallback,
                if_true: value,
            })))
    } else {
        let ty = match data_type {
            "INT" | "MENU" => SwitchValueType::Int,
            "BOOLEAN" => SwitchValueType::Bool,
            "VECTOR" | "RGBA" | "INT_VECTOR" => SwitchValueType::Vec3,
            "ROTATION" => SwitchValueType::Quat,
            "MATRIX" => SwitchValueType::Mat4,
            "OBJECT" => SwitchValueType::Object,
            "COLLECTION" => SwitchValueType::Collection,
            _ => SwitchValueType::Float,
        };
        ctx.prog.push(GeoInstr::SwitchValue {
            ty,
            cond: enable,
            if_false: fallback,
            if_true: value,
        })
    }
}

fn lower_split_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let separator = eval_geo_socket_in(node, "Separator", 1, scope, ctx, depth + 1);
    push(ctx, SpatialSceneInstr::SplitString { string, separator })
}

fn lower_string_to_value(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let is_int = node_prop_str(node, "data_type", "FLOAT") == "INT"
        || node
            .outputs
            .first()
            .is_some_and(|s| s.bl_idname == "NodeSocketInt" && s.identifier == "Value");
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let base = if is_int {
        Some(eval_geo_socket_in(node, "Base", 1, scope, ctx, depth + 1))
    } else {
        None
    };
    push(
        ctx,
        SpatialSceneInstr::StringToValue {
            string,
            base,
            is_int,
            want_length: out_ident == "Length",
        },
    )
}

fn lower_string_length(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    push(ctx, SpatialSceneInstr::StringLength { string })
}

fn literal_menu_norm(node: &GraphNodeIr, tree: &bevy_blender_nodes_ir::GeoTreeIr, id: &str) -> Option<String> {
    let sock = sockets::input(node, id)?;
    if has_incoming_link(tree, &node.name, &sock.identifier) {
        return None;
    }
    Some(
        sock.default_value
            .as_ref()
            .and_then(SocketValue::as_str)
            .unwrap_or_default()
            .to_ascii_uppercase()
            .replace(' ', "_"),
    )
}

fn lower_match_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let key = eval_geo_socket_in(node, "Key", 2, scope, ctx, depth + 1);
    let (op, op_reg) = if let Some(m) = literal_menu_norm(node, scope.tree, "Operation") {
        let parsed = match m.as_str() {
            "ENDS_WITH" => StringMatchOp::EndsWith,
            "CONTAINS" => StringMatchOp::Contains,
            _ => StringMatchOp::StartsWith,
        };
        (Some(parsed), None)
    } else {
        (
            None,
            eval_geo_socket_optional(node, "Operation", scope, ctx, depth + 1),
        )
    };
    push(
        ctx,
        SpatialSceneInstr::MatchString {
            string,
            key,
            op,
            op_reg,
        },
    )
}

fn lower_find_in_string(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let search = eval_geo_socket_in(node, "Search", 1, scope, ctx, depth + 1);
    let (from_end, mode_reg) = if let Some(m) = literal_menu_norm(node, scope.tree, "Mode") {
        (Some(m == "FROM_END"), None)
    } else {
        (
            None,
            eval_geo_socket_optional(node, "Mode", scope, ctx, depth + 1),
        )
    };
    push(
        ctx,
        SpatialSceneInstr::FindInString {
            string,
            search,
            from_end,
            mode_reg,
            want_count: out_ident == "Count",
        },
    )
}

fn lower_set_string_case(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let (uppercase, case_reg) = if let Some(m) = literal_menu_norm(node, scope.tree, "Case") {
        (Some(m != "LOWERCASE"), None)
    } else {
        (
            None,
            eval_geo_socket_optional(node, "Case", scope, ctx, depth + 1),
        )
    };
    push(
        ctx,
        SpatialSceneInstr::SetStringCase {
            string,
            uppercase,
            case_reg,
        },
    )
}

fn lower_slice_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let position = eval_geo_socket_in(node, "Position", 1, scope, ctx, depth + 1);
    let length = eval_geo_socket_in(node, "Length", 2, scope, ctx, depth + 1);
    push(
        ctx,
        SpatialSceneInstr::SliceString {
            string,
            position,
            length,
        },
    )
}

fn lower_trim_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let characters = eval_geo_socket_in(node, "Characters", 1, scope, ctx, depth + 1);
    let whitespace = eval_geo_socket_in(node, "Whitespace", 2, scope, ctx, depth + 1);
    let start = eval_geo_socket_in(node, "Start", 3, scope, ctx, depth + 1);
    let end = eval_geo_socket_in(node, "End", 4, scope, ctx, depth + 1);
    push(
        ctx,
        SpatialSceneInstr::TrimString {
            string,
            characters,
            whitespace,
            start,
            end,
        },
    )
}

fn lower_reverse_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    push(ctx, SpatialSceneInstr::ReverseString { string })
}

fn lower_replace_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let find = eval_geo_socket_in(node, "Find", 1, scope, ctx, depth + 1);
    let replace = eval_geo_socket_in(node, "Replace", 2, scope, ctx, depth + 1);
    push(
        ctx,
        SpatialSceneInstr::ReplaceString {
            string,
            find,
            replace,
        },
    )
}

fn lower_get_attribute_names(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let filter_data_type = if let Some(s) = sockets::input(node, "Filter Data Type") {
        eval_geo_socket(node, s, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstBool(false))
    };
    let filter_domain = if let Some(s) = sockets::input(node, "Filter Domain") {
        eval_geo_socket(node, s, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstBool(false))
    };
    let raw_type = sockets::input(node, "Data Type")
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .unwrap_or_else(|| node_prop_str(node, "data_type", "FLOAT"));
    let data_type = normalize_attr_type(raw_type);
    let raw_domain = sockets::input(node, "Domain")
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .unwrap_or_else(|| node_prop_str(node, "domain", "POINT"));
    let domain = parse_domain(&raw_domain.to_ascii_uppercase().replace(' ', "_"));
    push(
        ctx,
        SpatialSceneInstr::GetAttributeNames {
            geo,
            filter_data_type,
            data_type,
            filter_domain,
            domain,
        },
    )
}

fn parse_color_mode(node: &GraphNodeIr) -> ColorMode {
    match node_prop_str(node, "mode", "RGB") {
        "HSV" => ColorMode::Hsv,
        "HSL" => ColorMode::Hsl,
        _ => ColorMode::Rgb,
    }
}

fn lower_combine_color(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mode = parse_color_mode(node);
    let c0 = eval_geo_socket_in(node, "Red", 0, scope, ctx, depth + 1);
    let c1 = eval_geo_socket_in(node, "Green", 1, scope, ctx, depth + 1);
    let c2 = eval_geo_socket_in(node, "Blue", 2, scope, ctx, depth + 1);
    let alpha = eval_geo_socket_in(node, "Alpha", 3, scope, ctx, depth + 1);
    push(
        ctx,
        SpatialSceneInstr::CombineColor {
            mode,
            c0,
            c1,
            c2,
            alpha,
        },
    )
}

fn lower_separate_color(
    node: &GraphNodeIr,
    out_ident: &str,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mode = parse_color_mode(node);
    let color = eval_geo_socket_in(node, "Color", 0, scope, ctx, depth + 1);
    let channel = match out_ident {
        "Red" | "Hue" => 0,
        "Green" | "Saturation" => 1,
        "Blue" | "Value" | "Lightness" => 2,
        "Alpha" => 3,
        _ => match out_name {
            "Red" | "Hue" => 0,
            "Green" | "Saturation" => 1,
            "Blue" | "Value" | "Lightness" => 2,
            _ => 3,
        },
    };
    push(
        ctx,
        SpatialSceneInstr::SeparateColor {
            mode,
            color,
            channel,
        },
    )
}

fn normalize_attr_type(s: &str) -> String {
    match s.to_ascii_uppercase().replace(' ', "_").as_str() {
        "INT" | "INTEGER" => "INT".to_owned(),
        "BOOLEAN" | "BOOL" => "BOOLEAN".to_owned(),
        "FLOAT_VECTOR" | "VECTOR" => "FLOAT_VECTOR".to_owned(),
        "FLOAT_COLOR" | "COLOR" => "FLOAT_COLOR".to_owned(),
        "BYTE_COLOR" => "BYTE_COLOR".to_owned(),
        "FLOAT2" | "2D_VECTOR" => "FLOAT2".to_owned(),
        "QUATERNION" => "QUATERNION".to_owned(),
        "FLOAT4X4" | "4X4_MATRIX" => "FLOAT4X4".to_owned(),
        _ => "FLOAT".to_owned(),
    }
}

fn resolve_match_op(op: Option<StringMatchOp>, tag: i32) -> StringMatchOp {
    if let Some(op) = op {
        return op;
    }
    if tag == menu_tag("Ends With") || tag == menu_tag("ENDS_WITH") {
        StringMatchOp::EndsWith
    } else if tag == menu_tag("Contains") || tag == menu_tag("CONTAINS") {
        StringMatchOp::Contains
    } else {
        StringMatchOp::StartsWith
    }
}

fn resolve_from_end(from_end: Option<bool>, tag: i32) -> bool {
    from_end.unwrap_or_else(|| tag == menu_tag("From End") || tag == menu_tag("FROM_END"))
}

fn resolve_uppercase(uppercase: Option<bool>, tag: i32) -> bool {
    uppercase.unwrap_or_else(|| tag != menu_tag("Lowercase") && tag != menu_tag("LOWERCASE"))
}

/// Returns `true` when `reg` produces a `List` value (`GeoList`).
pub(super) fn is_list_reg(prog: &GeoSsaProgram, reg: GeoReg) -> bool {
    match prog.instructions.get(reg.0 as usize) {
        Some(GeoInstr::SpatialScene(op)) => matches!(
            op.as_ref(),
            SpatialSceneInstr::SplitString { .. }
                | SpatialSceneInstr::StringCompare { is_list: true, .. }
                | SpatialSceneInstr::GetAttributeNames { .. }
        ),
        Some(GeoInstr::ZonesVol(zv)) => match zv.as_ref() {
            ZonesVolInstr::Cb(cb) => matches!(
                cb.as_ref(),
                super::closures_bundles::CbInstr::FieldToList { .. }
                    | super::closures_bundles::CbInstr::FilterList { .. }
                    | super::closures_bundles::CbInstr::SortList { .. }
                    | super::closures_bundles::CbInstr::ListSlot { .. }
                    | super::closures_bundles::CbInstr::ClosureListRun { .. }
                    | super::closures_bundles::CbInstr::NestedBundlePaths { .. }
            ),
            ZonesVolInstr::SwitchDyn {
                if_false, if_true, ..
            } => is_list_reg(prog, *if_false) || is_list_reg(prog, *if_true),
            ZonesVolInstr::IndexSwitchDyn { branches, .. } => {
                branches.iter().any(|&r| is_list_reg(prog, r))
            }
            _ => false,
        },
        _ => false,
    }
}

fn eval_string_compare_list_ro(
    state: &InterpState<'_>,
    a: GeoReg,
    b: GeoReg,
    not_equal: bool,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let va = eval_dyn_reg_readonly(state, a, ectx);
    let vb = eval_dyn_reg_readonly(state, b, ectx);
    let n = match (&va, &vb) {
        (DynamicVal::List(la), DynamicVal::List(lb)) => la.items.len().min(lb.items.len()),
        (DynamicVal::List(l), _) | (_, DynamicVal::List(l)) => l.items.len(),
        _ => 0,
    };
    let ctx_geo = volume::index_context_geo(n);
    let items = (0..n)
        .map(|k| {
            let sa = if let DynamicVal::List(ref la) = va {
                la.get_item(k as i32).as_string()
            } else {
                eval_dyn_reg_readonly(state, a, EvalContext::on(&ctx_geo, AttrDomainIr::Point, k))
                    .as_string()
            };
            let sb = if let DynamicVal::List(ref lb) = vb {
                lb.get_item(k as i32).as_string()
            } else {
                eval_dyn_reg_readonly(state, b, EvalContext::on(&ctx_geo, AttrDomainIr::Point, k))
                    .as_string()
            };
            let eq = sa == sb;
            DynamicVal::Bool(if not_equal { !eq } else { eq })
        })
        .collect();
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::Bool,
        items,
    }))
}

fn eval_string_compare_list_mut(
    state: &mut InterpState<'_>,
    a: GeoReg,
    b: GeoReg,
    not_equal: bool,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let va = eval_dyn_mut(state, a, ectx);
    let vb = eval_dyn_mut(state, b, ectx);
    let n = match (&va, &vb) {
        (DynamicVal::List(la), DynamicVal::List(lb)) => la.items.len().min(lb.items.len()),
        (DynamicVal::List(l), _) | (_, DynamicVal::List(l)) => l.items.len(),
        _ => 0,
    };
    let ctx_geo = volume::index_context_geo(n);
    let items = (0..n)
        .map(|k| {
            let sa = if let DynamicVal::List(ref la) = va {
                la.get_item(k as i32).as_string()
            } else {
                eval_dyn_mut(state, a, EvalContext::on(&ctx_geo, AttrDomainIr::Point, k))
                    .as_string()
            };
            let sb = if let DynamicVal::List(ref lb) = vb {
                lb.get_item(k as i32).as_string()
            } else {
                eval_dyn_mut(state, b, EvalContext::on(&ctx_geo, AttrDomainIr::Point, k))
                    .as_string()
            };
            let eq = sa == sb;
            DynamicVal::Bool(if not_equal { !eq } else { eq })
        })
        .collect();
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::Bool,
        items,
    }))
}

/// Evaluates a geometry-producing [`SpatialSceneInstr`].
pub(crate) fn eval_geo(_state: &mut InterpState<'_>, _instr: &SpatialSceneInstr) -> Option<GeoData> {
    None
}

/// Evaluates a scalar/vector field [`SpatialSceneInstr`] in read-only interpreter context.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    instr: &SpatialSceneInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    let read_str = |r: GeoReg| eval_dyn_reg_readonly(state, r, ectx).as_string();
    Some(match instr {
        SpatialSceneInstr::StringToValue {
            string,
            base,
            is_int,
            want_length,
        } => {
            let s = read_str(*string);
            if *is_int {
                let b = base.map_or(10, |r| eval_field(state, r, ectx).as_i32());
                let (val, len) = scene_inputs::string_to_int(&s, b);
                FieldVal::Int(if *want_length { len } else { val })
            } else {
                let (val, len) = scene_inputs::string_to_float(&s);
                if *want_length {
                    FieldVal::Int(len)
                } else {
                    FieldVal::Float(val)
                }
            }
        }
        SpatialSceneInstr::StringCompare {
            a,
            b,
            not_equal,
            is_list: false,
        } => {
            let eq = read_str(*a) == read_str(*b);
            FieldVal::Bool(if *not_equal { !eq } else { eq })
        }
        SpatialSceneInstr::StringLength { string } => {
            let len = i32::try_from(read_str(*string).chars().count()).unwrap_or(i32::MAX);
            FieldVal::Int(len)
        }
        SpatialSceneInstr::MatchString {
            string,
            key,
            op,
            op_reg,
        } => {
            let tag = op_reg.map_or(0, |r| eval_field(state, r, ectx).as_i32());
            FieldVal::Bool(scene_inputs::match_string(
                &read_str(*string),
                &read_str(*key),
                resolve_match_op(*op, tag),
            ))
        }
        SpatialSceneInstr::FindInString {
            string,
            search,
            from_end,
            mode_reg,
            want_count,
        } => {
            let tag = mode_reg.map_or(0, |r| eval_field(state, r, ectx).as_i32());
            FieldVal::Int(scene_inputs::find_in_string(
                &read_str(*string),
                &read_str(*search),
                resolve_from_end(*from_end, tag),
                *want_count,
            ))
        }
        SpatialSceneInstr::ConstColor(c) => FieldVal::Vec3(Vec3::new(c[0], c[1], c[2])),
        SpatialSceneInstr::CombineColor {
            mode,
            c0,
            c1,
            c2,
            alpha,
        } => {
            let rgba = scene_inputs::combine_color(
                *mode,
                eval_field(state, *c0, ectx).as_f32(),
                eval_field(state, *c1, ectx).as_f32(),
                eval_field(state, *c2, ectx).as_f32(),
                eval_field(state, *alpha, ectx).as_f32(),
            );
            FieldVal::Vec3(Vec3::new(rgba[0], rgba[1], rgba[2]))
        }
        SpatialSceneInstr::SeparateColor {
            mode,
            color,
            channel,
        } => {
            let rgba = eval_dyn_reg_readonly(state, *color, ectx).as_color();
            FieldVal::Float(scene_inputs::separate_color(*mode, rgba, *channel))
        }
        _ => return None,
    })
}

/// Evaluates a dynamic-valued [`SpatialSceneInstr`] in read-only interpreter context.
pub(crate) fn eval_dyn_readonly(
    state: &InterpState<'_>,
    instr: &SpatialSceneInstr,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    let read_str = |r: GeoReg| eval_dyn_reg_readonly(state, r, ectx).as_string();
    Some(match instr {
        SpatialSceneInstr::SplitString { string, separator } => DynamicVal::List(Arc::new(
            scene_inputs::split_string_list(&read_str(*string), &read_str(*separator)),
        )),
        SpatialSceneInstr::StringCompare {
            a,
            b,
            not_equal,
            is_list: true,
        } => eval_string_compare_list_ro(state, *a, *b, *not_equal, ectx),
        SpatialSceneInstr::SetStringCase {
            string,
            uppercase,
            case_reg,
        } => {
            let tag = case_reg.map_or(0, |r| eval_field(state, r, ectx).as_i32());
            DynamicVal::String(scene_inputs::set_string_case(
                &read_str(*string),
                resolve_uppercase(*uppercase, tag),
            ))
        }
        SpatialSceneInstr::SliceString {
            string,
            position,
            length,
        } => DynamicVal::String(scene_inputs::slice_string(
            &read_str(*string),
            eval_field(state, *position, ectx).as_i32(),
            eval_field(state, *length, ectx).as_i32(),
        )),
        SpatialSceneInstr::TrimString {
            string,
            characters,
            whitespace,
            start,
            end,
        } => DynamicVal::String(scene_inputs::trim_string(
            &read_str(*string),
            &read_str(*characters),
            eval_field(state, *whitespace, ectx).as_bool(),
            eval_field(state, *start, ectx).as_bool(),
            eval_field(state, *end, ectx).as_bool(),
        )),
        SpatialSceneInstr::ReverseString { string } => {
            DynamicVal::String(read_str(*string).chars().rev().collect())
        }
        SpatialSceneInstr::ReplaceString {
            string,
            find,
            replace,
        } => DynamicVal::String(scene_inputs::replace_string(
            &read_str(*string),
            &read_str(*find),
            &read_str(*replace),
        )),
        SpatialSceneInstr::GetAttributeNames {
            geo,
            filter_data_type,
            data_type,
            filter_domain,
            domain,
        } => {
            let f_dt = eval_field(state, *filter_data_type, ectx).as_bool();
            let f_dom = eval_field(state, *filter_domain, ectx).as_bool();
            let filter = AttributeFilterSpec {
                filter_data_type: f_dt,
                data_type: f_dt.then(|| data_type.clone()),
                filter_domain: f_dom,
                domain: f_dom.then_some(*domain),
            };
            let names = state
                .geo_cache
                .get(geo)
                .map_or_else(Vec::new, |g| g.attribute_names(&filter));
            DynamicVal::List(Arc::new(GeoList {
                elem_type: DynType::String,
                items: names.into_iter().map(DynamicVal::String).collect(),
            }))
        }
        SpatialSceneInstr::ConstColor(c) => DynamicVal::Color(*c),
        SpatialSceneInstr::CombineColor {
            mode,
            c0,
            c1,
            c2,
            alpha,
        } => DynamicVal::Color(scene_inputs::combine_color(
            *mode,
            eval_field(state, *c0, ectx).as_f32(),
            eval_field(state, *c1, ectx).as_f32(),
            eval_field(state, *c2, ectx).as_f32(),
            eval_field(state, *alpha, ectx).as_f32(),
        )),
        _ => return None,
    })
}

/// Evaluates a dynamic-valued [`SpatialSceneInstr`] when `&mut InterpState` is available.
pub(crate) fn eval_dyn_mut_instr(
    state: &mut InterpState<'_>,
    instr: &SpatialSceneInstr,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    if let SpatialSceneInstr::GetAttributeNames {
        geo,
        filter_data_type,
        data_type,
        filter_domain,
        domain,
    } = instr
    {
        return Some(eval_get_attribute_names_mut(
            state,
            *geo,
            *filter_data_type,
            data_type,
            *filter_domain,
            *domain,
            ectx,
        ));
    }
    if !instr.is_dyn() {
        return None;
    }
    eval_dyn_mut_string_or_color(state, instr, ectx)
}

fn eval_get_attribute_names_mut(
    state: &mut InterpState<'_>,
    geo: GeoReg,
    filter_data_type: GeoReg,
    data_type: &str,
    filter_domain: GeoReg,
    domain: AttrDomainIr,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let g = eval_geo_reg(state, geo);
    let f_dt = eval_field(state, filter_data_type, ectx).as_bool();
    let f_dom = eval_field(state, filter_domain, ectx).as_bool();
    let filter = AttributeFilterSpec {
        filter_data_type: f_dt,
        data_type: f_dt.then(|| data_type.to_owned()),
        filter_domain: f_dom,
        domain: f_dom.then_some(domain),
    };
    let names = g.attribute_names(&filter);
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::String,
        items: names.into_iter().map(DynamicVal::String).collect(),
    }))
}

fn eval_dyn_mut_string_or_color(
    state: &mut InterpState<'_>,
    instr: &SpatialSceneInstr,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    let mut read_str = |r: GeoReg| eval_dyn_mut(state, r, ectx).as_string();
    Some(match instr {
        SpatialSceneInstr::SplitString { string, separator } => {
            let s = read_str(*string);
            let sep = read_str(*separator);
            DynamicVal::List(Arc::new(scene_inputs::split_string_list(&s, &sep)))
        }
        SpatialSceneInstr::StringCompare {
            a,
            b,
            not_equal,
            is_list: true,
        } => eval_string_compare_list_mut(state, *a, *b, *not_equal, ectx),
        SpatialSceneInstr::SetStringCase {
            string,
            uppercase,
            case_reg,
        } => {
            let s = read_str(*string);
            let tag = case_reg.map_or(0, |r| eval_field(state, r, ectx).as_i32());
            DynamicVal::String(scene_inputs::set_string_case(
                &s,
                resolve_uppercase(*uppercase, tag),
            ))
        }
        SpatialSceneInstr::SliceString {
            string,
            position,
            length,
        } => {
            let s = read_str(*string);
            let p = eval_field(state, *position, ectx).as_i32();
            let l = eval_field(state, *length, ectx).as_i32();
            DynamicVal::String(scene_inputs::slice_string(&s, p, l))
        }
        SpatialSceneInstr::TrimString {
            string,
            characters,
            whitespace,
            start,
            end,
        } => {
            let s = read_str(*string);
            let c = read_str(*characters);
            let ws = eval_field(state, *whitespace, ectx).as_bool();
            let st = eval_field(state, *start, ectx).as_bool();
            let en = eval_field(state, *end, ectx).as_bool();
            DynamicVal::String(scene_inputs::trim_string(&s, &c, ws, st, en))
        }
        SpatialSceneInstr::ReverseString { string } => {
            DynamicVal::String(read_str(*string).chars().rev().collect())
        }
        SpatialSceneInstr::ReplaceString {
            string,
            find,
            replace,
        } => {
            let s = read_str(*string);
            let f = read_str(*find);
            let rep = read_str(*replace);
            DynamicVal::String(scene_inputs::replace_string(&s, &f, &rep))
        }
        SpatialSceneInstr::ConstColor(c) => DynamicVal::Color(*c),
        SpatialSceneInstr::CombineColor {
            mode,
            c0,
            c1,
            c2,
            alpha,
        } => DynamicVal::Color(scene_inputs::combine_color(
            *mode,
            eval_field(state, *c0, ectx).as_f32(),
            eval_field(state, *c1, ectx).as_f32(),
            eval_field(state, *c2, ectx).as_f32(),
            eval_field(state, *alpha, ectx).as_f32(),
        )),
        _ => return None,
    })
}

const SI: &str = "bevy_blender_nodes::core::domain::scene_inputs";

/// Emits Rust SSA geometry expression for a geometry-producing [`SpatialSceneInstr`].
pub(crate) fn emit_geo_expr(
    _kinds: &[RustValKind],
    _instr: &SpatialSceneInstr,
) -> Option<String> {
    None
}

fn dyn_str_expr(reg: GeoReg, kinds: &[RustValKind]) -> String {
    format!(
        "({}).as_string()",
        call_field_as(reg, kinds, RustValKind::Dyn, "g", "dom", "i")
    )
}

/// Emits Rust SSA field body expression for a [`SpatialSceneInstr`].
pub(crate) fn emit_field_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &SpatialSceneInstr,
) -> String {
    if let Some(code) = emit_string_query_body(kinds, out_kind, instr) {
        return code;
    }
    if let Some(code) = emit_color_body(kinds, out_kind, instr) {
        return code;
    }
    emit_string_transform_body(kinds, out_kind, instr)
}

fn emit_color_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &SpatialSceneInstr,
) -> Option<String> {
    let dynv = |raw: &str| coerce_expr(raw, RustValKind::Dyn, out_kind);
    Some(match instr {
        SpatialSceneInstr::ConstColor(c) => dynv(&format!(
            "DynamicVal::Color([{:?}_f32, {:?}_f32, {:?}_f32, {:?}_f32])",
            c[0], c[1], c[2], c[3]
        )),
        SpatialSceneInstr::CombineColor {
            mode,
            c0,
            c1,
            c2,
            alpha,
        } => {
            let ff = |r: GeoReg| call_field_as(r, kinds, RustValKind::Float, "g", "dom", "i");
            dynv(&format!(
                "DynamicVal::Color({SI}::combine_color({SI}::ColorMode::{mode:?}, {}, {}, {}, {}))",
                ff(*c0),
                ff(*c1),
                ff(*c2),
                ff(*alpha)
            ))
        }
        SpatialSceneInstr::SeparateColor {
            mode,
            color,
            channel,
        } => {
            let col = call_field_as(*color, kinds, RustValKind::Dyn, "g", "dom", "i");
            coerce_expr(
                &format!(
                    "{SI}::separate_color({SI}::ColorMode::{mode:?}, ({col}).as_color(), {channel})"
                ),
                RustValKind::Float,
                out_kind,
            )
        }
        _ => return None,
    })
}

fn emit_string_query_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &SpatialSceneInstr,
) -> Option<String> {
    let s = |r: GeoReg| dyn_str_expr(r, kinds);
    let fi = |r: GeoReg| call_field_as(r, kinds, RustValKind::Int, "g", "dom", "i");
    let dynv = |raw: &str| coerce_expr(raw, RustValKind::Dyn, out_kind);
    Some(match instr {
        SpatialSceneInstr::SplitString { string, separator } => dynv(&format!(
            "DynamicVal::List(Arc::new({SI}::split_string_list(&{}, &{})))",
            s(*string),
            s(*separator)
        )),
        SpatialSceneInstr::StringToValue {
            string,
            base,
            is_int,
            want_length,
        } => {
            let idx = u8::from(*want_length);
            let actual = if *is_int || *want_length {
                RustValKind::Int
            } else {
                RustValKind::Float
            };
            let expr = if *is_int {
                let b = base.map_or_else(|| "10_i32".to_owned(), fi);
                format!("{SI}::string_to_int(&{}, {b}).{idx}", s(*string))
            } else {
                format!("{SI}::string_to_float(&{}).{idx}", s(*string))
            };
            coerce_expr(&expr, actual, out_kind)
        }
        SpatialSceneInstr::StringCompare {
            a,
            b,
            not_equal,
            is_list,
        } => emit_string_compare_body(kinds, out_kind, *a, *b, *not_equal, *is_list),
        SpatialSceneInstr::StringLength { string } => coerce_expr(
            &format!("({}.chars().count() as i32)", s(*string)),
            RustValKind::Int,
            out_kind,
        ),
        SpatialSceneInstr::MatchString {
            string,
            key,
            op,
            op_reg,
        } => {
            let op_expr = if let Some(m) = op {
                format!("{SI}::StringMatchOp::{m:?}")
            } else {
                let tag = op_reg.map_or_else(|| "0_i32".to_owned(), fi);
                format!(
                    "{{ let t = {tag}; if t == {} || t == {} {{ {SI}::StringMatchOp::EndsWith }} else if t == {} || t == {} {{ {SI}::StringMatchOp::Contains }} else {{ {SI}::StringMatchOp::StartsWith }} }}",
                    menu_tag("Ends With"),
                    menu_tag("ENDS_WITH"),
                    menu_tag("Contains"),
                    menu_tag("CONTAINS")
                )
            };
            coerce_expr(
                &format!("{SI}::match_string(&{}, &{}, {op_expr})", s(*string), s(*key)),
                RustValKind::Bool,
                out_kind,
            )
        }
        SpatialSceneInstr::FindInString {
            string,
            search,
            from_end,
            mode_reg,
            want_count,
        } => {
            let fe = if let Some(b) = from_end {
                b.to_string()
            } else {
                let tag = mode_reg.map_or_else(|| "0_i32".to_owned(), fi);
                format!(
                    "{{ let t = {tag}; t == {} || t == {} }}",
                    menu_tag("From End"),
                    menu_tag("FROM_END")
                )
            };
            coerce_expr(
                &format!(
                    "{SI}::find_in_string(&{}, &{}, {fe}, {want_count})",
                    s(*string),
                    s(*search)
                ),
                RustValKind::Int,
                out_kind,
            )
        }
        _ => return None,
    })
}

fn emit_string_compare_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    a: GeoReg,
    b: GeoReg,
    not_equal: bool,
    is_list: bool,
) -> String {
    let op = if not_equal { "!=" } else { "==" };
    if !is_list {
        return coerce_expr(
            &format!("({} {op} {})", dyn_str_expr(a, kinds), dyn_str_expr(b, kinds)),
            RustValKind::Bool,
            out_kind,
        );
    }
    let da = call_field_as(a, kinds, RustValKind::Dyn, "g", "dom", "i");
    let db = call_field_as(b, kinds, RustValKind::Dyn, "g", "dom", "i");
    let fa = call_field_as(a, kinds, RustValKind::Dyn, "&ctx_geo", "AttrDomainIr::Point", "k");
    let fb = call_field_as(b, kinds, RustValKind::Dyn, "&ctx_geo", "AttrDomainIr::Point", "k");
    coerce_expr(
        &format!(
            "{{ let va = {da}; let vb = {db}; let n = match (&va, &vb) {{ (DynamicVal::List(la), DynamicVal::List(lb)) => la.items.len().min(lb.items.len()), (DynamicVal::List(l), _) | (_, DynamicVal::List(l)) => l.items.len(), _ => 0 }}; let ctx_geo = volume::index_context_geo(n); let items = (0..n).map(|k| {{ let sa = if let DynamicVal::List(ref la) = va {{ la.get_item(k as i32).as_string() }} else {{ ({fa}).as_string() }}; let sb = if let DynamicVal::List(ref lb) = vb {{ lb.get_item(k as i32).as_string() }} else {{ ({fb}).as_string() }}; DynamicVal::Bool(sa {op} sb) }}).collect(); DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::Bool, items }})) }}"
        ),
        RustValKind::Dyn,
        out_kind,
    )
}

fn emit_string_transform_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &SpatialSceneInstr,
) -> String {
    let s = |r: GeoReg| dyn_str_expr(r, kinds);
    let fi = |r: GeoReg| call_field_as(r, kinds, RustValKind::Int, "g", "dom", "i");
    let fb = |r: GeoReg| call_field_as(r, kinds, RustValKind::Bool, "g", "dom", "i");
    let dynv = |raw: &str| coerce_expr(raw, RustValKind::Dyn, out_kind);
    match instr {
        SpatialSceneInstr::SetStringCase {
            string,
            uppercase,
            case_reg,
        } => {
            let up = if let Some(b) = uppercase {
                b.to_string()
            } else {
                let tag = case_reg.map_or_else(|| "0_i32".to_owned(), fi);
                format!(
                    "{{ let t = {tag}; t != {} && t != {} }}",
                    menu_tag("Lowercase"),
                    menu_tag("LOWERCASE")
                )
            };
            dynv(&format!(
                "DynamicVal::String({SI}::set_string_case(&{}, {up}))",
                s(*string)
            ))
        }
        SpatialSceneInstr::SliceString {
            string,
            position,
            length,
        } => dynv(&format!(
            "DynamicVal::String({SI}::slice_string(&{}, {}, {}))",
            s(*string),
            fi(*position),
            fi(*length)
        )),
        SpatialSceneInstr::TrimString {
            string,
            characters,
            whitespace,
            start,
            end,
        } => dynv(&format!(
            "DynamicVal::String({SI}::trim_string(&{}, &{}, {}, {}, {}))",
            s(*string),
            s(*characters),
            fb(*whitespace),
            fb(*start),
            fb(*end)
        )),
        SpatialSceneInstr::ReverseString { string } => dynv(&format!(
            "DynamicVal::String({}.chars().rev().collect())",
            s(*string)
        )),
        SpatialSceneInstr::ReplaceString {
            string,
            find,
            replace,
        } => dynv(&format!(
            "DynamicVal::String({SI}::replace_string(&{}, &{}, &{}))",
            s(*string),
            s(*find),
            s(*replace)
        )),
        SpatialSceneInstr::GetAttributeNames {
            geo,
            filter_data_type,
            data_type,
            filter_domain,
            domain,
        } => {
            let dom_tok = domain_tokens(*domain);
            let f_dt = rust_ssa::call_scalar_as(*filter_data_type, kinds, RustValKind::Bool);
            let f_dom = rust_ssa::call_scalar_as(*filter_domain, kinds, RustValKind::Bool);
            dynv(&format!(
                "{{ let f_dt = {f_dt}; let f_dom = {f_dom}; let filter = bevy_blender_nodes::core::AttributeFilterSpec {{ filter_data_type: f_dt, data_type: f_dt.then(|| {data_type:?}.to_owned()), filter_domain: f_dom, domain: f_dom.then_some({dom_tok}) }}; let names = reg_{}.attribute_names(&filter); DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::String, items: names.into_iter().map(DynamicVal::String).collect() }})) }}",
                geo.0
            ))
        }
        _ => out_kind.default_expr_str().to_owned(),
    }
}
