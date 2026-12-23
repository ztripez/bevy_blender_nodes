//! Cycles-exact CPU procedural evaluation for Blender Mapping, Noise, Wave, Voronoi, and
//! texture projection nodes (`openpbr-core`).

use crate::expr::{
    BlenderNoiseType, TexProjectionKind, VectorMappingType, VoronoiFeature, VoronoiMetric,
    VoronoiOutput, WaveBandsDir, WaveKind, WaveProfile, WaveRingsDir,
};
use bevy_math::{EulerRot, Mat3, Vec3, Vec4};
use std::f32::consts::{PI, TAU};

mod rounding;
pub(crate) use rounding::{Bli, CyclesCpu, Rounding};

#[inline]
pub(crate) fn eval_vector_mapping(
    v: Vec3,
    loc: Vec3,
    rot: Vec3,
    scale: Vec3,
    kind: VectorMappingType,
) -> Vec3 {
    let r = Mat3::from_euler(EulerRot::ZYX, rot.z, rot.y, rot.x);
    let safe_div = |a: Vec3, b: Vec3| {
        Vec3::new(
            if b.x == 0.0 { 0.0 } else { a.x / b.x },
            if b.y == 0.0 { 0.0 } else { a.y / b.y },
            if b.z == 0.0 { 0.0 } else { a.z / b.z },
        )
    };
    match kind {
        VectorMappingType::Point => r * (v * scale) + loc,
        VectorMappingType::Texture => safe_div(r.transpose() * (v - loc), scale),
        VectorMappingType::Vector => r * (v * scale),
        VectorMappingType::Normal => (r * safe_div(v, scale)).normalize_or_zero(),
    }
}

#[inline]
pub(crate) fn eval_tex_projection(co: Vec3, kind: TexProjectionKind) -> Vec3 {
    match kind {
        TexProjectionKind::Tube => {
            let p = (co - Vec3::splat(0.5)) * 2.0;
            let len = (p.x * p.x + p.y * p.y).sqrt();
            if len > 0.0 {
                Vec3::new(
                    (1.0 - (p.x / len).atan2(p.y / len) / PI) * 0.5,
                    f32::midpoint(p.z, 1.0),
                    0.0,
                )
            } else {
                Vec3::ZERO
            }
        }
        TexProjectionKind::Sphere => {
            let p = (co - Vec3::splat(0.5)) * 2.0;
            let l = p.length_squared();
            if l > 0.0 {
                let u = if p.x == 0.0 && p.y == 0.0 {
                    0.0
                } else {
                    0.5 - p.x.atan2(p.y) / TAU
                };
                let v = 1.0 - (p.z / l.sqrt()).clamp(-1.0, 1.0).acos() / PI;
                Vec3::new(u, v, 0.0)
            } else {
                Vec3::ZERO
            }
        }
        TexProjectionKind::Equirectangular => {
            let dir = co.normalize_or_zero();
            if dir.length_squared() == 0.0 {
                return Vec3::ZERO;
            }
            let u = 0.5 - dir.y.atan2(dir.x) / TAU;
            let v = 1.0 - (dir.z / dir.length()).clamp(-1.0, 1.0).acos() / PI;
            Vec3::new(u, v, 0.0)
        }
        TexProjectionKind::MirrorBall => {
            let mut dir = co.normalize_or_zero();
            dir.y -= 1.0;
            let denom = -0.5 * dir.y;
            if denom > 0.0 {
                dir *= 0.5 / denom.sqrt();
            } else {
                dir = Vec3::ZERO;
            }
            Vec3::new(f32::midpoint(dir.x, 1.0), f32::midpoint(dir.z, 1.0), 0.0)
        }
    }
}

/* ==== Cycles Jenkins Lookup3 & PCG Hashes ==== */

#[inline]
fn rot_mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    let sub = u32::wrapping_sub;
    let add = u32::wrapping_add;
    *a = sub(*a, *c) ^ c.rotate_left(4);
    *c = add(*c, *b);
    *b = sub(*b, *a) ^ a.rotate_left(6);
    *a = add(*a, *c);
    *c = sub(*c, *b) ^ b.rotate_left(8);
    *b = add(*b, *a);
    *a = sub(*a, *c) ^ c.rotate_left(16);
    *c = add(*c, *b);
    *b = sub(*b, *a) ^ a.rotate_left(19);
    *a = add(*a, *c);
    *c = sub(*c, *b) ^ b.rotate_left(4);
    *b = add(*b, *a);
}

#[inline]
fn rot_final(mut a: u32, mut b: u32, mut c: u32) -> u32 {
    for &(shift_c, shift_a, shift_b) in &[(14, 11, 25), (16, 4, 14)] {
        c = (c ^ b).wrapping_sub(b.rotate_left(shift_c));
        a = (a ^ c).wrapping_sub(c.rotate_left(shift_a));
        b = (b ^ a).wrapping_sub(a.rotate_left(shift_b));
    }
    (c ^ b).wrapping_sub(b.rotate_left(24))
}

#[inline]
pub(crate) fn hash_uint1(kx: u32) -> u32 {
    let base = 0xdead_beef_u32.wrapping_add(17);
    rot_final(base.wrapping_add(kx), base, base)
}

