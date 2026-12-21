//! Lowering, CPU interpreter evaluation, and Rust SSA codegen for Wave 4 Track 4:
//! `NodeEnableOutput`, dynamic string/list operations, color conversions, instance pivot
//! transforms, scene/image/bone inputs, and `GeometryNodeStringToCurves`.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GeoSsaProgram, GraphNodeIr,
    SeparateTransformOut, SocketValue, SwitchValueType, TreeScope, collections, eval_geo_socket,
    eval_geo_socket_in, eval_geo_socket_optional, has_incoming_link, node_error, node_prop_str,
    parse_domain, sockets,
    zones_vol::{ZonesVolInstr, eval_dyn_mut, eval_dyn_reg_readonly},
};
use crate::codegen::rust_ssa::{self, RustValKind, call_field_as, coerce_expr, domain_tokens};
use crate::interpreter::{
    EvalContext, FieldVal, InterpState, eval_field, eval_geo_reg, prewarm_geo_deps,
};
use bevy_blender_nodes_core::domain::scene_inputs::{
    self, BoneInfoOut, ColorMode, ImageExtension, ImageInterp, StringMatchOp,
};
use bevy_blender_nodes_core::domain::text_curves::{
    self, TextAlignX, TextAlignY, TextLayoutParams, TextOverflowMode, TextPivotMode,
};
use bevy_blender_nodes_core::volume::{self, DynType, DynamicVal, GeoList};
use bevy_blender_nodes_core::{AttributeFilterSpec, GeoData, menu_tag};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// `GeometryNodeRotateInstances` with per-instance `Pivot Point` and `Local Space`.
    RotateInstances {
        /// Input instances geometry.
        instances: GeoReg,
        /// Optional instance selection field.
        selection: Option<GeoReg>,
        /// Rotation field (quaternion or Euler).
        rotation: GeoReg,
        /// Pivot point field.
        pivot: GeoReg,
        /// Local space boolean field.
        local_space: GeoReg,
    },
    /// `GeometryNodeScaleInstances` with per-instance `Center` and `Local Space`.
    ScaleInstances {
        /// Input instances geometry.
        instances: GeoReg,
        /// Optional instance selection field.
        selection: Option<GeoReg>,
        /// Scale vector field.
        scale: GeoReg,
        /// Center point field.
        center: GeoReg,
        /// Local space boolean field.
        local_space: GeoReg,
    },
    /// Wraps geometry as a single inline instance (`GeometryNodeObjectInfo` with `As Instance=true`).
    ObjectAsInstance {
        /// Source object geometry.
        geo: GeoReg,
        /// Optional column-major relative transform applied to the instance.
        transform: Option<[f32; 16]>,
    },
    /// Constant image datablock reference (`GeometryNodeInputImage` / `NodeSocketImage`).
    ConstImage(Option<String>),
    /// Constant material datablock reference (`GeometryNodeInputMaterial` / `NodeSocketMaterial`).
    ConstMaterial(Option<String>),
    /// Constant font datablock reference (`GeometryNodeInputFont` / `NodeSocketFont`).
    ConstFont(Option<String>),
    /// `GeometryNodeImageTexture` (`Color` or `Alpha`).
    ImageTexture {
        /// Exported image datablock name.
        image_name: String,
        /// Optional UV vector field (defaults to `Position` when `None`).
        vector: Option<GeoReg>,
        /// Interpolation filter.
        interp: ImageInterp,
        /// Extension / wrap mode.
        ext: ImageExtension,
        /// `true` for `Alpha` output, `false` for `Color`.
        want_alpha: bool,
    },
    /// `GeometryNodeBoneInfo` reading from `referenced_armatures`.
    BoneInfo {
        /// Exported armature object name.
        armature_name: String,
        /// Bone name string register.
        bone_name: GeoReg,
        /// Armature-to-host transform (`IDENTITY` for `ORIGINAL`).
        geom_transform: [f32; 16],
        /// Requested output socket.
        out: BoneInfoOut,
    },
    /// `GeometryNodeCollectionChildren` (`Collections` or `Objects` list).
    CollectionChildren {
        /// Exported collection name.
        collection_name: String,
        /// Recursive traversal flag.
        recursive: GeoReg,
        /// `true` for `Objects` output, `false` for `Collections`.
        want_objects: bool,
    },
    /// `GeometryNodeStringToCurves` (`Curve Instances` output).
    StringToCurves {
        /// Text string register.
        text: GeoReg,
        /// Exported font name.
        font_name: String,
        /// Font size register.
        size: GeoReg,
        /// Character spacing register.
        char_spacing: GeoReg,
        /// Word spacing register.
        word_spacing: GeoReg,
        /// Line spacing register.
        line_spacing: GeoReg,
        /// Text box width register.
        textbox_width: GeoReg,
        /// Text box height register.
        textbox_height: GeoReg,
        /// Horizontal alignment.
        align_x: TextAlignX,
        /// Vertical alignment.
        align_y: TextAlignY,
        /// Character pivot mode.
        pivot_mode: TextPivotMode,
        /// Overflow mode.
        overflow: TextOverflowMode,
        /// Internal instance attribute name for `Line`.
        line_attr: String,
        /// Internal instance attribute name for `Word`.
        word_attr: String,
        /// Internal instance attribute name for `Pivot Point`.
        pivot_attr: String,
    },
    /// `GeometryNodeStringToCurves` (`Remainder` string output).
    StringToCurvesRemainder {
        /// Text string register.
        text: GeoReg,
        /// Exported font name.
        font_name: String,
        /// Font size register.
        size: GeoReg,
        /// Character spacing register.
        char_spacing: GeoReg,
        /// Word spacing register.
        word_spacing: GeoReg,
        /// Line spacing register.
        line_spacing: GeoReg,
        /// Text box width register.
        textbox_width: GeoReg,
        /// Text box height register.
        textbox_height: GeoReg,
        /// Horizontal alignment.
        align_x: TextAlignX,
        /// Vertical alignment.
        align_y: TextAlignY,
        /// Character pivot mode.
        pivot_mode: TextPivotMode,
        /// Overflow mode.
        overflow: TextOverflowMode,
    },
}

impl SpatialSceneInstr {
    /// Returns `true` when this instruction produces a [`GeoData`] stream.
    #[must_use]
    pub const fn produces_geometry(&self) -> bool {
        matches!(
            self,
            Self::RotateInstances { .. }
                | Self::ScaleInstances { .. }
                | Self::ObjectAsInstance { .. }
                | Self::StringToCurves { .. }
        )
    }

