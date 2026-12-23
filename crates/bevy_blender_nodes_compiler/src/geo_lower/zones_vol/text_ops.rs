//! `GeometryNodeStringToCurves` and `GeometryNodeInputFont`.
//!
//! The layout runs in `bevy_blender_nodes_core::text` on the glyph tables the exporter measured
//! with Blender; no font file is read. The menus and the font must be literal.

use super::string_ops::{StrInstr, string_input};
use super::{ZonesVolInstr, eval_dyn_mut};
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::geo_lower::{
    AttrDomainIr, AttrStorageType, CompilerDiagnostic, DiagnosticSeverity, GeoInstr, GeoLowerCtx,
    GeoReg, GraphNodeIr, SocketValue, TreeScope, eval_geo_socket_in, find_geo_node,
    has_incoming_link, node_prop_str, sockets, strings,
};
use crate::interpreter::{EvalContext, FieldVal, InterpState};
use bevy_blender_nodes_core::domain::GeoData;
use bevy_blender_nodes_core::text::{
    AlignX, AlignY, Overflow, PivotMode, TextModes, TextOutputs, TextParams, string_to_curves,
    text_remainder, unsupported_chars,
};
use bevy_blender_nodes_core::volume::DynamicVal;
use bevy_blender_nodes_ir::FontIr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Numeric inputs in the order of [`TextInstr::values`].
const VALUE_INPUTS: [&str; 6] = [
    "Size",
    "Character Spacing",
    "Word Spacing",
    "Line Spacing",
    "Text Box Width",
    "Text Box Height",
];

/// One `String to Curves` evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextInstr {
    /// Exported font name (a key of `ProjectIr::fonts`).
    pub font: String,
    /// Literal menu inputs.
    pub modes: TextModes,
    /// Anonymous instance attributes; empty names when not used.
    pub outputs: TextOutputs,
    /// `String`.
    pub text: GeoReg,
    /// The [`VALUE_INPUTS`].
    pub values: [GeoReg; 6],
    /// `true` for `Curve Instances`, `false` for `Remainder`.
    pub curves: bool,
}

impl TextInstr {
    pub(super) const fn produces_geometry(&self) -> bool {
        self.curves
    }

    pub(super) fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs = vec![self.text];
        regs.extend(self.values);
        regs
    }

    fn params(&self, values: [f32; 6]) -> TextParams {
        let [
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            box_width,
            box_height,
        ] = values;
        TextParams {
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            box_width,
            box_height,
            align_x: self.modes.align_x,
            align_y: self.modes.align_y,
            overflow: self.modes.overflow,
        }
        .normalized()
    }

    /// `Remainder`, reading operands with `dyn_at` and `field_at`.
    pub(super) fn eval_remainder(
        &self,
        dyn_at: &mut dyn FnMut(GeoReg) -> DynamicVal,
        field_at: &mut dyn FnMut(GeoReg) -> FieldVal,
        fonts: &BTreeMap<String, FontIr>,
    ) -> DynamicVal {
        let text = dyn_at(self.text).as_string();
        let params = self.params(self.values.map(|r| field_at(r).as_f32()));
        DynamicVal::String(
            fonts
                .get(&self.font)
                .map(|font| text_remainder(&text, font, &params))
                .unwrap_or_default(),
        )
    }

    /// Generated `TextParams` value; operands are read as single values.
    fn rust_params(&self, kinds: &[RustValKind], at: &dyn Fn(GeoReg) -> String) -> String {
        let [
            size,
            char_spacing,
            word_spacing,
            line_spacing,
            box_width,
            box_height,
        ] = self.values.map(at);
        let _ = kinds;
        format!(
            "{TEXT}::TextParams {{ size: {size}, char_spacing: {char_spacing}, word_spacing: {word_spacing}, line_spacing: {line_spacing}, box_width: {box_width}, box_height: {box_height}, align_x: {TEXT}::AlignX::{:?}, align_y: {TEXT}::AlignY::{:?}, overflow: {TEXT}::Overflow::{:?} }}.normalized()",
            self.modes.align_x, self.modes.align_y, self.modes.overflow
        )
    }

    /// Generated `Remainder` expression in a field closure over `g`, `dom` and `i`.
    pub(super) fn rust_remainder_expr(&self, kinds: &[RustValKind]) -> String {
        let float = |r| rust_ssa::call_field_as(r, kinds, RustValKind::Float, "g", "dom", "i");
        let text = rust_ssa::call_field_as(self.text, kinds, RustValKind::Dyn, "g", "dom", "i");
        format!(
            "DynamicVal::String(ctx.font({:?}).map(|font| {TEXT}::text_remainder(&({text}).as_string(), font, &{})).unwrap_or_default())",
            self.font,
            self.rust_params(kinds, &float)
        )
    }

    /// Generated `Curve Instances` expression (an `Arc<GeoData>`).
    pub(super) fn rust_curves_expr(&self, kinds: &[RustValKind]) -> String {
        let float = |r| rust_ssa::call_scalar_as(r, kinds, RustValKind::Float);
        let text = rust_ssa::call_scalar_as(self.text, kinds, RustValKind::Dyn);
        let o = &self.outputs;
        format!(
            "Arc::new(ctx.font({:?}).map_or_else(GeoData::default, |font| {TEXT}::string_to_curves(&({text}).as_string(), font, &{}, {TEXT}::PivotMode::{:?}, &{TEXT}::TextOutputs {{ line: {:?}.into(), word: {:?}.into(), pivot: {:?}.into() }})))",
            self.font,
            self.rust_params(kinds, &float),
            self.modes.pivot,
            o.line,
            o.word,
            o.pivot
        )
    }
}

