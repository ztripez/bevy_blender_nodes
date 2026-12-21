//! Cycles-exact 2D image interpolation (`Linear`, `Closest`, `Cubic`), extension addressing
//! (`Repeat`, `Extend`, `Clip`, `Mirror`), and 3-plane `BOX` triplanar projection.

use crate::{
    TextureEncoding, WrapMode,
    math::{srgb_to_linear, unit_or_z},
};
use bevy_math::{Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};

/// Texel filter mode matching Blender `ShaderNodeTexImage` / `ShaderNodeTexEnvironment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ImageInterpolation {
    /// Bilinear 2x2 texel interpolation (`INTERPOLATION_LINEAR`).
    #[default]
    Linear,
    /// Nearest-neighbor texel lookup (`INTERPOLATION_CLOSEST`).
    Closest,
    /// Bicubic 4x4 B-spline interpolation (`INTERPOLATION_CUBIC` / `INTERPOLATION_SMART`).
    Cubic,
}

/// UV out-of-bounds extension mode matching Cycles `ExtensionType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ImageExtension {
    /// Tile coordinates periodically (`EXTENSION_REPEAT`).
    #[default]
    Repeat,
    /// Clamp coordinates to edge texels (`EXTENSION_EXTEND`).
    Extend,
    /// Return transparent black `(0, 0, 0, 0)` outside `[0, 1]` (`EXTENSION_CLIP`).
    Clip,
    /// Reflect coordinates across integer boundaries (`EXTENSION_MIRROR`).
    Mirror,
}

impl ImageExtension {
    /// Maps a [`WrapMode`] to the corresponding [`ImageExtension`].
    pub const fn from_wrap_mode(wrap: WrapMode) -> Self {
        match wrap {
            WrapMode::Periodic => Self::Repeat,
            WrapMode::Clamp => Self::Extend,
            WrapMode::Mirror => Self::Mirror,
        }
    }
}

/// Row-major bottom-up 2D RGBA image buffer matching Blender `bpy.types.Image.pixels`.
#[derive(Debug, Clone, PartialEq)]
pub struct SampledImage2d {
    /// Width in texels.
    pub width: u32,
    /// Height in texels.
    pub height: u32,
    /// Row-major bottom-up RGBA texels (`width * height` entries).
    pub pixels: Vec<[f32; 4]>,
}

#[inline]
fn frac_floor(x: f32) -> (i32, f32) {
    let fl = x.floor();
    (fl as i32, x - fl)
}

#[inline]
const fn wrap_periodic(x: i32, width: i32) -> i32 {
    let r = x % width;
    if r < 0 { r + width } else { r }
}

#[inline]
const fn wrap_mirror(x: i32, width: i32) -> i32 {
    let adj = if x < 0 { x + 1 } else { x };
    let m = adj.abs() % (2 * width);
    if m >= width { 2 * width - m - 1 } else { m }
}

#[inline]
fn read_texel(img: &SampledImage2d, x: i32, y: i32, w: i32) -> Vec4 {
    let idx = (y * w + x) as usize;
    img.pixels
        .get(idx)
        .copied()
        .map_or(Vec4::ZERO, Vec4::from_array)
}

#[inline]
fn read_clip(img: &SampledImage2d, x: i32, y: i32, w: i32, h: i32) -> Vec4 {
    if x < 0 || x >= w || y < 0 || y >= h {
        Vec4::ZERO
    } else {
        read_texel(img, x, y, w)
    }
}

#[inline]
const fn wrap_coord(ix: i32, span: i32, ext: ImageExtension) -> i32 {
    match ext {
        ImageExtension::Repeat => wrap_periodic(ix, span),
        ImageExtension::Extend => {
            if ix < 0 {
                0
            } else if ix >= span {
                span - 1
            } else {
                ix
            }
        }
        ImageExtension::Mirror => wrap_mirror(ix, span),
        ImageExtension::Clip => ix,
    }
}

fn interp_closest(img: &SampledImage2d, x: f32, y: f32, ext: ImageExtension) -> Vec4 {
    let (w, h) = (img.width as i32, img.height as i32);
    let (ix, _) = frac_floor(x);
    let (iy, _) = frac_floor(y);
    if ext == ImageExtension::Clip {
        return read_clip(img, ix, iy, w, h);
    }
    read_texel(img, wrap_coord(ix, w, ext), wrap_coord(iy, h, ext), w)
}