    /// Returns `true` when this instruction anchors upstream params into CPU creation stage.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(
            self,
            Self::GetAttributeNames { .. }
                | Self::RotateInstances { .. }
                | Self::ScaleInstances { .. }
                | Self::ObjectAsInstance { .. }
                | Self::StringToCurves { .. }
        )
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
                | Self::ConstImage(_)
                | Self::ConstMaterial(_)
                | Self::ConstFont(_)
                | Self::ImageTexture {
                    want_alpha: false,
                    ..
                }
                | Self::CollectionChildren { .. }
                | Self::StringToCurvesRemainder { .. }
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
            _ => self.scene_operand_regs(),
        }
    }

    fn scene_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::GetAttributeNames {
                geo,
                filter_data_type,
                filter_domain,
                ..
            } => vec![*geo, *filter_data_type, *filter_domain],
            Self::CombineColor {
                c0, c1, c2, alpha, ..
            } => vec![*c0, *c1, *c2, *alpha],
            Self::SeparateColor { color, .. } => vec![*color],
            Self::RotateInstances {
                instances,
                selection,
                rotation,
                pivot,
                local_space,
            } => {
                let mut v = vec![*instances];
                v.extend(selection);
                v.extend([*rotation, *pivot, *local_space]);
                v
            }
            Self::ScaleInstances {
                instances,
                selection,
                scale,
                center,
                local_space,
            } => {
                let mut v = vec![*instances];
                v.extend(selection);
                v.extend([*scale, *center, *local_space]);
                v
            }
            Self::ObjectAsInstance { geo, .. } => vec![*geo],
            Self::ImageTexture { vector, .. } => vector.iter().copied().collect(),
            Self::BoneInfo { bone_name, .. } => vec![*bone_name],
            Self::CollectionChildren { recursive, .. } => vec![*recursive],
            Self::StringToCurves {
                text,
                size,
                char_spacing,
                word_spacing,
                line_spacing,
                textbox_width,
                textbox_height,
                ..
            }
            | Self::StringToCurvesRemainder {
                text,
                size,
                char_spacing,
                word_spacing,
                line_spacing,
                textbox_width,
                textbox_height,
                ..
            } => vec![
                *text,
                *size,
                *char_spacing,
                *word_spacing,
                *line_spacing,
                *textbox_width,
                *textbox_height,
            ],
            _ => Vec::new(),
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
            | Self::CombineColor { .. }
            | Self::ConstImage(_)
            | Self::ConstMaterial(_)
            | Self::ConstFont(_)
            | Self::ImageTexture {
                want_alpha: false, ..
            }
            | Self::CollectionChildren { .. }
            | Self::StringToCurvesRemainder { .. } => RustValKind::Dyn,
            Self::SeparateColor { .. }
            | Self::ImageTexture {
                want_alpha: true, ..
            }
            | Self::BoneInfo {
                out: BoneInfoOut::RestLength,
                ..
            } => RustValKind::Float,
            Self::BoneInfo {
                out: BoneInfoOut::Exists,
                ..
            } => RustValKind::Bool,
            Self::BoneInfo { .. } => RustValKind::Mat4,
            Self::RotateInstances { .. }
            | Self::ScaleInstances { .. }
            | Self::ObjectAsInstance { .. }
            | Self::StringToCurves { .. } => RustValKind::Geo,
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

/// Applies root modifier output attribute bindings (`ProjectIr::modifier_outputs`) onto `geo`.
pub(super) fn apply_modifier_outputs(
    mut geo: GeoReg,
    sink: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    use bevy_blender_nodes_ir::ValueType;
    let outs = ctx.project.modifier_outputs.clone();
    for out in outs {
        let Some(sock) = sink
            .inputs
            .iter()
            .find(|s| s.identifier == out.socket_identifier)
        else {
            continue;
        };
        let val = eval_geo_socket(sink, sock, scope, ctx, depth + 1);
        if out.attribute_name == "position" {
            geo = ctx.prog.push(GeoInstr::SetPosition {
                geo,
                selection: None,
                position: Some(val),
                offset: None,
            });
            continue;
        }
        let ty = match out.value_type {
            ValueType::Int | ValueType::Menu => AttrStorageType::Int,
            ValueType::Bool => AttrStorageType::Bool,
            ValueType::Vec3 | ValueType::Color => AttrStorageType::Vec3,
            ValueType::Rotation => AttrStorageType::Quat,
            ValueType::Matrix => AttrStorageType::Mat4,
            _ => AttrStorageType::Float,
        };
        geo = ctx.prog.push(GeoInstr::StoreNamedAttribute {
            geo,
            domain: out.domain,
            selection: None,
            name: out.attribute_name,
            value: val,
            ty,
        });
    }
    geo
}

/// Lowers static modifier inputs (datablocks, strings, and rotations) on the root tree.
pub(super) fn lower_static_modifier_input(
    inp: &bevy_blender_nodes_ir::AssetInputIr,
    is_driven: bool,
    tree_name: &str,
    prog: &mut GeoSsaProgram,
    diagnostics: &mut Vec<super::CompilerDiagnostic>,
) -> Option<GeoReg> {
    use bevy_blender_nodes_ir::ValueType;
    if !matches!(
        inp.value_type,
        ValueType::Collection
            | ValueType::Object
            | ValueType::String
            | ValueType::Image
            | ValueType::Material
            | ValueType::Rotation
    ) {
        return None;
    }
    if is_driven {
        diagnostics.push(super::CompilerDiagnostic {
            severity: super::DiagnosticSeverity::Error,
            tree: tree_name.to_owned(),
            node: inp.name.clone(),
            bl_idname: "NodeTreeInterface".into(),
            message: "datablock bindings cannot be driven by a numeric F-Curve".into(),
        });
    }
    if inp.value_type == ValueType::Rotation {
        let euler = prog.push(GeoInstr::ConstVec3(inp.default_value.as_vec3()));
        return Some(prog.push(GeoInstr::EulerToRotation { euler }));
    }
    let socket = match inp.value_type {
        ValueType::Object => "NodeSocketObject",
        ValueType::String => "NodeSocketString",
        ValueType::Image => "NodeSocketImage",
        ValueType::Material => "NodeSocketMaterial",
        _ => "NodeSocketCollection",
    };
    Some(super::literal_to_reg(&inp.default_value, socket, prog))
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
        "FunctionNodeSeparateColor" => Some(lower_separate_color(
            node, out_ident, out_name, scope, ctx, depth,
        )),
        "GeometryNodeRotateInstances" => Some(lower_rotate_instances(node, scope, ctx, depth)),
        "GeometryNodeScaleInstances" => Some(lower_scale_instances(node, scope, ctx, depth)),
        "GeometryNodeObjectInfo" => Some(lower_object_info(node, out_name, scope, ctx, depth)),
        "GeometryNodeInputImage" => Some(lower_input_image(node, ctx)),
        "GeometryNodeImageInfo" => Some(lower_image_info(node, out_name, scope, ctx, depth)),
        "GeometryNodeImageTexture" => Some(lower_image_texture(node, out_name, scope, ctx, depth)),
        "GeometryNodeInputMaterial" => Some(lower_input_material(node, ctx)),
        "GeometryNodeInputFont" => Some(lower_input_font(node, ctx)),
        "GeometryNodeInputActiveCamera" => Some(
            ctx.prog
                .push(GeoInstr::ConstObject(ctx.project.active_camera.clone())),
        ),
        "GeometryNodeSelfObject" => Some(
            ctx.prog
                .push(GeoInstr::ConstObject(Some(ctx.project.asset_name.clone()))),
        ),
        "GeometryNodeCameraInfo" => Some(lower_camera_info(node, out_name, scope, ctx, depth)),
        "GeometryNodeBoneInfo" => Some(lower_bone_info(node, out_name, scope, ctx, depth)),
        "GeometryNodeCollectionChildren" => {
            Some(lower_collection_children(node, out_name, scope, ctx, depth))
        }
        "GeometryNodeStringToCurves" => {
            Some(lower_string_to_curves(node, out_name, scope, ctx, depth))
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
        "BUNDLE" => ctx
            .prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Cb(Box::new(
                super::closures_bundles::CbInstr::CombineBundle {
                    names: Vec::new(),
                    regs: Vec::new(),
                    tys: Vec::new(),
                },
            ))))),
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