#[inline]
pub(crate) fn hash_uint2(kx: u32, ky: u32) -> u32 {
    let base = 0xdead_beef_u32.wrapping_add(21);
    rot_final(base.wrapping_add(kx), base.wrapping_add(ky), base)
}

#[inline]
pub(crate) fn hash_uint3(kx: u32, ky: u32, kz: u32) -> u32 {
    let base = 0xdead_beef_u32.wrapping_add(25);
    rot_final(
        base.wrapping_add(kx),
        base.wrapping_add(ky),
        base.wrapping_add(kz),
    )
}

#[inline]
pub(crate) fn hash_uint4(kx: u32, ky: u32, kz: u32, kw: u32) -> u32 {
    let base = 0xdead_beef_u32.wrapping_add(29);
    let mut a = base.wrapping_add(kx);
    let mut b = base.wrapping_add(ky);
    let mut c = base.wrapping_add(kz);
    rot_mix(&mut a, &mut b, &mut c);
    rot_final(a.wrapping_add(kw), b, c)
}

#[inline]
fn hash_float_to_float(k: f32) -> f32 {
    hash_uint1(k.to_bits()) as f32 * (1.0 / u32::MAX as f32)
}

#[inline]
fn hash_float2_to_float(x: f32, y: f32) -> f32 {
    hash_uint2(x.to_bits(), y.to_bits()) as f32 * (1.0 / u32::MAX as f32)
}

#[inline]
fn hash_float_to_vec3(k: f32) -> Vec3 {
    Vec3::new(
        hash_float_to_float(k),
        hash_float2_to_float(k, 1.0),
        hash_float2_to_float(k, 2.0),
    )
}

#[inline]
fn hash_pcg2d(mut v: [i32; 2]) -> [i32; 2] {
    v[0] = v[0].wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    v[1] = v[1].wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(1_664_525));
    v[1] = v[1].wrapping_add(v[0].wrapping_mul(1_664_525));
    v[0] ^= v[0] >> 16;
    v[1] ^= v[1] >> 16;
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(1_664_525));
    v[1] = v[1].wrapping_add(v[0].wrapping_mul(1_664_525));
    [v[0] & 0x7FFF_FFFF, v[1] & 0x7FFF_FFFF]
}

#[inline]
fn hash_pcg3d(mut v: [i32; 3]) -> [i32; 3] {
    for c in &mut v {
        *c = c.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    }
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[2]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    for c in &mut v {
        *c ^= *c >> 16;
    }
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[2]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    [v[0] & 0x7FFF_FFFF, v[1] & 0x7FFF_FFFF, v[2] & 0x7FFF_FFFF]
}

#[inline]
fn hash_pcg4d(mut v: [i32; 4]) -> [i32; 4] {
    for c in &mut v {
        *c = c.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    }
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[3]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    v[3] = v[3].wrapping_add(v[1].wrapping_mul(v[2]));
    for c in &mut v {
        *c ^= *c >> 16;
    }
    v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[3]));
    v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
    v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
    v[3] = v[3].wrapping_add(v[1].wrapping_mul(v[2]));
    [
        v[0] & 0x7FFF_FFFF,
        v[1] & 0x7FFF_FFFF,
        v[2] & 0x7FFF_FFFF,
        v[3] & 0x7FFF_FFFF,
    ]
}

/* ==== Cycles Exact Perlin & Fractal Noise ==== */

#[inline]
fn floorfrac(x: f32) -> (i32, f32) {
    let xi = x.floor();
    (xi as i32, x - xi)
}

/// Cycles' `snoise` coordinate wrap: repeat every `100000` and correct precision above `1e6`.
#[inline]
fn wrap_noise_coord(p: f32, fmod: fn(f32) -> f32) -> f32 {
    let corr = if p.abs() >= 1_000_000.0 { 0.5 } else { 0.0 };
    fmod(p) + corr
}

#[inline]
fn wrap_1d(p: f32) -> f32 {
    wrap_noise_coord(p, |p| p % 100_000.0)
}

#[inline]
fn grad1(hash: u32, x: f32) -> f32 {
    let h = hash & 15;
    let g = (1 + (h & 7)) as f32;
    (if (h & 8) != 0 { -g } else { g }) * x
}

#[inline]
fn grad2(hash: u32, x: f32, y: f32) -> f32 {
    let h = hash & 7;
    let u = if h < 4 { x } else { y };
    let v = 2.0 * if h < 4 { y } else { x };
    (if (h & 1) != 0 { -u } else { u }) + (if (h & 2) != 0 { -v } else { v })
}

#[inline]
fn grad3(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let vt = if h == 12 || h == 14 { x } else { z };
    let v = if h < 4 { y } else { vt };
    (if (h & 1) != 0 { -u } else { u }) + (if (h & 2) != 0 { -v } else { v })
}

#[inline]
fn grad4(hash: u32, x: f32, y: f32, z: f32, w: f32) -> f32 {
    let h = hash & 31;
    let u = if h < 24 { x } else { y };
    let v = if h < 16 { y } else { z };
    let s = if h < 8 { z } else { w };
    (if (h & 1) != 0 { -u } else { u })
        + (if (h & 2) != 0 { -v } else { v })
        + (if (h & 4) != 0 { -s } else { s })
}

