//! Cycles `White Noise`, `Magic`, `Brick` and `Gabor` textures, evaluated on the CPU.
//!
//! Formulas follow `intern/cycles/kernel/svm/{white_noise,magic,brick,gabor}.h` and
//! `intern/cycles/util/hash.h` of Blender `5.2`. The WGSL twins live in `wesl_patterns.wgsl`.

use crate::procedural::{hash_uint1, hash_uint2, hash_uint3, hash_uint4};
use bevy_math::{Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, SQRT_2, TAU};

const UNIT: f32 = 1.0 / u32::MAX as f32;

fn hash1(k: f32) -> f32 {
    hash_uint1(k.to_bits()) as f32 * UNIT
}

fn hash2(x: f32, y: f32) -> f32 {
    hash_uint2(x.to_bits(), y.to_bits()) as f32 * UNIT
}

fn hash3(x: f32, y: f32, z: f32) -> f32 {
    hash_uint3(x.to_bits(), y.to_bits(), z.to_bits()) as f32 * UNIT
}

fn hash4(k: Vec4) -> f32 {
    hash_uint4(k.x.to_bits(), k.y.to_bits(), k.z.to_bits(), k.w.to_bits()) as f32 * UNIT
}

/// Both outputs of the White Noise texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhiteNoise {
    /// The `Value` output in `[0, 1]`.
    pub value: f32,
    /// The `Color` output in `[0, 1]^3`.
    pub color: Vec3,
}

/// White Noise of `p`, reading `w` alone (`1`), `xy` (`2`), `xyz` (`3`) or `xyzw` (`4`).
pub fn white_noise(p: Vec4, dimensions: u8) -> WhiteNoise {
    let (value, color) = match dimensions {
        1 => {
            let value = hash1(p.w);
            (value, Vec3::new(value, hash2(p.w, 1.0), hash2(p.w, 2.0)))
        }
        2 => {
            let value = hash2(p.x, p.y);
            let color = Vec3::new(value, hash3(p.x, p.y, 1.0), hash3(p.x, p.y, 2.0));
            (value, color)
        }
        3 => {
            let value = hash3(p.x, p.y, p.z);
            let shifted = |w| hash4(p.truncate().extend(w));
            (value, Vec3::new(value, shifted(1.0), shifted(2.0)))
        }
        _ => {
            let value = hash4(p);
            let g = hash4(Vec4::new(p.z, p.x, p.w, p.y));
            let b = hash4(Vec4::new(p.w, p.z, p.y, p.x));
            (value, Vec3::new(value, g, b))
        }
    };
    WhiteNoise { value, color }
}

/// The Magic texture `Color`; its `Fac` output is the average of the channels.
pub fn magic(p: Vec3, scale: f32, distortion: f32, depth: u8) -> Vec3 {
    let q = p * scale;
    let [px, py, pz] = [q.x % TAU, q.y % TAU, q.z % TAU];
    let mut x = ((px + py + pz) * 5.0).sin();
    let mut y = ((-px + py - pz) * 5.0).cos();
    let mut z = -((-px - py + pz) * 5.0).cos();
    let mut d = distortion;
    if depth > 0 {
        x *= d;
        y *= d;
        z *= d;
        y = -(x - y + z).cos();
        y *= d;
        // Each further level rewrites one component from the other two.
        for level in 1..depth.min(10) {
            match level {
                1 => x = (x - y - z).cos() * d,
                2 => z = (-x - y - z).sin() * d,
                3 => x = -(-x + y - z).cos() * d,
                4 => y = -(-x + y + z).sin() * d,
                5 => y = -(-x + y + z).cos() * d,
                6 => x = (x + y + z).cos() * d,
                7 => z = (x + y - z).sin() * d,
                8 => x = -(-x - y + z).cos() * d,
                _ => y = -(x - y + z).sin() * d,
            }
        }
    }
    if d != 0.0 {
        d *= 2.0;
        x /= d;
        y /= d;
        z /= d;
    }
    Vec3::new(0.5 - x, 0.5 - y, 0.5 - z)
}

/// Socket values of the Brick texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrickParams {
    /// First brick color.
    pub color1: Vec3,
    /// Second brick color.
    pub color2: Vec3,
    /// Mortar color.
    pub mortar: Vec3,
    /// Coordinate multiplier.
    pub scale: f32,
    /// Mortar half width in brick space.
    pub mortar_size: f32,
    /// Width of the smooth brick-to-mortar transition, relative to the mortar size.
    pub mortar_smooth: f32,
    /// Offset added to the random per-brick color mix.
    pub bias: f32,
    /// Brick width.
    pub brick_width: f32,
    /// Row height.
    pub row_height: f32,
}