fn literal_menu_norm(
    node: &GraphNodeIr,
    tree: &bevy_blender_nodes_ir::GeoTreeIr,
    id: &str,
) -> Option<String> {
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

fn eval_or_default(
    node: &GraphNodeIr,
    id: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
    fallback: impl FnOnce(&mut GeoLowerCtx<'_>) -> GeoReg,
) -> GeoReg {
    match crate::sockets::input(node, id) {
        Some(sock) => eval_geo_socket(node, sock, scope, ctx, depth + 1),
        None => fallback(ctx),
    }
}

fn lower_slice_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let string = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let position = eval_or_default(node, "Position", scope, ctx, depth, |c| {
        c.prog.push(GeoInstr::ConstInt(0))
    });
    let length = eval_or_default(node, "Length", scope, ctx, depth, |c| {
        c.prog.push(GeoInstr::ConstInt(10))
    });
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
    let characters = eval_or_default(node, "Characters", scope, ctx, depth, |c| {
        c.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
                String::new(),
            ))))
    });
    let whitespace = eval_or_default(node, "Whitespace", scope, ctx, depth, |c| {
        c.prog.push(GeoInstr::ConstBool(true))
    });
    let start = eval_or_default(node, "Start", scope, ctx, depth, |c| {
        c.prog.push(GeoInstr::ConstBool(true))
    });
    let end = eval_or_default(node, "End", scope, ctx, depth, |c| {
        c.prog.push(GeoInstr::ConstBool(true))
    });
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

fn lower_rotate_instances(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let rotation = eval_geo_socket_in(node, "Rotation", 2, scope, ctx, depth + 1);
    let pivot = eval_geo_socket_in(node, "Pivot Point", 3, scope, ctx, depth + 1);
    let local_space = eval_geo_socket_in(node, "Local Space", 4, scope, ctx, depth + 1);
    push(
        ctx,
        SpatialSceneInstr::RotateInstances {
            instances,
            selection,
            rotation,
            pivot,
            local_space,
        },
    )
}

fn lower_scale_instances(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
    let center = eval_geo_socket_in(node, "Center", 3, scope, ctx, depth + 1);
    let local_space = eval_geo_socket_in(node, "Local Space", 4, scope, ctx, depth + 1);
    push(
        ctx,
        SpatialSceneInstr::ScaleInstances {
            instances,
            selection,
            scale,
            center,
            local_space,
        },
    )
}

const IDENTITY_MAT4: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

fn lower_object_info(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let source = if let Some(socket) = sockets::input(node, "Object") {
        eval_geo_socket(node, socket, scope, ctx, depth + 1)
    } else {
        collections::object_binding(ctx.prog, node_prop_str(node, "object_name", ""))
    };
    let relative = node_prop_str(node, "transform_space", "ORIGINAL") == "RELATIVE";
    if out_name != "Geometry" {
        let mut memo = BTreeMap::new();
        let mat_reg = match specialize_object_transform(source, relative, ctx, &mut memo) {
            Ok(r) => r,
            Err(msg) => {
                node_error(msg, node, scope, ctx);
                return ctx.prog.push(GeoInstr::ConstMat4(IDENTITY_MAT4));
            }
        };
        return match out_name {
            "Location" => ctx.prog.push(GeoInstr::SeparateTransform {
                transform: mat_reg,
                output: SeparateTransformOut::Translation,
            }),
            "Rotation" => ctx.prog.push(GeoInstr::SeparateTransform {
                transform: mat_reg,
                output: SeparateTransformOut::Rotation,
            }),
            "Scale" => ctx.prog.push(GeoInstr::SeparateTransform {
                transform: mat_reg,
                output: SeparateTransformOut::Scale,
            }),
            _ => mat_reg,
        };
    }
    let as_instance = sockets::input(node, "As Instance")
        .map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
    let mut memo = BTreeMap::new();
    match specialize_object_geo(source, relative, as_instance, ctx, &mut memo) {
        Ok(reg) => reg,
        Err(msg) => {
            node_error(msg, node, scope, ctx);
            ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] })
        }
    }
}

fn object_matrix(
    project: &bevy_blender_nodes_ir::ProjectIr,
    name: &str,
    relative: bool,
) -> Result<[f32; 16], String> {
    let matrix = if relative {
        project.object_relative_transforms.get(name).ok_or_else(|| {
            format!("RELATIVE Object Info requires the object-to-host transform of {name:?}. Re-export the Blender asset with the current exporter.")
        })?
    } else {
        project.object_world_transforms.get(name).ok_or_else(|| {
            format!("Object Info transform requires the world transform of {name:?}. Re-export the Blender asset with the current exporter.")
        })?
    };
    if !matrix.iter().all(|v| v.is_finite()) {
        return Err(format!("non-finite Object Info transform for {name:?}"));
    }
    Ok(*matrix)
}

fn specialize_object_transform(
    source: GeoReg,
    relative: bool,
    ctx: &mut GeoLowerCtx<'_>,
    memo: &mut BTreeMap<GeoReg, GeoReg>,
) -> Result<GeoReg, String> {
    if let Some(&reg) = memo.get(&source) {
        return Ok(reg);
    }
    let instr = match ctx.prog.instructions[source.0 as usize].clone() {
        GeoInstr::ConstObject(None) => GeoInstr::ConstMat4(IDENTITY_MAT4),
        GeoInstr::ConstObject(Some(name)) => {
            GeoInstr::ConstMat4(object_matrix(ctx.project, &name, relative)?)
        }
        GeoInstr::SwitchValue {
            ty: SwitchValueType::Object,
            cond,
            if_false,
            if_true,
        } => match ctx.prog.instructions[cond.0 as usize] {
            GeoInstr::ConstBool(v) => {
                return specialize_object_transform(
                    if v { if_true } else { if_false },
                    relative,
                    ctx,
                    memo,
                );
            }
            _ => GeoInstr::SwitchValue {
                ty: SwitchValueType::Mat4,
                cond,
                if_false: specialize_object_transform(if_false, relative, ctx, memo)?,
                if_true: specialize_object_transform(if_true, relative, ctx, memo)?,
            },
        },
        GeoInstr::IndexSwitchValue {
            ty: SwitchValueType::Object,
            index,
            branches,
        } => match ctx.prog.instructions[index.0 as usize] {
            GeoInstr::ConstInt(i) => {
                if let Some(&sel) = branches.get(i as usize) {
                    return specialize_object_transform(sel, relative, ctx, memo);
                }
                GeoInstr::ConstMat4(IDENTITY_MAT4)
            }
            _ => GeoInstr::IndexSwitchValue {
                ty: SwitchValueType::Mat4,
                index,
                branches: branches
                    .into_iter()
                    .map(|r| specialize_object_transform(r, relative, ctx, memo))
                    .collect::<Result<_, _>>()?,
            },
        },
        _ => return Err("Object Info requires an exported object binding".into()),
    };
    let reg = ctx.prog.push(instr);
    memo.insert(source, reg);
    Ok(reg)
}

fn build_object_geo_leaf(
    name: &str,
    relative: bool,
    as_instance: Option<GeoReg>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Result<GeoReg, String> {
    let has_geo = ctx.project.referenced_curves.contains_key(name)
        || ctx.project.referenced_meshes.contains_key(name)
        || ctx.project.referenced_grease_pencils.contains_key(name);
    let has_transform = ctx.project.object_world_transforms.contains_key(name)
        || ctx.project.object_relative_transforms.contains_key(name);
    if !has_geo && !has_transform {
        return Err(format!(
            "Object Info requires an exported mesh or curve for `{name}`"
        ));
    }
    let rel = if relative {
        Some(object_matrix(ctx.project, name, true)?)
    } else {
        None
    };
    let make_geo = |ctx: &mut GeoLowerCtx<'_>, inst: bool| -> GeoReg {
        if inst {
            let base = if has_geo {
                ctx.prog.push(GeoInstr::ObjectInfoGeometry {
                    object_name: name.to_owned(),
                    relative_transform: None,
                })
            } else {
                ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] })
            };
            push(
                ctx,
                SpatialSceneInstr::ObjectAsInstance {
                    geo: base,
                    transform: rel,
                },
            )
        } else if has_geo {
            ctx.prog.push(GeoInstr::ObjectInfoGeometry {
                object_name: name.to_owned(),
                relative_transform: rel,
            })
        } else {
            ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] })
        }
    };
    match as_instance {
        None => Ok(make_geo(ctx, false)),
        Some(cond) => {
            if let GeoInstr::ConstBool(flag) = ctx.prog.instructions[cond.0 as usize] {
                Ok(make_geo(ctx, flag))
            } else {
                let if_false = make_geo(ctx, false);
                let if_true = make_geo(ctx, true);
                Ok(ctx.prog.push(GeoInstr::SwitchGeometry {
                    cond,
                    if_false,
                    if_true,
                }))
            }
        }
    }
}