#[inline]
fn lerp_f(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn snoise_1d<R: Rounding>(px: f32) -> f32 {
    let (xi, fx) = floorfrac(wrap_1d(px));
    let u = R::fade1(fx);
    let x0 = xi as u32;
    let x1 = xi.wrapping_add(1) as u32;
    0.25 * R::mix1(
        grad1(hash_uint1(x0), fx),
        grad1(hash_uint1(x1), fx - 1.0),
        u,
    )
}

fn snoise_2d<R: Rounding>(px: f32, py: f32) -> f32 {
    let (xi, fx) = floorfrac(wrap_noise_coord(px, R::fmod_n));
    let (yi, fy) = floorfrac(wrap_noise_coord(py, R::fmod_n));
    let (u, v) = (R::fade_n(fx), R::fade_n(fy));
    let (x0, x1) = (xi as u32, xi.wrapping_add(1) as u32);
    let (y0, y1) = (yi as u32, yi.wrapping_add(1) as u32);
    let c0 = lerp_f(
        grad2(hash_uint2(x0, y0), fx, fy),
        grad2(hash_uint2(x1, y0), fx - 1.0, fy),
        u,
    );
    let c1 = lerp_f(
        grad2(hash_uint2(x0, y1), fx, fy - 1.0),
        grad2(hash_uint2(x1, y1), fx - 1.0, fy - 1.0),
        u,
    );
    0.6616 * lerp_f(c0, c1, v)
}

fn snoise_3d<R: Rounding>(px: f32, py: f32, pz: f32) -> f32 {
    let (xi, fx) = floorfrac(wrap_noise_coord(px, R::fmod_n));
    let (yi, fy) = floorfrac(wrap_noise_coord(py, R::fmod_n));
    let (zi, fz) = floorfrac(wrap_noise_coord(pz, R::fmod_n));
    let (u, v, w) = (R::fade_n(fx), R::fade_n(fy), R::fade_n(fz));
    let mut c = [0.0_f32; 8];
    for dz in 0..=1_i32 {
        for dy in 0..=1_i32 {
            for dx in 0..=1_i32 {
                let h = hash_uint3(
                    xi.wrapping_add(dx) as u32,
                    yi.wrapping_add(dy) as u32,
                    zi.wrapping_add(dz) as u32,
                );
                c[((dz * 2 + dy) * 2 + dx) as usize] =
                    grad3(h, fx - dx as f32, fy - dy as f32, fz - dz as f32);
            }
        }
    }
    let z0 = lerp_f(lerp_f(c[0], c[1], u), lerp_f(c[2], c[3], u), v);
    let z1 = lerp_f(lerp_f(c[4], c[5], u), lerp_f(c[6], c[7], u), v);
    0.9820 * lerp_f(z0, z1, w)
}

fn snoise_4d<R: Rounding>(p: Vec4) -> f32 {
    let (xi, fx) = floorfrac(wrap_noise_coord(p.x, R::fmod_n));
    let (yi, fy) = floorfrac(wrap_noise_coord(p.y, R::fmod_n));
    let (zi, fz) = floorfrac(wrap_noise_coord(p.z, R::fmod_n));
    let (wi, fw) = floorfrac(wrap_noise_coord(p.w, R::fmod_n));
    let (u, v, t, s) = (R::fade_n(fx), R::fade_n(fy), R::fade_n(fz), R::fade_n(fw));
    // c[dw][corner], corner = (dz * 2 + dy) * 2 + dx.
    let mut c = [[0.0_f32; 8]; 2];
    for (dw, layer) in c.iter_mut().enumerate() {
        for dz in 0..=1_i32 {
            for dy in 0..=1_i32 {
                for dx in 0..=1_i32 {
                    let h = hash_uint4(
                        xi.wrapping_add(dx) as u32,
                        yi.wrapping_add(dy) as u32,
                        zi.wrapping_add(dz) as u32,
                        wi.wrapping_add(dw as i32) as u32,
                    );
                    layer[((dz * 2 + dy) * 2 + dx) as usize] = grad4(
                        h,
                        fx - dx as f32,
                        fy - dy as f32,
                        fz - dz as f32,
                        fw - dw as f32,
                    );
                }
            }
        }
    }
    let tri = |c: &[f32; 8]| {
        let z0 = lerp_f(lerp_f(c[0], c[1], u), lerp_f(c[2], c[3], u), v);
        let z1 = lerp_f(lerp_f(c[4], c[5], u), lerp_f(c[6], c[7], u), v);
        lerp_f(z0, z1, t)
    };
    let r = if R::CYCLES {
        // Cycles' AVX `quad_mix` interpolates along W first.
        tri(&std::array::from_fn(|i| lerp_f(c[0][i], c[1][i], s)))
    } else {
        lerp_f(tri(&c[0]), tri(&c[1]), s)
    };
    0.8344 * r
}

#[inline]
fn snoise_dim<R: Rounding>(dims: u8, p: Vec4) -> f32 {
    match dims {
        1 => snoise_1d::<R>(p.w),
        2 => snoise_2d::<R>(p.x, p.y),
        3 => snoise_3d::<R>(p.x, p.y, p.z),
        _ => snoise_4d::<R>(p),
    }
}

pub(crate) fn noise_fbm<R: Rounding>(
    dims: u8,
    p: Vec4,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    normalize: bool,
) -> f32 {
    let mut fscale = 1.0_f32;
    let mut amp = 1.0_f32;
    let mut maxamp = 0.0_f32;
    let mut sum = 0.0_f32;
    let n = detail as i32;
    for _ in 0..=n {
        sum = R::madd(snoise_dim::<R>(dims, p * fscale), amp, sum);
        maxamp += amp;
        amp *= roughness;
        fscale *= lacunarity;
    }
    let rmd = detail - detail.floor();
    if rmd != 0.0 {
        let sum2 = R::madd(snoise_dim::<R>(dims, p * fscale), amp, sum);
        if normalize {
            R::mix1(
                0.5 * sum / maxamp + 0.5,
                0.5 * sum2 / (maxamp + amp) + 0.5,
                rmd,
            )
        } else {
            R::mix1(sum, sum2, rmd)
        }
    } else if normalize {
        0.5 * sum / maxamp + 0.5
    } else {
        sum
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "matches Cycles noise_select parameter list"
)]
fn noise_select<R: Rounding>(
    dims: u8,
    mut p: Vec4,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    offset: f32,
    gain: f32,
    noise_type: BlenderNoiseType,
    normalize: bool,
) -> f32 {
    let n = detail as i32;
    let rmd = detail - detail.floor();
    match noise_type {
        BlenderNoiseType::Fbm => noise_fbm::<R>(dims, p, detail, roughness, lacunarity, normalize),
        BlenderNoiseType::Multifractal => {
            let mut val = 1.0_f32;
            let mut pwr = 1.0_f32;
            for _ in 0..=n {
                val *= R::madd(pwr, snoise_dim::<R>(dims, p), 1.0);
                pwr *= roughness;
                p *= lacunarity;
            }
            if rmd != 0.0 {
                val *= R::madd(rmd * pwr, snoise_dim::<R>(dims, p), 1.0);
            }
            val
        }
        BlenderNoiseType::HeteroTerrain => {
            let mut pwr = roughness;
            let mut val = offset + snoise_dim::<R>(dims, p);
            p *= lacunarity;
            for _ in 1..=n {
                val = R::madd((snoise_dim::<R>(dims, p) + offset) * pwr, val, val);
                pwr *= roughness;
                p *= lacunarity;
            }
            if rmd != 0.0 {
                let signal = snoise_dim::<R>(dims, p) + offset;
                val = if R::CYCLES {
                    R::madd(rmd, signal * pwr * val, val)
                } else {
                    val + rmd * signal * pwr * val
                };
            }
            val
        }
        BlenderNoiseType::HybridMultifractal => {
            let mut pwr = 1.0_f32;
            let mut val = 0.0_f32;
            let mut weight = 1.0_f32;
            for _ in 0..=n {
                if weight <= 0.001 {
                    break;
                }
                weight = weight.min(1.0);
                let signal = (snoise_dim::<R>(dims, p) + offset) * pwr;
                pwr *= roughness;
                val = R::madd(weight, signal, val);
                weight *= gain * signal;
                p *= lacunarity;
            }
            if rmd != 0.0 && weight > 0.001 {
                weight = weight.min(1.0);
                let noise = snoise_dim::<R>(dims, p) + offset;
                val = if R::CYCLES {
                    R::madd(rmd * weight, noise * pwr, val)
                } else {
                    val + rmd * weight * noise * pwr
                };
            }
            val
        }
        BlenderNoiseType::RidgedMultifractal => {
            let mut pwr = roughness;
            let mut signal = offset - snoise_dim::<R>(dims, p).abs();
            signal *= signal;
            let mut val = signal;
            for _ in 1..=n {
                p *= lacunarity;
                let weight = (signal * gain).clamp(0.0, 1.0);
                signal = offset - snoise_dim::<R>(dims, p).abs();
                signal = signal * signal * weight;
                val = R::madd(signal, pwr, val);
                pwr *= roughness;
            }
            val
        }
    }
}

#[inline]
fn random_offset<R: Rounding>(dims: u8, seed: f32) -> Vec4 {
    let offset = |h: f32| R::madd(h, 100.0, 100.0);
    if dims == 1 {
        Vec4::new(0.0, 0.0, 0.0, offset(hash_float_to_float(seed)))
    } else {
        Vec4::new(
            offset(hash_float2_to_float(seed, 0.0)),
            offset(hash_float2_to_float(seed, 1.0)),
            offset(hash_float2_to_float(seed, 2.0)),
            offset(hash_float2_to_float(seed, 3.0)),
        )
    }
}

/// Evaluates Cycles `ShaderNodeTexNoise` (`Fac` or `Color`).
#[expect(
    clippy::too_many_arguments,
    reason = "matches Cycles noise_select parameter list"
)]
pub(crate) fn eval_blender_noise<R: Rounding>(
    vector: Vec3,
    w: f32,
    scale: f32,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    offset: f32,
    gain: f32,
    distortion: f32,
    dimensions: u8,
    noise_type: BlenderNoiseType,
    normalize: bool,
    output_color: bool,
) -> Vec3 {
    let detail = detail.clamp(0.0, 15.0);
    let roughness = roughness.max(0.0);
    let mut p = Vec4::new(vector.x, vector.y, vector.z, w) * scale;
    if distortion != 0.0 {
        let orig = p;
        if dimensions == 1 {
            p.w += snoise_dim::<R>(1, orig + random_offset::<R>(1, 0.0)) * distortion;
        } else {
            p.x += snoise_dim::<R>(dimensions, orig + random_offset::<R>(dimensions, 0.0))
                * distortion;
            p.y += snoise_dim::<R>(dimensions, orig + random_offset::<R>(dimensions, 1.0))
                * distortion;
            if dimensions >= 3 {
                p.z += snoise_dim::<R>(dimensions, orig + random_offset::<R>(dimensions, 2.0))
                    * distortion;
            }
            if dimensions >= 4 {
                p.w += snoise_dim::<R>(dimensions, orig + random_offset::<R>(dimensions, 3.0))
                    * distortion;
            }
        }
    }
    let val = noise_select::<R>(
        dimensions, p, detail, roughness, lacunarity, offset, gain, noise_type, normalize,
    );
    if !output_color {
        return Vec3::splat(val);
    }
    let s1 = f32::from(dimensions);
    let s2 = s1 + 1.0;
    Vec3::new(
        val,
        noise_select::<R>(
            dimensions,
            p + random_offset::<R>(dimensions, s1),
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            noise_type,
            normalize,
        ),
        noise_select::<R>(
            dimensions,
            p + random_offset::<R>(dimensions, s2),
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            noise_type,
            normalize,
        ),
    )
}

