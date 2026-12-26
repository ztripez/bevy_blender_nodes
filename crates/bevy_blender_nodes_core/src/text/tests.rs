use super::*;
use bevy_blender_nodes_ir::{BezierPointIr, BezierSplineIr, GlyphIr};

/// A font with Blender's default metrics where every glyph is a unit square of `width`.
fn font(widths: &[(char, f32)]) -> FontIr {
    let square = |w: f32| CurveObjectIr {
        material_slots: Vec::new(),
        without_radius: false,
        name: String::new(),
        splines: vec![BezierSplineIr {
            spline_type: Some("POLY".into()),
            resolution_u: 12,
            cyclic: true,
            points: [[0.0, 0.0], [w, 0.0], [w, 0.7], [0.0, 0.7]]
                .iter()
                .map(|&[x, y]| BezierPointIr {
                    co: [x, y, 0.0],
                    handle_left: [x, y, 0.0],
                    handle_right: [x, y, 0.0],
                    radius: 1.0,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }],
        attributes: Vec::new(),
    };
    FontIr {
        builtin: true,
        ascent: 0.8,
        descent: 0.2,
        glyphs: widths
            .iter()
            .map(|&(c, w)| {
                let outline = if c == ' ' {
                    CurveObjectIr::default()
                } else {
                    square(w)
                };
                (
                    u32::from(c),
                    GlyphIr {
                        width: Some(w),
                        outline,
                    },
                )
            })
            .collect(),
    }
}

fn params() -> TextParams {
    TextParams {
        size: 1.0,
        char_spacing: 1.0,
        word_spacing: 1.0,
        line_spacing: 1.0,
        ..TextParams::default()
    }
}

/// Lays out a non-empty string.
fn lay(text: &str, font: &FontIr, params: &TextParams) -> TextLayout {
    let Some(layout) = layout_text(text, font, params) else {
        panic!("layout of `{text}` failed");
    };
    layout
}

fn assert_close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

#[test]
fn advances_by_glyph_width_and_spacing() {
    let f = font(&[('a', 0.5), ('b', 0.25), (' ', 0.3)]);
    let l = lay("ab a", &f, &params());
    let xs: Vec<f32> = l.positions.iter().map(|p| p.x).collect();
    assert_eq!(xs, [0.0, 0.5, 0.75, 1.05]);
    assert_eq!(l.words, [0, 0, 1, 1]);
    // Character spacing 2 adds half an em after every character.
    let wide = TextParams {
        char_spacing: 2.0,
        ..params()
    };
    let l = lay("ab", &f, &wide);
    assert_close(l.positions[1].x, 1.0);
}

#[test]
fn wraps_at_spaces_and_truncates_to_the_box() {
    let f = font(&[('a', 0.5), (' ', 0.3)]);
    let boxed = TextParams {
        box_width: 1.2,
        box_height: 2.5,
        overflow: Overflow::Truncate,
        ..params()
    }
    .normalized();
    let l = lay("aa aa aa", &f, &boxed);
    assert_eq!(&l.lines[..6], &[0, 0, 0, 1, 1, 1]);
    assert_close(l.positions[3].y, -1.0);
    assert_eq!(l.remainder, "aa");
    assert_eq!(l.chars.len(), 6);
}

#[test]
fn aligns_lines_and_rows() {
    let f = font(&[('a', 0.5)]);
    let centered = TextParams {
        align_x: AlignX::Center,
        align_y: AlignY::Top,
        ..params()
    };
    let l = lay("aa\na", &f, &centered);
    assert_eq!(l.positions[0], Vec3::new(-0.5, -0.8, 0.0));
    assert_eq!(l.positions[3], Vec3::new(-0.25, -1.8, 0.0));
}

#[test]
fn scale_to_fit_shrinks_a_long_line() {
    let f = font(&[('a', 0.5)]);
    let fit = TextParams {
        box_width: 1.0,
        overflow: Overflow::ScaleToFit,
        ..params()
    }
    .normalized();
    let l = lay("aaaa", &f, &fit);
    assert_close(l.font_size, 0.5);
    assert_close(l.positions[3].x, 0.75);
}

#[test]
fn builds_shared_scaled_references_with_attributes() {
    let f = font(&[('a', 0.5), (' ', 0.3)]);
    let outputs = TextOutputs {
        line: "\0line".into(),
        word: String::new(),
        pivot: "\0pivot".into(),
    };
    let sized = TextParams {
        size: 2.0,
        ..params()
    };
    let geo = string_to_curves("a a", &f, &sized, PivotMode::TopRight, &outputs);
    assert_eq!(geo.instances.len(), 3);
    assert_eq!(geo.instances[2].position_zup, Vec3::new(1.6, 0.0, 0.0));
    let pivot = geo.instances[0].attributes.get("\0pivot").copied();
    assert_eq!(pivot, Some(AttrValue::Vec3(Vec3::new(1.0, 1.4, 0.0))));
    let space = geo.instances[1].attributes.get("\0pivot").copied();
    assert_eq!(space, Some(AttrValue::Vec3(Vec3::ZERO)));
    assert!(
        string_to_curves("", &f, &sized, PivotMode::Midpoint, &outputs)
            .instances
            .is_empty()
    );
    assert_eq!(unsupported_chars("a\nb", &f), ['b']);
}
