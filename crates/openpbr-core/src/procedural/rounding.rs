//! Floating-point rounding of the two Blender noise implementations.
//!
//! Noise with a high Detail evaluates Perlin noise at coordinates near `1e5`, where one
//! rounding step moves the result visibly. Blender's own C++ (Geometry Nodes) uses plain IEEE
//! operations. Cycles' CPU kernel, which renders shaders, is compiled for AVX2 with fused
//! multiply-adds: its vectorized `fade` uses `madd`, the compiler fuses scalar `a * b + c`,
//! and its vector `fmod` divides by multiplying with the reciprocal. The vector `mix` and the
//! distortion sum are not fused. These were matched bit for bit against Blender `5.2`'s
//! `texture/noise` and `texture/noise_lacunarity` Cycles renders.

/// The rounding of one noise implementation.
pub(crate) trait Rounding {
    /// `true` for Cycles' CPU kernel, whose fractal remainders associate differently.
    const CYCLES: bool;
    /// `a * b + c`, fused where the implementation's compiler fuses it.
    fn madd(a: f32, b: f32, c: f32) -> f32;
    /// `fade` of scalar 1D Perlin noise.
    fn fade1(t: f32) -> f32;
    /// `fade` of 2D, 3D and 4D Perlin noise.
    fn fade_n(t: f32) -> f32;
    /// Scalar `mix(a, b, t)`.
    fn mix1(a: f32, b: f32, t: f32) -> f32;
    /// `fmod(p, 100000)` of 2D, 3D and 4D noise, before the precision correction.
    fn fmod_n(p: f32) -> f32;
}

/// Blender's C++ noise (`BLI_noise.hh`), used by Geometry Nodes.
pub(crate) struct Bli;

/// Cycles' AVX2 CPU kernel, used for shaders.
pub(crate) struct CyclesCpu;

#[inline]
fn fade_plain(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

impl Rounding for Bli {
    const CYCLES: bool = false;
    #[inline]
    fn madd(a: f32, b: f32, c: f32) -> f32 {
        a * b + c
    }
    #[inline]
    fn fade1(t: f32) -> f32 {
        fade_plain(t)
    }
    #[inline]
    fn fade_n(t: f32) -> f32 {
        fade_plain(t)
    }
    #[inline]
    fn mix1(a: f32, b: f32, t: f32) -> f32 {
        a + (b - a) * t
    }
    #[inline]
    fn fmod_n(p: f32) -> f32 {
        p % 100_000.0
    }
}

impl Rounding for CyclesCpu {
    const CYCLES: bool = true;
    #[inline]
    fn madd(a: f32, b: f32, c: f32) -> f32 {
        a.mul_add(b, c)
    }
    #[inline]
    fn fade1(t: f32) -> f32 {
        let a = t.mul_add(6.0, -15.0);
        t * t * t * t.mul_add(a, 10.0)
    }
    #[inline]
    fn fade_n(t: f32) -> f32 {
        // `madd(t, 6, -15)`, `madd(t, a, 10)`, then `(t * t) * (t * b)`.
        let a = t.mul_add(6.0, -15.0);
        let b = t.mul_add(a, 10.0);
        (t * t) * (t * b)
    }
    #[inline]
    fn mix1(a: f32, b: f32, t: f32) -> f32 {
        t.mul_add(b - a, a)
    }
    #[inline]
    fn fmod_n(p: f32) -> f32 {
        p - 100_000.0 * (p * (1.0 / 100_000.0)).trunc()
    }
}