/* ==== Cycles Exact Wave Texture ==== */

/// Evaluates Cycles `ShaderNodeTexWave`.
#[expect(
    clippy::too_many_arguments,
    reason = "matches Cycles noise_select parameter list"
)]
pub(crate) fn eval_blender_wave(
    vector: Vec3,
    scale: f32,
    distortion: f32,
    detail: f32,
    detail_scale: f32,
    detail_roughness: f32,
    phase_offset: f32,
    kind: WaveKind,
    bands_dir: WaveBandsDir,
    rings_dir: WaveRingsDir,
    profile: WaveProfile,
) -> f32 {
    let p = (vector * scale + Vec3::splat(1e-6)) * 0.999_999;
    let mut n = match kind {
        WaveKind::Bands => match bands_dir {
            WaveBandsDir::X => p.x * 20.0,
            WaveBandsDir::Y => p.y * 20.0,
            WaveBandsDir::Z => p.z * 20.0,
            WaveBandsDir::Diagonal => (p.x + p.y + p.z) * 10.0,
        },
        WaveKind::Rings => {
            let rp = match rings_dir {
                WaveRingsDir::X => p * Vec3::new(0.0, 1.0, 1.0),
                WaveRingsDir::Y => p * Vec3::new(1.0, 0.0, 1.0),
                WaveRingsDir::Z => p * Vec3::new(1.0, 1.0, 0.0),
                WaveRingsDir::Spherical => p,
            };
            rp.length() * 20.0
        }
    };
    n += phase_offset;
    if distortion != 0.0 {
        let d = detail.clamp(0.0, 15.0);
        let dr = detail_roughness.max(0.0);
        let fbm = noise_fbm::<Bli>(3, (p * detail_scale).extend(0.0), d, dr, 2.0, true);
        n += distortion * (fbm * 2.0 - 1.0);
    }
    match profile {
        WaveProfile::Sine => 0.5 + 0.5 * (n - PI * 0.5).sin(),
        WaveProfile::Saw => {
            let t = n / TAU;
            t - t.floor()
        }
        WaveProfile::Triangle => {
            let t = n / TAU;
            (t - (t + 0.5).floor()).abs() * 2.0
        }
    }
}

