//! Geometry Nodes `Image Texture` sampling, ported from Blender's `node_geo_image_texture.cc`.

use bevy_blender_nodes_ir::GeoImageIr;
use bevy_math::Vec3;

/// `interpolation` of the node: `Linear`.
pub const INTERP_LINEAR: u8 = 0;
/// `interpolation` of the node: `Closest`.
pub const INTERP_CLOSEST: u8 = 1;
/// `interpolation` of the node: `Cubic` (and `Smart`, which Blender samples as cubic).
pub const INTERP_CUBIC: u8 = 2;
/// `extension` of the node: `Repeat`.
pub const EXT_REPEAT: u8 = 0;
/// `extension` of the node: `Extend`.
pub const EXT_EXTEND: u8 = 1;
/// `extension` of the node: `Clip`.
pub const EXT_CLIP: u8 = 2;
/// `extension` of the node: `Mirror`.
pub const EXT_MIRROR: u8 = 3;

type Px = [f32; 4];

fn wrap_periodic(x: i32, width: i32) -> i32 {
    x.rem_euclid(width)
}

fn wrap_clamp(x: i32, width: i32) -> i32 {
    x.clamp(0, width - 1)
}

fn wrap_mirror(x: i32, width: i32) -> i32 {
    let m = (x + i32::from(x < 0)).abs() % (2 * width);
    if m >= width { 2 * width - m - 1 } else { m }
}

fn frac(x: f32) -> (f32, i32) {
    let i = x as i32 - i32::from(x < 0.0);
    let f = x - i as f32;
    (f, i)
}

fn lookup(img: &GeoImageIr, x: i32, y: i32) -> Px {
    let (Ok(w), Ok(h)) = (i32::try_from(img.width), i32::try_from(img.height)) else {
        return [0.0; 4];
    };
    if x < 0 || y < 0 || x >= w || y >= h {
        return [0.0; 4];
    }
    let at = (y as usize * img.width as usize + x as usize) * 4;
    img.pixels
        .get(at..at + 4)
        .map_or([0.0; 4], |p| [p[0], p[1], p[2], p[3]])
}

fn madd(acc: Px, p: Px, w: f32) -> Px {
    [
        acc[0] + p[0] * w,
        acc[1] + p[1] * w,
        acc[2] + p[2] * w,
        acc[3] + p[3] * w,
    ]
}

fn dims(img: &GeoImageIr) -> (i32, i32) {
    (
        i32::try_from(img.width).unwrap_or(0),
        i32::try_from(img.height).unwrap_or(0),
    )
}

fn closest(img: &GeoImageIr, px: f32, py: f32, ext: u8) -> Px {
    let (w, h) = dims(img);
    let (tx, ix) = frac(px * w as f32);
    let (ty, iy) = frac(py * h as f32);
    match ext {
        EXT_REPEAT => lookup(img, wrap_periodic(ix, w), wrap_periodic(iy, h)),
        EXT_CLIP | EXT_EXTEND => {
            if ext == EXT_CLIP
                && (tx < 0.0
                    || ty < 0.0
                    || tx > 1.0
                    || ty > 1.0
                    || ix < 0
                    || iy < 0
                    || ix > w
                    || iy > h)
            {
                return [0.0; 4];
            }
            lookup(img, wrap_clamp(ix, w), wrap_clamp(iy, h))
        }
        EXT_MIRROR => lookup(img, wrap_mirror(ix, w), wrap_mirror(iy, h)),
        _ => [0.0; 4],
    }
}

fn linear(img: &GeoImageIr, px: f32, py: f32, ext: u8) -> Px {
    let (w, h) = dims(img);
    let (nfx, mut pix) = frac(px * w as f32 - 0.5);
    let (nfy, mut piy) = frac(py * h as f32 - 0.5);
    let (nix, niy);
    match ext {
        EXT_CLIP => {
            nix = pix + 1;
            niy = piy + 1;
        }
        EXT_EXTEND => {
            nix = wrap_clamp(pix + 1, w);
            niy = wrap_clamp(piy + 1, h);
            pix = wrap_clamp(pix, w);
            piy = wrap_clamp(piy, h);
        }
        EXT_MIRROR => {
            nix = wrap_mirror(pix + 1, w);
            niy = wrap_mirror(piy + 1, h);
            pix = wrap_mirror(pix, w);
            piy = wrap_mirror(piy, h);
        }
        _ => {
            pix = wrap_periodic(pix, w);
            piy = wrap_periodic(piy, h);
            nix = wrap_periodic(pix + 1, w);
            niy = wrap_periodic(piy + 1, h);
        }
    }
    let (ptx, pty) = (1.0 - nfx, 1.0 - nfy);
    let mut out = madd([0.0; 4], lookup(img, pix, piy), ptx * pty);
    out = madd(out, lookup(img, nix, piy), nfx * pty);
    out = madd(out, lookup(img, pix, niy), ptx * nfy);
    madd(out, lookup(img, nix, niy), nfx * nfy)
}