fn specialize_object_geo(
    source: GeoReg,
    relative: bool,
    as_instance: Option<GeoReg>,
    ctx: &mut GeoLowerCtx<'_>,
    memo: &mut BTreeMap<GeoReg, GeoReg>,
) -> Result<GeoReg, String> {
    if let Some(&reg) = memo.get(&source) {
        return Ok(reg);
    }
    let reg = match ctx.prog.instructions[source.0 as usize].clone() {
        GeoInstr::ConstObject(None) => ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] }),
        GeoInstr::ConstObject(Some(name)) => {
            build_object_geo_leaf(&name, relative, as_instance, ctx)?
        }
        GeoInstr::SwitchValue {
            ty: SwitchValueType::Object,
            cond,
            if_false,
            if_true,
        } => {
            if let GeoInstr::ConstBool(v) = ctx.prog.instructions[cond.0 as usize] {
                return specialize_object_geo(
                    if v { if_true } else { if_false },
                    relative,
                    as_instance,
                    ctx,
                    memo,
                );
            }
            let if_false = specialize_object_geo(if_false, relative, as_instance, ctx, memo)?;
            let if_true = specialize_object_geo(if_true, relative, as_instance, ctx, memo)?;
            ctx.prog.push(GeoInstr::SwitchGeometry {
                cond,
                if_false,
                if_true,
            })
        }
        GeoInstr::IndexSwitchValue {
            ty: SwitchValueType::Object,
            index,
            branches,
        } => {
            if let GeoInstr::ConstInt(i) = ctx.prog.instructions[index.0 as usize] {
                if let Some(&sel) = branches.get(i as usize) {
                    return specialize_object_geo(sel, relative, as_instance, ctx, memo);
                }
                ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] })
            } else {
                let branches = branches
                    .into_iter()
                    .map(|r| specialize_object_geo(r, relative, as_instance, ctx, memo))
                    .collect::<Result<_, _>>()?;
                ctx.prog
                    .push(GeoInstr::IndexSwitchGeometry { index, branches })
            }
        }
        _ => return Err("Object Info requires an exported object binding".into()),
    };
    memo.insert(source, reg);
    Ok(reg)
}

fn lower_input_image(node: &GraphNodeIr, ctx: &mut GeoLowerCtx<'_>) -> GeoReg {
    let name = node_prop_str(node, "image", node_prop_str(node, "image_name", ""));
    push(
        ctx,
        SpatialSceneInstr::ConstImage((!name.is_empty()).then(|| name.to_owned())),
    )
}

fn lower_input_material(node: &GraphNodeIr, ctx: &mut GeoLowerCtx<'_>) -> GeoReg {
    let name = node_prop_str(node, "material", "");
    push(
        ctx,
        SpatialSceneInstr::ConstMaterial((!name.is_empty()).then(|| name.to_owned())),
    )
}

fn lower_input_font(node: &GraphNodeIr, ctx: &mut GeoLowerCtx<'_>) -> GeoReg {
    let name = node_prop_str(node, "font", "Bfont Regular");
    push(
        ctx,
        SpatialSceneInstr::ConstFont((!name.is_empty()).then(|| name.to_owned())),
    )
}

fn resolve_const_image(prog: &GeoSsaProgram, reg: GeoReg) -> Result<Option<String>, String> {
    match prog.instructions.get(reg.0 as usize) {
        Some(GeoInstr::SpatialScene(op)) => match op.as_ref() {
            SpatialSceneInstr::ConstImage(opt) => Ok(opt.clone()),
            _ => Err("Image socket requires an exported image datablock".into()),
        },
        Some(GeoInstr::ZonesVol(zv)) => match zv.as_ref() {
            ZonesVolInstr::ConstString(s) => Ok((!s.is_empty()).then(|| s.clone())),
            _ => Err("Image socket requires an exported image datablock".into()),
        },
        Some(GeoInstr::ConstFloat(_)) => Ok(None),
        _ => Err("Image socket requires an exported image datablock".into()),
    }
}

fn lower_image_info(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let img_reg = eval_geo_socket_in(node, "Image", 0, scope, ctx, depth + 1);
    let image_name = match resolve_const_image(ctx.prog, img_reg) {
        Ok(Some(name)) => name,
        Ok(None) => {
            return match out_name {
                "Has Alpha" => ctx.prog.push(GeoInstr::ConstBool(false)),
                "FPS" => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
                _ => ctx.prog.push(GeoInstr::ConstInt(0)),
            };
        }
        Err(msg) => {
            node_error(msg, node, scope, ctx);
            return ctx.prog.push(GeoInstr::ConstInt(0));
        }
    };
    let Some(img) = ctx.project.referenced_images.get(&image_name) else {
        node_error(
            format!("Image Info requires exported image `{image_name}`"),
            node,
            scope,
            ctx,
        );
        return ctx.prog.push(GeoInstr::ConstInt(0));
    };
    match out_name {
        "Width" => ctx.prog.push(GeoInstr::ConstInt(img.width as i32)),
        "Height" => ctx.prog.push(GeoInstr::ConstInt(img.height as i32)),
        "Has Alpha" => ctx.prog.push(GeoInstr::ConstBool(img.has_alpha)),
        "Frame Count" => ctx.prog.push(GeoInstr::ConstInt(1)),
        "FPS" => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
        _ => ctx.prog.push(GeoInstr::ConstInt(0)),
    }
}

fn lower_image_texture(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let img_reg = eval_geo_socket_in(node, "Image", 0, scope, ctx, depth + 1);
    let image_name = match resolve_const_image(ctx.prog, img_reg) {
        Ok(Some(name)) => name,
        Ok(None) => {
            return if out_name == "Alpha" {
                ctx.prog.push(GeoInstr::ConstFloat(0.0))
            } else {
                push(ctx, SpatialSceneInstr::ConstColor([0.0; 4]))
            };
        }
        Err(msg) => {
            node_error(msg, node, scope, ctx);
            return ctx.prog.push(GeoInstr::ConstFloat(0.0));
        }
    };
    if !ctx.project.referenced_images.contains_key(&image_name) {
        node_error(
            format!(
                "Image Texture requires exported image `{image_name}`. Re-export the Blender asset with the current exporter."
            ),
            node,
            scope,
            ctx,
        );
        return ctx.prog.push(GeoInstr::ConstFloat(0.0));
    }
    let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
    let interp = match node_prop_str(node, "interpolation", "Linear")
        .to_ascii_uppercase()
        .as_str()
    {
        "CLOSEST" => ImageInterp::Closest,
        "CUBIC" | "SMART" => ImageInterp::Cubic,
        _ => ImageInterp::Linear,
    };
    let ext = match node_prop_str(node, "extension", "REPEAT")
        .to_ascii_uppercase()
        .as_str()
    {
        "EXTEND" => ImageExtension::Extend,
        "CLIP" => ImageExtension::Clip,
        "MIRROR" => ImageExtension::Mirror,
        _ => ImageExtension::Repeat,
    };
    push(
        ctx,
        SpatialSceneInstr::ImageTexture {
            image_name,
            vector,
            interp,
            ext,
            want_alpha: out_name == "Alpha",
        },
    )
}