/* ==== Cycles Exact Voronoi Texture ==== */

struct VoronoiCfg {
    dims: u8,
    feature: VoronoiFeature,
    metric: VoronoiMetric,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    smoothness: f32,
    exponent: f32,
    randomness: f32,
    normalize: bool,
    scale: f32,
}

#[derive(Clone, Copy, Default)]
struct VoronoiOut {
    distance: f32,
    color: Vec3,
    position: Vec4,
}

fn voronoi_dist_n(dims: u8, a: Vec4, b: Vec4, metric: VoronoiMetric, exp: f32) -> f32 {
    if dims == 1 {
        return (a.w - b.w).abs();
    }
    let dx = (a.x - b.x).abs();
    let dy = (a.y - b.y).abs();
    let dz = if dims >= 3 { (a.z - b.z).abs() } else { 0.0 };
    let dw = if dims >= 4 { (a.w - b.w).abs() } else { 0.0 };
    match metric {
        VoronoiMetric::Euclidean => (dx * dx + dy * dy + dz * dz + dw * dw).sqrt(),
        VoronoiMetric::Manhattan => dx + dy + dz + dw,
        VoronoiMetric::Chebychev => dx.max(dy).max(dz).max(dw),
        VoronoiMetric::Minkowski => {
            let safe_p = |v: f32| if v <= 0.0 { 0.0 } else { v.powf(exp) };
            let s = safe_p(dx)
                + safe_p(dy)
                + if dims >= 3 { safe_p(dz) } else { 0.0 }
                + if dims >= 4 { safe_p(dw) } else { 0.0 };
            if s <= 0.0 { 0.0 } else { s.powf(1.0 / exp) }
        }
    }
}

