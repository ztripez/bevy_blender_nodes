//! Port of Blender 5.2's 3D text layout (`vfont_to_curve` in `blenkernel/intern/vfont_curve.cc`)
//! for one text box, without text on a curve, styles, kerning edits or a text cursor.

use bevy_blender_nodes_ir::FontIr;
use bevy_math::Vec2;

use super::{AlignX, AlignY, Overflow, TextParams};

const SCALE_ITERATIONS: i32 = 20;
const SCALE_THRESHOLD: f32 = 0.0001;

/// Layout of one character (Blender's `CharTrans`).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct CharTrans {
    pub offset: Vec2,
    pub line: i32,
    pub char_nr: i32,
    pub word: i32,
    pub do_break: bool,
    pub is_overflow: bool,
}

/// Per-line data for alignment (Blender's `TempLineInfo`).
#[derive(Debug, Clone, Copy, Default)]
struct LineInfo {
    x_min: f32,
    x_max: f32,
    char_nr: i32,
    wspace_nr: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Init,
    Bisect,
    ScaleOnce,
    Done,
}

/// Scale-to-fit iteration state (Blender's `VFontToCurveIter`).
struct Iteration {
    remaining: i32,
    scale_to_fit: f32,
    bisect: (f32, f32),
    word_wrap: bool,
    status: Status,
}

/// Result of a full layout: one entry per character plus the terminator.
pub(super) struct Layout {
    pub chars: Vec<CharTrans>,
    pub font_size: f32,
}

/// Advance width of `code`, using Blender's placeholder width for a glyph the font lacks.
pub(super) fn char_width(font: &FontIr, code: u32) -> f32 {
    font.glyphs
        .get(&code)
        .and_then(|g| g.width)
        .unwrap_or(0.5 * font.em())
}

/// Lays out `text` like `BKE_vfont_to_curve_ex` with mode `FO_DUPLI`.
pub(super) fn layout(text: &[u32], font: &FontIr, params: &TextParams) -> Layout {
    let mut iter = Iteration {
        remaining: SCALE_ITERATIONS,
        scale_to_fit: 1.0,
        bisect: (0.0, 0.0),
        word_wrap: true,
        status: Status::Init,
    };
    loop {
        let pass = Pass::new(text, font, params, &iter).run();
        pass.update_iteration(params, &mut iter);
        if !matches!(iter.status, Status::ScaleOnce | Status::Bisect) {
            return Layout {
                font_size: pass.font_size,
                chars: pass.ct,
            };
        }
    }
}

fn safe_divide(a: f32, b: f32) -> f32 {
    if b == 0.0 { 0.0 } else { a / b }
}

/// One `vfont_to_curve` pass at a fixed scale.
struct Pass<'a> {
    mem: Vec<u32>,
    font: &'a FontIr,
    params: &'a TextParams,
    font_size: f32,
    word_wrap: bool,
    /// Text box size divided by the font size (`tb_scale`).
    tb_w: f32,
    tb_h: f32,
    xtrax: f32,
    xtrax_contract: bool,
    ct: Vec<CharTrans>,
    lines: Vec<LineInfo>,
    last_line: i32,
    lnr: i32,
    longest_line_length: f32,
}

impl<'a> Pass<'a> {
    fn new(text: &[u32], font: &'a FontIr, params: &'a TextParams, iter: &Iteration) -> Self {
        let font_size = params.size * iter.scale_to_fit;
        let inv = safe_divide(1.0, font_size);
        let mut mem = text.to_vec();
        mem.push(0);
        let xtrax_contract = params.char_spacing < 1.0;
        let xtrax = if xtrax_contract {
            params.char_spacing - 1.0
        } else {
            0.5 * params.char_spacing - 0.5
        };
        Self {
            ct: vec![CharTrans::default(); mem.len()],
            lines: vec![LineInfo::default(); text.len() * 2 + 1],
            mem,
            font,
            params,
            font_size,
            word_wrap: iter.word_wrap,
            tb_w: params.box_width * inv,
            tb_h: params.box_height * inv,
            xtrax,
            xtrax_contract,
            last_line: -1,
            lnr: 0,
            longest_line_length: 0.0,
        }
    }

    fn xtrax_with(&self, twidth: f32) -> f32 {
        if self.xtrax_contract {
            self.xtrax * twidth
        } else {
            self.xtrax
        }
    }

    fn run(mut self) -> Self {
        let use_textbox = self.tb_w != 0.0;
        self.place_chars();
        self.align_x(use_textbox);
        self.align_y();
        self
    }