fn lower_bone_info(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let out = match out_name {
        "Local Pose" => BoneInfoOut::LocalPose,
        "Transform Pose" => BoneInfoOut::TransformPose,
        "Rest Pose" => BoneInfoOut::RestPose,
        "Rest Length" => BoneInfoOut::RestLength,
        "Exists" => BoneInfoOut::Exists,
        _ => BoneInfoOut::Pose,
    };
    let arm_reg = eval_geo_socket_in(node, "Armature", 0, scope, ctx, depth + 1);
    let bone_name = eval_geo_socket_in(node, "Bone Name", 1, scope, ctx, depth + 1);
    let relative = node_prop_str(node, "transform_space", "ORIGINAL") == "RELATIVE";
    let armature_name = match ctx.prog.instructions.get(arm_reg.0 as usize).cloned() {
        Some(GeoInstr::ConstObject(None)) => {
            return match out {
                BoneInfoOut::RestLength => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
                BoneInfoOut::Exists => ctx.prog.push(GeoInstr::ConstBool(false)),
                _ => ctx.prog.push(GeoInstr::ConstMat4(IDENTITY_MAT4)),
            };
        }
        Some(GeoInstr::ConstObject(Some(name))) => name,
        _ => {
            node_error(
                "Bone Info requires a static exported Armature object binding".into(),
                node,
                scope,
                ctx,
            );
            return ctx.prog.push(GeoInstr::ConstMat4(IDENTITY_MAT4));
        }
    };
    if !ctx
        .project
        .referenced_armatures
        .contains_key(&armature_name)
    {
        node_error(
            format!("Bone Info requires exported armature `{armature_name}`"),
            node,
            scope,
            ctx,
        );
        return ctx.prog.push(GeoInstr::ConstMat4(IDENTITY_MAT4));
    }
    let geom_transform = if relative {
        match object_matrix(ctx.project, &armature_name, true) {
            Ok(m) => m,
            Err(msg) => {
                node_error(msg, node, scope, ctx);
                return ctx.prog.push(GeoInstr::ConstMat4(IDENTITY_MAT4));
            }
        }
    } else {
        IDENTITY_MAT4
    };
    push(
        ctx,
        SpatialSceneInstr::BoneInfo {
            armature_name,
            bone_name,
            geom_transform,
            out,
        },
    )
}

fn lower_camera_info(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let cam_reg = eval_geo_socket_in(node, "Camera", 0, scope, ctx, depth + 1);
    let default_out = |ctx: &mut GeoLowerCtx<'_>| match out_name {
        "Projection Matrix" => ctx.prog.push(GeoInstr::ConstMat4(IDENTITY_MAT4)),
        "Sensor" | "Shift" => ctx.prog.push(GeoInstr::ConstVec3([0.0; 3])),
        "Is Orthographic" => ctx.prog.push(GeoInstr::ConstBool(false)),
        _ => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
    };
    let cam_name = match ctx.prog.instructions.get(cam_reg.0 as usize).cloned() {
        Some(GeoInstr::ConstObject(None)) => return default_out(ctx),
        Some(GeoInstr::ConstObject(Some(name))) => name,
        _ => {
            node_error(
                "Camera Info requires an exported Camera object binding".into(),
                node,
                scope,
                ctx,
            );
            return default_out(ctx);
        }
    };
    let Some(cam) = ctx.project.referenced_cameras.get(&cam_name) else {
        return default_out(ctx);
    };
    match out_name {
        "Projection Matrix" => ctx.prog.push(GeoInstr::ConstMat4(cam.projection_matrix)),
        "Focal Length" => ctx.prog.push(GeoInstr::ConstFloat(cam.focal_length)),
        "Sensor" => ctx
            .prog
            .push(GeoInstr::ConstVec3([cam.sensor[0], cam.sensor[1], 0.0])),
        "Shift" => ctx
            .prog
            .push(GeoInstr::ConstVec3([cam.shift[0], cam.shift[1], 0.0])),
        "Clip Start" => ctx.prog.push(GeoInstr::ConstFloat(cam.clip_start)),
        "Clip End" => ctx.prog.push(GeoInstr::ConstFloat(cam.clip_end)),
        "Focus Distance" => ctx.prog.push(GeoInstr::ConstFloat(cam.focus_distance)),
        "Is Orthographic" => ctx.prog.push(GeoInstr::ConstBool(cam.is_orthographic)),
        "Orthographic Scale" => ctx.prog.push(GeoInstr::ConstFloat(cam.orthographic_scale)),
        _ => default_out(ctx),
    }
}

fn lower_collection_children(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let col_reg = eval_geo_socket_in(node, "Collection", 0, scope, ctx, depth + 1);
    let recursive = eval_geo_socket_in(node, "Recursive", 1, scope, ctx, depth + 1);
    let collection_name = match ctx.prog.instructions.get(col_reg.0 as usize).cloned() {
        Some(GeoInstr::ConstCollection(Some(name))) => name,
        Some(GeoInstr::ConstCollection(None)) => String::new(),
        _ => {
            node_error(
                "Collection Children requires an exported Collection binding".into(),
                node,
                scope,
                ctx,
            );
            String::new()
        }
    };
    push(
        ctx,
        SpatialSceneInstr::CollectionChildren {
            collection_name,
            recursive,
            want_objects: out_name == "Objects",
        },
    )
}

fn parse_text_align_x(s: &str) -> TextAlignX {
    match s {
        "CENTER" => TextAlignX::Center,
        "RIGHT" => TextAlignX::Right,
        "JUSTIFY" => TextAlignX::Justify,
        "FLUSH" => TextAlignX::Flush,
        _ => TextAlignX::Left,
    }
}

fn parse_text_align_y(s: &str) -> TextAlignY {
    match s {
        "TOP" => TextAlignY::Top,
        "MIDDLE" => TextAlignY::Middle,
        "BOTTOM_BASELINE" => TextAlignY::BottomBaseline,
        "BOTTOM" => TextAlignY::Bottom,
        _ => TextAlignY::TopBaseline,
    }
}

fn parse_text_pivot(s: &str) -> TextPivotMode {
    match s {
        "TOP_LEFT" => TextPivotMode::TopLeft,
        "TOP_CENTER" => TextPivotMode::TopCenter,
        "TOP_RIGHT" => TextPivotMode::TopRight,
        "BOTTOM_LEFT" => TextPivotMode::BottomLeft,
        "BOTTOM_CENTER" => TextPivotMode::BottomCenter,
        "BOTTOM_RIGHT" => TextPivotMode::BottomRight,
        _ => TextPivotMode::Midpoint,
    }
}

fn parse_text_overflow(s: &str) -> TextOverflowMode {
    match s {
        "SCALE_TO_FIT" => TextOverflowMode::ScaleToFit,
        "TRUNCATE" => TextOverflowMode::Truncate,
        _ => TextOverflowMode::Overflow,
    }
}

fn resolve_const_font(prog: &GeoSsaProgram, reg: GeoReg) -> Result<Option<String>, String> {
    match prog.instructions.get(reg.0 as usize) {
        Some(GeoInstr::SpatialScene(op)) => match op.as_ref() {
            SpatialSceneInstr::ConstFont(opt) => Ok(opt.clone()),
            _ => Err("Font socket requires an exported font datablock".into()),
        },
        Some(GeoInstr::ZonesVol(zv)) => match zv.as_ref() {
            ZonesVolInstr::ConstString(s) => Ok((!s.is_empty()).then(|| s.clone())),
            _ => Err("Font socket requires an exported font datablock".into()),
        },
        Some(GeoInstr::ConstFloat(_)) => Ok(None),
        _ => Err("Font socket requires an exported font datablock".into()),
    }
}