fn interp_linear(img: &SampledImage2d, x: f32, y: f32, ext: ImageExtension) -> Vec4 {
    let (w, h) = (img.width as i32, img.height as i32);
    let (ix, tx) = frac_floor(x - 0.5);
    let (iy, ty) = frac_floor(y - 0.5);
    if ext == ImageExtension::Clip {
        if ix < -1 || ix >= w || iy < -1 || iy >= h {
            return Vec4::ZERO;
        }
        let c00 = read_clip(img, ix, iy, w, h);
        let c10 = read_clip(img, ix + 1, iy, w, h);
        let c01 = read_clip(img, ix, iy + 1, w, h);
        let c11 = read_clip(img, ix + 1, iy + 1, w, h);
        return (1.0 - ty) * ((1.0 - tx) * c00 + tx * c10) + ty * ((1.0 - tx) * c01 + tx * c11);
    }
    let (x0, x1) = (wrap_coord(ix, w, ext), wrap_coord(ix + 1, w, ext));
    let (y0, y1) = (wrap_coord(iy, h, ext), wrap_coord(iy + 1, h, ext));
    let c00 = read_texel(img, x0, y0, w);
    let c10 = read_texel(img, x1, y0, w);
    let c01 = read_texel(img, x0, y1, w);
    let c11 = read_texel(img, x1, y1, w);
    (1.0 - ty) * ((1.0 - tx) * c00 + tx * c10) + ty * ((1.0 - tx) * c01 + tx * c11)
}

#[inline]
fn cubic_weights(t: f32) -> [f32; 4] {
    [
        (((-1.0 / 6.0) * t + 0.5) * t - 0.5) * t + (1.0 / 6.0),
        ((0.5 * t - 1.0) * t) * t + (2.0 / 3.0),
        ((-0.5 * t + 0.5) * t + 0.5) * t + (1.0 / 6.0),
        (1.0 / 6.0) * t * t * t,
    ]
}

fn interp_cubic(img: &SampledImage2d, x: f32, y: f32, ext: ImageExtension) -> Vec4 {
    let (w, h) = (img.width as i32, img.height as i32);
    let (ix, tx) = frac_floor(x - 0.5);
    let (iy, ty) = frac_floor(y - 0.5);
    if ext == ImageExtension::Clip && (ix < -2 || ix > w || iy < -2 || iy > h) {
        return Vec4::ZERO;
    }
    let xc = [
        wrap_coord(ix - 1, w, ext),
        wrap_coord(ix, w, ext),
        wrap_coord(ix + 1, w, ext),
        wrap_coord(ix + 2, w, ext),
    ];
    let yc = [
        wrap_coord(iy - 1, h, ext),
        wrap_coord(iy, h, ext),
        wrap_coord(iy + 1, h, ext),
        wrap_coord(iy + 2, h, ext),
    ];
    let u = cubic_weights(tx);
    let v = cubic_weights(ty);
    let mut acc = Vec4::ZERO;
    for row in 0..4 {
        let mut row_sum = Vec4::ZERO;
        for col in 0..4 {
            row_sum += u[col] * read_clip(img, xc[col], yc[row], w, h);
        }
        acc += v[row] * row_sum;
    }
    acc
}

/// Samples `img` at UV `(u, v)` and applies Cycles unassociation + transfer decode.
pub fn sample_decoded_2d(
    img: &SampledImage2d,
    uv: Vec2,
    interp: ImageInterpolation,
    ext: ImageExtension,
    encoding: TextureEncoding,
    unassociate_alpha: bool,
) -> (Vec3, f32) {
    if img.width == 0 || img.height == 0 || img.pixels.is_empty() {
        return (Vec3::ZERO, 0.0);
    }
    let x = uv.x * (img.width as f32);
    let y = uv.y * (img.height as f32);
    let mut r = match interp {
        ImageInterpolation::Closest => interp_closest(img, x, y, ext),
        ImageInterpolation::Linear => interp_linear(img, x, y, ext),
        ImageInterpolation::Cubic => interp_cubic(img, x, y, ext),
    };
    let alpha = r.w;
    if unassociate_alpha && (alpha - 1.0).abs() > 0.0 && alpha.abs() > 0.0 {
        r /= alpha;
        r.w = alpha;
    }
    let rgb_raw = r.truncate();
    let rgb = match encoding {
        TextureEncoding::Linear => rgb_raw,
        TextureEncoding::Srgb => srgb_to_linear(rgb_raw),
        TextureEncoding::TangentNormal => unit_or_z(rgb_raw * 2.0 - Vec3::ONE),
    };
    (rgb, r.w)
}

