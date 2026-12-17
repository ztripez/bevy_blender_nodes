//! Bit-exact ports of Blender 5.x `BLI_noise.hh` Jenkins `lookup3` integer hashing for
//! `FunctionNodeRandomValue`, plus deterministic 3D Perlin/fBm (`ShaderNodeTexNoise`) and
//! white-noise (`ShaderNodeTexWhiteNoise`) evaluators.

use bevy_math::Vec3;

#[inline]
const fn rot(x: u32, k: u32) -> u32 {
    x.rotate_left(k)
}

#[inline]
const fn bjfinal(mut a: u32, mut b: u32, mut c: u32) -> u32 {
    c ^= b;
    c = c.wrapping_sub(rot(b, 14));
    a ^= c;
    a = a.wrapping_sub(rot(c, 11));
    b ^= a;
    b = b.wrapping_sub(rot(a, 25));
    c ^= b;
    c = c.wrapping_sub(rot(b, 16));
    a ^= c;
    a = a.wrapping_sub(rot(c, 4));
    b ^= a;
    b = b.wrapping_sub(rot(a, 14));
    c ^= b;
    c = c.wrapping_sub(rot(b, 24));
    c
}

#[inline]
const fn bjmack(mut a: u32, mut b: u32, mut c: u32) -> (u32, u32, u32) {
    a = a.wrapping_sub(c);
    a ^= rot(c, 4);
    c = c.wrapping_add(b);
    b = b.wrapping_sub(a);
    b ^= rot(a, 6);
    a = a.wrapping_add(c);
    c = c.wrapping_sub(b);
    c ^= rot(b, 8);
    b = b.wrapping_add(a);
    a = a.wrapping_sub(c);
    a ^= rot(c, 16);
    c = c.wrapping_add(b);
    b = b.wrapping_sub(a);
    b ^= rot(a, 19);
    a = a.wrapping_add(c);
    c = c.wrapping_sub(b);
    c ^= rot(b, 4);
    b = b.wrapping_add(a);
    (a, b, c)
}

/// Exact port of Blender `noise::hash(uint kx)`.
#[inline]
pub const fn hash_uint(kx: u32) -> u32 {
    let init = 0xdead_beef_u32.wrapping_add(1 << 2).wrapping_add(13);
    bjfinal(init.wrapping_add(kx), init, init)
}

/// Exact port of Blender `noise::hash(uint kx, uint ky)`.
#[inline]
pub const fn hash_uint2(kx: u32, ky: u32) -> u32 {
    let init = 0xdead_beef_u32.wrapping_add(2 << 2).wrapping_add(13);
    let a = init.wrapping_add(kx);
    let b = init.wrapping_add(ky);
    let c = init;
    bjfinal(a, b, c)
}

/// Exact port of Blender `noise::hash(uint kx, uint ky, uint kz)`.
#[inline]
pub const fn hash_uint3(kx: u32, ky: u32, kz: u32) -> u32 {
    let init = 0xdead_beef_u32.wrapping_add(3 << 2).wrapping_add(13);
    let a = init.wrapping_add(kx);
    let b = init.wrapping_add(ky);
    let c = init.wrapping_add(kz);
    bjfinal(a, b, c)
}

/// Exact port of Blender `noise::hash(uint kx, uint ky, uint kz, uint kw)`.
#[inline]
pub const fn hash_uint4(kx: u32, ky: u32, kz: u32, kw: u32) -> u32 {
    let init = 0xdead_beef_u32.wrapping_add(4 << 2).wrapping_add(13);
    let (a, b, c) = bjmack(
        init.wrapping_add(kx),
        init.wrapping_add(ky),
        init.wrapping_add(kz),
    );
    bjfinal(a.wrapping_add(kw), b, c)
}

/// Converts `hash_uint2(kx, ky)` to a normalized float in `[0, 1]`.
#[inline]
pub fn hash_uint2_to_unit_f32(kx: u32, ky: u32) -> f32 {
    (hash_uint2(kx, ky) as f32) * (1.0_f32 / (u32::MAX as f32))
}

/// Bit-exact port of Blender 5.x `FunctionNodeRandomValue` (`data_type = "FLOAT"`).
///
/// Argument order `(seed, id)` matches `noise::hash_to_float(seed, id)` in Blender.
#[inline]
pub fn random_value_float(min: f32, max: f32, id: i32, seed: i32) -> f32 {
    let t = hash_uint2_to_unit_f32(seed as u32, id as u32);
    min + t * (max - min)
}

/// Port of Blender 5.x `FunctionNodeRandomValue` (`data_type = "INT"`, inclusive `[min, max]`).
#[inline]
pub fn random_value_int(min: i32, max: i32, id: i32, seed: i32) -> i32 {
    let (min, max) = (min.min(max), min.max(max));
    let hash = hash_uint2(id as u32, seed as u32);
    // The range wraps to zero when it covers every integer.
    let range = (max as u32).wrapping_sub(min as u32).wrapping_add(1);
    let offset = hash.checked_rem(range).unwrap_or(hash);
    (min as u32).wrapping_add(offset) as i32
}