const TEXT: &str = "bevy_blender_nodes::core::text";

/// Interpreter evaluation of `Curve Instances`.
pub(super) fn eval_curves(state: &mut InterpState<'_>, t: &TextInstr) -> GeoData {
    for reg in t.values {
        crate::interpreter::prewarm_geo_deps(state, reg);
    }
    let empty = state.empty_geo.clone();
    let text = eval_dyn_mut(state, t.text, EvalContext::empty(&empty)).as_string();
    let values = t
        .values
        .map(|r| crate::interpreter::eval_field(state, r, EvalContext::empty(&empty)).as_f32());
    let params = t.params(values);
    state
        .project
        .fonts
        .get(&t.font)
        .map_or_else(GeoData::default, |font| {
            string_to_curves(&text, font, &params, t.modes.pivot, &t.outputs)
        })
}

struct Lowering<'a, 'b, 'c> {
    node: &'a GraphNodeIr,
    scope: &'a mut TreeScope<'b>,
    ctx: &'a mut GeoLowerCtx<'c>,
    depth: usize,
}

impl Lowering<'_, '_, '_> {
    fn report(&mut self, severity: DiagnosticSeverity, message: String) {
        self.ctx.diagnostics.push(CompilerDiagnostic {
            severity,
            tree: self.scope.tree.name.clone(),
            node: self.node.name.clone(),
            bl_idname: self.node.bl_idname.clone(),
            message,
        });
    }

    /// A literal menu input, upper-cased with `_` for spaces.
    fn menu(&mut self, id: &str, default: &str) -> String {
        let Some(socket) = sockets::input(self.node, id) else {
            return default.into();
        };
        if has_incoming_link(self.scope.tree, &self.node.name, &socket.identifier) {
            self.report(
                DiagnosticSeverity::Error,
                format!("linked `{id}` input is unsupported"),
            );
        }
        socket
            .default_value
            .as_ref()
            .and_then(SocketValue::as_str)
            .unwrap_or(default)
            .to_ascii_uppercase()
            .replace(' ', "_")
    }

    fn modes(&mut self) -> TextModes {
        let mut bad = Vec::new();
        let align_x = match self.menu("Align X", "LEFT").as_str() {
            "LEFT" => AlignX::Left,
            "CENTER" => AlignX::Center,
            "RIGHT" => AlignX::Right,
            "JUSTIFY" => AlignX::Justify,
            "FLUSH" => AlignX::Flush,
            other => {
                bad.push(other.to_owned());
                AlignX::Left
            }
        };
        let align_y = match self.menu("Align Y", "TOP_BASELINE").as_str() {
            "TOP" => AlignY::Top,
            "TOP_BASELINE" => AlignY::TopBaseline,
            "MIDDLE" => AlignY::Middle,
            "BOTTOM_BASELINE" => AlignY::BottomBaseline,
            "BOTTOM" => AlignY::Bottom,
            other => {
                bad.push(other.to_owned());
                AlignY::TopBaseline
            }
        };
        let overflow = match self.menu("Overflow", "OVERFLOW").as_str() {
            "OVERFLOW" => Overflow::Overflow,
            "SCALE_TO_FIT" => Overflow::ScaleToFit,
            "TRUNCATE" => Overflow::Truncate,
            other => {
                bad.push(other.to_owned());
                Overflow::Overflow
            }
        };
        let pivot = self.pivot(&mut bad);
        for mode in bad {
            self.report(
                DiagnosticSeverity::Error,
                format!("unsupported mode `{mode}`"),
            );
        }
        TextModes {
            align_x,
            align_y,
            overflow,
            pivot,
        }
    }

    fn pivot(&mut self, bad: &mut Vec<String>) -> PivotMode {
        // The `Pivot Point` menu input shares its identifier with the output.
        let linked = self
            .scope
            .tree
            .links
            .iter()
            .any(|l| l.to_node == self.node.name && l.to_socket == "Pivot Point");
        if linked {
            self.report(
                DiagnosticSeverity::Error,
                "linked `Pivot Point` input is unsupported".into(),
            );
        }
        let value = self
            .node
            .inputs
            .iter()
            .find(|s| s.identifier == "Pivot Point")
            .and_then(|s| s.default_value.as_ref())
            .and_then(SocketValue::as_str)
            .unwrap_or("MIDPOINT")
            .to_ascii_uppercase()
            .replace(' ', "_");
        match value.as_str() {
            "MIDPOINT" => PivotMode::Midpoint,
            "TOP_LEFT" => PivotMode::TopLeft,
            "TOP_CENTER" => PivotMode::TopCenter,
            "TOP_RIGHT" => PivotMode::TopRight,
            "BOTTOM_LEFT" => PivotMode::BottomLeft,
            "BOTTOM_CENTER" => PivotMode::BottomCenter,
            "BOTTOM_RIGHT" => PivotMode::BottomRight,
            _ => {
                bad.push(value);
                PivotMode::Midpoint
            }
        }
    }

    /// The literal font name, from the socket or a linked `Font` node.
    fn font(&mut self) -> Option<String> {
        let socket = sockets::input(self.node, "Font")?;
        let mut source = self
            .scope
            .tree
            .links
            .iter()
            .find(|l| l.to_node == self.node.name && l.to_socket == socket.identifier)
            .map(|l| l.from_node.clone());
        let mut name = socket
            .default_value
            .as_ref()
            .and_then(SocketValue::as_str)
            .map(str::to_owned);
        while let Some(from) = source.take() {
            let Some(n) = find_geo_node(self.scope.tree, &from) else {
                break;
            };
            match n.bl_idname.as_str() {
                "GeometryNodeInputFont" => {
                    name = Some(node_prop_str(n, "font", "").to_owned()).filter(|f| !f.is_empty());
                }
                "NodeReroute" => {
                    source = self
                        .scope
                        .tree
                        .links
                        .iter()
                        .find(|l| l.to_node == n.name)
                        .map(|l| l.from_node.clone());
                    name = None;
                }
                other => {
                    self.report(
                        DiagnosticSeverity::Error,
                        format!("a `Font` linked from `{other}` is unsupported; use a Font node or the socket value"),
                    );
                    return None;
                }
            }
        }
        name
    }
}

