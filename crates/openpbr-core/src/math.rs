//! Shared OpenPBR `1.1.2` optical mathematics, procedural noise/ramp/curve evaluation,
//! deterministic CPU evaluator, and compile-time UV texture & normal-map bakers.

use crate::expr::{CoordinateSpace, TransformKind};
use crate::patterns;
use crate::{
    AttributeBinding, BakedRgba8Image, BevyPbrMappedSample, EvaluatedOpenPbr, Input,
    OpenPbrSurface, SurfaceSampleCtx, TextureBinding, TextureEncoding, TextureSwizzle,
    expr::{
        ColorBlendMode, ColorRampStop, ColorSpaceMode, ExprGraph, ExprId, ExprNode, GeometryInput,
        GradientKind, MapRangeInterp, RampInterp, VecBinaryOp, VecTernaryOp, VecToScalarOp,
        VecUnaryOp, WaveKind, WaveProfile, eval_scalar_binary, eval_scalar_ternary,
        eval_scalar_unary,
    },
};
use bevy_math::{EulerRot, Mat3, Vec2, Vec3};
use std::f32::consts::{PI, TAU};

/// Converts a single IEC 61966-2-1 sRGB channel in `[0, 1]` to linear Rec.709.
pub fn srgb_channel_to_linear(v: f32) -> f32 {
    let x = v.max(0.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a single linear Rec.709 channel in `[0, 1]` to IEC 61966-2-1 sRGB.
pub fn linear_channel_to_srgb(v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts a three-channel sRGB color to linear Rec.709.
pub fn srgb_to_linear(rgb: Vec3) -> Vec3 {
    Vec3::new(
        srgb_channel_to_linear(rgb.x),
        srgb_channel_to_linear(rgb.y),
        srgb_channel_to_linear(rgb.z),
    )
}

/// Normalizes `v`, defaulting to `+Z` when degenerate.
pub fn unit_or_z(v: Vec3) -> Vec3 {
    if v.length_squared() < 1e-8 {
        Vec3::Z
    } else {
        v.normalize()
    }
}

/// Reoriented Normal Mapping (`rnm`): rotates `detail` onto `base` along the shortest arc from `+Z`
/// so a flat `(0, 0, 1)` detail normal is an exact identity.
pub fn rnm(base: Vec3, detail: Vec3) -> Vec3 {
    if detail.x == 0.0 && detail.y == 0.0 && detail.z >= 0.0 {
        return unit_or_z(base);
    }
    let n = unit_or_z(base);
    let t = n + Vec3::Z;
    let u = Vec3::new(-detail.x, -detail.y, detail.z);
    unit_or_z(t * (t.dot(u) / t.z.max(1e-6)) - u)
}

/// Hemisphere-consistent anisotropy tangent interpolation (`axis_mix`).
pub fn axis_mix(a: Vec3, b: Vec3, factor: f32) -> Vec3 {
    if b.length_squared() < 1e-8 {
        return unit_or_z(a);
    }
    let v = b.normalize();
    let aligned = if a.dot(v) < 0.0 { -v } else { v };
    unit_or_z(a.lerp(aligned, factor.clamp(0.0, 1.0)))
}

/// Dielectric normal-incidence Fresnel reflectance `F0 = ((ior - 1) / (ior + 1))^2`.
pub fn normal_reflectance(ior: f32) -> f32 {
    let a = (ior - 1.0) / (ior + 1.0);
    a * a
}

/// OpenPBR coat-induced substrate roughness broadening `(r^4 + 2 * coat_r^4)^0.25`.
pub fn coat_roughened_base(base_roughness: f32, coat_roughness: f32, coat_weight: f32) -> f32 {
    let r4 = base_roughness.powi(4);
    let cr4 = coat_roughness.powi(4);
    let affected = (r4 + 2.0 * cr4).min(1.0).powf(0.25);
    base_roughness + (affected - base_roughness) * coat_weight.clamp(0.0, 1.0)
}

/// OpenPBR substrate internal-reflection darkening and tinted transmittance under a clearcoat.
pub fn coat_substrate_color(
    base_color: Vec3,
    coat_ior: f32,
    coat_weight: f32,
    coat_darkening: f32,
    coat_color: Vec3,
) -> Vec3 {
    let w = coat_weight.clamp(0.0, 1.0);
    if w <= 0.0 {
        return base_color;
    }
    let cf0 = normal_reflectance(coat_ior.max(1.0));
    let internal = 1.0 - (1.0 - cf0) / (coat_ior * coat_ior).max(1e-5);
    let denom = (Vec3::ONE - base_color * internal).max(Vec3::splat(1e-5));
    let darkening = Vec3::splat(1.0 - internal) / denom;
    let darkened = base_color * Vec3::ONE.lerp(darkening, w * coat_darkening.clamp(0.0, 1.0));
    darkened * Vec3::ONE.lerp(coat_color, w)
}

/// Three-wavelength `(0.630, 0.535, 0.455) µm` Airy thin-film interference reflectance.
pub fn thin_film_airy(
    f0: Vec3,
    cos_theta: f32,
    weight: f32,
    thickness_um: f32,
    film_ior: f32,
) -> Vec3 {
    let w = weight.clamp(0.0, 1.0);
    if w <= 0.0 {
        return f0;
    }
    let eta = film_ior.max(1.0);
    let c = cos_theta.clamp(0.0, 1.0);
    let cos_t = (1.0 - (1.0 - c * c) / (eta * eta)).max(0.0).sqrt();
    let wavelengths = Vec3::new(0.630, 0.535, 0.455);
    let phase = (4.0 * PI * eta * thickness_um * cos_t) / wavelengths;
    let a = (1.0 - eta) / (1.0 + eta);
    let r = f0.clamp(Vec3::ZERO, Vec3::splat(0.9999)).map(f32::sqrt);
    let one = Vec3::ONE;
    let b = (eta * (one - r) - (one + r)) / (eta * (one - r) + (one + r));
    let cos_phase = Vec3::new(phase.x.cos(), phase.y.cos(), phase.z.cos());
    let osc = 2.0 * a * b * cos_phase;
    let a2 = a * a;
    let b2 = b * b;
    let airy = ((Vec3::splat(a2) + b2 + osc) / (one + a2 * b2 + osc)).clamp(Vec3::ZERO, one);
    f0.lerp(airy, w)
}

/// Blends two scalar values using [`ColorBlendMode`].
pub fn blend_scalar(factor: f32, a: f32, b: f32, mode: ColorBlendMode, clamp_01: bool) -> f32 {
    blend_rgb(
        factor.clamp(0.0, 1.0),
        Vec3::splat(a),
        Vec3::splat(b),
        mode,
        clamp_01,
    )
    .x
}

/// Blends two RGB colors with a saturated blend weight.
pub fn blend_vec3(
    factor: f32,
    a: [f32; 3],
    b: [f32; 3],
    mode: ColorBlendMode,
    clamp_01: bool,
) -> [f32; 3] {
    blend_rgb(factor.clamp(0.0, 1.0), a.into(), b.into(), mode, clamp_01).to_array()
}

/// Blender's ramp blend. The caller applies Clamp Factor independently of Clamp Result.
pub fn blend_rgb(t: f32, a: Vec3, b: Vec3, mode: ColorBlendMode, clamp_result: bool) -> Vec3 {
    use ColorBlendMode as M;
    let mix = |target: Vec3| (1.0 - t) * a + t * target;
    let channels =
        |f: fn(f32, f32, f32) -> f32| Vec3::from_array(std::array::from_fn(|i| f(a[i], b[i], t)));
    let out = match mode {
        M::Mix => mix(b),
        M::Multiply => a * (Vec3::splat(1.0 - t) + t * b),
        M::Add => a + t * b,
        M::Screen => Vec3::ONE - (Vec3::ONE - a) * (Vec3::ONE - t * b),
        M::Subtract => a - t * b,
        M::Overlay => mix(Vec3::select(
            a.cmplt(Vec3::splat(0.5)),
            2.0 * a * b,
            Vec3::ONE - 2.0 * (Vec3::ONE - a) * (Vec3::ONE - b),
        )),
        M::Darken => mix(a.min(b)),
        M::Lighten => mix(a.max(b)),
        M::Divide => channels(|x, y, f| {
            if y == 0.0 {
                x
            } else {
                (1.0 - f) * x + f * x / y
            }
        }),
        M::Dodge => channels(|x, y, f| {
            let d = 1.0 - f * y;
            if x == 0.0 {
                0.0
            } else if d <= 0.0 {
                1.0
            } else {
                (x / d).min(1.0)
            }
        }),
        M::Burn => channels(|x, y, f| {
            let d = 1.0 - f + f * y;
            if d <= 0.0 {
                0.0
            } else {
                (1.0 - (1.0 - x) / d).clamp(0.0, 1.0)
            }
        }),
        M::Difference => mix((a - b).abs()),
        M::Exclusion => mix(a + b - 2.0 * a * b).max(Vec3::ZERO),
        M::SoftLight => mix(a * (a + 2.0 * b * (Vec3::ONE - a))),
        M::LinearLight => a + t * (2.0 * b - Vec3::ONE),
        M::Hue | M::Saturation | M::Color | M::Value => {
            // A hue is an RGB direction down from white, normalized by chroma.
            // Recompose it with the requested saturation and value without angles.
            let (va, vb) = (a.max_element(), b.max_element());
            let (ca, cb) = (va - a.min_element(), vb - b.min_element());
            let (sa, sb) = (ca / (va + 1e-20), cb / (vb + 1e-20));
            let hue =
                |rgb: Vec3, value: f32, chroma: f32| (rgb - Vec3::splat(value)) / (chroma + 1e-20);
            if mode == M::Value {
                let v = (1.0 - t) * va + t * vb;
                v * (Vec3::ONE + sa * hue(a, va, ca))
            } else if mode == M::Saturation && ca != 0.0 {
                va * (Vec3::ONE + ((1.0 - t) * sa + t * sb) * hue(a, va, ca))
            } else if mode != M::Saturation && cb != 0.0 {
                let s = if mode == M::Hue { sa } else { sb };
                mix(va * (Vec3::ONE + s * hue(b, vb, cb)))
            } else {
                a
            }
        }
    };
    if clamp_result {
        out.clamp(Vec3::ZERO, Vec3::ONE)
    } else {
        out
    }
}

fn pcg3d_mix([mut x, mut y, mut z]: [u32; 3]) -> [u32; 3] {
    x = x.wrapping_add(y.wrapping_mul(z));
    y = y.wrapping_add(z.wrapping_mul(x));
    z = z.wrapping_add(x.wrapping_mul(y));
    [x, y, z]
}

fn pcg3d_seed(x: i32, y: i32, z: i32) -> [u32; 3] {
    pcg3d_mix([x, y, z].map(|n| {
        (n as u32)
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223)
    }))
}

/// Deterministic 3D unsigned PCG hash used by the procedural noise evaluator.
pub fn pcg3d_unit_float3(ix: i32, iy: i32, iz: i32) -> Vec3 {
    let folded = pcg3d_seed(ix, iy, iz).map(|word| word ^ (word >> 16));
    Vec3::from_array(pcg3d_mix(folded).map(|word| word as f32 / u32::MAX as f32))
}

// Blender 5.x places each feature using the signed PCG variant. Its shift
// propagates the sign bit and the final color is normalized from 31 bits.
fn voronoi_cell_jitter(x: i32, y: i32, z: i32) -> Vec3 {
    let folded = pcg3d_seed(x, y, z).map(|word| word ^ ((word as i32 >> 16) as u32));
    let unit = pcg3d_mix(folded).map(|word| (word & 0x7fff_ffff) as f32 / i32::MAX as f32);
    Vec3::from_array(unit)
}

/// 3D Euclidean F1 cellular Voronoi distance (`ShaderNodeTexVoronoi`).
pub fn voronoi_f1_3d(pos: Vec3, scale: f32, randomness: f32) -> f32 {
    let r = randomness.clamp(0.0, 1.0);
    let scaled = pos * scale;
    let cell = scaled.floor();
    let local = scaled - cell;
    let cx = cell.x as i32;
    let cy = cell.y as i32;
    let cz = cell.z as i32;
    let mut min_dist = f32::MAX;
    for k in -1..=1 {
        for j in -1..=1 {
            for i in -1..=1 {
                let jitter = voronoi_cell_jitter(cx + i, cy + j, cz + k) * r;
                let pt = Vec3::new(i as f32, j as f32, k as f32) + jitter;
                min_dist = min_dist.min(pt.distance(local));
            }
        }
    }
    min_dist
}

/// 3D value-gradient Perlin noise octave in `[0, 1]` shared between CPU and WESL shaders.
pub fn shader_noise_octave_3d(p: Vec3, seed_offset: i32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let cx = (cell.x as i32).wrapping_add(seed_offset);
    let cy = (cell.y as i32).wrapping_add(seed_offset.wrapping_mul(31));
    let cz = (cell.z as i32).wrapping_add(seed_offset.wrapping_mul(73));
    let sample = |dx: i32, dy: i32, dz: i32| -> f32 {
        let g = pcg3d_unit_float3(cx + dx, cy + dy, cz + dz) * 2.0 - Vec3::ONE;
        let d = f - Vec3::new(dx as f32, dy as f32, dz as f32);
        g.dot(d)
    };
    let x00 = sample(0, 0, 0) + u.x * (sample(1, 0, 0) - sample(0, 0, 0));
    let x10 = sample(0, 1, 0) + u.x * (sample(1, 1, 0) - sample(0, 1, 0));
    let x01 = sample(0, 0, 1) + u.x * (sample(1, 0, 1) - sample(0, 0, 1));
    let x11 = sample(0, 1, 1) + u.x * (sample(1, 1, 1) - sample(0, 1, 1));
    let y0 = x00 + u.y * (x10 - x00);
    let y1 = x01 + u.y * (x11 - x01);
    f32::midpoint(1.0, y0 + u.z * (y1 - y0)).clamp(0.0, 1.0)
}

/// Multi-octave 3D fBm noise (`ShaderNodeTexNoise`) returning `[0, 1]`.
pub fn shader_fbm_3d(
    pos: Vec3,
    scale: f32,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    seed_offset: i32,
) -> f32 {
    let octaves = detail.clamp(0.0, 15.0);
    let full = octaves.floor() as u32;
    let rem = octaves - full as f32;
    let mut freq = scale;
    let mut amp = 1.0_f32;
    let mut sum = 0.0_f32;
    let mut norm = 0.0_f32;
    for oct in 0..=full {
        let weight = if oct < full { 1.0 } else { rem };
        if weight > 0.0 {
            let n =
                shader_noise_octave_3d(pos * freq, seed_offset.wrapping_add((oct as i32) * 197));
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

/// Evaluates [`ExprNode::MapRange`] (`ShaderNodeMapRange`).
#[allow(clippy::too_many_arguments)]
pub fn eval_map_range(
    value: f32,
    from_min: f32,
    from_max: f32,
    to_min: f32,
    to_max: f32,
    steps: f32,
    interp: MapRangeInterp,
    clamp: bool,
) -> f32 {
    let span = from_max - from_min;
    if span == 0.0 {
        return to_min;
    }
    let mut t = (value - from_min) / span;
    if matches!(
        interp,
        MapRangeInterp::Smoothstep | MapRangeInterp::Smootherstep
    ) {
        t = t.clamp(0.0, 1.0);
    }
    let mapped_t = match interp {
        MapRangeInterp::Linear => t,
        MapRangeInterp::Stepped => {
            if steps == 0.0 {
                0.0
            } else {
                (t * (steps + 1.0)).floor() / steps
            }
        }
        MapRangeInterp::Smoothstep => t * t * (3.0 - 2.0 * t),
        MapRangeInterp::Smootherstep => t * t * t * (t * (t * 6.0 - 15.0) + 10.0),
    };
    let out = to_min + mapped_t * (to_max - to_min);
    if clamp {
        out.clamp(to_min.min(to_max), to_min.max(to_max))
    } else {
        out
    }
}

/// Evaluates [`ExprNode::ColorRamp`] (`ShaderNodeValToRGB`).
pub fn eval_color_ramp(factor: f32, stops: &[ColorRampStop], interp: RampInterp) -> Vec3 {
    if stops.is_empty() {
        return Vec3::splat(factor.clamp(0.0, 1.0));
    }
    let t = factor.clamp(0.0, 1.0);
    if t <= stops[0].position || stops.len() == 1 {
        return Vec3::from_array(stops[0].color);
    }
    let last = &stops[stops.len() - 1];
    if t >= last.position {
        return Vec3::from_array(last.color);
    }
    for win in stops.windows(2) {
        let a = &win[0];
        let b = &win[1];
        if t >= a.position && t <= b.position {
            if interp == RampInterp::Constant || (b.position - a.position).abs() < 1e-12 {
                return Vec3::from_array(a.color);
            }
            let mut u = ((t - a.position) / (b.position - a.position)).clamp(0.0, 1.0);
            if interp == RampInterp::Ease {
                u = u * u * (3.0 - 2.0 * u);
            }
            return Vec3::from_array(a.color).lerp(Vec3::from_array(b.color), u);
        }
    }
    Vec3::from_array(last.color)
}

/// Evaluates [`ExprNode::FloatCurve`] (`ShaderNodeFloatCurve`).
pub fn eval_float_curve(factor: f32, value: f32, points: &[[f32; 2]]) -> f32 {
    if points.is_empty() {
        return value;
    }
    let mapped = if value <= points[0][0] || points.len() == 1 {
        points[0][1]
    } else if value >= points[points.len() - 1][0] {
        points[points.len() - 1][1]
    } else {
        let mut out = points[points.len() - 1][1];
        for win in points.windows(2) {
            if value >= win[0][0] && value <= win[1][0] {
                let dx = win[1][0] - win[0][0];
                let u = if dx.abs() < 1e-12 {
                    0.0
                } else {
                    ((value - win[0][0]) / dx).clamp(0.0, 1.0)
                };
                out = win[0][1] + u * (win[1][1] - win[0][1]);
                break;
            }
        }
        out
    };
    value + (mapped - value) * factor
}

/// Evaluates an [`OpenPbrSurface`] at a single surface point using `ctx`.
pub fn evaluate_openpbr(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    ctx: &SurfaceSampleCtx,
) -> EvaluatedOpenPbr {
    EvaluatedOpenPbr {
        base_color: eval_input_vec3(&surface.base_color, graph, ctx).max(Vec3::ZERO),
        base_metalness: eval_input_f32(&surface.base_metalness, graph, ctx).clamp(0.0, 1.0),
        specular_roughness: eval_input_f32(&surface.specular_roughness, graph, ctx).clamp(0.0, 1.0),
        specular_ior: eval_input_f32(&surface.specular_ior, graph, ctx).clamp(1.0, 3.0),
        specular_color: eval_input_vec3(&surface.specular_color, graph, ctx).max(Vec3::ZERO),
        specular_roughness_anisotropy: eval_input_f32(
            &surface.specular_roughness_anisotropy,
            graph,
            ctx,
        )
        .clamp(0.0, 1.0),
        geometry_tangent: unit_or_z(eval_input_vec3(&surface.geometry_tangent, graph, ctx)),
        coat_weight: eval_input_f32(&surface.coat_weight, graph, ctx).clamp(0.0, 1.0),
        coat_color: eval_input_vec3(&surface.coat_color, graph, ctx).clamp(Vec3::ZERO, Vec3::ONE),
        coat_roughness: eval_input_f32(&surface.coat_roughness, graph, ctx).clamp(0.0, 1.0),
        coat_ior: eval_input_f32(&surface.coat_ior, graph, ctx).clamp(1.0, 3.0),
        coat_darkening: eval_input_f32(&surface.coat_darkening, graph, ctx).clamp(0.0, 1.0),
        fuzz_weight: eval_input_f32(&surface.fuzz_weight, graph, ctx).clamp(0.0, 1.0),
        fuzz_color: eval_input_vec3(&surface.fuzz_color, graph, ctx).clamp(Vec3::ZERO, Vec3::ONE),
        fuzz_roughness: eval_input_f32(&surface.fuzz_roughness, graph, ctx).clamp(0.0, 1.0),
        thin_film_weight: eval_input_f32(&surface.thin_film_weight, graph, ctx).clamp(0.0, 1.0),
        thin_film_thickness: eval_input_f32(&surface.thin_film_thickness, graph, ctx).max(0.0),
        thin_film_ior: eval_input_f32(&surface.thin_film_ior, graph, ctx).clamp(1.0, 3.0),
        subsurface_weight: eval_input_f32(&surface.subsurface_weight, graph, ctx).clamp(0.0, 1.0),
        subsurface_color: eval_input_vec3(&surface.subsurface_color, graph, ctx)
            .clamp(Vec3::ZERO, Vec3::ONE),
        subsurface_radius: eval_input_f32(&surface.subsurface_radius, graph, ctx).max(0.0),
        subsurface_radius_scale: eval_input_vec3(&surface.subsurface_radius_scale, graph, ctx)
            .max(Vec3::ZERO),
        subsurface_scatter_anisotropy: eval_input_f32(
            &surface.subsurface_scatter_anisotropy,
            graph,
            ctx,
        )
        .clamp(-1.0, 1.0),
        transmission_weight: eval_input_f32(&surface.transmission_weight, graph, ctx)
            .clamp(0.0, 1.0),
        transmission_color: eval_input_vec3(&surface.transmission_color, graph, ctx)
            .clamp(Vec3::ZERO, Vec3::ONE),
        transmission_depth: eval_input_f32(&surface.transmission_depth, graph, ctx).max(0.0),
        geometry_thin_walled: eval_input_bool(&surface.geometry_thin_walled, graph, ctx),
        emission_luminance: eval_input_f32(&surface.emission_luminance, graph, ctx).max(0.0),
        emission_color: eval_input_vec3(&surface.emission_color, graph, ctx).max(Vec3::ZERO),
        geometry_opacity: eval_input_f32(&surface.geometry_opacity, graph, ctx).clamp(0.0, 1.0),
        geometry_normal: sample_normal(
            &surface.geometry_normal,
            surface.geometry_normal_space,
            graph,
            ctx,
        ),
        geometry_coat_normal: sample_normal(
            &surface.geometry_coat_normal,
            surface.geometry_coat_normal_space,
            graph,
            ctx,
        ),
        base_height: eval_input_f32(&surface.base_height, graph, ctx),
        coat_height: eval_input_f32(&surface.coat_height, graph, ctx),
        ambient_occlusion: eval_input_f32(&surface.ambient_occlusion, graph, ctx).clamp(0.0, 1.0),
    }
}

/// Maps an [`EvaluatedOpenPbr`] point sample onto Bevy `0.20.1`'s native `PbrInput` parameters.
pub fn map_openpbr_to_bevy_pbr(s: &EvaluatedOpenPbr, ndotv: f32) -> BevyPbrMappedSample {
    let mut base = s.base_color;
    if s.subsurface_weight > 0.0 {
        base = base.lerp(s.subsurface_color, s.subsurface_weight * 0.35);
    }
    // Bevy tints transmitted light with `base_color`.
    if s.transmission_weight > 0.0 {
        base = base.lerp(s.transmission_color, s.transmission_weight);
    }
    base = coat_substrate_color(
        base,
        s.coat_ior,
        s.coat_weight,
        s.coat_darkening,
        s.coat_color,
    );
    if s.fuzz_weight > 0.0 {
        let edge = (1.0 - ndotv.clamp(0.0, 1.0)).powf(2.5) + 0.22 * s.fuzz_roughness.powi(2);
        base = base * (1.0 - 0.4 * s.fuzz_weight * edge) + s.fuzz_color * (s.fuzz_weight * edge);
    }
    let rough = coat_roughened_base(s.specular_roughness, s.coat_roughness, s.coat_weight);
    let f0_scalar = normal_reflectance(s.specular_ior);
    // Blender's Specular Tint scales the dielectric reflectance at normal incidence.
    let f0_tinted = thin_film_airy(
        Vec3::splat(f0_scalar) * s.specular_color,
        ndotv,
        s.thin_film_weight,
        s.thin_film_thickness,
        s.thin_film_ior,
    );
    let bevy_reflectance = (f0_tinted / 0.16).max(Vec3::ZERO).map(f32::sqrt);
    BevyPbrMappedSample {
        base_color: [base.x, base.y, base.z, s.geometry_opacity],
        perceptual_roughness: rough.clamp(0.045, 1.0),
        metallic: s.base_metalness,
        reflectance: bevy_reflectance.to_array(),
        ior: s.specular_ior,
        clearcoat: s.coat_weight,
        clearcoat_perceptual_roughness: s.coat_roughness.clamp(0.045, 1.0),
        // Bevy's diffuse transmission leaves through the back. Blender's subsurface does on
        // thin walls only; on a solid object it exits near where it entered, like diffuse.
        diffuse_transmission: if s.geometry_thin_walled {
            s.subsurface_weight
        } else {
            0.0
        },
        specular_transmission: s.transmission_weight,
        attenuation_color: s.transmission_color.to_array(),
        attenuation_distance: if s.transmission_depth > 0.0 {
            s.transmission_depth
        } else {
            f32::INFINITY
        },
        anisotropy_strength: s.specular_roughness_anisotropy,
        emissive: (s.emission_color * s.emission_luminance).to_array(),
        tangent_normal: s.geometry_normal.to_array(),
        coat_tangent_normal: s.geometry_coat_normal.to_array(),
        vertex_normal_displacement_m: s.base_height,
        diffuse_occlusion: s.ambient_occlusion,
    }
}

/// Rasterizes a parameter-free UV procedural expression `root` across a `width × height` grid
/// into a [`BakedRgba8Image`] (`Static surface noise -> Baked texture`).
pub fn bake_uv_expression_rgba8(
    graph: &ExprGraph,
    root: ExprId,
    width: u32,
    height: u32,
    srgb: bool,
) -> BakedRgba8Image {
    let w = width.max(1);
    let h = height.max(1);
    let mut rgba8 = Vec::with_capacity((w * h * 4) as usize);
    let mut ctx = SurfaceSampleCtx::standard_test();

    for y in 0..h {
        // Flip V to top-down PNG/Bevy texture orientation (`v_bl = 1.0 - v_img`)
        let v = 1.0 - ((y as f32 + 0.5) / (h as f32));
        for x in 0..w {
            let u = (x as f32 + 0.5) / (w as f32);
            ctx.uv = Vec2::new(u, v);
            let linear = eval_expr_vec3(root, graph, &ctx).clamp(Vec3::ZERO, Vec3::ONE);
            let encoded = if srgb {
                Vec3::new(
                    linear_channel_to_srgb(linear.x),
                    linear_channel_to_srgb(linear.y),
                    linear_channel_to_srgb(linear.z),
                )
            } else {
                linear
            };
            rgba8.push((encoded.x * 255.0).round() as u8);
            rgba8.push((encoded.y * 255.0).round() as u8);
            rgba8.push((encoded.z * 255.0).round() as u8);
            rgba8.push(255);
        }
    }

    BakedRgba8Image {
        width: w,
        height: h,
        encoding: if srgb {
            TextureEncoding::Srgb
        } else {
            TextureEncoding::Linear
        },
        rgba8,
    }
}

/// Rasterizes a parameter-free UV height expression `height_expr` using central finite differences
/// into a tangent-space normal map [`BakedRgba8Image`] (`Static leaf veins -> Baked normal map`).
pub fn bake_uv_height_to_normal_rgba8(
    graph: &ExprGraph,
    height_expr: ExprId,
    strength: f32,
    distance_scale: f32,
    invert: bool,
    width: u32,
    height: u32,
) -> BakedRgba8Image {
    let w = width.max(2);
    let h = height.max(2);
    let du = 1.0 / (w as f32);
    let dv = 1.0 / (h as f32);
    let sign = if invert { -1.0 } else { 1.0 };
    let slope_scale = distance_scale * sign;
    let mut rgba8 = Vec::with_capacity((w * h * 4) as usize);
    let mut ctx = SurfaceSampleCtx::standard_test();

    for y in 0..h {
        let v = 1.0 - ((y as f32 + 0.5) / (h as f32));
        for x in 0..w {
            let u = (x as f32 + 0.5) / (w as f32);
            ctx.uv = Vec2::new((u + du).fract(), v);
            let hu_pos = eval_expr_vec3(height_expr, graph, &ctx).x;
            ctx.uv = Vec2::new((u - du).rem_euclid(1.0), v);
            let hu_neg = eval_expr_vec3(height_expr, graph, &ctx).x;

            ctx.uv = Vec2::new(u, (v + dv).fract());
            let hv_pos = eval_expr_vec3(height_expr, graph, &ctx).x;
            ctx.uv = Vec2::new(u, (v - dv).rem_euclid(1.0));
            let hv_neg = eval_expr_vec3(height_expr, graph, &ctx).x;

            let dh_du = (hu_pos - hu_neg) / (2.0 * du);
            let dh_dv = (hv_pos - hv_neg) / (2.0 * dv);
            let bump = unit_or_z(Vec3::new(-dh_du * slope_scale, -dh_dv * slope_scale, 1.0));
            let n = unit_or_z(Vec3::Z.lerp(bump, strength.max(0.0)));
            let packed = (n * 0.5 + Vec3::splat(0.5)).clamp(Vec3::ZERO, Vec3::ONE);
            rgba8.push((packed.x * 255.0).round() as u8);
            rgba8.push((packed.y * 255.0).round() as u8);
            rgba8.push((packed.z * 255.0).round() as u8);
            rgba8.push(255);
        }
    }

    BakedRgba8Image {
        width: w,
        height: h,
        encoding: TextureEncoding::TangentNormal,
        rgba8,
    }
}

fn sample_tex(tex: &TextureBinding, ctx: &SurfaceSampleCtx) -> (Vec3, f32) {
    if let Some(img) = ctx.images.get(&tex.slot_name) {
        // The mesh UV through the binding's constant Point mapping, as the GPU samples it.
        let uv =
            ctx.uv * bevy_math::Vec2::from(tex.uv_scale) + bevy_math::Vec2::from(tex.uv_offset);
        let rgba = decode_image_sample(tex, img.sample(uv, tex.wrap, false));
        return (rgba.truncate(), rgba.w);
    }
    let raw = ctx
        .textures_rgb
        .get(&tex.slot_name)
        .copied()
        .unwrap_or(Vec3::splat(0.5));
    let alpha = ctx
        .textures_alpha
        .get(&tex.slot_name)
        .copied()
        .unwrap_or(1.0);
    let decoded = match tex.encoding {
        TextureEncoding::Linear => raw,
        TextureEncoding::Srgb => srgb_to_linear(raw),
        TextureEncoding::TangentNormal => unit_or_z(raw * 2.0 - Vec3::ONE),
    };
    (decoded, alpha)
}

/// Cycles' `svm_image_texture` color decoding of one interpolated sample: byte sRGB images
/// interpolate the stored values and convert to linear afterwards.
fn decode_image_sample(tex: &TextureBinding, raw: bevy_math::Vec4) -> bevy_math::Vec4 {
    let rgb = raw.truncate();
    let decoded = match tex.encoding {
        TextureEncoding::Linear => rgb,
        TextureEncoding::Srgb => srgb_to_linear(rgb),
        TextureEncoding::TangentNormal => unit_or_z(rgb * 2.0 - Vec3::ONE),
    };
    decoded.extend(raw.w)
}

/// Reads an image node's channel from its decoded RGBA `sample`, or from the constant
/// [`SurfaceSampleCtx::textures_rgb`] value when the context holds no image for the slot.
fn sample_image_node(
    tex: &TextureBinding,
    ctx: &SurfaceSampleCtx,
    sample: impl FnOnce(&crate::images::SampledImage) -> bevy_math::Vec4,
) -> Vec3 {
    let (rgb, alpha) = match ctx.images.get(&tex.slot_name) {
        Some(img) => {
            let rgba = sample(img);
            (rgba.truncate(), rgba.w)
        }
        None => sample_tex(tex, ctx),
    };
    if tex.swizzle == TextureSwizzle::Rgb {
        rgb
    } else {
        Vec3::splat(swizzle_scalar(rgb, alpha, tex.swizzle))
    }
}

fn swizzle_scalar(rgb: Vec3, alpha: f32, sw: TextureSwizzle) -> f32 {
    match sw {
        TextureSwizzle::Rgb | TextureSwizzle::R => rgb.x,
        TextureSwizzle::G => rgb.y,
        TextureSwizzle::B => rgb.z,
        TextureSwizzle::A => alpha,
    }
}

fn read_attr_vec3(attr: &AttributeBinding, ctx: &SurfaceSampleCtx) -> Vec3 {
    let v = ctx
        .vec_attributes
        .get(&attr.name)
        .copied()
        .unwrap_or(Vec3::ZERO);
    match attr.component {
        None => v,
        Some(0) => Vec3::splat(v.x),
        Some(1) => Vec3::splat(v.y),
        Some(2) => Vec3::splat(v.z),
        Some(_) => Vec3::splat(ctx.attribute_alpha.get(&attr.name).copied().unwrap_or(1.0)),
    }
}

/// Evaluates a scalar [`Input<f32>`] against `graph` and `ctx`.
pub fn eval_input_f32(input: &Input<f32>, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> f32 {
    match input {
        Input::Constant(v) => *v,
        Input::Texture(tex) => {
            let (rgb, a) = sample_tex(tex, ctx);
            swizzle_scalar(rgb, a, tex.swizzle)
        }
        Input::Attribute(attr) => read_attr_vec3(attr, ctx).x,
        Input::Expression(id) => eval_expr_vec3(*id, graph, ctx).x,
    }
}

/// Evaluates a three-channel [`Input<[f32; 3]>`] against `graph` and `ctx`.
pub fn eval_input_vec3(input: &Input<[f32; 3]>, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    match input {
        Input::Constant(v) => Vec3::from_array(*v),
        Input::Texture(tex) => sample_tex(tex, ctx).0,
        Input::Attribute(attr) => read_attr_vec3(attr, ctx),
        Input::Expression(id) => eval_expr_vec3(*id, graph, ctx),
    }
}

/// Evaluates a boolean [`Input<bool>`] against `graph` and `ctx`.
pub fn eval_input_bool(input: &Input<bool>, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> bool {
    match input {
        Input::Constant(v) => *v,
        Input::Texture(tex) => {
            let (rgb, a) = sample_tex(tex, ctx);
            swizzle_scalar(rgb, a, tex.swizzle) > 0.5
        }
        Input::Attribute(attr) => read_attr_vec3(attr, ctx).x > 0.5,
        Input::Expression(id) => eval_expr_vec3(*id, graph, ctx).x > 0.5,
    }
}

/// Evaluates node `id` inside `graph` at `ctx`, returning a `Vec3` (scalars broadcast across `xyz`).
pub fn eval_expr_vec3(id: ExprId, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    let Some(node) = graph.get(id) else {
        return Vec3::ZERO;
    };
    match node {
        ExprNode::ConstFloat(v) => Vec3::splat(*v),
        ExprNode::ConstVec3(v) => Vec3::from_array(*v),
        ExprNode::ConstBool(b) => Vec3::splat(if *b { 1.0 } else { 0.0 }),
        ExprNode::Param {
            name,
            default_value,
        } => Vec3::splat(ctx.params.get(name).copied().unwrap_or(*default_value)),
        ExprNode::Attribute(attr) => read_attr_vec3(attr, ctx),
        ExprNode::Texture(tex) => {
            let (rgb, a) = sample_tex(tex, ctx);
            if tex.swizzle == TextureSwizzle::Rgb {
                rgb
            } else {
                Vec3::splat(swizzle_scalar(rgb, a, tex.swizzle))
            }
        }
        ExprNode::TangentNormalMap { color, strength } => {
            // Blender's `node_normal_map` scales the tangent-space XY by Strength, then
            // normalizes in the tangent frame.
            let frame = sample_tangent_frame(ctx);
            let weight = eval_expr_vec3(*strength, graph, ctx).x;
            let tangent = eval_expr_vec3(*color, graph, ctx) * 2.0 - Vec3::ONE;
            unit_or_z(frame * (tangent * Vec3::new(weight, weight, 1.0)))
        }
        ExprNode::Geometry(g) => match g {
            GeometryInput::Uv0 => Vec3::new(ctx.uv.x, ctx.uv.y, 0.0),
            GeometryInput::ObjectPosition => ctx.object_position,
            GeometryInput::WorldPosition => ctx.world_position,
            GeometryInput::WorldNormal => unit_or_z(ctx.world_normal),
            GeometryInput::UpComponent => {
                Vec3::splat(unit_or_z(ctx.world_normal).dot(unit_or_z(ctx.up_vector)))
            }
            GeometryInput::Backfacing => Vec3::splat(if ctx.backfacing { 1.0 } else { 0.0 }),
            GeometryInput::BakedAmbientOcclusion => Vec3::splat(ctx.baked_ao.clamp(0.0, 1.0)),
            GeometryInput::WorldTangent => {
                let [x, y, z, _] = ctx.world_tangent;
                unit_or_z(Vec3::new(x, y, z))
            }
            GeometryInput::ObjectRandom => Vec3::splat(ctx.object_random),
        },
        ExprNode::GeneratedPosition => ctx.generated_position.unwrap_or(ctx.object_position),
        ExprNode::TexCoordReflection => {
            let n = unit_or_z(ctx.world_normal);
            let v = Vec3::Z;
            2.0 * n.dot(v) * n - v
        }
        ExprNode::TexCoordWindow => Vec3::ZERO,
        ExprNode::ScalarUnary {
            op,
            input,
            clamp_01,
        } => {
            let mut v = eval_scalar_unary(*op, eval_expr_vec3(*input, graph, ctx).x);
            if *clamp_01 {
                v = v.clamp(0.0, 1.0);
            }
            Vec3::splat(v)
        }
        ExprNode::ScalarBinary {
            op,
            lhs,
            rhs,
            clamp_01,
        } => {
            let a = eval_expr_vec3(*lhs, graph, ctx).x;
            let b = eval_expr_vec3(*rhs, graph, ctx).x;
            let mut v = eval_scalar_binary(*op, a, b);
            if *clamp_01 {
                v = v.clamp(0.0, 1.0);
            }
            Vec3::splat(v)
        }
        ExprNode::ScalarTernary {
            op,
            a,
            b,
            c,
            clamp_01,
        } => {
            let va = eval_expr_vec3(*a, graph, ctx).x;
            let vb = eval_expr_vec3(*b, graph, ctx).x;
            let vc = eval_expr_vec3(*c, graph, ctx).x;
            let mut v = eval_scalar_ternary(*op, va, vb, vc);
            if *clamp_01 {
                v = v.clamp(0.0, 1.0);
            }
            Vec3::splat(v)
        }
        other => eval_complex_expr_vec3(other, graph, ctx),
    }
}

/// Component-wise Blender vector power. Negative bases require integer exponents.
pub fn vector_power(a: Vec3, b: Vec3) -> Vec3 {
    let pow = |x: f32, y: f32| {
        if x < 0.0 && y.fract() != 0.0 {
            0.0
        } else {
            x.powf(y)
        }
    };
    Vec3::new(pow(a.x, b.x), pow(a.y, b.y), pow(a.z, b.z))
}

/// Blender sign with both positive and negative zero mapped to zero.
pub fn vector_sign(v: Vec3) -> Vec3 {
    Vec3::select(v.cmpeq(Vec3::ZERO), Vec3::ZERO, v.signum())
}

/// Component-wise floor snap with safe division for zero increments.
pub fn vector_snap(a: Vec3, b: Vec3) -> Vec3 {
    let divisor = Vec3::select(b.cmpeq(Vec3::ZERO), Vec3::ONE, b);
    (a / divisor).floor() * b
}

/// Evaluates the three-input vector operations shared by geometry and materials.
pub fn eval_vector_ternary(op: VecTernaryOp, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    match op {
        VecTernaryOp::Mix { clamp_factor } => {
            let t = if clamp_factor {
                c.clamp(Vec3::ZERO, Vec3::ONE)
            } else {
                c
            };
            a * (Vec3::ONE - t) + b * t
        }
        VecTernaryOp::Wrap => {
            let range = b - c;
            let safe_range = Vec3::select(range.cmpeq(Vec3::ZERO), Vec3::ONE, range);
            Vec3::select(
                range.cmpeq(Vec3::ZERO),
                c,
                a - range * ((a - c) / safe_range).floor(),
            )
        }
        VecTernaryOp::Faceforward => {
            if b.dot(c) < 0.0 {
                a
            } else {
                -a
            }
        }
        VecTernaryOp::Refract => {
            let n = b.normalize_or_zero();
            let eta = c.x;
            let dot = n.dot(a);
            let k = 1.0 - eta * eta * (1.0 - dot * dot);
            if k < 0.0 {
                Vec3::ZERO
            } else {
                a * eta - n * (eta * dot + k.sqrt())
            }
        }
    }
}

fn eval_vec_op_node(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Option<Vec3> {
    match node {
        ExprNode::VecUnary { op, input } => {
            let v = eval_expr_vec3(*input, graph, ctx);
            Some(match op {
                VecUnaryOp::Normalize => v.normalize_or_zero(),
                VecUnaryOp::Floor => v.floor(),
                VecUnaryOp::Round => (v + Vec3::splat(0.5)).floor(),
                VecUnaryOp::Sign => vector_sign(v),
                VecUnaryOp::Ceil => v.ceil(),
                VecUnaryOp::Fract => v - v.floor(),
                VecUnaryOp::Abs => v.abs(),
                VecUnaryOp::Negate => -v,
                VecUnaryOp::Sin => Vec3::new(v.x.sin(), v.y.sin(), v.z.sin()),
                VecUnaryOp::Cos => Vec3::new(v.x.cos(), v.y.cos(), v.z.cos()),
                VecUnaryOp::Tan => Vec3::new(v.x.tan(), v.y.tan(), v.z.tan()),
            })
        }
        ExprNode::VecBinary { op, lhs, rhs } => {
            let a = eval_expr_vec3(*lhs, graph, ctx);
            let b = eval_expr_vec3(*rhs, graph, ctx);
            Some(match op {
                VecBinaryOp::Add => a + b,
                VecBinaryOp::Subtract => a - b,
                VecBinaryOp::Multiply => a * b,
                VecBinaryOp::Divide => Vec3::new(
                    eval_scalar_binary(crate::expr::ScalarBinaryOp::Divide, a.x, b.x),
                    eval_scalar_binary(crate::expr::ScalarBinaryOp::Divide, a.y, b.y),
                    eval_scalar_binary(crate::expr::ScalarBinaryOp::Divide, a.z, b.z),
                ),
                VecBinaryOp::Cross => a.cross(b),
                VecBinaryOp::Project => {
                    let len_sq = b.length_squared();
                    if len_sq > 1e-12 {
                        b * (a.dot(b) / len_sq)
                    } else {
                        Vec3::ZERO
                    }
                }
                VecBinaryOp::Reflect => {
                    let n = b.normalize_or_zero();
                    a - 2.0 * a.dot(n) * n
                }
                VecBinaryOp::Minimum => a.min(b),
                VecBinaryOp::Maximum => a.max(b),
                VecBinaryOp::Snap => vector_snap(a, b),
                VecBinaryOp::Power => vector_power(a, b),
                VecBinaryOp::Modulo => Vec3::new(
                    eval_scalar_binary(crate::expr::ScalarBinaryOp::Modulo, a.x, b.x),
                    eval_scalar_binary(crate::expr::ScalarBinaryOp::Modulo, a.y, b.y),
                    eval_scalar_binary(crate::expr::ScalarBinaryOp::Modulo, a.z, b.z),
                ),
            })
        }
        ExprNode::VecTernary { op, a, b, c } => Some(eval_vector_ternary(
            *op,
            eval_expr_vec3(*a, graph, ctx),
            eval_expr_vec3(*b, graph, ctx),
            eval_expr_vec3(*c, graph, ctx),
        )),
        ExprNode::VecScale { vec, scale } => {
            Some(eval_expr_vec3(*vec, graph, ctx) * eval_expr_vec3(*scale, graph, ctx).x)
        }
        ExprNode::VecToScalar { op, lhs, rhs } => {
            let a = eval_expr_vec3(*lhs, graph, ctx);
            let s = match op {
                VecToScalarOp::Dot => a.dot(eval_expr_vec3(*rhs, graph, ctx)),
                VecToScalarOp::Distance => a.distance(eval_expr_vec3(*rhs, graph, ctx)),
                VecToScalarOp::Length => a.length(),
            };
            Some(Vec3::splat(s))
        }
        _ => None,
    }
}

fn eval_complex_expr_vec3(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    if let Some(v) = eval_vec_op_node(node, graph, ctx) {
        return v;
    }
    match node {
        ExprNode::Smoothstep { edge0, edge1, x } => {
            let e0 = eval_expr_vec3(*edge0, graph, ctx).x;
            let e1 = eval_expr_vec3(*edge1, graph, ctx).x;
            let xv = eval_expr_vec3(*x, graph, ctx).x;
            let denom = e1 - e0;
            let t = if denom.abs() < 1e-12 {
                0.0
            } else {
                ((xv - e0) / denom).clamp(0.0, 1.0)
            };
            Vec3::splat(t * t * (3.0 - 2.0 * t))
        }
        ExprNode::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            interp,
            clamp,
        } => Vec3::splat(eval_map_range(
            eval_expr_vec3(*value, graph, ctx).x,
            eval_expr_vec3(*from_min, graph, ctx).x,
            eval_expr_vec3(*from_max, graph, ctx).x,
            eval_expr_vec3(*to_min, graph, ctx).x,
            eval_expr_vec3(*to_max, graph, ctx).x,
            eval_expr_vec3(*steps, graph, ctx).x,
            *interp,
            *clamp,
        )),
        ExprNode::ColorRamp {
            factor,
            stops,
            interp,
        } => eval_color_ramp(eval_expr_vec3(*factor, graph, ctx).x, stops, *interp),
        ExprNode::FloatCurve {
            factor,
            value,
            points,
            table,
        } => {
            let f = eval_expr_vec3(*factor, graph, ctx).x;
            let x = eval_expr_vec3(*value, graph, ctx).x;
            Vec3::splat(
                table
                    .as_ref()
                    .map_or_else(|| eval_float_curve(f, x, points), |lut| lut.evaluate(f, x)),
            )
        }
        ExprNode::HueSaturationValue {
            hue,
            saturation,
            value,
            factor,
            color,
        } => eval_hsv_adjust(
            eval_expr_vec3(*color, graph, ctx),
            eval_expr_vec3(*hue, graph, ctx).x,
            eval_expr_vec3(*saturation, graph, ctx).x,
            eval_expr_vec3(*value, graph, ctx).x,
            eval_expr_vec3(*factor, graph, ctx).x,
        ),
        ExprNode::BrightContrast {
            color,
            bright,
            contrast,
        } => {
            let c = eval_expr_vec3(*color, graph, ctx);
            let b = eval_expr_vec3(*bright, graph, ctx).x;
            let k = eval_expr_vec3(*contrast, graph, ctx).x;
            (c * (1.0 + k) + Vec3::splat(b - k * 0.5)).max(Vec3::ZERO)
        }
        ExprNode::Gamma { color, gamma } => gamma_rgb(
            eval_expr_vec3(*color, graph, ctx),
            eval_expr_vec3(*gamma, graph, ctx).x,
        ),
        ExprNode::Fresnel { .. }
        | ExprNode::LayerWeightFresnel { .. }
        | ExprNode::LayerWeightFacing { .. }
        | ExprNode::CombineColor { .. }
        | ExprNode::SeparateColor { .. } => eval_fresnel_or_color_space(node, graph, ctx),
        ExprNode::UvMapping {
            vector,
            location,
            rotation,
            scale,
        } => {
            let v = eval_expr_vec3(*vector, graph, ctx);
            let rot = Mat3::from_euler(EulerRot::ZYX, rotation[2], rotation[1], rotation[0]);
            rot * (v * Vec3::from_array(*scale)) + Vec3::from_array(*location)
        }
        other => eval_blend_or_texture_vec3(other, graph, ctx),
    }
}

fn eval_fresnel_or_color_space(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    match node {
        ExprNode::Fresnel { ior } => {
            let raw = eval_expr_vec3(*ior, graph, ctx).x.max(1e-5);
            let eta = if ctx.backfacing { 1.0 / raw } else { raw };
            Vec3::splat(fresnel_dielectric_cos(ctx.ndotv, eta))
        }
        ExprNode::LayerWeightFresnel { blend } => {
            let b = eval_expr_vec3(*blend, graph, ctx).x;
            let raw = (1.0 - b).max(1e-5);
            let eta = if ctx.backfacing { raw } else { 1.0 / raw };
            Vec3::splat(fresnel_dielectric_cos(ctx.ndotv, eta))
        }
        ExprNode::LayerWeightFacing { blend } => {
            let b = eval_expr_vec3(*blend, graph, ctx).x.clamp(0.0, 0.999_99);
            let exp = if b < 0.5 { 2.0 * b } else { 0.5 / (1.0 - b) };
            Vec3::splat(1.0 - ctx.ndotv.clamp(0.0, 1.0).powf(exp))
        }
        ExprNode::CombineColor { mode, a, b, c } => {
            let v = Vec3::new(
                eval_expr_vec3(*a, graph, ctx).x,
                eval_expr_vec3(*b, graph, ctx).x,
                eval_expr_vec3(*c, graph, ctx).x,
            );
            match mode {
                ColorSpaceMode::Rgb => v,
                ColorSpaceMode::Hsv => hsv_to_rgb_cycles(v),
                ColorSpaceMode::Hsl => hsl_to_rgb_cycles(v),
            }
        }
        ExprNode::SeparateColor {
            mode,
            color,
            channel,
        } => {
            let rgb = eval_expr_vec3(*color, graph, ctx);
            let converted = match mode {
                ColorSpaceMode::Rgb => rgb,
                ColorSpaceMode::Hsv => rgb_to_hsv_cycles(rgb),
                ColorSpaceMode::Hsl => rgb_to_hsl_cycles(rgb),
            };
            Vec3::splat(match channel {
                0 => converted.x,
                1 => converted.y,
                _ => converted.z,
            })
        }
        _ => Vec3::ZERO,
    }
}

fn eval_blend_or_texture_vec3(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    match node {
        ExprNode::MixScalar {
            factor,
            a,
            b,
            mode,
            clamp_01,
        } => Vec3::splat(blend_scalar(
            eval_expr_vec3(*factor, graph, ctx).x,
            eval_expr_vec3(*a, graph, ctx).x,
            eval_expr_vec3(*b, graph, ctx).x,
            *mode,
            *clamp_01,
        )),
        ExprNode::MixVec3 {
            factor,
            a,
            b,
            mode,
            clamp_01,
            unclamped_factor,
        } => {
            let t = eval_expr_vec3(*factor, graph, ctx).x;
            blend_rgb(
                if *unclamped_factor {
                    t
                } else {
                    t.clamp(0.0, 1.0)
                },
                eval_expr_vec3(*a, graph, ctx),
                eval_expr_vec3(*b, graph, ctx),
                *mode,
                *clamp_01,
            )
        }
        ExprNode::CombineVec3 { x, y, z } => Vec3::new(
            eval_expr_vec3(*x, graph, ctx).x,
            eval_expr_vec3(*y, graph, ctx).x,
            eval_expr_vec3(*z, graph, ctx).x,
        ),
        ExprNode::ExtractComponent { vec, index } => {
            let v = eval_expr_vec3(*vec, graph, ctx);
            Vec3::splat(match index {
                0 => v.x,
                1 => v.y,
                _ => v.z,
            })
        }
        ExprNode::SplatVec3(s) => Vec3::splat(eval_expr_vec3(*s, graph, ctx).x),
        ExprNode::ReorientedNormal { base, detail } => rnm(
            eval_expr_vec3(*base, graph, ctx),
            eval_expr_vec3(*detail, graph, ctx),
        ),
        ExprNode::AxisMix { a, b, factor } => axis_mix(
            eval_expr_vec3(*a, graph, ctx),
            eval_expr_vec3(*b, graph, ctx),
            eval_expr_vec3(*factor, graph, ctx).x,
        ),
        ExprNode::BumpNormal {
            base_normal,
            height,
            strength,
            distance,
            invert,
        } => eval_bump_normal(
            *base_normal,
            *height,
            *strength,
            *distance,
            *invert,
            graph,
            ctx,
        ),
        other => eval_procedural_texture_vec3(other, graph, ctx),
    }
}

fn sample_tangent_frame(ctx: &SurfaceSampleCtx) -> bevy_math::Mat3 {
    let n = unit_or_z(ctx.world_normal);
    let [x, y, z, sign] = ctx.world_tangent;
    let t = Vec3::new(x, y, z);
    let t = (t - n * n.dot(t))
        .try_normalize()
        .unwrap_or_else(|| n.any_orthonormal_vector());
    bevy_math::Mat3::from_cols(t, n.cross(t) * sign.signum(), n)
}

fn sample_normal(
    input: &Input<[f32; 3]>,
    space: crate::NormalSpace,
    graph: &ExprGraph,
    ctx: &SurfaceSampleCtx,
) -> Vec3 {
    let v = eval_input_vec3(input, graph, ctx);
    unit_or_z(match space {
        crate::NormalSpace::Tangent => v,
        crate::NormalSpace::BlenderWorld => sample_tangent_frame(ctx).transpose() * v,
    })
}

fn eval_bump_normal(
    base_normal: ExprId,
    height: ExprId,
    strength: ExprId,
    distance: ExprId,
    invert: bool,
    graph: &ExprGraph,
    ctx: &SurfaceSampleCtx,
) -> Vec3 {
    let base = unit_or_z(eval_expr_vec3(base_normal, graph, ctx));
    let eps = 0.00025_f32;
    let h0 = eval_expr_vec3(height, graph, ctx).x;
    let mut ctx_x = ctx.clone();
    let frame = sample_tangent_frame(ctx);
    ctx_x.world_position += frame.x_axis * eps;
    ctx_x.object_position.x += eps;
    ctx_x.uv.x += eps;
    let hx = eval_expr_vec3(height, graph, &ctx_x).x;
    let mut ctx_y = ctx.clone();
    ctx_y.world_position += frame.y_axis * eps;
    ctx_y.object_position.y += eps;
    ctx_y.uv.y += eps;
    let hy = eval_expr_vec3(height, graph, &ctx_y).x;
    let sign = if invert { -1.0 } else { 1.0 };
    let scale = eval_expr_vec3(distance, graph, ctx).x * sign;
    let weight = eval_expr_vec3(strength, graph, ctx).x.max(0.0);
    let r1 = frame.y_axis.cross(base);
    let r2 = base.cross(frame.x_axis);
    let det = frame.x_axis.dot(r1);
    if det.abs() < f32::EPSILON {
        return base;
    }
    let grad = ((hx - h0) * r1 + (hy - h0) * r2) * (scale * det.signum() / eps);
    unit_or_z(base.lerp(unit_or_z(det.abs() * base - grad), weight))
}

fn eval_procedural_texture_vec3(
    node: &ExprNode,
    graph: &ExprGraph,
    ctx: &SurfaceSampleCtx,
) -> Vec3 {
    match node {
        ExprNode::Noise3d {
            vector,
            scale,
            detail,
            roughness,
            lacunarity,
            color_output,
        } => {
            let p = eval_expr_vec3(*vector, graph, ctx);
            let sc = eval_expr_vec3(*scale, graph, ctx).x;
            let det = eval_expr_vec3(*detail, graph, ctx).x;
            let rgh = eval_expr_vec3(*roughness, graph, ctx).x;
            let lac = eval_expr_vec3(*lacunarity, graph, ctx).x;
            let r = shader_fbm_3d(p, sc, det, rgh, lac, 0);
            if *color_output {
                let g = shader_fbm_3d(p, sc, det, rgh, lac, 1_319);
                let b = shader_fbm_3d(p, sc, det, rgh, lac, 3_571);
                Vec3::new(r, g, b)
            } else {
                Vec3::splat(r)
            }
        }
        ExprNode::Voronoi3dF1 {
            vector,
            scale,
            randomness,
        } => Vec3::splat(voronoi_f1_3d(
            eval_expr_vec3(*vector, graph, ctx),
            eval_expr_vec3(*scale, graph, ctx).x,
            eval_expr_vec3(*randomness, graph, ctx).x,
        )),
        ExprNode::Wave3d {
            vector,
            scale,
            distortion,
            detail,
            kind,
            profile,
        } => {
            let p = eval_expr_vec3(*vector, graph, ctx) * eval_expr_vec3(*scale, graph, ctx).x;
            let dist = eval_expr_vec3(*distortion, graph, ctx).x;
            let det = eval_expr_vec3(*detail, graph, ctx).x;
            let coord = match kind {
                WaveKind::Bands => (p.x + p.y + p.z) * 10.0,
                WaveKind::Rings => p.length() * 20.0,
            };
            let phase = if dist.abs() > 1e-6 {
                coord + dist * (shader_fbm_3d(p, 1.0, det, 0.5, 2.0, 17) * 2.0 - 1.0)
            } else {
                coord
            };
            let v = match profile {
                WaveProfile::Sine => 0.5 + 0.5 * phase.sin(),
                WaveProfile::Saw => (phase / TAU).rem_euclid(1.0),
                WaveProfile::Triangle => (2.0 * (phase / TAU).rem_euclid(1.0) - 1.0).abs(),
            };
            Vec3::splat(v)
        }
        ExprNode::Gradient3d { vector, kind } => {
            let p = eval_expr_vec3(*vector, graph, ctx);
            Vec3::splat(eval_gradient_scalar(p, *kind))
        }
        ExprNode::Checker3d {
            vector,
            color1,
            color2,
            scale,
        } => {
            let scaled = eval_expr_vec3(*vector, graph, ctx) * eval_expr_vec3(*scale, graph, ctx).x;
            let p = ((scaled + Vec3::splat(0.000_001)) * 0.999_999).floor();
            let xi = (p.x as i32).abs();
            let yi = (p.y as i32).abs();
            let zi = (p.z as i32).abs();
            if i32::from(xi % 2 == yi % 2) == (zi % 2) {
                eval_expr_vec3(*color1, graph, ctx)
            } else {
                eval_expr_vec3(*color2, graph, ctx)
            }
        }
        ExprNode::Checkerboard2d {
            color1,
            color2,
            uv_tiling,
            uv_offset,
        } => {
            let c1 = eval_expr_vec3(*color1, graph, ctx);
            let c2 = eval_expr_vec3(*color2, graph, ctx);
            let scaled = ctx.uv * Vec2::from_array(*uv_tiling) - Vec2::from_array(*uv_offset);
            let cell = ((scaled.x.floor() as i32) + (scaled.y.floor() as i32)).rem_euclid(2);
            if cell == 0 { c1 } else { c2 }
        }
        other => eval_blender_texture_vec3(other, graph, ctx),
    }
}

fn eval_blender_texture_vec3(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    match node {
        ExprNode::VectorMapping {
            vector,
            location,
            rotation,
            scale,
            kind,
        } => crate::procedural::eval_vector_mapping(
            eval_expr_vec3(*vector, graph, ctx),
            eval_expr_vec3(*location, graph, ctx),
            eval_expr_vec3(*rotation, graph, ctx),
            eval_expr_vec3(*scale, graph, ctx),
            *kind,
        ),
        ExprNode::BlenderNoise {
            vector,
            w,
            scale,
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            distortion,
            dimensions,
            noise_type,
            normalize,
            output_color,
        } => crate::procedural::eval_blender_noise::<crate::procedural::CyclesCpu>(
            eval_expr_vec3(*vector, graph, ctx),
            eval_expr_vec3(*w, graph, ctx).x,
            eval_expr_vec3(*scale, graph, ctx).x,
            eval_expr_vec3(*detail, graph, ctx).x,
            eval_expr_vec3(*roughness, graph, ctx).x,
            eval_expr_vec3(*lacunarity, graph, ctx).x,
            eval_expr_vec3(*offset, graph, ctx).x,
            eval_expr_vec3(*gain, graph, ctx).x,
            eval_expr_vec3(*distortion, graph, ctx).x,
            *dimensions,
            *noise_type,
            *normalize,
            *output_color,
        ),
        ExprNode::BlenderWave {
            vector,
            scale,
            distortion,
            detail,
            detail_scale,
            detail_roughness,
            phase_offset,
            kind,
            bands_dir,
            rings_dir,
            profile,
        } => Vec3::splat(crate::procedural::eval_blender_wave(
            eval_expr_vec3(*vector, graph, ctx),
            eval_expr_vec3(*scale, graph, ctx).x,
            eval_expr_vec3(*distortion, graph, ctx).x,
            eval_expr_vec3(*detail, graph, ctx).x,
            eval_expr_vec3(*detail_scale, graph, ctx).x,
            eval_expr_vec3(*detail_roughness, graph, ctx).x,
            eval_expr_vec3(*phase_offset, graph, ctx).x,
            *kind,
            *bands_dir,
            *rings_dir,
            *profile,
        )),
        other => eval_blender_voronoi_vec3(other, graph, ctx),
    }
}

fn eval_blender_voronoi_vec3(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    match node {
        ExprNode::BlenderVoronoi {
            vector,
            w,
            scale,
            detail,
            roughness,
            lacunarity,
            smoothness,
            exponent,
            randomness,
            dimensions,
            feature,
            metric,
            normalize,
            output,
        } => crate::procedural::eval_blender_voronoi(
            eval_expr_vec3(*vector, graph, ctx),
            eval_expr_vec3(*w, graph, ctx).x,
            eval_expr_vec3(*scale, graph, ctx).x,
            eval_expr_vec3(*detail, graph, ctx).x,
            eval_expr_vec3(*roughness, graph, ctx).x,
            eval_expr_vec3(*lacunarity, graph, ctx).x,
            eval_expr_vec3(*smoothness, graph, ctx).x,
            eval_expr_vec3(*exponent, graph, ctx).x,
            eval_expr_vec3(*randomness, graph, ctx).x,
            *dimensions,
            *feature,
            *metric,
            *normalize,
            *output,
        ),
        ExprNode::SpaceTransform {
            vector,
            from,
            to,
            kind,
        } => space_transform(eval_expr_vec3(*vector, graph, ctx), *from, *to, *kind, ctx),
        ExprNode::Blackbody { temperature } => {
            crate::blackbody::blackbody_rec709(eval_expr_vec3(*temperature, graph, ctx).x)
        }
        ExprNode::TexProjection { coord, kind } => {
            crate::procedural::eval_tex_projection(eval_expr_vec3(*coord, graph, ctx), *kind)
        }
        ExprNode::ImageTexture { tex, uv, closest } => {
            let uv = eval_expr_vec3(*uv, graph, ctx).truncate();
            sample_image_node(tex, ctx, |img| {
                decode_image_sample(tex, img.sample(uv, tex.wrap, *closest))
            })
        }
        ExprNode::ImageBox {
            tex,
            position,
            normal,
            blend,
            closest,
        } => {
            let co = eval_expr_vec3(*position, graph, ctx);
            let n = eval_expr_vec3(*normal, graph, ctx);
            let weights = crate::images::box_projection_weights(n, *blend);
            let uvs = crate::images::box_projection_uvs(co, n);
            sample_image_node(tex, ctx, |img| {
                (0..3)
                    .filter(|&i| weights[i] > 0.0)
                    .map(|i| {
                        weights[i]
                            * decode_image_sample(tex, img.sample(uvs[i], tex.wrap, *closest))
                    })
                    .sum()
            })
        }
        other => eval_pattern_vec3(other, graph, ctx),
    }
}

fn eval_pattern_vec3(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    let vec = |id: ExprId| eval_expr_vec3(id, graph, ctx);
    let scalar = |id: ExprId| eval_expr_vec3(id, graph, ctx).x;
    match *node {
        ExprNode::WhiteNoise {
            vector,
            w,
            dimensions,
            output_color,
        } => {
            let out = patterns::white_noise(vec(vector).extend(scalar(w)), dimensions);
            if output_color {
                out.color
            } else {
                Vec3::splat(out.value)
            }
        }
        ExprNode::Magic {
            vector,
            scale,
            distortion,
            depth,
            output_color,
        } => {
            let color = patterns::magic(vec(vector), scalar(scale), scalar(distortion), depth);
            if output_color {
                color
            } else {
                Vec3::splat((color.x + color.y + color.z) / 3.0)
            }
        }
        ExprNode::Gabor {
            vector,
            scale,
            frequency,
            anisotropy,
            orientation,
            three_d,
            output,
        } => {
            let params = patterns::GaborParams {
                scale: scalar(scale),
                frequency: scalar(frequency),
                anisotropy: scalar(anisotropy),
                orientation: vec(orientation),
            };
            let sample = if three_d {
                patterns::gabor_3d(vec(vector), &params)
            } else {
                patterns::gabor_2d(vec(vector), &params)
            };
            Vec3::splat(sample.output(output))
        }
        _ => eval_brick_vec3(node, graph, ctx),
    }
}

fn eval_brick_vec3(node: &ExprNode, graph: &ExprGraph, ctx: &SurfaceSampleCtx) -> Vec3 {
    let vec = |id: ExprId| eval_expr_vec3(id, graph, ctx);
    let scalar = |id: ExprId| eval_expr_vec3(id, graph, ctx).x;
    let ExprNode::Brick {
        vector,
        color1,
        color2,
        mortar,
        scale,
        mortar_size,
        mortar_smooth,
        bias,
        brick_width,
        row_height,
        layout,
        output_fac,
    } = *node
    else {
        return Vec3::ZERO;
    };
    let params = patterns::BrickParams {
        color1: vec(color1),
        color2: vec(color2),
        mortar: vec(mortar),
        scale: scalar(scale),
        mortar_size: scalar(mortar_size),
        mortar_smooth: scalar(mortar_smooth),
        bias: scalar(bias),
        brick_width: scalar(brick_width),
        row_height: scalar(row_height),
    };
    let out = patterns::brick(vec(vector), &params, layout);
    if output_fac {
        Vec3::splat(out.fac)
    } else {
        out.color
    }
}

/// Cycles `svm_node_vector_transform`.
fn space_transform(
    v: Vec3,
    from: CoordinateSpace,
    to: CoordinateSpace,
    kind: TransformKind,
    ctx: &SurfaceSampleCtx,
) -> Vec3 {
    if from == to {
        return v;
    }
    let apply = |m: bevy_math::Affine3A, v: Vec3| match kind {
        TransformKind::Point => m.transform_point3(v),
        TransformKind::Vector => m.transform_vector3(v),
        TransformKind::Normal => bevy_math::Mat3::from(m.matrix3)
            .inverse()
            .transpose()
            .mul_vec3(v)
            .normalize_or_zero(),
    };
    let world = match from {
        CoordinateSpace::World => v,
        CoordinateSpace::Object => apply(ctx.world_from_object, v),
        CoordinateSpace::Camera => apply(ctx.camera_from_world.inverse(), v),
    };
    match to {
        CoordinateSpace::World => world,
        CoordinateSpace::Object => apply(ctx.world_from_object.inverse(), world),
        CoordinateSpace::Camera => apply(ctx.camera_from_world, world),
    }
}

fn eval_gradient_scalar(p: Vec3, kind: GradientKind) -> f32 {
    let raw = match kind {
        GradientKind::Linear => p.x,
        GradientKind::Quadratic => p.x.max(0.0).powi(2),
        GradientKind::Easing => {
            let r = p.x.clamp(0.0, 1.0);
            r * r * (3.0 - 2.0 * r)
        }
        GradientKind::Diagonal => f32::midpoint(p.x, p.y),
        GradientKind::Spherical => (0.999_999 - p.length()).max(0.0),
        GradientKind::QuadraticSphere => (0.999_999 - p.length()).max(0.0).powi(2),
        GradientKind::Radial => {
            let a = if p.x == 0.0 && p.y == 0.0 {
                0.0
            } else {
                p.y.atan2(p.x)
            };
            a / TAU + 0.5
        }
    };
    raw.clamp(0.0, 1.0)
}

fn fresnel_dielectric_cos(cosi: f32, eta: f32) -> f32 {
    let c = cosi.abs();
    let g = eta * eta - 1.0 + c * c;
    if g > 0.0 {
        let gs = g.sqrt();
        let a = (gs - c) / (gs + c);
        let b = (c * (gs + c) - 1.0) / (c * (gs - c) + 1.0);
        0.5 * a * a * (1.0 + b * b)
    } else {
        1.0
    }
}

#[allow(clippy::float_cmp)]
fn rgb_to_hsv_cycles(rgb: Vec3) -> Vec3 {
    let cmax = rgb.x.max(rgb.y).max(rgb.z);
    let cmin = rgb.x.min(rgb.y).min(rgb.z);
    let cdelta = cmax - cmin;
    let s = if cmax == 0.0 { 0.0 } else { cdelta / cmax };
    let h = if s == 0.0 {
        0.0
    } else {
        let c = (Vec3::splat(cmax) - rgb) / cdelta;
        let mut raw = if rgb.x == cmax {
            c.z - c.y
        } else if rgb.y == cmax {
            2.0 + c.x - c.z
        } else {
            4.0 + c.y - c.x
        } / 6.0;
        if raw < 0.0 {
            raw += 1.0;
        }
        raw
    };
    Vec3::new(h, s, cmax)
}

#[allow(clippy::float_cmp)]
fn hsv_to_rgb_cycles(hsv: Vec3) -> Vec3 {
    let (mut h, s, v) = (hsv.x, hsv.y, hsv.z);
    if s == 0.0 {
        return Vec3::splat(v);
    }
    if h == 1.0 {
        h = 0.0;
    }
    h *= 6.0;
    let i = h.floor();
    let f = h - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i as i32 {
        0 => Vec3::new(v, t, p),
        1 => Vec3::new(q, v, p),
        2 => Vec3::new(p, v, t),
        3 => Vec3::new(p, q, v),
        4 => Vec3::new(t, p, v),
        _ => Vec3::new(v, p, q),
    }
}

#[allow(clippy::float_cmp)]
fn rgb_to_hsl_cycles(rgb: Vec3) -> Vec3 {
    let cmax = rgb.x.max(rgb.y).max(rgb.z);
    let cmin = rgb.x.min(rgb.y).min(rgb.z);
    let l = f32::midpoint(cmax, cmin).min(1.0);
    if cmax == cmin {
        return Vec3::new(0.0, 0.0, l);
    }
    let cdelta = cmax - cmin;
    let s = if l > 0.5 {
        cdelta / (2.0 - cmax - cmin)
    } else {
        cdelta / (cmax + cmin)
    };
    let raw_h = if cmax == rgb.x {
        (rgb.y - rgb.z) / cdelta + if rgb.y < rgb.z { 6.0 } else { 0.0 }
    } else if cmax == rgb.y {
        (rgb.z - rgb.x) / cdelta + 2.0
    } else {
        (rgb.x - rgb.y) / cdelta + 4.0
    };
    Vec3::new(raw_h / 6.0, s, l)
}

fn hsl_to_rgb_cycles(hsl: Vec3) -> Vec3 {
    let (h, s, l) = (hsl.x, hsl.y, hsl.z);
    let nr = ((h * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    let ng = (2.0 - (h * 6.0 - 2.0).abs()).clamp(0.0, 1.0);
    let nb = (2.0 - (h * 6.0 - 4.0).abs()).clamp(0.0, 1.0);
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    Vec3::new(
        (nr - 0.5) * chroma + l,
        (ng - 0.5) * chroma + l,
        (nb - 0.5) * chroma + l,
    )
}

fn eval_hsv_adjust(rgb: Vec3, hue: f32, sat: f32, val: f32, fac: f32) -> Vec3 {
    let mut hsv = rgb_to_hsv_cycles(rgb);
    let h_sum = hsv.x + hue + 0.5;
    hsv.x = h_sum - h_sum.floor();
    hsv.y = (hsv.y * sat).clamp(0.0, 1.0);
    hsv.z *= val;
    let out = hsv_to_rgb_cycles(hsv);
    (out * fac + rgb * (1.0 - fac)).max(Vec3::ZERO)
}

/// Blender Gamma leaves non-positive channels unchanged, even for a fractional exponent.
pub fn gamma_rgb(color: Vec3, gamma: f32) -> Vec3 {
    color.map(|x| if x > 0.0 { x.powf(gamma) } else { x })
}
