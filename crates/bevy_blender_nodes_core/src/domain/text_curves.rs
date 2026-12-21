//! Text-to-curves layout and glyph curve generation (`GeometryNodeStringToCurves`).

use super::{AttrValue, GeoData, InstanceSource, PlacedInstance};
use crate::curves::EvaluatedCurve;
use bevy_blender_nodes_ir::{BezierPointIr, BezierSplineIr, CurveObjectIr, FontAtlasIr};
use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

const SCALE_ITERATIONS: i32 = 20;
const SCALE_THRESHOLD: f32 = 0.0001;

/// Horizontal alignment mode for `GeometryNodeStringToCurves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlignX {
    /// Align left.
    Left,
    /// Align center.
    Center,
    /// Align right.
    Right,
    /// Justify spaces.
    Justify,
    /// Flush characters evenly.
    Flush,
}

/// Vertical alignment mode for `GeometryNodeStringToCurves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlignY {
    /// Top of ascent.
    Top,
    /// Top line baseline.
    TopBaseline,
    /// Vertically centered.
    Middle,
    /// Bottom line baseline.
    BottomBaseline,
    /// Bottom of descent.
    Bottom,
}

/// Per-character pivot mode for `GeometryNodeStringToCurves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextPivotMode {
    /// Bounding box center.
    Midpoint,
    /// Top left corner.
    TopLeft,
    /// Top center.
    TopCenter,
    /// Top right corner.
    TopRight,
    /// Bottom left corner.
    BottomLeft,
    /// Bottom center.
    BottomCenter,
    /// Bottom right corner.
    BottomRight,
}

/// Text box overflow mode for `GeometryNodeStringToCurves`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextOverflowMode {
    /// Allow text to exceed box height.
    Overflow,
    /// Scale font size down to fit width and height.
    ScaleToFit,
    /// Truncate overflowing text and emit `Remainder`.
    Truncate,
}

/// Layout parameters for `GeometryNodeStringToCurves`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextLayoutParams {
    /// Requested font size (`Size`).
    pub size: f32,
    /// Character spacing factor (`Character Spacing`).
    pub char_spacing: f32,
    /// Word spacing multiplier (`Word Spacing`).
    pub word_spacing: f32,
    /// Line spacing multiplier (`Line Spacing`).
    pub line_spacing: f32,
    /// Text box width (`Text Box Width`).
    pub textbox_width: f32,
    /// Text box height (`Text Box Height`).
    pub textbox_height: f32,
    /// Horizontal alignment (`Align X`).
    pub align_x: TextAlignX,
    /// Vertical alignment (`Align Y`).
    pub align_y: TextAlignY,
    /// Character pivot mode (`Pivot Point`).
    pub pivot_mode: TextPivotMode,
    /// Overflow mode (`Overflow`).
    pub overflow: TextOverflowMode,
}

#[derive(Clone, Copy, Default)]
struct CharTrans {
    offset: Vec2,
    linenr: i32,
    charnr: i32,
    wordnr: i32,
    do_break: bool,
    is_overflow: bool,
}