fn cell_jitter_and_color(dims: u8, cell_f: Vec4, cell_i: [i32; 4], off: [i32; 4]) -> (Vec4, Vec3) {
    let inv = 1.0 / 2_147_483_647.0_f32;
    match dims {
        1 => {
            let c = cell_f.w + off[3] as f32;
            (
                Vec4::new(0.0, 0.0, 0.0, hash_float_to_float(c)),
                hash_float_to_vec3(c),
            )
        }
        2 => {
            let h = hash_pcg2d([
                cell_i[0].wrapping_add(off[0]),
                cell_i[1].wrapping_add(off[1]),
            ]);
            let hc = hash_pcg3d([
                cell_i[0].wrapping_add(off[0]),
                cell_i[1].wrapping_add(off[1]),
                0,
            ]);
            (
                Vec4::new(h[0] as f32 * inv, h[1] as f32 * inv, 0.0, 0.0),
                Vec3::new(hc[0] as f32 * inv, hc[1] as f32 * inv, hc[2] as f32 * inv),
            )
        }
        3 => {
            let h = hash_pcg3d([
                cell_i[0].wrapping_add(off[0]),
                cell_i[1].wrapping_add(off[1]),
                cell_i[2].wrapping_add(off[2]),
            ]);
            let v = Vec3::new(h[0] as f32 * inv, h[1] as f32 * inv, h[2] as f32 * inv);
            (v.extend(0.0), v)
        }
        _ => {
            let h = hash_pcg4d([
                cell_i[0].wrapping_add(off[0]),
                cell_i[1].wrapping_add(off[1]),
                cell_i[2].wrapping_add(off[2]),
                cell_i[3].wrapping_add(off[3]),
            ]);
            let v = Vec4::new(
                h[0] as f32 * inv,
                h[1] as f32 * inv,
                h[2] as f32 * inv,
                h[3] as f32 * inv,
            );
            (v, v.truncate())
        }
    }
}

fn voronoi_loop<F: FnMut([i32; 4], Vec4)>(dims: u8, r: i32, mut f: F) {
    let rx = if dims >= 2 { -r..=r } else { 0..=0 };
    let ry = if dims >= 2 { -r..=r } else { 0..=0 };
    let rz = if dims >= 3 { -r..=r } else { 0..=0 };
    let rw = if dims == 1 || dims == 4 {
        -r..=r
    } else {
        0..=0
    };
    for w in rw {
        for z in rz.clone() {
            for y in ry.clone() {
                for x in rx.clone() {
                    let off = [x, y, z, w];
                    let off_f = Vec4::new(
                        if dims >= 2 { x as f32 } else { 0.0 },
                        if dims >= 2 { y as f32 } else { 0.0 },
                        if dims >= 3 { z as f32 } else { 0.0 },
                        if dims == 1 || dims == 4 {
                            w as f32
                        } else {
                            0.0
                        },
                    );
                    f(off, off_f);
                }
            }
        }
    }
}

fn voronoi_dim_mask(dims: u8) -> Vec4 {
    match dims {
        1 => Vec4::new(0.0, 0.0, 0.0, 1.0),
        2 => Vec4::new(1.0, 1.0, 0.0, 0.0),
        3 => Vec4::new(1.0, 1.0, 1.0, 0.0),
        _ => Vec4::ONE,
    }
}

fn voronoi_cell_base(coord: Vec4, dims: u8) -> (Vec4, Vec4, [i32; 4]) {
    let masked = match dims {
        1 => Vec4::new(0.0, 0.0, 0.0, coord.w),
        2 => Vec4::new(coord.x, coord.y, 0.0, 0.0),
        3 => Vec4::new(coord.x, coord.y, coord.z, 0.0),
        _ => coord,
    };
    let cf = masked.floor();
    let local = masked - cf;
    let ci = [cf.x as i32, cf.y as i32, cf.z as i32, cf.w as i32];
    (cf, local, ci)
}