/// Computes Cycles 7-zone barycentric triplanar weights for `svm_node_tex_image_box`.
pub fn box_projection_weights(n_obj: Vec3, blend: f32) -> Vec3 {
    let mut n = n_obj.abs();
    let sum = n.x + n.y + n.z;
    if sum <= 1e-12 {
        return Vec3::X;
    }
    n /= sum;
    let limit = f32::midpoint(1.0, blend);
    if n.x > limit * (n.x + n.y) && n.x > limit * (n.x + n.z) {
        Vec3::X
    } else if n.y > limit * (n.x + n.y) && n.y > limit * (n.y + n.z) {
        Vec3::Y
    } else if n.z > limit * (n.x + n.z) && n.z > limit * (n.y + n.z) {
        Vec3::Z
    } else if blend > 0.0 {
        if n.z < (1.0 - limit) * (n.y + n.x) {
            let wx = ((n.x / (n.x + n.y) - 0.5 * (1.0 - blend)) / blend).clamp(0.0, 1.0);
            Vec3::new(wx, 1.0 - wx, 0.0)
        } else if n.x < (1.0 - limit) * (n.y + n.z) {
            let wy = ((n.y / (n.y + n.z) - 0.5 * (1.0 - blend)) / blend).clamp(0.0, 1.0);
            Vec3::new(0.0, wy, 1.0 - wy)
        } else if n.y < (1.0 - limit) * (n.x + n.z) {
            let wx = ((n.x / (n.x + n.z) - 0.5 * (1.0 - blend)) / blend).clamp(0.0, 1.0);
            Vec3::new(wx, 0.0, 1.0 - wx)
        } else {
            let denom = 2.0 * limit - 1.0;
            Vec3::new(
                ((2.0 - limit) * n.x + (limit - 1.0)) / denom,
                ((2.0 - limit) * n.y + (limit - 1.0)) / denom,
                ((2.0 - limit) * n.z + (limit - 1.0)) / denom,
            )
        }
    } else {
        Vec3::X
    }
}

/// Evaluates Cycles `svm_node_tex_image_box` triplanar projection on `img`.
#[expect(
    clippy::too_many_arguments,
    reason = "matches Cycles svm_node_tex_image_box parameter list"
)]
pub fn sample_decoded_box(
    img: &SampledImage2d,
    co: Vec3,
    signed_n: Vec3,
    blend: f32,
    interp: ImageInterpolation,
    ext: ImageExtension,
    encoding: TextureEncoding,
    unassociate_alpha: bool,
) -> (Vec3, f32) {
    let w = box_projection_weights(signed_n, blend);
    let mut rgb = Vec3::ZERO;
    let mut alpha = 0.0_f32;
    if w.x > 0.0 {
        let uv = Vec2::new(if signed_n.x < 0.0 { 1.0 - co.y } else { co.y }, co.z);
        let (c, a) = sample_decoded_2d(img, uv, interp, ext, encoding, unassociate_alpha);
        rgb += w.x * c;
        alpha += w.x * a;
    }
    if w.y > 0.0 {
        let uv = Vec2::new(if signed_n.y > 0.0 { 1.0 - co.x } else { co.x }, co.z);
        let (c, a) = sample_decoded_2d(img, uv, interp, ext, encoding, unassociate_alpha);
        rgb += w.y * c;
        alpha += w.y * a;
    }
    if w.z > 0.0 {
        let uv = Vec2::new(if signed_n.z > 0.0 { 1.0 - co.y } else { co.y }, co.x);
        let (c, a) = sample_decoded_2d(img, uv, interp, ext, encoding, unassociate_alpha);
        rgb += w.z * c;
        alpha += w.z * a;
    }
    (rgb, alpha)
}
