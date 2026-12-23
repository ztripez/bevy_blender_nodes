//! CPU image sampling for `ShaderNodeTexImage`, following Cycles' CPU image interpolation.

use crate::WrapMode;
use bevy_math::{Vec2, Vec3, Vec4};

/// Image texels for CPU evaluation, as stored: before color space decoding.
///
/// Rows run bottom to top, as Blender stores images, so texel `(0, 0)` is at UV `(0, 0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct SampledImage {
    /// Width in texels.
    pub width: u32,
    /// Height in texels.
    pub height: u32,
    /// `width * height` RGBA texels, row-major from the bottom row.
    pub texels: Vec<[f32; 4]>,
}

/// Cycles' `wrap_periodic`.
fn wrap_periodic(x: i32, width: i32) -> i32 {
    x.rem_euclid(width)
}

/// Cycles' `wrap_mirror`.
fn wrap_mirror(x: i32, width: i32) -> i32 {
    let m = (x + i32::from(x < 0)).abs() % (2 * width);
    if m >= width { 2 * width - m - 1 } else { m }
}

fn wrap(x: i32, width: i32, mode: WrapMode) -> i32 {
    match mode {
        WrapMode::Periodic => wrap_periodic(x, width),
        WrapMode::Clamp => x.clamp(0, width - 1),
        WrapMode::Mirror => wrap_mirror(x, width),
    }
}

impl SampledImage {
    fn texel(&self, x: i32, y: i32) -> Vec4 {
        let index = y as usize * self.width as usize + x as usize;
        self.texels
            .get(index)
            .map_or(Vec4::ZERO, |t| Vec4::from_array(*t))
    }

    /// Samples at Blender UV `uv` like Cycles' CPU `interp_closest` or `interp_linear`.
    /// The result is in the image's stored encoding.
    pub fn sample(&self, uv: Vec2, mode: WrapMode, closest: bool) -> Vec4 {
        let (w, h) = (self.width as i32, self.height as i32);
        if w <= 0 || h <= 0 || self.texels.len() < (w * h) as usize {
            return Vec4::ZERO;
        }
        if closest {
            let ix = wrap((uv.x * w as f32).floor() as i32, w, mode);
            let iy = wrap((uv.y * h as f32).floor() as i32, h, mode);
            return self.texel(ix, iy);
        }
        let x = uv.x * w as f32 - 0.5;
        let y = uv.y * h as f32 - 0.5;
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let (ix, iy) = (fx as i32, fy as i32);
        let (x0, x1) = (wrap(ix, w, mode), wrap(ix + 1, w, mode));
        let (y0, y1) = (wrap(iy, h, mode), wrap(iy + 1, h, mode));
        (1.0 - ty) * (1.0 - tx) * self.texel(x0, y0)
            + (1.0 - ty) * tx * self.texel(x1, y0)
            + ty * (1.0 - tx) * self.texel(x0, y1)
            + ty * tx * self.texel(x1, y1)
    }
}

/// Cycles' Box projection weights for the X, Y and Z facing projections, from the object-space
/// normal `n` and `projection_blend`.
pub fn box_projection_weights(n: Vec3, blend: f32) -> Vec3 {
    let mut n = n.abs();
    n /= n.x + n.y + n.z;
    let limit = 0.5 * (1.0 + blend);
    let mut weight = Vec3::ZERO;
    if n.x > limit * (n.x + n.y) && n.x > limit * (n.x + n.z) {
        weight.x = 1.0;
    } else if n.y > limit * (n.x + n.y) && n.y > limit * (n.y + n.z) {
        weight.y = 1.0;
    } else if n.z > limit * (n.x + n.z) && n.z > limit * (n.y + n.z) {
        weight.z = 1.0;
    } else if blend > 0.0 {
        let side = |a: f32, b: f32| (((a / (a + b)) - 0.5 * (1.0 - blend)) / blend).clamp(0.0, 1.0);
        if n.z < (1.0 - limit) * (n.y + n.x) {
            weight.x = side(n.x, n.y);
            weight.y = 1.0 - weight.x;
        } else if n.x < (1.0 - limit) * (n.y + n.z) {
            weight.y = side(n.y, n.z);
            weight.z = 1.0 - weight.y;
        } else if n.y < (1.0 - limit) * (n.x + n.z) {
            weight.x = side(n.x, n.z);
            weight.z = 1.0 - weight.x;
        } else {
            let corner = |a: f32| ((2.0 - limit) * a + (limit - 1.0)) / (2.0 * limit - 1.0);
            weight = Vec3::new(corner(n.x), corner(n.y), corner(n.z));
        }
    } else {
        // Cycles' "desperate mode": no valid choice, so fall back to one side.
        weight.x = 1.0;
    }
    weight
}

/// The three Box projection UVs for position `co` (X, Y and Z facing), flipped by the sign of
/// the object-space normal `n` so that no texture appears mirrored.
pub fn box_projection_uvs(co: Vec3, n: Vec3) -> [Vec2; 3] {
    [
        Vec2::new(if n.x < 0.0 { 1.0 - co.y } else { co.y }, co.z),
        Vec2::new(if n.y > 0.0 { 1.0 - co.x } else { co.x }, co.z),
        Vec2::new(if n.z > 0.0 { 1.0 - co.y } else { co.y }, co.x),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker() -> SampledImage {
        // 2x2: bottom row black, white; top row red, green.
        SampledImage {
            width: 2,
            height: 2,
            texels: vec![
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
            ],
        }
    }

    #[test]
    fn texel_centres_read_exact_values() {
        let img = checker();
        let at = |u, v| img.sample(Vec2::new(u, v), WrapMode::Clamp, false);
        assert_eq!(at(0.25, 0.25), Vec4::new(0.0, 0.0, 0.0, 1.0));
        assert_eq!(at(0.75, 0.75), Vec4::new(0.0, 1.0, 0.0, 1.0));
        // Halfway between the two bottom texels.
        assert_eq!(at(0.5, 0.25), Vec4::new(0.5, 0.5, 0.5, 1.0));
        // Repeat wraps the left edge onto the right column.
        let wrapped = img.sample(Vec2::new(0.0, 0.25), WrapMode::Periodic, false);
        assert_eq!(wrapped, Vec4::new(0.5, 0.5, 0.5, 1.0));
        assert_eq!(
            img.sample(Vec2::new(0.99, 0.01), WrapMode::Periodic, true),
            Vec4::ONE
        );
    }

    #[test]
    fn box_weights_pick_the_facing_side() {
        assert_eq!(box_projection_weights(Vec3::Z, 0.0), Vec3::Z);
        assert_eq!(box_projection_weights(-Vec3::X, 0.3), Vec3::X);
        let w = box_projection_weights(Vec3::new(1.0, 1.0, 0.0), 0.5);
        assert!((w.x - 0.5).abs() < 1e-6 && (w.y - 0.5).abs() < 1e-6, "{w}");
        assert!(((w.x + w.y + w.z) - 1.0).abs() < 1e-6);
    }
}