fn cubic_weights(t: f32) -> [f32; 4] {
    [
        (((-1.0 / 6.0) * t + 0.5) * t - 0.5) * t + (1.0 / 6.0),
        ((0.5 * t - 1.0) * t) * t + (2.0 / 3.0),
        ((-0.5 * t + 0.5) * t + 0.5) * t + (1.0 / 6.0),
        (1.0 / 6.0) * t * t * t,
    ]
}

/// Four cubic taps around `p` along one axis, or `None` for an unsupported extension.
fn cubic_taps(p: i32, size: i32, ext: u8) -> Option<[i32; 4]> {
    let wrap: fn(i32, i32) -> i32 = match ext {
        EXT_REPEAT => wrap_periodic,
        EXT_CLIP => |x, _| x,
        EXT_EXTEND => wrap_clamp,
        EXT_MIRROR => wrap_mirror,
        _ => return None,
    };
    // Blender wraps the centre tap first for Repeat; the others step from the wrapped centre.
    let c = if ext == EXT_REPEAT {
        wrap_periodic(p, size)
    } else {
        p
    };
    let centre = if ext == EXT_MIRROR || ext == EXT_EXTEND {
        wrap(c, size)
    } else {
        c
    };
    Some([
        wrap(c - 1, size),
        centre,
        wrap(c + 1, size),
        wrap(c + 2, size),
    ])
}

fn cubic(img: &GeoImageIr, px: f32, py: f32, ext: u8) -> Px {
    let (w, h) = dims(img);
    let (tx, pix) = frac(px * w as f32 - 0.5);
    let (ty, piy) = frac(py * h as f32 - 0.5);
    let (Some(xc), Some(yc)) = (cubic_taps(pix, w, ext), cubic_taps(piy, h, ext)) else {
        return [0.0; 4];
    };
    let (u, v) = (cubic_weights(tx), cubic_weights(ty));
    let mut out = [0.0; 4];
    for (row, vw) in yc.iter().zip(v) {
        let mut line = [0.0; 4];
        for (col, uw) in xc.iter().zip(u) {
            line = madd(line, lookup(img, *col, *row), uw);
        }
        out = madd(out, line, vw);
    }
    out
}

