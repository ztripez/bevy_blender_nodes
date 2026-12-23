//! Glyph tables of the fonts read by `GeometryNodeStringToCurves`.
//!
//! The exporter measures every glyph with Blender's own text layout, so outlines, advance
//! widths and metrics match Blender without shipping a font file.

use crate::project::CurveObjectIr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A Blender `VectorFont` as `String to Curves` uses it, at unit font size.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FontIr {
    /// Blender's built-in font (`<builtin>`), which falls back to the UI fonts.
    pub builtin: bool,
    /// Ascent (`ascend_ratio * em_ratio`).
    pub ascent: f32,
    /// Descent (`em_ratio - ascent`).
    pub descent: f32,
    /// Glyphs keyed by Unicode code point.
    pub glyphs: BTreeMap<u32, GlyphIr>,
}

impl FontIr {
    /// Em height (`ascent + descent`).
    pub fn em(&self) -> f32 {
        self.ascent + self.descent
    }
}

/// One glyph at unit font size.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GlyphIr {
    /// Advance width; `None` for a tab, whose layout width cannot be measured.
    #[serde(default)]
    pub width: Option<f32>,
    /// Outline curves as Blender converts them; empty for a blank or missing glyph.
    pub outline: CurveObjectIr,
}