/// Node properties of the Brick texture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrickLayout {
    /// Row shift as a fraction of the brick width.
    pub offset: f32,
    /// Shift every Nth row.
    pub offset_frequency: i32,
    /// Width multiplier of squashed rows.
    pub squash: f32,
    /// Squash every Nth row.
    pub squash_frequency: i32,
}

impl Default for BrickLayout {
    fn default() -> Self {
        Self {
            offset: 0.5,
            offset_frequency: 2,
            squash: 1.0,
            squash_frequency: 2,
        }
    }
}

/// Both outputs of the Brick texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Brick {
    /// The `Color` output.
    pub color: Vec3,
    /// The `Fac` output: `1` inside mortar.
    pub fac: f32,
}

/// Cycles' integer hash used for the per-brick tint.
fn brick_noise(n: u32) -> f32 {
    let n = n.wrapping_add(1013) & 0x7fff_ffff;
    let n = (n >> 13) ^ n;
    let inner = n
        .wrapping_mul(n)
        .wrapping_mul(60_493)
        .wrapping_add(19_990_303);
    let nn = n.wrapping_mul(inner).wrapping_add(1_376_312_589) & 0x7fff_ffff;
    0.5 * (nn as f32 / 1_073_741_824.0)
}

/// The Brick texture at `p`.
pub fn brick(p: Vec3, params: &BrickParams, layout: BrickLayout) -> Brick {
    let p = p * params.scale;
    let row = (p.y / params.row_height).floor() as i32;
    let mut width = params.brick_width;
    let mut offset = 0.0;
    if layout.offset_frequency != 0 && layout.squash_frequency != 0 {
        if row % layout.squash_frequency == 0 {
            width *= layout.squash;
        }
        if row % layout.offset_frequency == 0 {
            offset = width * layout.offset;
        }
    }
    let column = ((p.x + offset) / width).floor() as i32;
    let x = (p.x + offset) - width * column as f32;
    let y = p.y - params.row_height * row as f32;
    let seed = row.wrapping_shl(16).wrapping_add(column & 0xffff);
    let tint = (brick_noise(seed as u32) + params.bias).clamp(0.0, 1.0);

    let edge = x.min(y).min(width - x).min(params.row_height - y);
    let fac = if edge >= params.mortar_size {
        0.0
    } else if params.mortar_smooth == 0.0 {
        1.0
    } else {
        let t = 1.0 - edge / params.mortar_size;
        if t < params.mortar_smooth {
            let t = t / params.mortar_smooth;
            (3.0 - 2.0 * t) * t * t
        } else {
            1.0
        }
    };
    let body = if fac >= 1.0 {
        params.color1
    } else {
        params.color1 * (1.0 - tint) + params.color2 * tint
    };
    Brick {
        color: body * (1.0 - fac) + params.mortar * fac,
        fac,
    }
}

/// Socket values of the Gabor texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaborParams {
    /// Coordinate multiplier.
    pub scale: f32,
    /// Kernel frequency.
    pub frequency: f32,
    /// `1` follows [`Self::orientation`] exactly, `0` is isotropic.
    pub anisotropy: f32,
    /// The 3D direction, or the 2D angle in `x`.
    pub orientation: Vec3,
}

/// All outputs of the Gabor texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gabor {
    /// The `Value` output.
    pub value: f32,
    /// The `Phase` output in `[0, 1]`.
    pub phase: f32,
    /// The `Intensity` output.
    pub intensity: f32,
}

/// Selected output of the Gabor texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GaborOutput {
    /// The `Value` output.
    Value,
    /// The `Phase` output.
    Phase,
    /// The `Intensity` output.
    Intensity,
}

impl Gabor {
    /// The value of one output socket.
    pub const fn output(self, output: GaborOutput) -> f32 {
        match output {
            GaborOutput::Value => self.value,
            GaborOutput::Phase => self.phase,
            GaborOutput::Intensity => self.intensity,
        }
    }
}

const IMPULSES: u8 = 8;

fn gabor_envelope(distance_squared: f32) -> f32 {
    (-PI * distance_squared).exp() * (0.5 + 0.5 * (PI * distance_squared).cos())
}

fn phasor(magnitude: f32, angle: f32) -> Vec2 {
    Vec2::new(angle.cos(), angle.sin()) * magnitude
}