fn voronoi_octave_fx(cfg: &VoronoiCfg, coord: Vec4) -> VoronoiOut {
    let (cf, local, ci) = voronoi_cell_base(coord, cfg.dims);
    if cfg.feature == VoronoiFeature::SmoothF1 && cfg.smoothness != 0.0 {
        let mut s_dist = 0.0_f32;
        let mut s_pos = Vec4::ZERO;
        let mut s_col = Vec3::ZERO;
        let mut started = false;
        // Blender keeps the smoothed position in `dims` components, so the correction must not
        // leak into the unused ones (a 2D position's Z stays zero).
        let mask = voronoi_dim_mask(cfg.dims);
        voronoi_loop(cfg.dims, 2, |off, off_f| {
            let (jit, col) = cell_jitter_and_color(cfg.dims, cf, ci, off);
            let pt = off_f + jit * cfg.randomness;
            let d = voronoi_dist_n(cfg.dims, pt, local, cfg.metric, cfg.exponent);
            let h = if started {
                let t = (0.5 + 0.5 * (s_dist - d) / cfg.smoothness).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            } else {
                started = true;
                1.0
            };
            let corr = cfg.smoothness * h * (1.0 - h);
            s_dist = lerp_f(s_dist, d, h) - corr;
            let corr_cp = corr / (1.0 + 3.0 * cfg.smoothness);
            s_col = s_col.lerp(col, h) - Vec3::splat(corr_cp);
            s_pos = s_pos.lerp(pt, h) - mask * corr_cp;
        });
        return VoronoiOut {
            distance: s_dist,
            color: s_col,
            position: cf + s_pos,
        };
    }
    let mut d1 = f32::MAX;
    let mut d2 = f32::MAX;
    let mut o1 = [0_i32; 4];
    let mut p1 = Vec4::ZERO;
    let mut o2 = [0_i32; 4];
    let mut p2 = Vec4::ZERO;
    voronoi_loop(cfg.dims, 1, |off, off_f| {
        let (jit, _) = cell_jitter_and_color(cfg.dims, cf, ci, off);
        let pt = off_f + jit * cfg.randomness;
        let d = voronoi_dist_n(cfg.dims, pt, local, cfg.metric, cfg.exponent);
        if d < d1 {
            d2 = d1;
            d1 = d;
            o2 = o1;
            o1 = off;
            p2 = p1;
            p1 = pt;
        } else if d < d2 {
            d2 = d;
            o2 = off;
            p2 = pt;
        }
    });
    if cfg.feature == VoronoiFeature::F2 {
        let (_, col) = cell_jitter_and_color(cfg.dims, cf, ci, o2);
        VoronoiOut {
            distance: d2,
            color: col,
            position: cf + p2,
        }
    } else {
        let (_, col) = cell_jitter_and_color(cfg.dims, cf, ci, o1);
        VoronoiOut {
            distance: d1,
            color: col,
            position: cf + p1,
        }
    }
}

fn voronoi_distance_to_edge_octave(cfg: &VoronoiCfg, coord: Vec4) -> f32 {
    let (cf, local, ci) = voronoi_cell_base(coord, cfg.dims);
    let mut vec_closest = Vec4::ZERO;
    let mut min_sq = f32::MAX;
    voronoi_loop(cfg.dims, 1, |off, off_f| {
        let (jit, _) = cell_jitter_and_color(cfg.dims, cf, ci, off);
        let vp = off_f + jit * cfg.randomness - local;
        let sq = vp.length_squared();
        if sq < min_sq {
            min_sq = sq;
            vec_closest = vp;
        }
    });
    let mut min_d = f32::MAX;
    voronoi_loop(cfg.dims, 1, |off, off_f| {
        let (jit, _) = cell_jitter_and_color(cfg.dims, cf, ci, off);
        let vp = off_f + jit * cfg.randomness - local;
        let perp = vp - vec_closest;
        let p_sq = perp.length_squared();
        if p_sq > 0.0001 {
            let d = ((vec_closest + vp) * 0.5).dot(perp / p_sq.sqrt());
            min_d = min_d.min(d);
        }
    });
    min_d
}

fn voronoi_n_sphere_radius_eval(cfg: &VoronoiCfg, coord: Vec4) -> f32 {
    let (cf, local, ci) = voronoi_cell_base(coord, cfg.dims);
    let mut closest = Vec4::ZERO;
    let mut closest_off = [0_i32; 4];
    let mut min_sq = f32::MAX;
    voronoi_loop(cfg.dims, 1, |off, off_f| {
        let (jit, _) = cell_jitter_and_color(cfg.dims, cf, ci, off);
        let pt = off_f + jit * cfg.randomness;
        let sq = (pt - local).length_squared();
        if sq < min_sq {
            min_sq = sq;
            closest = pt;
            closest_off = off;
        }
    });
    let mut min_n = f32::MAX;
    let mut closest_n = Vec4::ZERO;
    voronoi_loop(cfg.dims, 1, |off, _| {
        if off == [0, 0, 0, 0] {
            return;
        }
        let shifted = [
            off[0] + closest_off[0],
            off[1] + closest_off[1],
            off[2] + closest_off[2],
            off[3] + closest_off[3],
        ];
        let sh_f = Vec4::new(
            if cfg.dims >= 2 {
                shifted[0] as f32
            } else {
                0.0
            },
            if cfg.dims >= 2 {
                shifted[1] as f32
            } else {
                0.0
            },
            if cfg.dims >= 3 {
                shifted[2] as f32
            } else {
                0.0
            },
            if cfg.dims == 1 || cfg.dims == 4 {
                shifted[3] as f32
            } else {
                0.0
            },
        );
        let (jit, _) = cell_jitter_and_color(cfg.dims, cf, ci, shifted);
        let pt = sh_f + jit * cfg.randomness;
        let sq = (closest - pt).length_squared();
        if sq < min_n {
            min_n = sq;
            closest_n = pt;
        }
    });
    (closest_n - closest).length() * 0.5
}

fn voronoi_max_distance(cfg: &VoronoiCfg) -> f32 {
    if cfg.feature == VoronoiFeature::DistanceToEdge {
        return 0.5 + 0.5 * cfg.randomness;
    }
    let h = 0.5 + 0.5 * cfg.randomness;
    let corner = match cfg.dims {
        1 => Vec4::new(0.0, 0.0, 0.0, h),
        2 => Vec4::new(h, h, 0.0, 0.0),
        3 => Vec4::new(h, h, h, 0.0),
        _ => Vec4::splat(h),
    };
    let mult = if cfg.feature == VoronoiFeature::F2 {
        2.0
    } else {
        1.0
    };
    voronoi_dist_n(cfg.dims, Vec4::ZERO, corner, cfg.metric, cfg.exponent) * mult
}

