//! `GeometryNodeStringToCurves`: Blender's text layout plus one curve instance per character.
//!
//! Glyph outlines and metrics come from the exported [`FontIr`]; see `node_geo_string_to_curves.cc`.

mod layout;

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_blender_nodes_ir::{CurveObjectIr, FontIr};
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::curves::EvaluatedCurve;
use crate::domain::{AttrValue, GeoData, InstanceSource, PlacedInstance};

/// `Align X` of `String to Curves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlignX {
    /// `Left`.
    #[default]
    Left,
    /// `Center`.
    Center,
    /// `Right`.
    Right,
    /// `Justify`.
    Justify,
    /// `Flush`.
    Flush,
}

/// `Align Y` of `String to Curves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlignY {
    /// `Top`.
    Top,
    /// `Top Baseline`.
    #[default]
    TopBaseline,
    /// `Middle`.
    Middle,
    /// `Bottom Baseline`.
    BottomBaseline,
    /// `Bottom`.
    Bottom,
}

/// `Overflow` of `String to Curves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Overflow {
    /// `Overflow`: the text may use more space than the box height.
    #[default]
    Overflow,
    /// `Scale To Fit`.
    ScaleToFit,
    /// `Truncate`: characters past the box go to `Remainder`.
    Truncate,
}

/// `Pivot Point` of `String to Curves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PivotMode {
    /// `Midpoint`.
    #[default]
    Midpoint,
    /// `Top Left`.
    TopLeft,
    /// `Top Center`.
    TopCenter,
    /// `Top Right`.
    TopRight,
    /// `Bottom Left`.
    BottomLeft,
    /// `Bottom Center`.
    BottomCenter,
    /// `Bottom Right`.
    BottomRight,
}

/// Literal menu settings of a `String to Curves` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TextModes {
    /// `Align X`.
    pub align_x: AlignX,
    /// `Align Y`.
    pub align_y: AlignY,
    /// `Overflow`.
    pub overflow: Overflow,
    /// `Pivot Point`.
    pub pivot: PivotMode,
}

/// Inputs of `String to Curves` other than the string and the font.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextParams {
    /// Font size (`Size`, clamped to zero).
    pub size: f32,
    /// `Character Spacing`.
    pub char_spacing: f32,
    /// `Word Spacing`.
    pub word_spacing: f32,
    /// `Line Spacing`.
    pub line_spacing: f32,
    /// `Text Box Width`.
    pub box_width: f32,
    /// `Text Box Height`; zero in `Overflow` mode.
    pub box_height: f32,
    /// `Align X`.
    pub align_x: AlignX,
    /// `Align Y`.
    pub align_y: AlignY,
    /// `Overflow`.
    pub overflow: Overflow,
}

impl TextParams {
    /// Applies the input handling of `get_text_layout`: a negative size becomes zero, and the
    /// box height is ignored in `Overflow` mode.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.size = self.size.max(0.0);
        if self.overflow == Overflow::Overflow {
            self.box_height = 0.0;
        }
        self
    }
}

/// Anonymous instance attribute names for the `Line`, `Word` and `Pivot Point` outputs; an
/// empty name skips that output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextOutputs {
    /// `Line` attribute name.
    pub line: String,
    /// `Word` attribute name.
    pub word: String,
    /// `Pivot Point` attribute name.
    pub pivot: String,
}

/// Laid-out characters that fit the text box, and the `Remainder` string.
#[derive(Debug, Clone, Default)]
pub struct TextLayout {
    /// Code points of the placed characters.
    pub chars: Vec<u32>,
    /// Instance translations.
    pub positions: Vec<Vec3>,
    /// Line number of each character.
    pub lines: Vec<i32>,
    /// Word number of each character.
    pub words: Vec<i32>,
    /// Text cut off in `Truncate` mode.
    pub remainder: String,
    /// Font size after `Scale To Fit`.
    pub font_size: f32,
}

/// Lays out `text` like `get_text_layout`; `None` for an empty string.
pub fn layout_text(text: &str, font: &FontIr, params: &TextParams) -> Option<TextLayout> {
    if text.is_empty() {
        return None;
    }
    let codes: Vec<u32> = text.chars().map(u32::from).collect();
    let result = layout::layout(&codes, font, params);
    let mut out = TextLayout {
        font_size: result.font_size,
        ..TextLayout::default()
    };
    for (i, ct) in result.chars.iter().take(codes.len()).enumerate() {
        out.positions
            .push((ct.offset * result.font_size).extend(0.0));
        out.lines.push(ct.line);
        out.words.push(ct.word);
        out.chars.push(codes[i]);
        if ct.is_overflow && params.overflow == Overflow::Truncate {
            out.remainder = text.chars().skip(i + 1).collect();
            break;
        }
    }
    Some(out)
}