/// Port of Blender 5.x `FunctionNodeRandomValue` (`data_type = "BOOLEAN"`).
#[inline]
pub fn random_value_bool(probability: f32, id: i32, seed: i32) -> bool {
    // Unlike the float type, Blender hashes booleans with the ID first.
    hash_uint2_to_unit_f32(id as u32, seed as u32) <= probability.clamp(0.0, 1.0)
}

/// Port of Blender 5.x `FunctionNodeRandomValue` (`data_type = "FLOAT_VECTOR"`).
#[inline]
pub fn random_value_vec3(min: Vec3, max: Vec3, id: i32, seed: i32) -> Vec3 {
    let inv = 1.0_f32 / (u32::MAX as f32);
    let su = seed as u32;
    let iu = id as u32;
    let rx = (hash_uint3(su, iu, 0) as f32) * inv;
    let ry = (hash_uint3(su, iu, 1) as f32) * inv;
    let rz = (hash_uint3(su, iu, 2) as f32) * inv;
    min + Vec3::new(rx, ry, rz) * (max - min)
}

/// Deterministic 3D white noise (`ShaderNodeTexWhiteNoise`) returning `(value, color)`.
#[inline]
pub fn white_noise_3d(p: Vec3) -> (f32, Vec3) {
    let inv = 1.0_f32 / (u32::MAX as f32);
    let bx = p.x.to_bits();
    let by = p.y.to_bits();
    let bz = p.z.to_bits();
    let v = (hash_uint3(bx, by, bz) as f32) * inv;
    let r = (hash_uint4(bx, by, bz, 101) as f32) * inv;
    let g = (hash_uint4(bx, by, bz, 211) as f32) * inv;
    let b = (hash_uint4(bx, by, bz, 307) as f32) * inv;
    (v, Vec3::new(r, g, b))
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn grad3(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if (h & 1) == 0 { u } else { -u }) + (if (h & 2) == 0 { v } else { -v })
}

/// Single-octave 3D Perlin gradient noise mapped to `[0, 1]`.
pub fn perlin_3d(p: Vec3, seed: u32) -> f32 {
    let fl = p.floor();
    let xi = fl.x as i32 as u32;
    let yi = fl.y as i32 as u32;
    let zi = fl.z as i32 as u32;
    let f = p - fl;
    let u = fade(f.x);
    let v = fade(f.y);
    let w = fade(f.z);

    let g = |dx: u32, dy: u32, dz: u32| -> f32 {
        let h = hash_uint4(
            xi.wrapping_add(dx),
            yi.wrapping_add(dy),
            zi.wrapping_add(dz),
            seed,
        );
        grad3(h, f.x - dx as f32, f.y - dy as f32, f.z - dz as f32)
    };

    let x00 = g(0, 0, 0) + u * (g(1, 0, 0) - g(0, 0, 0));
    let x10 = g(0, 1, 0) + u * (g(1, 1, 0) - g(0, 1, 0));
    let x01 = g(0, 0, 1) + u * (g(1, 0, 1) - g(0, 0, 1));
    let x11 = g(0, 1, 1) + u * (g(1, 1, 1) - g(0, 1, 1));
    let y0 = x00 + v * (x10 - x00);
    let y1 = x01 + v * (x11 - x01);
    f32::midpoint(1.0, (y0 + w * (y1 - y0)).clamp(-1.0, 1.0))
}

/// Multi-octave 3D fBm Perlin noise (`ShaderNodeTexNoise` `Fac` output) returning `[0, 1]`.
pub fn perlin_fbm_3d(p: Vec3, scale: f32, detail: f32, roughness: f32, lacunarity: f32) -> f32 {
    perlin_fbm_3d_seeded(p, scale, detail, roughness, lacunarity, 0)
}

/// Multi-octave 3D fBm Perlin noise (`ShaderNodeTexNoise` `Color` output) returning `[0, 1]^3`.
pub fn perlin_fbm_color_3d(
    p: Vec3,
    scale: f32,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
) -> Vec3 {
    Vec3::new(
        perlin_fbm_3d_seeded(p, scale, detail, roughness, lacunarity, 0),
        perlin_fbm_3d_seeded(p, scale, detail, roughness, lacunarity, 19_417),
        perlin_fbm_3d_seeded(p, scale, detail, roughness, lacunarity, 47_293),
    )
}

fn perlin_fbm_3d_seeded(
    p: Vec3,
    scale: f32,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    base_seed: u32,
) -> f32 {
    let octaves = detail.clamp(0.0, 15.0);
    let full = octaves.floor() as u32;
    let rem = octaves - full as f32;
    let mut freq = scale;
    let mut amp = 1.0_f32;
    let mut sum = 0.0_f32;
    let mut norm = 0.0_f32;
    for oct in 0..=full {
        let n = perlin_3d(p * freq, base_seed.wrapping_add(oct.wrapping_mul(7919)));
        let weight = if oct < full { 1.0 } else { rem };
        if weight > 0.0 {
            sum += n * amp * weight;
            norm += amp * weight;
        }
        amp *= roughness.clamp(0.0, 1.0);
        freq *= lacunarity.max(0.001);
    }
    if norm > 0.0 {
        (sum / norm).clamp(0.0, 1.0)
    } else {
        0.5
    }
}