    /// Searches back from `i` for a space or hyphen to wrap at, as Blender does.
    /// Returns the new `(i, cnr, wsnr, wnr, offset_x)` when a break was inserted.
    fn find_break(&mut self, i: usize, cnr: i32, wsnr: i32) -> Option<(usize, i32, i32, i32, f32)> {
        let slen = self.mem.len() - 1;
        let mut j = i;
        while self.mem[j] != u32::from('\n') && !self.ct[j].do_break {
            if j == 0 {
                if i == slen {
                    // A single word that cannot break behaves like a zero-height text box.
                    self.tb_h = 0.0;
                }
                return None;
            }
            if self.mem[j] == u32::from(' ') || self.mem[j] == u32::from('-') {
                let back = (i - (j - 1)) as i32;
                let wsnr = if self.mem[j] == u32::from(' ') {
                    wsnr - 1
                } else {
                    wsnr + 1
                };
                let i = j - 1;
                self.ct[i + 1].do_break = true;
                return Some((i, cnr - back, wsnr, self.ct[i].word, self.ct[i].offset.x));
            }
            j -= 1;
        }
        None
    }

    fn place_chars(&mut self) {
        let slen = self.mem.len() - 1;
        let linedist = self.params.line_spacing;
        let (mut cnr, mut wsnr, mut wnr) = (0_i32, 0_i32, 0_i32);
        let mut offset = Vec2::ZERO;
        let mut twidth = 0.0_f32;
        let mut current_line_length = 0.0_f32;
        let mut in_space = true;
        let mut i = 0;
        while i <= slen {
            let code = self.mem[i];
            let is_line_end = code == u32::from('\n') || code == 0;
            let is_space = [' ', '\n', '\r', '\t']
                .iter()
                .any(|c| u32::from(*c) == code);
            if is_space && !in_space {
                wnr += 1;
            }
            in_space = is_space;
            self.ct[i].word = wnr;
            twidth = if is_line_end {
                0.0
            } else {
                char_width(self.font, code)
            };
            if self.tb_w != 0.0
                && !self.ct[i].do_break
                && self.word_wrap
                && offset.x + twidth > self.tb_w
                && let Some((ni, ncnr, nwsnr, nwnr, x)) = self.find_break(i, cnr, wsnr)
            {
                (i, cnr, wsnr, wnr, offset.x) = (ni, ncnr, nwsnr, nwnr, x);
                if self.tb_h == 0.0 {
                    self.ct[i + 1].is_overflow = true;
                }
                continue;
            }
            let ct = &mut self.ct[i];
            if is_line_end || ct.do_break {
                ct.offset = offset;
                ct.line = self.lnr;
                ct.char_nr = cnr;
                offset.y -= linedist;
                let x_min = offset.x - self.xtrax_with(twidth);
                self.lines[self.lnr as usize] = LineInfo {
                    x_min,
                    x_max: self.tb_w,
                    char_nr: cnr,
                    wspace_nr: wsnr,
                };
                if self.tb_h != 0.0 && -offset.y > self.tb_h - linedist && self.last_line == -1 {
                    self.last_line = self.lnr + 1;
                    self.ct[i].is_overflow = true;
                }
                current_line_length += offset.x;
                if self.ct[i].do_break {
                    current_line_length += twidth;
                } else {
                    self.longest_line_length = self.longest_line_length.max(current_line_length);
                    current_line_length = 0.0;
                }
                offset.x = 0.0;
                self.lnr += 1;
                cnr = 0;
                wsnr = 0;
            } else if code == u32::from('\t') {
                ct.offset = offset;
                ct.line = self.lnr;
                ct.char_nr = cnr;
                cnr += 1;
                let tabfac = offset.x + 0.01;
                offset.x = 2.0 * (tabfac / 2.0).ceil();
            } else {
                ct.offset = offset;
                ct.line = self.lnr;
                ct.char_nr = cnr;
                cnr += 1;
                let wsfac = if code == u32::from(' ') {
                    wsnr += 1;
                    self.params.word_spacing
                } else {
                    1.0
                };
                offset.x += twidth * wsfac * 1.0 + self.xtrax_with(twidth);
            }
            i += 1;
        }
        current_line_length += offset.x + twidth;
        self.longest_line_length = self.longest_line_length.max(current_line_length);
    }

    fn align_x(&mut self, use_textbox: bool) {
        let lnr = self.lnr as usize;
        match self.params.align_x {
            AlignX::Right | AlignX::Center => {
                let half = self.params.align_x == AlignX::Center;
                for li in &mut self.lines[..lnr] {
                    li.x_min = li.x_max - li.x_min;
                    if half {
                        li.x_min /= 2.0;
                    }
                }
                for ct in &mut self.ct {
                    ct.offset.x += self.lines[ct.line as usize].x_min;
                }
            }
            AlignX::Flush if use_textbox => {
                for li in &mut self.lines[..lnr] {
                    li.x_min = li.x_max - li.x_min;
                    if li.char_nr > 1 {
                        li.x_min /= (li.char_nr - 1) as f32;
                    }
                }
                for ct in &mut self.ct {
                    ct.offset.x += ct.char_nr as f32 * self.lines[ct.line as usize].x_min;
                }
            }
            AlignX::Justify if use_textbox => self.justify(),
            AlignX::Left | AlignX::Flush | AlignX::Justify => {}
        }
    }