fn stc_menu_str(
    node: &GraphNodeIr,
    tree: &bevy_blender_nodes_ir::GeoTreeIr,
    sock: &str,
    prop: &str,
    default: &str,
) -> String {
    literal_menu_norm(node, tree, sock).unwrap_or_else(|| {
        node_prop_str(node, prop, default)
            .to_ascii_uppercase()
            .replace(' ', "_")
    })
}

fn stc_inputs(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<(
    String,
    [GeoReg; 7],
    TextAlignX,
    TextAlignY,
    TextPivotMode,
    TextOverflowMode,
)> {
    let font_reg =
        sockets::input(node, "Font").map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
    let font_opt = match font_reg {
        Some(r) => match resolve_const_font(ctx.prog, r) {
            Ok(v) => v,
            Err(msg) => {
                node_error(msg, node, scope, ctx);
                return None;
            }
        },
        None => None,
    };
    let font_name = font_opt.unwrap_or_else(|| "Bfont Regular".to_owned());
    if !ctx.project.referenced_fonts.contains_key(&font_name) {
        node_error(
            format!(
                "String to Curves requires exported font `{font_name}`. Re-export the Blender asset with the current exporter."
            ),
            node,
            scope,
            ctx,
        );
        return None;
    }
    let text = eval_geo_socket_in(node, "String", 0, scope, ctx, depth + 1);
    let size = eval_geo_socket_in(node, "Size", 1, scope, ctx, depth + 1);
    let char_spacing = eval_geo_socket_in(node, "Character Spacing", 2, scope, ctx, depth + 1);
    let word_spacing = eval_geo_socket_in(node, "Word Spacing", 3, scope, ctx, depth + 1);
    let line_spacing = eval_geo_socket_in(node, "Line Spacing", 4, scope, ctx, depth + 1);
    let textbox_width = eval_geo_socket_in(node, "Text Box Width", 5, scope, ctx, depth + 1);
    let textbox_height = eval_geo_socket_in(node, "Text Box Height", 6, scope, ctx, depth + 1);
    let align_x = parse_text_align_x(&stc_menu_str(
        node, scope.tree, "Align X", "align_x", "LEFT",
    ));
    let align_y = parse_text_align_y(&stc_menu_str(
        node,
        scope.tree,
        "Align Y",
        "align_y",
        "TOP_BASELINE",
    ));
    let pivot_mode = parse_text_pivot(&stc_menu_str(
        node,
        scope.tree,
        "Pivot Point",
        "pivot_mode",
        "BOTTOM_LEFT",
    ));
    let overflow = parse_text_overflow(&stc_menu_str(
        node, scope.tree, "Overflow", "overflow", "OVERFLOW",
    ));
    Some((
        font_name,
        [
            text,
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            textbox_width,
            textbox_height,
        ],
        align_x,
        align_y,
        pivot_mode,
        overflow,
    ))
}

fn lower_string_to_curves(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if out_name == "Remainder" {
        let Some((font_name, regs, align_x, align_y, pivot_mode, overflow)) =
            stc_inputs(node, scope, ctx, depth)
        else {
            return ctx
                .prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
                    String::new(),
                ))));
        };
        return push(
            ctx,
            SpatialSceneInstr::StringToCurvesRemainder {
                text: regs[0],
                font_name,
                size: regs[1],
                char_spacing: regs[2],
                word_spacing: regs[3],
                line_spacing: regs[4],
                textbox_width: regs[5],
                textbox_height: regs[6],
                align_x,
                align_y,
                pivot_mode,
                overflow,
            },
        );
    }
    let geo = if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        existing
    } else {
        let Some((font_name, regs, align_x, align_y, pivot_mode, overflow)) =
            stc_inputs(node, scope, ctx, depth)
        else {
            return ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] });
        };
        let id = ctx.prog.instructions.len() as u32;
        let linked = |sock: &str| {
            scope
                .tree
                .links
                .iter()
                .any(|l| l.from_node == node.name && l.from_socket == sock)
        };
        let g = push(
            ctx,
            SpatialSceneInstr::StringToCurves {
                text: regs[0],
                font_name,
                size: regs[1],
                char_spacing: regs[2],
                word_spacing: regs[3],
                line_spacing: regs[4],
                textbox_width: regs[5],
                textbox_height: regs[6],
                align_x,
                align_y,
                pivot_mode,
                overflow,
                line_attr: if linked("Line") {
                    format!("\0stc_line_{id}")
                } else {
                    String::new()
                },
                word_attr: if linked("Word") {
                    format!("\0stc_word_{id}")
                } else {
                    String::new()
                },
                pivot_attr: if linked("Pivot Point") {
                    format!("\0stc_pivot_{id}")
                } else {
                    String::new()
                },
            },
        );
        scope.node_primary_geo.insert(node.name.clone(), g);
        g
    };
    let id = geo.0;
    match out_name {
        "Line" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0stc_line_{id}"),
            domain: Some(AttrDomainIr::Instance),
            ty: AttrStorageType::Int,
        }),
        "Word" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0stc_word_{id}"),
            domain: Some(AttrDomainIr::Instance),
            ty: AttrStorageType::Int,
        }),
        "Pivot Point" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0stc_pivot_{id}"),
            domain: Some(AttrDomainIr::Instance),
            ty: AttrStorageType::Vec3,
        }),
        _ => geo,
    }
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
                | SpatialSceneInstr::CollectionChildren { .. }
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
pub(crate) fn eval_geo(state: &mut InterpState<'_>, instr: &SpatialSceneInstr) -> Option<GeoData> {
    let at = |st: &InterpState<'_>, r: GeoReg, g: &GeoData, i: usize| {
        eval_field(st, r, EvalContext::on(g, AttrDomainIr::Instance, i))
    };
    match instr {
        SpatialSceneInstr::RotateInstances {
            instances,
            selection,
            rotation,
            pivot,
            local_space,
        } => {
            for dep in selection.iter().chain([rotation, pivot, local_space]) {
                prewarm_geo_deps(state, *dep);
            }
            let base = eval_geo_reg(state, *instances);
            let st = &*state;
            Some((*base).clone().rotate_instances_with_pivot(
                &st.project.collections,
                |g, i| selection.is_none_or(|r| at(st, r, g, i).as_bool()),
                |g, i| at(st, *rotation, g, i).as_quat(),
                |g, i| at(st, *pivot, g, i).as_vec3(),
                |g, i| at(st, *local_space, g, i).as_bool(),
            ))
        }
        SpatialSceneInstr::ScaleInstances {
            instances,
            selection,
            scale,
            center,
            local_space,
        } => {
            for dep in selection.iter().chain([scale, center, local_space]) {
                prewarm_geo_deps(state, *dep);
            }
            let base = eval_geo_reg(state, *instances);
            let st = &*state;
            Some((*base).clone().scale_instances_with_center(
                &st.project.collections,
                |g, i| selection.is_none_or(|r| at(st, r, g, i).as_bool()),
                |g, i| at(st, *scale, g, i).as_vec3(),
                |g, i| at(st, *center, g, i).as_vec3(),
                |g, i| at(st, *local_space, g, i).as_bool(),
            ))
        }
        SpatialSceneInstr::ObjectAsInstance { geo, transform } => {
            let base = eval_geo_reg(state, *geo);
            Some((*base).clone().as_single_instance(*transform))
        }
        SpatialSceneInstr::StringToCurves { .. } => eval_string_to_curves(state, instr),
        _ => None,
    }
}