impl Lowering<'_, '_, '_> {
    /// Checks that the exported glyphs cover the string, or warns for a runtime string.
    fn check_glyphs(&mut self, font_name: &str, font: &FontIr) {
        match strings::input(self.scope.tree, self.node, "String") {
            Ok(text) => {
                let missing = unsupported_chars(&text, font);
                if !missing.is_empty() {
                    self.report(
                        DiagnosticSeverity::Error,
                        format!(
                            "font `{font_name}` has no exported glyph for {missing:?}, or they are combining marks, which are not positioned like Blender's; re-export with the current exporter"
                        ),
                    );
                }
            }
            Err(_) => self.report(
                DiagnosticSeverity::Warning,
                format!(
                    "the String input is computed at runtime: only the glyphs of printable ASCII and of the strings in the node trees are exported from `{font_name}`; other characters lay out as missing glyphs and combining marks are not positioned"
                ),
            ),
        }
    }

    fn instr(&mut self, font: String, curves: bool) -> TextInstr {
        let modes = self.modes();
        let (text, _) = string_input(self.node, "String", 0, self.scope, self.ctx, self.depth);
        super::string_ops::reject_lists(self.node, &[text], self.scope, self.ctx);
        let values = VALUE_INPUTS.map(|id| {
            if sockets::input(self.node, id).is_some() {
                eval_geo_socket_in(self.node, id, 0, self.scope, self.ctx, self.depth + 1)
            } else {
                // `Text Box Height` is hidden in `Overflow` mode, where it is not read.
                self.ctx.prog.push(GeoInstr::ConstFloat(0.0))
            }
        });
        let linked = |port: &str| {
            self.scope
                .tree
                .links
                .iter()
                .any(|l| l.from_node == self.node.name && l.from_socket == port)
        };
        // Anonymous (`\0`-prefixed) like Blender's anonymous attributes.
        let base = self.ctx.prog.instructions.len();
        let key = |port: &str, id: &str| {
            if curves && linked(port) {
                format!("\0text_{id}_{base}")
            } else {
                String::new()
            }
        };
        let outputs = TextOutputs {
            line: key("Line", "line"),
            word: key("Word", "word"),
            pivot: key("Pivot Point", "pivot"),
        };
        TextInstr {
            font,
            modes,
            outputs,
            text,
            values,
            curves,
        }
    }

    fn lower(&mut self, output: &str) -> Option<GeoReg> {
        let Some(font_name) = self.font() else {
            self.report(DiagnosticSeverity::Error, "font not specified".into());
            return None;
        };
        let Some(font) = self.ctx.project.fonts.get(&font_name) else {
            self.report(
                DiagnosticSeverity::Error,
                format!("font `{font_name}` was not exported; re-export with the current exporter"),
            );
            return None;
        };
        if output == "Remainder" {
            let instr = self.instr(font_name, false);
            return Some(push(self.ctx, instr));
        }
        let geo = if let Some(&geo) = self.scope.node_primary_geo.get(&self.node.name) {
            geo
        } else {
            self.check_glyphs(&font_name, font);
            let instr = self.instr(font_name, true);
            let geo = push(self.ctx, instr);
            self.scope
                .node_primary_geo
                .insert(self.node.name.clone(), geo);
            geo
        };
        let GeoInstr::ZonesVol(zv) = &self.ctx.prog.instructions[geo.0 as usize] else {
            return Some(geo);
        };
        let ZonesVolInstr::Str(s) = zv.as_ref() else {
            return Some(geo);
        };
        let StrInstr::Text(t) = s.as_ref() else {
            return Some(geo);
        };
        let (name, ty) = match output {
            "Line" => (t.outputs.line.clone(), AttrStorageType::Int),
            "Word" => (t.outputs.word.clone(), AttrStorageType::Int),
            "Pivot Point" => (t.outputs.pivot.clone(), AttrStorageType::Vec3),
            _ => return Some(geo),
        };
        Some(self.ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name,
            domain: Some(AttrDomainIr::Instance),
            ty,
        }))
    }
}

fn push(ctx: &mut GeoLowerCtx<'_>, instr: TextInstr) -> GeoReg {
    ctx.prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Str(Box::new(
            StrInstr::Text(Box::new(instr)),
        )))))
}

/// Lowers `GeometryNodeStringToCurves`; `GeometryNodeInputFont` is read where it is linked.
pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    if node.bl_idname != "GeometryNodeStringToCurves" {
        return None;
    }
    let mut lowering = Lowering {
        node,
        scope,
        ctx,
        depth,
    };
    // A failed lowering has already reported an error; a placeholder keeps the program well formed.
    let reg = lowering.lower(output);
    Some(reg.unwrap_or_else(|| ctx.prog.push(GeoInstr::ConstFloat(0.0))))
}