    fn justify(&mut self) {
        let slen = self.mem.len() - 1;
        let newline = u32::from('\n');
        let mut curofs = 0.0_f32;
        for i in 0..=slen {
            let mut j = i;
            while self.mem[j] != 0 && self.mem[j] != newline && !self.ct[j].do_break && j < slen {
                j += 1;
            }
            if self.mem[j] != newline && self.ct[j].do_break {
                if self.mem[i] == u32::from(' ') && !self.ct[i].do_break {
                    let li = self.lines[self.ct[i].line as usize];
                    curofs += (li.x_max - li.x_min) / li.wspace_nr as f32;
                }
                self.ct[i].offset.x += curofs;
            }
            if self.mem[i] == newline || self.ct[i].do_break {
                curofs = 0.0;
            }
        }
    }

    fn align_y(&mut self) {
        let align = self.params.align_y;
        if align == AlignY::TopBaseline {
            return;
        }
        let linedist = self.params.line_spacing;
        let (ascent, descent, em) = (self.font.ascent, self.font.descent, self.font.em());
        let yoff = if self.tb_h == 0.0 {
            let lines = (self.lnr - 1) as f32;
            match align {
                AlignY::TopBaseline => 0.0,
                AlignY::Top => -ascent,
                AlignY::Middle => (em + lines * linedist) * 0.5 - ascent,
                AlignY::BottomBaseline => lines * linedist,
                AlignY::Bottom => lines * linedist + descent,
            }
        } else {
            let slen = self.mem.len() - 1;
            let mut lines = self.ct[slen].line - self.ct[0].line + 1;
            if self.params.overflow == Overflow::Truncate && self.last_line != -1 {
                lines = self.last_line - self.ct[0].line;
            }
            let lines = (lines - 1) as f32;
            self.tb_w = self.params.box_width * (1.0 / self.font_size);
            self.tb_h = self.params.box_height * (1.0 / self.font_size);
            match align {
                AlignY::TopBaseline => 0.0,
                AlignY::Top => 1.0 - ascent,
                AlignY::Middle => (em + lines * linedist) * 0.5 - ascent - self.tb_h * 0.5 + 1.0,
                AlignY::BottomBaseline => 1.0 + lines * linedist - self.tb_h,
                AlignY::Bottom => 1.0 + lines * linedist - self.tb_h + descent,
            }
        };
        for ct in &mut self.ct {
            ct.offset.y += yoff;
        }
    }

    /// Scale-to-fit bookkeeping at the end of `vfont_to_curve`.
    fn update_iteration(&self, params: &TextParams, iter: &mut Iteration) {
        let overflowing = self.last_line != -1 && self.lnr > self.last_line;
        let total_text_height = self.lnr as f32 * params.line_spacing;
        if iter.status == Status::ScaleOnce {
            iter.status = Status::Done;
        } else if params.overflow != Overflow::ScaleToFit || (self.tb_h == 0.0 && self.tb_w == 0.0)
        {
        } else if self.tb_w == 0.0 {
            if overflowing {
                iter.scale_to_fit = self.tb_h / total_text_height;
                iter.status = Status::ScaleOnce;
                iter.word_wrap = false;
            }
        } else if self.tb_h == 0.0 {
            if self.longest_line_length > self.tb_w {
                iter.scale_to_fit = self.tb_w / self.longest_line_length;
                iter.status = Status::ScaleOnce;
                iter.word_wrap = false;
            }
        } else if iter.status == Status::Init {
            let valid = params.box_width != 0.0 && params.box_height != 0.0;
            if valid && overflowing {
                iter.bisect = (self.tb_h / total_text_height, 1.0);
                iter.status = Status::Bisect;
            }
        } else {
            let mut valid = false;
            if overflowing {
                iter.bisect.1 = iter.scale_to_fit;
            } else {
                iter.bisect.0 = iter.scale_to_fit;
                valid = true;
            }
            iter.scale_to_fit = (iter.bisect.1 + iter.bisect.0) * 0.5;
            let exhausted = iter.remaining == 0;
            iter.remaining -= 1;
            if exhausted || iter.bisect.1 - iter.bisect.0 < params.size * SCALE_THRESHOLD {
                if valid {
                    iter.status = Status::Done;
                } else {
                    iter.scale_to_fit = iter.bisect.0;
                    iter.status = Status::ScaleOnce;
                }
            }
        }
    }
}