fn eval_string_to_curves(
    state: &mut InterpState<'_>,
    instr: &SpatialSceneInstr,
) -> Option<GeoData> {
    let SpatialSceneInstr::StringToCurves {
        text,
        font_name,
        size,
        char_spacing,
        word_spacing,
        line_spacing,
        textbox_width,
        textbox_height,
        align_x,
        align_y,
        pivot_mode,
        overflow,
        line_attr,
        word_attr,
        pivot_attr,
    } = instr
    else {
        return None;
    };
    for dep in [
        *text,
        *size,
        *char_spacing,
        *word_spacing,
        *line_spacing,
        *textbox_width,
        *textbox_height,
    ] {
        prewarm_geo_deps(state, dep);
    }
    let empty_geo = GeoData::default();
    let ectx = EvalContext::empty(&empty_geo);
    let s = eval_dyn_mut(state, *text, ectx).as_string();
    let Some(atlas) = state.project.referenced_fonts.get(font_name) else {
        return Some(GeoData::default());
    };
    let params = TextLayoutParams {
        size: eval_field(state, *size, ectx).as_f32(),
        char_spacing: eval_field(state, *char_spacing, ectx).as_f32(),
        word_spacing: eval_field(state, *word_spacing, ectx).as_f32(),
        line_spacing: eval_field(state, *line_spacing, ectx).as_f32(),
        textbox_width: eval_field(state, *textbox_width, ectx).as_f32(),
        textbox_height: eval_field(state, *textbox_height, ectx).as_f32(),
        align_x: *align_x,
        align_y: *align_y,
        pivot_mode: *pivot_mode,
        overflow: *overflow,
    };
    let (geo, _) = text_curves::string_to_curves(
        atlas,
        &s,
        params,
        (!line_attr.is_empty()).then_some(line_attr.as_str()),
        (!word_attr.is_empty()).then_some(word_attr.as_str()),
        (!pivot_attr.is_empty()).then_some(pivot_attr.as_str()),
    );
    Some(geo)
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
        other => return eval_field_color_or_scene(state, other, ectx),
    })
}

fn eval_field_color_or_scene(
    state: &InterpState<'_>,
    instr: &SpatialSceneInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    Some(match instr {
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
        SpatialSceneInstr::ImageTexture {
            image_name,
            vector,
            interp,
            ext,
            want_alpha,
        } => {
            let rgba = eval_image_tex_rgba(state, image_name, *vector, *interp, *ext, ectx);
            if *want_alpha {
                FieldVal::Float(rgba[3])
            } else {
                FieldVal::Vec3(Vec3::new(rgba[0], rgba[1], rgba[2]))
            }
        }
        SpatialSceneInstr::BoneInfo {
            armature_name,
            bone_name,
            geom_transform,
            out,
        } => eval_bone_info_field(
            state,
            armature_name,
            *bone_name,
            *geom_transform,
            *out,
            ectx,
        ),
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
        other => return eval_dyn_scene_input(state, other, ectx),
    })
}