fn eval_voronoi_d2e(cfg: &VoronoiCfg, p: Vec4, max_d: f32) -> f32 {
    let zero_in = cfg.detail == 0.0 || cfg.roughness == 0.0;
    let limit = cfg.detail.ceil() as i32;
    let rem = cfg.detail - cfg.detail.floor();
    let mut amp = 1.0_f32;
    let mut max_amp = max_d;
    let mut sc = 1.0_f32;
    let mut dist = 8.0_f32;
    for i in 0..=limit {
        let oct = voronoi_distance_to_edge_octave(cfg, p * sc);
        if zero_in {
            dist = oct;
            break;
        }
        if (i as f32) <= cfg.detail {
            max_amp = lerp_f(max_amp, max_d / sc, amp);
            dist = lerp_f(dist, dist.min(oct / sc), amp);
            sc *= cfg.lacunarity;
            amp *= cfg.roughness;
        } else if rem != 0.0 {
            let la = lerp_f(max_amp, max_d / sc, amp);
            max_amp = lerp_f(max_amp, la, rem);
            let ld = lerp_f(dist, dist.min(oct / sc), amp);
            dist = lerp_f(dist, dist.min(ld), rem);
        }
    }
    if cfg.normalize && max_amp != 0.0 {
        dist /= max_amp;
    }
    dist
}

fn eval_voronoi_fx(cfg: &VoronoiCfg, p: Vec4, max_d: f32, output: VoronoiOutput) -> Vec3 {
    let zero_in = cfg.detail == 0.0 || cfg.roughness == 0.0;
    let limit = cfg.detail.ceil() as i32;
    let rem = cfg.detail - cfg.detail.floor();
    let mut amp = 1.0_f32;
    let mut max_amp = 0.0_f32;
    let mut sc = 1.0_f32;
    let mut acc = VoronoiOut::default();
    for i in 0..=limit {
        let oct = voronoi_octave_fx(cfg, p * sc);
        if zero_in {
            max_amp = 1.0;
            acc = oct;
            break;
        }
        if (i as f32) <= cfg.detail {
            max_amp += amp;
            acc.distance += oct.distance * amp;
            acc.color += oct.color * amp;
            acc.position = acc.position.lerp(oct.position / sc, amp);
            sc *= cfg.lacunarity;
            amp *= cfg.roughness;
        } else if rem != 0.0 {
            max_amp = lerp_f(max_amp, max_amp + amp, rem);
            acc.distance = lerp_f(acc.distance, acc.distance + oct.distance * amp, rem);
            acc.color = acc.color.lerp(acc.color + oct.color * amp, rem);
            let next_pos = acc.position.lerp(oct.position / sc, amp);
            acc.position = acc.position.lerp(next_pos, rem);
        }
    }
    if cfg.normalize && max_amp != 0.0 {
        if max_d != 0.0 {
            acc.distance /= max_amp * max_d;
        }
        acc.color /= max_amp;
    }
    acc.position = if cfg.scale == 0.0 {
        Vec4::ZERO
    } else {
        acc.position / cfg.scale
    };
    match output {
        VoronoiOutput::Distance => Vec3::splat(acc.distance),
        VoronoiOutput::Color => acc.color,
        VoronoiOutput::Position => acc.position.truncate(),
        VoronoiOutput::W => Vec3::splat(acc.position.w),
        VoronoiOutput::Radius => Vec3::ZERO,
    }
}

/// Evaluates Cycles `ShaderNodeTexVoronoi`.
#[expect(
    clippy::too_many_arguments,
    reason = "matches Cycles noise_select parameter list"
)]
pub(crate) fn eval_blender_voronoi(
    vector: Vec3,
    w: f32,
    scale: f32,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    smoothness: f32,
    exponent: f32,
    randomness: f32,
    dims: u8,
    feature: VoronoiFeature,
    metric: VoronoiMetric,
    normalize: bool,
    output: VoronoiOutput,
) -> Vec3 {
    let cfg = VoronoiCfg {
        dims,
        feature,
        metric,
        detail: detail.clamp(0.0, 15.0),
        roughness: roughness.clamp(0.0, 1.0),
        lacunarity,
        smoothness: (smoothness * 0.5).clamp(0.0, 0.5),
        exponent,
        randomness: randomness.clamp(0.0, 1.0),
        normalize,
        scale,
    };
    let p = Vec4::new(vector.x, vector.y, vector.z, w) * scale;
    let max_d = voronoi_max_distance(&cfg);
    match feature {
        VoronoiFeature::NSphereRadius => match output {
            VoronoiOutput::Radius => Vec3::splat(voronoi_n_sphere_radius_eval(&cfg, p)),
            _ => Vec3::ZERO,
        },
        VoronoiFeature::DistanceToEdge => match output {
            VoronoiOutput::Distance => Vec3::splat(eval_voronoi_d2e(&cfg, p, max_d)),
            _ => Vec3::ZERO,
        },
        _ => eval_voronoi_fx(&cfg, p, max_d, output),
    }
}