fn gabor_cell_2d(cell: Vec2, position: Vec2, frequency: f32, isotropy: f32, base: f32) -> Vec2 {
    let mut sum = Vec2::ZERO;
    for i in 0..IMPULSES {
        let seed = f32::from(i) * 3.0;
        let random = (hash3(cell.x, cell.y, seed) - 0.5) * PI;
        let orientation = base + random * isotropy;
        let s = seed + 1.0;
        let center = Vec2::new(hash3(cell.x, cell.y, s), hash3(s, cell.x, cell.y));
        let local = position - center;
        if local.length_squared() >= 1.0 {
            continue;
        }
        let weight = if hash3(cell.x, cell.y, seed + 2.0) < 0.5 {
            -1.0
        } else {
            1.0
        };
        let angle = TAU * local.dot(phasor(frequency, orientation));
        sum += weight * phasor(gabor_envelope(local.length_squared()), angle);
    }
    sum
}

fn gabor_orientation_3d(base: Vec3, isotropy: f32, seed: Vec4) -> Vec3 {
    if isotropy == 0.0 {
        return base;
    }
    let planar = base.truncate().length();
    let mut inclination = base.z.acos();
    // Cycles divides by zero for a direction along `z`; the azimuth is arbitrary there.
    let cosine = if planar > 0.0 { base.x / planar } else { 1.0 };
    let mut azimuth = if base.y < 0.0 { -1.0 } else { 1.0 } * cosine.acos();
    let random_a = hash4(seed) * PI;
    let random_b = hash4(Vec4::new(seed.z, seed.x, seed.w, seed.y)) * PI;
    inclination += random_a * isotropy;
    azimuth += random_b * isotropy;
    Vec3::new(
        inclination.sin() * azimuth.cos(),
        inclination.sin() * azimuth.sin(),
        inclination.cos(),
    )
}

fn gabor_cell_3d(cell: Vec3, position: Vec3, frequency: f32, isotropy: f32, base: Vec3) -> Vec2 {
    let mut sum = Vec2::ZERO;
    for i in 0..IMPULSES {
        let seed = f32::from(i) * 3.0;
        let orientation = gabor_orientation_3d(base, isotropy, cell.extend(seed));
        let k = cell.extend(seed + 1.0);
        let center = Vec3::new(
            hash4(k),
            hash4(Vec4::new(k.z, k.x, k.w, k.y)),
            hash4(Vec4::new(k.w, k.z, k.y, k.x)),
        );
        let local = position - center;
        if local.length_squared() >= 1.0 {
            continue;
        }
        let weight = if hash4(cell.extend(seed + 2.0)) < 0.5 {
            -1.0
        } else {
            1.0
        };
        let angle = TAU * local.dot(frequency * orientation);
        sum += weight * phasor(gabor_envelope(local.length_squared()), angle);
    }
    sum
}

fn gabor_outputs(sum: Vec2, integral_of_kernel_squared: f32) -> Gabor {
    let deviation = (f32::from(IMPULSES) * 0.5 * integral_of_kernel_squared).sqrt();
    let normalization = 6.0 * deviation;
    Gabor {
        value: (sum.y / normalization) * 0.5 + 0.5,
        phase: (sum.y.atan2(sum.x) + PI) / TAU,
        intensity: sum.length() / normalization,
    }
}

/// The 2D Gabor texture at `p` (`z` is ignored).
pub fn gabor_2d(p: Vec3, params: &GaborParams) -> Gabor {
    let coordinates = p.truncate() * params.scale;
    let isotropy = 1.0 - params.anisotropy.clamp(0.0, 1.0);
    let frequency = params.frequency.max(0.001);
    let cell = coordinates.floor();
    let local = coordinates - cell;
    let mut sum = Vec2::ZERO;
    for j in -1_i8..=1 {
        for i in -1_i8..=1 {
            let offset = Vec2::new(f32::from(i), f32::from(j));
            sum += gabor_cell_2d(
                cell + offset,
                local - offset,
                frequency,
                isotropy,
                params.orientation.x,
            );
        }
    }
    gabor_outputs(sum, 0.25)
}

/// The 3D Gabor texture at `p`.
pub fn gabor_3d(p: Vec3, params: &GaborParams) -> Gabor {
    let coordinates = p * params.scale;
    let isotropy = 1.0 - params.anisotropy.clamp(0.0, 1.0);
    let frequency = params.frequency.max(0.001);
    let orientation = params.orientation.normalize_or_zero();
    let cell = coordinates.floor();
    let local = coordinates - cell;
    let mut sum = Vec2::ZERO;
    for k in -1_i8..=1 {
        for j in -1_i8..=1 {
            for i in -1_i8..=1 {
                let offset = Vec3::new(f32::from(i), f32::from(j), f32::from(k));
                sum += gabor_cell_3d(
                    cell + offset,
                    local - offset,
                    frequency,
                    isotropy,
                    orientation,
                );
            }
        }
    }
    gabor_outputs(sum, 1.0 / (4.0 * SQRT_2))
}