/// Samples `img` at `uv` like Blender's geometry `Image Texture`, returning premultiplied RGBA.
/// A missing or empty image yields zero.
#[must_use]
pub fn sample_geo_image(
    img: Option<&GeoImageIr>,
    interpolation: u8,
    extension: u8,
    uv: Vec3,
) -> Px {
    let Some(img) = img.filter(|i| i.width > 0 && i.height > 0) else {
        return [0.0; 4];
    };
    let mut c = match interpolation {
        INTERP_CLOSEST => closest(img, uv.x, uv.y, extension),
        INTERP_CUBIC => cubic(img, uv.x, uv.y, extension),
        _ => linear(img, uv.x, uv.y, extension),
    };
    match img.alpha_mode.as_str() {
        "STRAIGHT" => {
            // Blender's `straight_to_premul_v4`.
            let a = c[3];
            c = [c[0] * a, c[1] * a, c[2] * a, a];
        }
        "NONE" => c[3] = 1.0,
        _ => {}
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker() -> GeoImageIr {
        // 2x2: bottom row red, green; top row blue, white.
        GeoImageIr {
            width: 2,
            height: 2,
            pixels: vec![
                1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            ],
            alpha_mode: "PREMUL".into(),
            has_alpha: true,
            frame_count: 1,
            fps: 0.0,
        }
    }

    fn close(a: [f32; 4], b: [f32; 4]) {
        assert!(
            a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6),
            "{a:?} != {b:?}"
        );
    }

    #[test]
    fn closest_and_linear_match_blender_formulas() {
        let img = checker();
        let s = |i, e, x, y| sample_geo_image(Some(&img), i, e, Vec3::new(x, y, 0.0));
        close(
            s(INTERP_CLOSEST, EXT_REPEAT, 0.75, 0.25),
            [0.0, 1.0, 0.0, 1.0],
        );
        close(
            s(INTERP_CLOSEST, EXT_REPEAT, 1.25, -0.75),
            [1.0, 0.0, 0.0, 1.0],
        );
        close(s(INTERP_CLOSEST, EXT_CLIP, 1.5, 0.25), [0.0; 4]);
        close(
            s(INTERP_LINEAR, EXT_EXTEND, 0.5, 0.25),
            [0.5, 0.5, 0.0, 1.0],
        );
        close(s(INTERP_LINEAR, EXT_CLIP, 0.25, 0.0), [0.5, 0.0, 0.0, 0.5]);
        assert_eq!(wrap_mirror(-1, 2), 0);
        assert_eq!(wrap_mirror(2, 2), 1);
    }

    /// A 4x1 byte image exported as the exporter does (`IMB_float_from_byte`): sRGB texels are
    /// linearized, then every texel is premultiplied.
    fn bytes(srgb: bool, alpha_mode: &str) -> GeoImageIr {
        const TEXELS: [[u8; 4]; 4] = [
            [0, 64, 128, 255],
            [255, 191, 32, 128],
            [100, 200, 50, 0],
            [10, 20, 30, 64],
        ];
        let decode = |b: u8| {
            let c = f32::from(b) / 255.0;
            if !srgb {
                c
            } else if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let pixels = TEXELS
            .iter()
            .flat_map(|t| {
                let a = f32::from(t[3]) / 255.0;
                [decode(t[0]) * a, decode(t[1]) * a, decode(t[2]) * a, a]
            })
            .collect();
        GeoImageIr {
            width: 4,
            height: 1,
            pixels,
            alpha_mode: alpha_mode.into(),
            has_alpha: true,
            frame_count: 1,
            fps: 0.0,
        }
    }

    fn near(a: [f32; 4], b: [f32; 4], tolerance: f32) {
        assert!(
            a.iter().zip(b).all(|(x, y)| (x - y).abs() < tolerance),
            "{a:?} != {b:?}"
        );
    }

    /// Colors Blender 5.2.0 sampled from the same bytes at `(x, 0.5)` with `Extend`.
    #[test]
    fn byte_images_sample_like_blender() {
        let at = |img: &GeoImageIr, interpolation, x| {
            sample_geo_image(Some(img), interpolation, EXT_EXTEND, Vec3::new(x, 0.5, 0.0))
        };
        // A data color space is channel packed: the exported premultiplication is all.
        let data = bytes(false, "CHANNEL_PACKED");
        let exact = 2e-6;
        near(
            at(&data, INTERP_CLOSEST, 0.375),
            [0.501_961, 0.375_978, 0.062_991, 0.501_961],
            exact,
        );
        near(
            at(&data, INTERP_LINEAR, 0.25),
            [0.250_98, 0.313_479, 0.282_476, 0.750_98],
            exact,
        );
        near(
            at(&data, INTERP_LINEAR, 0.5),
            [0.250_98, 0.187_989, 0.031_496, 0.250_98],
            exact,
        );
        near(
            at(&data, INTERP_CUBIC, 0.3),
            [0.296_241, 0.310_402, 0.214_2, 0.648_907],
            exact,
        );
        // Straight sRGB is premultiplied again after sampling; Blender's byte curve differs from
        // the analytic one by up to 2.5e-5.
        let straight = bytes(true, "STRAIGHT");
        let curve = 5e-5;
        near(
            at(&straight, INTERP_CLOSEST, 0.375),
            [0.251_971, 0.131_27, 0.003_639, 0.501_961],
            curve,
        );
        near(
            at(&straight, INTERP_LINEAR, 0.25),
            [0.188_486, 0.117_447, 0.083_774, 0.750_98],
            curve,
        );
        near(
            at(&straight, INTERP_CUBIC, 0.3),
            [0.192_237, 0.111_883, 0.052_175, 0.648_907],
            curve,
        );
        let premul = bytes(true, "PREMUL");
        near(
            at(&premul, INTERP_CUBIC, 0.3),
            [0.296_248, 0.172_418, 0.080_404, 0.648_907],
            curve,
        );
        let opaque = bytes(true, "NONE");
        near(
            at(&opaque, INTERP_LINEAR, 0.5),
            [0.250_986, 0.130_757, 0.003_625, 1.0],
            curve,
        );
    }

    #[test]
    fn cubic_weights_sum_to_one() {
        let img = checker();
        let c = sample_geo_image(
            Some(&img),
            INTERP_CUBIC,
            EXT_EXTEND,
            Vec3::new(0.4, 0.6, 0.0),
        );
        assert!((c[3] - 1.0).abs() < 1e-6);
    }
}