/// The `Remainder` output of `String to Curves`.
pub fn text_remainder(text: &str, font: &FontIr, params: &TextParams) -> String {
    layout_text(text, font, params)
        .map(|l| l.remainder)
        .unwrap_or_default()
}

/// Glyph outline of `code` scaled by `size`, or `None` without curves.
fn glyph_curve(font: &FontIr, code: u32, size: f32) -> Option<EvaluatedCurve> {
    let outline = &font.glyphs.get(&code)?.outline;
    if outline.splines.is_empty() {
        return None;
    }
    let mut scaled: CurveObjectIr = outline.clone();
    for point in scaled.splines.iter_mut().flat_map(|s| s.points.iter_mut()) {
        for v in [
            &mut point.co,
            &mut point.handle_left,
            &mut point.handle_right,
        ] {
            *v = v.map(|c| c * size);
        }
    }
    Some(EvaluatedCurve::from_ir(&scaled))
}

/// Pivot of a glyph from its control point bounds (`get_pivot_point`).
fn pivot_point(curve: Option<&EvaluatedCurve>, mode: PivotMode) -> Vec3 {
    let Some(curve) = curve else {
        return Vec3::ZERO;
    };
    let mut points = curve
        .splines
        .iter()
        .flat_map(|s| s.control_positions.iter());
    let Some(first) = points.next() else {
        return Vec3::ZERO;
    };
    let (min, max) = points.fold((*first, *first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let mid_x = f32::midpoint(min.x, max.x);
    match mode {
        PivotMode::Midpoint => (min + max) / 2.0,
        PivotMode::BottomLeft => Vec3::new(min.x, min.y, 0.0),
        PivotMode::BottomCenter => Vec3::new(mid_x, min.y, 0.0),
        PivotMode::BottomRight => Vec3::new(max.x, min.y, 0.0),
        PivotMode::TopLeft => Vec3::new(min.x, max.y, 0.0),
        PivotMode::TopCenter => Vec3::new(mid_x, max.y, 0.0),
        PivotMode::TopRight => Vec3::new(max.x, max.y, 0.0),
    }
}

/// The `Curve Instances` output: one instance per laid-out character, sharing one reference
/// per distinct character, with the requested anonymous attributes.
pub fn string_to_curves(
    text: &str,
    font: &FontIr,
    params: &TextParams,
    pivot: PivotMode,
    outputs: &TextOutputs,
) -> GeoData {
    let Some(layout) = layout_text(text, font, params) else {
        return GeoData::default();
    };
    let mut references: BTreeMap<u32, (Arc<GeoData>, Vec3)> = BTreeMap::new();
    let mut instances = Vec::with_capacity(layout.chars.len());
    for (i, &code) in layout.chars.iter().enumerate() {
        let (geometry, pivot_value) = references
            .entry(code)
            .or_insert_with(|| {
                let curve = glyph_curve(font, code, layout.font_size);
                let pivot_value = pivot_point(curve.as_ref(), pivot);
                let geo =
                    curve.map_or_else(GeoData::default, |c| GeoData::from_curves(Arc::new(c)));
                (Arc::new(geo), pivot_value)
            })
            .clone();
        let mut attributes = BTreeMap::new();
        if !outputs.line.is_empty() {
            attributes.insert(outputs.line.clone(), AttrValue::Int(layout.lines[i]));
        }
        if !outputs.word.is_empty() {
            attributes.insert(outputs.word.clone(), AttrValue::Int(layout.words[i]));
        }
        if !outputs.pivot.is_empty() {
            attributes.insert(outputs.pivot.clone(), AttrValue::Vec3(pivot_value));
        }
        instances.push(PlacedInstance {
            position_zup: layout.positions[i],
            rotation_euler_zup: Vec3::ZERO,
            scale_zup: Vec3::ONE,
            source: InstanceSource::InlineGeometry(geometry),
            attributes,
        });
    }
    GeoData {
        instances,
        ..GeoData::default()
    }
}

/// Characters of `text` whose glyphs `font` does not carry, or that are combining marks
/// (zero-width glyphs with an outline), which are not positioned like Blender's.
pub fn unsupported_chars(text: &str, font: &FontIr) -> Vec<char> {
    let mut found: Vec<char> = text
        .chars()
        .filter(|c| !matches!(c, '\n' | '\0'))
        .filter(|&c| match font.glyphs.get(&u32::from(c)) {
            None => true,
            Some(g) => g.width == Some(0.0) && !g.outline.splines.is_empty(),
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[cfg(test)]
mod tests;