#[derive(Clone, Copy, Default)]
struct LineInfo {
    x_min: f32,
    x_max: f32,
    char_nr: i32,
    wspace_nr: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IterStatus {
    Init,
    Bisect,
    ScaleOnce,
    Done,
}

struct IterState {
    status: IterStatus,
    scale_to_fit: f32,
    word_wrap: bool,
    bisect_min: f32,
    bisect_max: f32,
    iteration: i32,
}

struct LayoutResult {
    positions: Vec<Vec2>,
    lines: Vec<i32>,
    words: Vec<i32>,
    chars: Vec<char>,
    remainder: String,
    final_font_size: f32,
}

fn char_advance(atlas: &FontAtlasIr, ch: char) -> f32 {
    if matches!(ch, '\n' | '\0') {
        return 0.0;
    }
    let mut buf = [0u8; 4];
    let key = ch.encode_utf8(&mut buf);
    atlas
        .glyphs
        .get(key)
        .map_or(f32::midpoint(atlas.ascent, atlas.descent), |g| g.advance)
}

fn xtrax_for(spacing: f32, twidth: f32) -> f32 {
    if spacing < 1.0 {
        (spacing - 1.0) * twidth
    } else {
        0.5 * spacing - 0.5
    }
}

fn apply_align_x(
    params: &TextLayoutParams,
    mem: &[char],
    ct: &mut [CharTrans],
    lineinfo: &mut [LineInfo],
    lnr: usize,
    use_textbox: bool,
) {
    let slen = mem.len() - 1;
    match params.align_x {
        TextAlignX::Right => {
            for li in &mut lineinfo[..lnr] {
                li.x_min = li.x_max - li.x_min;
            }
            for c in &mut ct[..=slen] {
                c.offset.x += lineinfo[c.linenr as usize].x_min;
            }
        }
        TextAlignX::Center => {
            for li in &mut lineinfo[..lnr] {
                li.x_min = (li.x_max - li.x_min) * 0.5;
            }
            for c in &mut ct[..=slen] {
                c.offset.x += lineinfo[c.linenr as usize].x_min;
            }
        }
        TextAlignX::Flush if use_textbox => {
            for li in &mut lineinfo[..lnr] {
                li.x_min = li.x_max - li.x_min;
                if li.char_nr > 1 {
                    li.x_min /= (li.char_nr - 1) as f32;
                }
            }
            for c in &mut ct[..=slen] {
                c.offset.x += (c.charnr as f32) * lineinfo[c.linenr as usize].x_min;
            }
        }
        TextAlignX::Justify if use_textbox => {
            let mut curofs = 0.0_f32;
            for i in 0..=slen {
                let mut j = i;
                while j < slen && mem[j] != '\0' && mem[j] != '\n' && !ct[j].do_break {
                    j += 1;
                }
                if mem[j] != '\n' && ct[j].do_break && mem[i] == ' ' && !ct[i].do_break {
                    let li = &lineinfo[ct[i].linenr as usize];
                    if li.wspace_nr > 0 {
                        curofs += (li.x_max - li.x_min) / (li.wspace_nr as f32);
                    }
                }
                ct[i].offset.x += curofs;
                if mem[i] == '\n' || ct[i].do_break {
                    curofs = 0.0;
                }
            }
        }
        _ => {}
    }
}

fn apply_align_y(
    atlas: &FontAtlasIr,
    params: &TextLayoutParams,
    ct: &mut [CharTrans],
    tb_h: f32,
    lnr: i32,
    last_line: i32,
) {
    if params.align_y == TextAlignY::TopBaseline {
        return;
    }
    let ascent = atlas.ascent;
    let descent = atlas.descent;
    let em_ratio = ascent + descent;
    let linedist = params.line_spacing;
    let yoff = if tb_h == 0.0 {
        match params.align_y {
            TextAlignY::TopBaseline => 0.0,
            TextAlignY::Top => -ascent,
            TextAlignY::Middle => f32::midpoint(em_ratio, ((lnr - 1) as f32) * linedist) - ascent,
            TextAlignY::BottomBaseline => ((lnr - 1) as f32) * linedist,
            TextAlignY::Bottom => ((lnr - 1) as f32) * linedist + descent,
        }
    } else {
        let mut lines = ct.last().map_or(1, |c| c.linenr + 1);
        if params.overflow == TextOverflowMode::Truncate && last_line != -1 {
            lines = last_line;
        }
        let tb_y_origin = 1.0_f32;
        match params.align_y {
            TextAlignY::TopBaseline => 0.0,
            TextAlignY::Top => tb_y_origin - ascent,
            TextAlignY::Middle => {
                (f32::midpoint(em_ratio, ((lines - 1) as f32) * linedist) - ascent) - (tb_h * 0.5)
                    + tb_y_origin
            }
            TextAlignY::BottomBaseline => tb_y_origin + ((lines - 1) as f32) * linedist - tb_h,
            TextAlignY::Bottom => tb_y_origin + ((lines - 1) as f32) * linedist - tb_h + descent,
        }
    };
    for c in ct.iter_mut() {
        c.offset.y += yoff;
    }
}

#[allow(clippy::too_many_arguments)]
fn try_word_wrap(
    mem: &[char],
    ct: &mut [CharTrans],
    i: &mut usize,
    cnr: &mut i32,
    wsnr: &mut i32,
    wnr: &mut i32,
    offset_x: &mut f32,
    tb_h: &mut f32,
) -> bool {
    let slen = mem.len() - 1;
    let mut j = *i;
    loop {
        if mem[j] == '\n' || ct[j].do_break {
            return false;
        }
        if j == 0 {
            if *i == slen {
                *tb_h = 0.0;
            }
            return false;
        }
        if mem[j] == ' ' || mem[j] == '-' {
            *cnr -= (*i - (j - 1)) as i32;
            if mem[j] == ' ' {
                *wsnr -= 1;
            } else {
                *wsnr += 1;
            }
            *i = j - 1;
            *offset_x = ct[*i].offset.x;
            *wnr = ct[*i].wordnr;
            ct[*i + 1].do_break = true;
            if *tb_h == 0.0 {
                ct[*i + 1].is_overflow = true;
            }
            return true;
        }
        j -= 1;
    }
}

#[derive(Default)]
struct LineState {
    offset: Vec2,
    cnr: i32,
    lnr: i32,
    wsnr: i32,
    last_line: i32,
    cur_line_len: f32,
    longest_line_len: f32,
}

fn finish_line(
    st: &mut LineState,
    ct_i: &mut CharTrans,
    lineinfo: &mut [LineInfo],
    params: &TextLayoutParams,
    tb_w: f32,
    tb_h: f32,
    twidth: f32,
) {
    let linedist = params.line_spacing;
    st.offset.y -= linedist;
    lineinfo[st.lnr as usize] = LineInfo {
        x_min: st.offset.x - xtrax_for(params.char_spacing, twidth),
        x_max: tb_w,
        char_nr: st.cnr,
        wspace_nr: st.wsnr,
    };
    if tb_h != 0.0 && -st.offset.y > (tb_h - linedist) && st.last_line == -1 {
        st.last_line = st.lnr + 1;
        ct_i.is_overflow = true;
    }
    st.cur_line_len += st.offset.x;
    if ct_i.do_break {
        st.cur_line_len += twidth;
    } else {
        st.longest_line_len = st.longest_line_len.max(st.cur_line_len);
        st.cur_line_len = 0.0;
    }
    st.offset.x = 0.0;
    st.lnr += 1;
    st.cnr = 0;
    st.wsnr = 0;
}

fn layout_pass(
    atlas: &FontAtlasIr,
    mem: &[char],
    params: &TextLayoutParams,
    iter: &mut IterState,
) -> (Vec<CharTrans>, f32) {
    let slen = mem.len() - 1;
    let font_size = params.size.max(0.0) * iter.scale_to_fit;
    let inv_size = if font_size == 0.0 {
        0.0
    } else {
        1.0 / font_size
    };
    let tb_w = params.textbox_width * inv_size;
    let mut tb_h = if params.overflow == TextOverflowMode::Overflow {
        0.0
    } else {
        params.textbox_height * inv_size
    };
    let mut ct = vec![CharTrans::default(); slen + 1];
    let mut lineinfo = vec![LineInfo::default(); slen * 2 + 2];
    let mut st = LineState {
        last_line: -1,
        ..LineState::default()
    };
    let mut wnr = 0_i32;
    let mut in_space = true;
    let mut i = 0_usize;
    let mut twidth = 0.0_f32;
    while i <= slen {
        let ch = mem[i];
        let is_space = matches!(ch, ' ' | '\n' | '\r' | '\t');
        if is_space && !in_space {
            wnr += 1;
        }
        in_space = is_space;
        ct[i].wordnr = wnr;
        twidth = char_advance(atlas, ch);
        if tb_w != 0.0
            && !ct[i].do_break
            && iter.word_wrap
            && (st.offset.x + twidth) > tb_w
            && try_word_wrap(
                mem,
                &mut ct,
                &mut i,
                &mut st.cnr,
                &mut st.wsnr,
                &mut wnr,
                &mut st.offset.x,
                &mut tb_h,
            )
        {
            continue;
        }
        ct[i].offset = st.offset;
        ct[i].linenr = st.lnr;
        ct[i].charnr = st.cnr;
        if ch == '\n' || ch == '\0' || ct[i].do_break {
            finish_line(
                &mut st,
                &mut ct[i],
                &mut lineinfo,
                params,
                tb_w,
                tb_h,
                twidth,
            );
        } else if ch == '\t' {
            st.cnr += 1;
            st.offset.x = 2.0 * f32::midpoint(st.offset.x, 0.01).ceil();
        } else {
            st.cnr += 1;
            let wsfac = if ch == ' ' {
                st.wsnr += 1;
                params.word_spacing
            } else {
                1.0
            };
            st.offset.x += twidth * wsfac + xtrax_for(params.char_spacing, twidth);
        }
        i += 1;
    }
    st.cur_line_len += st.offset.x + twidth;
    st.longest_line_len = st.longest_line_len.max(st.cur_line_len);
    apply_align_x(
        params,
        mem,
        &mut ct,
        &mut lineinfo,
        st.lnr as usize,
        tb_w != 0.0,
    );
    apply_align_y(atlas, params, &mut ct, tb_h, st.lnr, st.last_line);
    update_scale_to_fit(
        params,
        iter,
        tb_w,
        tb_h,
        st.lnr,
        st.last_line,
        st.longest_line_len,
    );
    (ct, font_size)
}

fn update_scale_to_fit(
    params: &TextLayoutParams,
    iter: &mut IterState,
    tb_w: f32,
    tb_h: f32,
    lnr: i32,
    last_line: i32,
    longest_line_len: f32,
) {
    if iter.status == IterStatus::ScaleOnce {
        iter.status = IterStatus::Done;
        return;
    }
    if params.overflow != TextOverflowMode::ScaleToFit || (tb_w == 0.0 && tb_h == 0.0) {
        return;
    }
    let linedist = params.line_spacing;
    if tb_w == 0.0 {
        if last_line != -1 && lnr > last_line {
            iter.scale_to_fit = tb_h / ((lnr as f32) * linedist);
            iter.status = IterStatus::ScaleOnce;
            iter.word_wrap = false;
        }
    } else if tb_h == 0.0 {
        if longest_line_len > tb_w {
            iter.scale_to_fit = tb_w / longest_line_len;
            iter.status = IterStatus::ScaleOnce;
            iter.word_wrap = false;
        }
    } else if iter.status == IterStatus::Init {
        if last_line != -1 && lnr > last_line {
            iter.bisect_max = 1.0;
            iter.bisect_min = tb_h / ((lnr as f32) * linedist);
            iter.status = IterStatus::Bisect;
        }
    } else {
        let valid = if last_line != -1 && lnr > last_line {
            iter.bisect_max = iter.scale_to_fit;
            false
        } else {
            iter.bisect_min = iter.scale_to_fit;
            true
        };
        iter.scale_to_fit = f32::midpoint(iter.bisect_max, iter.bisect_min);
        let done_iters = iter.iteration == 0;
        iter.iteration -= 1;
        if done_iters
            || (iter.bisect_max - iter.bisect_min) < (params.size.max(0.0) * SCALE_THRESHOLD)
        {
            if valid {
                iter.status = IterStatus::Done;
            } else {
                iter.scale_to_fit = iter.bisect_min;
                iter.status = IterStatus::ScaleOnce;
            }
        }
    }
}

fn compute_layout(
    atlas: &FontAtlasIr,
    text: &str,
    params: &TextLayoutParams,
) -> Option<LayoutResult> {
    if text.is_empty() {
        return None;
    }
    let mut mem: Vec<char> = text.chars().collect();
    let slen = mem.len();
    mem.push('\0');
    let mut iter = IterState {
        status: IterStatus::Init,
        scale_to_fit: 1.0,
        word_wrap: true,
        bisect_min: 0.0,
        bisect_max: 1.0,
        iteration: SCALE_ITERATIONS,
    };
    let (ct, final_font_size) = loop {
        let res = layout_pass(atlas, &mem, params, &mut iter);
        if !matches!(iter.status, IterStatus::ScaleOnce | IterStatus::Bisect) {
            break res;
        }
    };
    let mut positions = Vec::with_capacity(slen);
    let mut lines = Vec::with_capacity(slen);
    let mut words = Vec::with_capacity(slen);
    let mut kept_chars = Vec::with_capacity(slen);
    let mut remainder = String::new();
    for i in 0..slen {
        positions.push(ct[i].offset * final_font_size);
        lines.push(ct[i].linenr);
        words.push(ct[i].wordnr);
        kept_chars.push(mem[i]);
        if ct[i].is_overflow && params.overflow == TextOverflowMode::Truncate {
            remainder = mem[i + 1..slen].iter().collect();
            break;
        }
    }
    Some(LayoutResult {
        positions,
        lines,
        words,
        chars: kept_chars,
        remainder,
        final_font_size,
    })
}

fn scaled_glyph_curve(splines: &[BezierSplineIr], scale: f32) -> (Arc<GeoData>, Vec3, Vec3) {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    let scaled: Vec<BezierSplineIr> = splines
        .iter()
        .map(|sp| {
            let points = sp
                .points
                .iter()
                .map(|pt| {
                    let co = [pt.co[0] * scale, pt.co[1] * scale, pt.co[2] * scale];
                    let p = Vec3::from_array(co);
                    min_p = min_p.min(p);
                    max_p = max_p.max(p);
                    BezierPointIr {
                        co,
                        handle_left: [
                            pt.handle_left[0] * scale,
                            pt.handle_left[1] * scale,
                            pt.handle_left[2] * scale,
                        ],
                        handle_right: [
                            pt.handle_right[0] * scale,
                            pt.handle_right[1] * scale,
                            pt.handle_right[2] * scale,
                        ],
                        handle_left_type: pt.handle_left_type.clone(),
                        handle_right_type: pt.handle_right_type.clone(),
                        radius: pt.radius,
                        tilt: pt.tilt,
                    }
                })
                .collect();
            BezierSplineIr {
                spline_type: sp.spline_type.clone(),
                resolution_u: sp.resolution_u,
                cyclic: sp.cyclic,
                order_u: sp.order_u,
                knots_mode: sp.knots_mode.clone(),
                weights: sp.weights.clone(),
                points,
            }
        })
        .collect();
    let ir = CurveObjectIr {
        name: String::new(),
        splines: scaled,
    };
    let curve = Arc::new(EvaluatedCurve::from_ir(&ir));
    (Arc::new(GeoData::from_curves(curve)), min_p, max_p)
}

fn pivot_from_bounds(mode: TextPivotMode, min_p: Vec3, max_p: Vec3) -> Vec3 {
    if !min_p.is_finite() || !max_p.is_finite() {
        return Vec3::ZERO;
    }
    match mode {
        TextPivotMode::Midpoint => (min_p + max_p) * 0.5,
        TextPivotMode::BottomLeft => Vec3::new(min_p.x, min_p.y, 0.0),
        TextPivotMode::BottomCenter => Vec3::new(f32::midpoint(min_p.x, max_p.x), min_p.y, 0.0),
        TextPivotMode::BottomRight => Vec3::new(max_p.x, min_p.y, 0.0),
        TextPivotMode::TopLeft => Vec3::new(min_p.x, max_p.y, 0.0),
        TextPivotMode::TopCenter => Vec3::new(f32::midpoint(min_p.x, max_p.x), max_p.y, 0.0),
        TextPivotMode::TopRight => Vec3::new(max_p.x, max_p.y, 0.0),
    }
}

/// Evaluates `GeometryNodeStringToCurves`, returning `(curve_instances, remainder)`.
#[must_use]
pub fn string_to_curves(
    atlas: &FontAtlasIr,
    text: &str,
    params: TextLayoutParams,
    line_attr: Option<&str>,
    word_attr: Option<&str>,
    pivot_attr: Option<&str>,
) -> (GeoData, String) {
    let Some(layout) = compute_layout(atlas, text, &params) else {
        return (GeoData::default(), String::new());
    };
    let remainder = if params.overflow == TextOverflowMode::Truncate {
        layout.remainder
    } else {
        String::new()
    };
    let mut glyph_cache: BTreeMap<char, (Arc<GeoData>, Vec3)> = BTreeMap::new();
    let empty_geo = Arc::new(GeoData::default());
    let mut buf = [0u8; 4];
    for &ch in &layout.chars {
        if glyph_cache.contains_key(&ch) {
            continue;
        }
        let key = ch.encode_utf8(&mut buf);
        let splines = atlas.glyphs.get(key).map(|g| g.splines.as_slice());
        let entry = match splines {
            Some(sp) if !sp.is_empty() => {
                let (geo, lo, hi) = scaled_glyph_curve(sp, layout.final_font_size);
                (geo, pivot_from_bounds(params.pivot_mode, lo, hi))
            }
            _ => (Arc::clone(&empty_geo), Vec3::ZERO),
        };
        glyph_cache.insert(ch, entry);
    }
    let mut instances = Vec::with_capacity(layout.positions.len());
    for (i, &pos) in layout.positions.iter().enumerate() {
        let ch = layout.chars[i];
        let (geo, pivot) = glyph_cache
            .get(&ch)
            .cloned()
            .unwrap_or_else(|| (Arc::clone(&empty_geo), Vec3::ZERO));
        let mut attributes = BTreeMap::new();
        if let Some(name) = line_attr {
            attributes.insert(name.to_owned(), AttrValue::Int(layout.lines[i]));
        }
        if let Some(name) = word_attr {
            attributes.insert(name.to_owned(), AttrValue::Int(layout.words[i]));
        }
        if let Some(name) = pivot_attr {
            attributes.insert(name.to_owned(), AttrValue::Vec3(pivot));
        }
        instances.push(PlacedInstance {
            position_zup: Vec3::new(pos.x, pos.y, 0.0),
            rotation_euler_zup: Vec3::ZERO,
            scale_zup: Vec3::ONE,
            source: InstanceSource::InlineGeometry(geo),
            attributes,
        });
    }
    (
        GeoData {
            instances,
            ..GeoData::default()
        },
        remainder,
    )
}