fn eval_dyn_scene_input(
    state: &InterpState<'_>,
    instr: &SpatialSceneInstr,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    Some(match instr {
        SpatialSceneInstr::ConstImage(v) => DynamicVal::Image(v.clone()),
        SpatialSceneInstr::ConstMaterial(v) => DynamicVal::Material(v.clone()),
        SpatialSceneInstr::ConstFont(v) => DynamicVal::String(v.clone().unwrap_or_default()),
        SpatialSceneInstr::ImageTexture {
            image_name,
            vector,
            interp,
            ext,
            want_alpha: false,
        } => DynamicVal::Color(eval_image_tex_rgba(
            state, image_name, *vector, *interp, *ext, ectx,
        )),
        SpatialSceneInstr::CollectionChildren {
            collection_name,
            recursive,
            want_objects,
        } => {
            let rec = eval_field(state, *recursive, ectx).as_bool();
            DynamicVal::List(Arc::new(scene_inputs::collection_children_list(
                &state.project.collections,
                collection_name,
                rec,
                *want_objects,
            )))
        }
        SpatialSceneInstr::StringToCurvesRemainder {
            text,
            font_name,
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            textbox_width,
            textbox_height,
            align_x,
            align_y,
            pivot_mode,
            overflow,
        } => {
            let s = eval_dyn_reg_readonly(state, *text, ectx).as_string();
            let Some(atlas) = state.project.referenced_fonts.get(font_name) else {
                return Some(DynamicVal::String(String::new()));
            };
            let params = TextLayoutParams {
                size: eval_field(state, *size, ectx).as_f32(),
                char_spacing: eval_field(state, *char_spacing, ectx).as_f32(),
                word_spacing: eval_field(state, *word_spacing, ectx).as_f32(),
                line_spacing: eval_field(state, *line_spacing, ectx).as_f32(),
                textbox_width: eval_field(state, *textbox_width, ectx).as_f32(),
                textbox_height: eval_field(state, *textbox_height, ectx).as_f32(),
                align_x: *align_x,
                align_y: *align_y,
                pivot_mode: *pivot_mode,
                overflow: *overflow,
            };
            let (_, rem) = text_curves::string_to_curves(atlas, &s, params, None, None, None);
            DynamicVal::String(rem)
        }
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
    if let SpatialSceneInstr::StringToCurvesRemainder { text, .. } = instr {
        prewarm_geo_deps(state, *text);
    }
    if let Some(v) = eval_dyn_scene_input(state, instr, ectx) {
        return Some(v);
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
const TC: &str = "bevy_blender_nodes::core::domain::text_curves";

/// Emits Rust SSA geometry expression for a geometry-producing [`SpatialSceneInstr`].
pub(crate) fn emit_geo_expr(kinds: &[RustValKind], instr: &SpatialSceneInstr) -> Option<String> {
    let dom = domain_tokens(AttrDomainIr::Instance);
    let at = |r: GeoReg, kind: RustValKind| call_field_as(r, kinds, kind, "g", dom, "k");
    Some(match instr {
        SpatialSceneInstr::RotateInstances {
            instances,
            selection,
            rotation,
            pivot,
            local_space,
        } => format!(
            "Arc::new((*reg_{}).clone().rotate_instances_with_pivot(&ctx.collections, |g, k| {}, |g, k| {}, |g, k| {}, |g, k| {}))",
            instances.0,
            selection.map_or_else(|| "true".to_owned(), |r| at(r, RustValKind::Bool)),
            at(*rotation, RustValKind::Quat),
            at(*pivot, RustValKind::Vec3),
            at(*local_space, RustValKind::Bool),
        ),
        SpatialSceneInstr::ScaleInstances {
            instances,
            selection,
            scale,
            center,
            local_space,
        } => format!(
            "Arc::new((*reg_{}).clone().scale_instances_with_center(&ctx.collections, |g, k| {}, |g, k| {}, |g, k| {}, |g, k| {}))",
            instances.0,
            selection.map_or_else(|| "true".to_owned(), |r| at(r, RustValKind::Bool)),
            at(*scale, RustValKind::Vec3),
            at(*center, RustValKind::Vec3),
            at(*local_space, RustValKind::Bool),
        ),
        SpatialSceneInstr::ObjectAsInstance { geo, transform } => format!(
            "Arc::new((*reg_{}).clone().as_single_instance({transform:?}))",
            geo.0
        ),
        SpatialSceneInstr::StringToCurves {
            text,
            font_name,
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            textbox_width,
            textbox_height,
            align_x,
            align_y,
            pivot_mode,
            overflow,
            line_attr,
            word_attr,
            pivot_attr,
        } => {
            let sf = |r: GeoReg| rust_ssa::call_scalar_as(r, kinds, RustValKind::Float);
            let s = format!(
                "({}).as_string()",
                rust_ssa::call_scalar_as(*text, kinds, RustValKind::Dyn)
            );
            let la = (!line_attr.is_empty()).then_some(line_attr.as_str());
            let wa = (!word_attr.is_empty()).then_some(word_attr.as_str());
            let pa = (!pivot_attr.is_empty()).then_some(pivot_attr.as_str());
            format!(
                "Arc::new(ctx.referenced_fonts.get({font_name:?}).map_or_else(GeoData::default, |atlas| {TC}::string_to_curves(atlas, &{s}, {TC}::TextLayoutParams {{ size: {}, char_spacing: {}, word_spacing: {}, line_spacing: {}, textbox_width: {}, textbox_height: {}, align_x: {TC}::TextAlignX::{align_x:?}, align_y: {TC}::TextAlignY::{align_y:?}, pivot_mode: {TC}::TextPivotMode::{pivot_mode:?}, overflow: {TC}::TextOverflowMode::{overflow:?} }}, {la:?}, {wa:?}, {pa:?}).0))",
                sf(*size),
                sf(*char_spacing),
                sf(*word_spacing),
                sf(*line_spacing),
                sf(*textbox_width),
                sf(*textbox_height),
            )
        }
        _ => return None,
    })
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
    if let Some(code) = emit_scene_input_body(kinds, out_kind, instr) {
        return code;
    }
    emit_string_transform_body(kinds, out_kind, instr)
}

fn eval_image_tex_rgba(
    state: &InterpState<'_>,
    image_name: &str,
    vector: Option<GeoReg>,
    interp: ImageInterp,
    ext: ImageExtension,
    ectx: EvalContext<'_>,
) -> [f32; 4] {
    let Some(img) = state.project.referenced_images.get(image_name) else {
        return [0.0; 4];
    };
    let uv = vector.map_or_else(
        || ectx.geo.points.domain_position(ectx.domain, ectx.idx),
        |r| eval_field(state, r, ectx).as_vec3(),
    );
    scene_inputs::sample_image_texture(img, uv, interp, ext)
}

fn eval_bone_info_field(
    state: &InterpState<'_>,
    armature_name: &str,
    bone_name: GeoReg,
    geom_transform: [f32; 16],
    out: BoneInfoOut,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let bname = eval_dyn_reg_readonly(state, bone_name, ectx).as_string();
    let arm = state.project.referenced_armatures.get(armature_name);
    match out {
        BoneInfoOut::RestLength => {
            FieldVal::Float(scene_inputs::eval_bone_info_length(arm, &bname))
        }
        BoneInfoOut::Exists => FieldVal::Bool(scene_inputs::eval_bone_info_exists(arm, &bname)),
        _ => FieldVal::Mat4(scene_inputs::eval_bone_info_mat(
            arm,
            &bname,
            geom_transform,
            out,
        )),
    }
}

fn emit_scene_input_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &SpatialSceneInstr,
) -> Option<String> {
    let dynv = |raw: &str| coerce_expr(raw, RustValKind::Dyn, out_kind);
    Some(match instr {
        SpatialSceneInstr::ConstImage(v) => match v {
            Some(s) => dynv(&format!("DynamicVal::Image(Some({s:?}.to_owned()))")),
            None => dynv("DynamicVal::Image(None)"),
        },
        SpatialSceneInstr::ConstMaterial(v) => match v {
            Some(s) => dynv(&format!("DynamicVal::Material(Some({s:?}.to_owned()))")),
            None => dynv("DynamicVal::Material(None)"),
        },
        SpatialSceneInstr::ConstFont(v) => {
            let s = v.as_deref().unwrap_or("");
            dynv(&format!("DynamicVal::String({s:?}.to_owned())"))
        }
        SpatialSceneInstr::ImageTexture {
            image_name,
            vector,
            interp,
            ext,
            want_alpha,
        } => {
            let uv = vector.map_or_else(
                || "g.points.domain_position(dom, i)".to_owned(),
                |r| call_field_as(r, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            let call = format!(
                "ctx.referenced_images.get({image_name:?}).map_or([0.0_f32; 4], |im| {SI}::sample_image_texture(im, {uv}, {SI}::ImageInterp::{interp:?}, {SI}::ImageExtension::{ext:?}))"
            );
            if *want_alpha {
                coerce_expr(&format!("({call})[3]"), RustValKind::Float, out_kind)
            } else {
                dynv(&format!("DynamicVal::Color({call})"))
            }
        }
        SpatialSceneInstr::BoneInfo {
            armature_name,
            bone_name,
            geom_transform,
            out,
        } => {
            let bn = dyn_str_expr(*bone_name, kinds);
            let arm = format!("ctx.referenced_armatures.get({armature_name:?})");
            match out {
                BoneInfoOut::RestLength => coerce_expr(
                    &format!("{SI}::eval_bone_info_length({arm}, &{bn})"),
                    RustValKind::Float,
                    out_kind,
                ),
                BoneInfoOut::Exists => coerce_expr(
                    &format!("{SI}::eval_bone_info_exists({arm}, &{bn})"),
                    RustValKind::Bool,
                    out_kind,
                ),
                _ => coerce_expr(
                    &format!(
                        "{SI}::eval_bone_info_mat({arm}, &{bn}, {geom_transform:?}, {SI}::BoneInfoOut::{out:?})"
                    ),
                    RustValKind::Mat4,
                    out_kind,
                ),
            }
        }
        SpatialSceneInstr::CollectionChildren {
            collection_name,
            recursive,
            want_objects,
        } => {
            let rec = call_field_as(*recursive, kinds, RustValKind::Bool, "g", "dom", "i");
            dynv(&format!(
                "DynamicVal::List(Arc::new({SI}::collection_children_list(&ctx.collections, {collection_name:?}, {rec}, {want_objects})))"
            ))
        }
        SpatialSceneInstr::StringToCurvesRemainder {
            text,
            font_name,
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            textbox_width,
            textbox_height,
            align_x,
            align_y,
            pivot_mode,
            overflow,
        } => {
            let ff = |r: GeoReg| call_field_as(r, kinds, RustValKind::Float, "g", "dom", "i");
            let s = dyn_str_expr(*text, kinds);
            dynv(&format!(
                "DynamicVal::String(ctx.referenced_fonts.get({font_name:?}).map_or_else(String::new, |atlas| {TC}::string_to_curves(atlas, &{s}, {TC}::TextLayoutParams {{ size: {}, char_spacing: {}, word_spacing: {}, line_spacing: {}, textbox_width: {}, textbox_height: {}, align_x: {TC}::TextAlignX::{align_x:?}, align_y: {TC}::TextAlignY::{align_y:?}, pivot_mode: {TC}::TextPivotMode::{pivot_mode:?}, overflow: {TC}::TextOverflowMode::{overflow:?} }}, None, None, None).1))",
                ff(*size),
                ff(*char_spacing),
                ff(*word_spacing),
                ff(*line_spacing),
                ff(*textbox_width),
                ff(*textbox_height),
            ))
        }
        _ => return None,
    })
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
                &format!(
                    "{SI}::match_string(&{}, &{}, {op_expr})",
                    s(*string),
                    s(*key)
                ),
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
            &format!(
                "({} {op} {})",
                dyn_str_expr(a, kinds),
                dyn_str_expr(b, kinds)
            ),
            RustValKind::Bool,
            out_kind,
        );
    }
    let da = call_field_as(a, kinds, RustValKind::Dyn, "g", "dom", "i");
    let db = call_field_as(b, kinds, RustValKind::Dyn, "g", "dom", "i");
    let fa = call_field_as(
        a,
        kinds,
        RustValKind::Dyn,
        "&ctx_geo",
        "AttrDomainIr::Point",
        "k",
    );
    let fb = call_field_as(
        b,
        kinds,
        RustValKind::Dyn,
        "&ctx_geo",
        "AttrDomainIr::Point",
        "k",
    );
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
