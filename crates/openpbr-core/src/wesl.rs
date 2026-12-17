//! WESL / WGSL code generation for [`crate::OpenPbrSurface`] and [`crate::expr::ExprGraph`],
//! targeting Bevy `0.20.1`'s `ExtendedMaterial<StandardMaterial, ...>` while retaining Bevy's
//! native PBR lighting, shadows, environment maps, and tonemapping.

use crate::{
    AttributeBinding, Input, OpenPbrSurface, TextureBinding, TextureSwizzle,
    expr::{
        ColorBlendMode, ColorRampStop, ColorSpaceMode, ExprGraph, ExprId, ExprNode, GeometryInput,
        GradientKind, MapRangeInterp, RampInterp, ScalarBinaryOp, ScalarTernaryOp, ScalarUnaryOp,
        VecBinaryOp, VecTernaryOp, VecToScalarOp, VecUnaryOp, WaveKind, WaveProfile,
    },
};
use bevy_math::{EulerRot, Mat3};
use std::{collections::BTreeSet, fmt::Write};

const OPENPBR_WESL_LIBRARY: &str = r"
const OPENPBR_PI: f32 = 3.14159265359;
const OPENPBR_TAU: f32 = 6.28318530718;

fn openpbr_unit_or_z(v: vec3<f32>) -> vec3<f32> {
    if dot(v, v) < 1e-8 {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return normalize(v);
}

fn openpbr_rnm(base: vec3<f32>, detail: vec3<f32>) -> vec3<f32> {
    if all(detail.xy == vec2<f32>(0.0)) && detail.z >= 0.0 {
        return openpbr_unit_or_z(base);
    }
    let n = openpbr_unit_or_z(base);
    let t = n + vec3<f32>(0.0, 0.0, 1.0);
    let u = detail * vec3<f32>(-1.0, -1.0, 1.0);
    return openpbr_unit_or_z(t * (dot(t, u) / max(1e-6, t.z)) - u);
}

fn openpbr_axis_mix(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    if dot(b, b) < 1e-8 {
        return openpbr_unit_or_z(a);
    }
    let v = normalize(b);
    return openpbr_unit_or_z(mix(a, select(v, -v, dot(a, v) < 0.0), clamp(t, 0.0, 1.0)));
}

fn openpbr_normal_reflectance(ior: f32) -> f32 {
    let a = (ior - 1.0) / (ior + 1.0);
    return a * a;
}

fn openpbr_coat_roughness(base_r: f32, coat_r: f32, coat_w: f32) -> f32 {
    let r2 = base_r * base_r;
    let cr2 = coat_r * coat_r;
    let affected = pow(min(1.0, r2 * r2 + 2.0 * cr2 * cr2), 0.25);
    return mix(base_r, affected, clamp(coat_w, 0.0, 1.0));
}

fn openpbr_coat_substrate(
    base_rgb: vec3<f32>,
    coat_ior: f32,
    coat_w: f32,
    coat_darkening: f32,
    coat_color: vec3<f32>,
) -> vec3<f32> {
    let w = clamp(coat_w, 0.0, 1.0);
    if w <= 0.0 {
        return base_rgb;
    }
    let cf0 = openpbr_normal_reflectance(max(1.0, coat_ior));
    let internal = 1.0 - (1.0 - cf0) / max(1e-5, coat_ior * coat_ior);
    let darkening = vec3<f32>(1.0 - internal) / max(vec3<f32>(1e-5), vec3<f32>(1.0) - base_rgb * internal);
    let darkened = base_rgb * mix(vec3<f32>(1.0), darkening, w * clamp(coat_darkening, 0.0, 1.0));
    return darkened * mix(vec3<f32>(1.0), coat_color, w);
}

fn openpbr_thin_film(
    f0: vec3<f32>,
    cos_theta: f32,
    weight: f32,
    thickness_um: f32,
    film_ior: f32,
) -> vec3<f32> {
    let w = clamp(weight, 0.0, 1.0);
    if w <= 0.0 {
        return f0;
    }
    let eta = max(1.0, film_ior);
    let c = clamp(cos_theta, 0.0, 1.0);
    let cos_t = sqrt(max(0.0, 1.0 - (1.0 - c * c) / (eta * eta)));
    let phase = (4.0 * OPENPBR_PI * eta * thickness_um * cos_t) / vec3<f32>(0.630, 0.535, 0.455);
    let a = (1.0 - eta) / (1.0 + eta);
    let r = sqrt(clamp(f0, vec3<f32>(0.0), vec3<f32>(0.9999)));
    let b = (eta * (vec3<f32>(1.0) - r) - (vec3<f32>(1.0) + r))
          / (eta * (vec3<f32>(1.0) - r) + (vec3<f32>(1.0) + r));
    let osc = 2.0 * a * b * cos(phase);
    let airy = (vec3<f32>(a * a) + b * b + osc) / (vec3<f32>(1.0) + a * a * b * b + osc);
    return mix(f0, clamp(airy, vec3<f32>(0.0), vec3<f32>(1.0)), w);
}

fn openpbr_pcg3d_mix(words: vec3<u32>) -> vec3<u32> {
    let x = words.x + words.y * words.z;
    let y = words.y + words.z * x;
    let z = words.z + x * y;
    return vec3<u32>(x, y, z);
}

fn openpbr_pcg3d_seed(cell: vec3<i32>) -> vec3<u32> {
    return openpbr_pcg3d_mix(bitcast<vec3<u32>>(cell) * 1664525u + vec3<u32>(1013904223u));
}

fn openpbr_pcg3d(ix: i32, iy: i32, iz: i32) -> vec3<f32> {
    let seed = openpbr_pcg3d_seed(vec3<i32>(ix, iy, iz));
    return vec3<f32>(openpbr_pcg3d_mix(seed ^ (seed >> vec3<u32>(16u)))) / 4294967295.0;
}

fn openpbr_voronoi_jitter(cell: vec3<i32>) -> vec3<f32> {
    let seed = openpbr_pcg3d_seed(cell);
    let shifted = bitcast<vec3<i32>>(seed) >> vec3<u32>(16u);
    let hash = openpbr_pcg3d_mix(seed ^ bitcast<vec3<u32>>(shifted));
    return vec3<f32>(hash & vec3<u32>(0x7fffffffu)) / 2147483647.0;
}

fn openpbr_voronoi_f1_3d(pos: vec3<f32>, scale: f32, randomness: f32) -> f32 {
    let r = clamp(randomness, 0.0, 1.0);
    let scaled = pos * scale;
    let cell = floor(scaled);
    let local = scaled - cell;
    let cx = i32(cell.x);
    let cy = i32(cell.y);
    let cz = i32(cell.z);
    var min_dist = 1e9;
    for (var k = -1; k <= 1; k = k + 1) {
        for (var j = -1; j <= 1; j = j + 1) {
            for (var i = -1; i <= 1; i = i + 1) {
                let jitter = openpbr_voronoi_jitter(vec3<i32>(cx + i, cy + j, cz + k)) * r;
                let pt = vec3<f32>(f32(i), f32(j), f32(k)) + jitter;
                min_dist = min(min_dist, distance(pt, local));
            }
        }
    }
    return min_dist;
}

fn openpbr_noise_octave_3d(p: vec3<f32>, seed_off: i32) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let cx = i32(cell.x) + seed_off;
    let cy = i32(cell.y) + seed_off * 31;
    let cz = i32(cell.z) + seed_off * 73;
    let g000 = dot(openpbr_pcg3d(cx, cy, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 0.0, 0.0));
    let g100 = dot(openpbr_pcg3d(cx + 1, cy, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 0.0, 0.0));
    let g010 = dot(openpbr_pcg3d(cx, cy + 1, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 1.0, 0.0));
    let g110 = dot(openpbr_pcg3d(cx + 1, cy + 1, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 1.0, 0.0));
    let g001 = dot(openpbr_pcg3d(cx, cy, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 0.0, 1.0));
    let g101 = dot(openpbr_pcg3d(cx + 1, cy, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 0.0, 1.0));
    let g011 = dot(openpbr_pcg3d(cx, cy + 1, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 1.0, 1.0));
    let g111 = dot(openpbr_pcg3d(cx + 1, cy + 1, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 1.0, 1.0));
    let x00 = mix(g000, g100, u.x);
    let x10 = mix(g010, g110, u.x);
    let x01 = mix(g001, g101, u.x);
    let x11 = mix(g011, g111, u.x);
    let y0 = mix(x00, x10, u.y);
    let y1 = mix(x01, x11, u.y);
    return clamp(0.5 + 0.5 * mix(y0, y1, u.z), 0.0, 1.0);
}

fn openpbr_fbm_3d(pos: vec3<f32>, scale: f32, detail: f32, roughness: f32, lacunarity: f32, seed_off: i32) -> f32 {
    let octs = clamp(detail, 0.0, 15.0);
    let full = i32(floor(octs));
    let rem = octs - f32(full);
    var freq = scale;
    var amp = 1.0;
    var sum = 0.0;
    var norm = 0.0;
    let r = clamp(roughness, 0.0, 1.0);
    let lac = max(0.001, lacunarity);
    for (var oct = 0; oct <= full; oct = oct + 1) {
        let w = select(rem, 1.0, oct < full);
        if w > 0.0 {
            sum = sum + openpbr_noise_octave_3d(pos * freq, seed_off + oct * 197) * amp * w;
            norm = norm + amp * w;
        }
        amp = amp * r;
        freq = freq * lac;
    }
    if norm > 0.0 {
        return clamp(sum / norm, 0.0, 1.0);
    }
    return 0.5;
}

fn openpbr_dodge(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let one = vec3<f32>(1.0);
    let zero = vec3<f32>(0.0);
    let d = one - t * b;
    let ratio = a / select(one, d, d > zero);
    return select(select(one, min(one, ratio), d > zero), zero, a == zero);
}

fn openpbr_burn(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let one = vec3<f32>(1.0);
    let zero = vec3<f32>(0.0);
    let d = vec3<f32>(1.0 - t) + t * b;
    let ratio = (one - a) / select(one, d, d > zero);
    return select(zero, clamp(one - ratio, zero, one), d > zero);
}

// Match blend_rgb's normalized hue direction and achromatic guards.
fn openpbr_blend_hsv(a: vec3<f32>, b: vec3<f32>, t: f32, mode: u32) -> vec3<f32> {
    let va = max(a.x, max(a.y, a.z));
    let vb = max(b.x, max(b.y, b.z));
    let ca = va - min(a.x, min(a.y, a.z));
    let cb = vb - min(b.x, min(b.y, b.z));
    let sa = ca / (va + 1e-20);
    let sb = cb / (vb + 1e-20);
    let ha = (a - vec3<f32>(va)) / (ca + 1e-20);
    let hb = (b - vec3<f32>(vb)) / (cb + 1e-20);
    if mode == 3u {
        return mix(va, vb, t) * (vec3<f32>(1.0) + sa * ha);
    }
    if mode == 1u {
        if ca == 0.0 { return a; }
        return va * (vec3<f32>(1.0) + mix(sa, sb, t) * ha);
    }
    if cb == 0.0 { return a; }
    let sat = select(sb, sa, mode == 0u);
    return mix(a, va * (vec3<f32>(1.0) + sat * hb), t);
}

fn openpbr_fresnel_dielectric_cos(cosi: f32, eta: f32) -> f32 {
    let c = abs(cosi);
    let g = eta * eta - 1.0 + c * c;
    if g > 0.0 {
        let gs = sqrt(g);
        let a_term = (gs - c) / (gs + c);
        let b_term = (c * (gs + c) - 1.0) / (c * (gs - c) + 1.0);
        return 0.5 * a_term * a_term * (1.0 + b_term * b_term);
    }
    return 1.0;
}

fn openpbr_rgb_to_hsv(rgb: vec3<f32>) -> vec3<f32> {
    let c_max = max(rgb.x, max(rgb.y, rgb.z));
    let c_min = min(rgb.x, min(rgb.y, rgb.z));
    let c_delta = c_max - c_min;
    let s_val = select(0.0, c_delta / c_max, c_max != 0.0);
    var h_val = 0.0;
    if s_val != 0.0 {
        let c_vec = (vec3<f32>(c_max) - rgb) / c_delta;
        if rgb.x == c_max {
            h_val = c_vec.z - c_vec.y;
        } else if rgb.y == c_max {
            h_val = 2.0 + c_vec.x - c_vec.z;
        } else {
            h_val = 4.0 + c_vec.y - c_vec.x;
        }
        h_val = h_val / 6.0;
        if h_val < 0.0 {
            h_val = h_val + 1.0;
        }
    }
    return vec3<f32>(h_val, s_val, c_max);
}

fn openpbr_hsv_to_rgb(hsv: vec3<f32>) -> vec3<f32> {
    var h_val = hsv.x;
    let s_val = hsv.y;
    let v_val = hsv.z;
    if s_val == 0.0 {
        return vec3<f32>(v_val);
    }
    if h_val == 1.0 {
        h_val = 0.0;
    }
    h_val = h_val * 6.0;
    let sector = floor(h_val);
    let frac = h_val - sector;
    let p_ch = v_val * (1.0 - s_val);
    let q_ch = v_val * (1.0 - s_val * frac);
    let t_ch = v_val * (1.0 - s_val * (1.0 - frac));
    if sector == 0.0 { return vec3<f32>(v_val, t_ch, p_ch); }
    if sector == 1.0 { return vec3<f32>(q_ch, v_val, p_ch); }
    if sector == 2.0 { return vec3<f32>(p_ch, v_val, t_ch); }
    if sector == 3.0 { return vec3<f32>(p_ch, q_ch, v_val); }
    if sector == 4.0 { return vec3<f32>(t_ch, p_ch, v_val); }
    return vec3<f32>(v_val, p_ch, q_ch);
}

fn openpbr_rgb_to_hsl(rgb: vec3<f32>) -> vec3<f32> {
    let c_max = max(rgb.x, max(rgb.y, rgb.z));
    let c_min = min(rgb.x, min(rgb.y, rgb.z));
    let l_val = min(1.0, (c_max + c_min) * 0.5);
    if c_max == c_min {
        return vec3<f32>(0.0, 0.0, l_val);
    }
    let c_delta = c_max - c_min;
    let s_val = select(c_delta / (c_max + c_min), c_delta / (2.0 - c_max - c_min), l_val > 0.5);
    var h_val = 0.0;
    if c_max == rgb.x {
        h_val = (rgb.y - rgb.z) / c_delta + select(0.0, 6.0, rgb.y < rgb.z);
    } else if c_max == rgb.y {
        h_val = (rgb.z - rgb.x) / c_delta + 2.0;
    } else {
        h_val = (rgb.x - rgb.y) / c_delta + 4.0;
    }
    return vec3<f32>(h_val / 6.0, s_val, l_val);
}

fn openpbr_hsl_to_rgb(hsl: vec3<f32>) -> vec3<f32> {
    let h_val = hsl.x;
    let s_val = hsl.y;
    let l_val = hsl.z;
    let nr = clamp(abs(h_val * 6.0 - 3.0) - 1.0, 0.0, 1.0);
    let ng = clamp(2.0 - abs(h_val * 6.0 - 2.0), 0.0, 1.0);
    let nb = clamp(2.0 - abs(h_val * 6.0 - 4.0), 0.0, 1.0);
    let chroma = (1.0 - abs(2.0 * l_val - 1.0)) * s_val;
    return vec3<f32>(
        (nr - 0.5) * chroma + l_val,
        (ng - 0.5) * chroma + l_val,
        (nb - 0.5) * chroma + l_val,
    );
}

fn openpbr_hsv_adjust(rgb: vec3<f32>, hue: f32, sat: f32, val: f32, fac: f32) -> vec3<f32> {
    var hsv = openpbr_rgb_to_hsv(rgb);
    let h_sum = hsv.x + hue + 0.5;
    hsv.x = h_sum - floor(h_sum);
    hsv.y = clamp(hsv.y * sat, 0.0, 1.0);
    hsv.z = hsv.z * val;
    let adjusted = openpbr_hsv_to_rgb(hsv);
    return max(vec3<f32>(0.0), adjusted * fac + rgb * (1.0 - fac));
}

fn openpbr_bump_world_normal(
    world_pos: vec3<f32>,
    base_world_n: vec3<f32>,
    height_field: f32,
    distance_m: f32,
    strength: f32,
) -> vec3<f32> {
    let n = normalize(base_world_n);
    let dpdx_p = dpdx(world_pos);
    let dpdy_p = dpdy(world_pos);
    let dhdx = dpdx(height_field);
    let dhdy = dpdy(height_field);
    let r1 = cross(dpdy_p, n);
    let r2 = cross(n, dpdx_p);
    let det = dot(dpdx_p, r1);
    let abs_det = abs(det);
    if abs_det < 1e-12 {
        return n;
    }
    let sign_det = select(-1.0, 1.0, det >= 0.0);
    let scaled_grad = (distance_m * sign_det) * (dhdx * r1 + dhdy * r2);
    let perturbed = normalize(abs_det * n - scaled_grad);
    return normalize(mix(n, perturbed, max(strength, 0.0)));
}
";

/// Reusable WESL helper library implementing OpenPBR `1.1.2` optical bridges (`openpbr_rnm`,
/// `openpbr_axis_mix`, `openpbr_coat_roughness`, `openpbr_coat_substrate`, `openpbr_thin_film`)
/// and procedural noise/bump/color-space helpers shared by vertex and fragment stages.
pub const fn openpbr_wesl_library() -> &'static str {
    OPENPBR_WESL_LIBRARY
}

/// Hooks mapping abstract [`ExprGraph`] `Param`, `Attribute`, `Texture`, and `Geometry` nodes
/// onto concrete WGSL identifiers inside a generated Bevy `0.20.1` vertex or fragment shader.
pub trait WeslBindingResolver {
    /// Resolves a dynamic scalar parameter `name` to a WGSL `f32` expression.
    fn resolve_param(&self, name: &str, default_value: f32) -> String;
    /// Resolves a mesh or instance attribute binding to a WGSL `vec3<f32>` expression.
    fn resolve_attribute(&self, attr: &AttributeBinding) -> String;
    /// Resolves a three-channel RGB/tangent-normal texture sample to a WGSL `vec3<f32>` expression.
    fn resolve_texture_vec3(&self, tex: &TextureBinding) -> String;
    /// Resolves a single-channel texture read to a WGSL `f32` expression.
    fn resolve_texture_scalar(&self, tex: &TextureBinding) -> String;
    /// Resolves a built-in [`GeometryInput`] to a WGSL `vec3<f32>` expression.
    fn resolve_geometry(&self, input: GeometryInput) -> String;
    /// Whether Bevy has already applied this exact texture to the substrate normal.
    fn standard_normal_applied(&self, _tex: &TextureBinding) -> bool {
        false
    }

    /// Resolves clamped `dot(N, V)` for view-dependent Fresnel/fuzz/thin-film expressions.
    fn resolve_ndotv(&self) -> String {
        "clamp(dot(pbr_input.N, pbr_input.V), 0.0, 1.0)".to_string()
    }

    /// Resolves Blender-space view direction pointing toward the viewer.
    fn resolve_view_dir(&self) -> String {
        if self.resolve_ndotv().contains("pbr_input") {
            "normalize(vec3<f32>(pbr_input.V.x, -pbr_input.V.z, pbr_input.V.y))".to_string()
        } else {
            "vec3<f32>(0.0, 0.0, 1.0)".to_string()
        }
    }
}

fn collect_reachable(graph: &ExprGraph, root: ExprId, set: &mut BTreeSet<ExprId>) {
    if !set.insert(root) {
        return;
    }
    if let Some(node) = graph.get(root) {
        for child in node.child_ids() {
            collect_reachable(graph, child, set);
        }
    }
}

/// Emits WGSL setup statements and returns `(setup_lines, scalar_wgsl_expr)` for a scalar
/// [`Input<f32>`] (for example, [`OpenPbrSurface::base_height`] inside a generated vertex shader).
pub fn emit_scalar_input_wesl(
    input: &Input<f32>,
    graph: &ExprGraph,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) -> (String, String) {
    match input {
        Input::Constant(v) => (String::new(), format!("{v:?}")),
        Input::Texture(tex) => (String::new(), resolver.resolve_texture_scalar(tex)),
        Input::Attribute(attr) => (
            String::new(),
            format!("{}.x", resolver.resolve_attribute(attr)),
        ),
        Input::Expression(root) => {
            let mut reachable = BTreeSet::new();
            collect_reachable(graph, *root, &mut reachable);
            let setup = emit_expr_ssa_bindings(graph, Some(&reachable), var_prefix, resolver);
            (setup, format!("{var_prefix}{}.x", root.0))
        }
    }
}

/// Emits SSA `let <var_prefix><idx>: vec3<f32> = ...;` WGSL statements for nodes in `graph`,
/// returning the emitted statements in dependency order.
pub fn emit_expr_ssa_bindings(
    graph: &ExprGraph,
    filter: Option<&BTreeSet<ExprId>>,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) -> String {
    let mut out = String::new();
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    for (idx, node) in graph.nodes.iter().enumerate() {
        let id = ExprId(idx as u32);
        if filter.is_some_and(|set| !set.contains(&id)) {
            continue;
        }
        let var = format!("{var_prefix}{idx}");
        match node {
            ExprNode::ConstFloat(v) => {
                let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({v:?});");
            }
            ExprNode::ConstVec3([x, y, z]) => {
                let _ = writeln!(
                    out,
                    "    let {var}: vec3<f32> = vec3<f32>({x:?}, {y:?}, {z:?});"
                );
            }
            ExprNode::ConstBool(b) => {
                let v = if *b { "1.0" } else { "0.0" };
                let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({v});");
            }
            ExprNode::Param {
                name,
                default_value,
            } => {
                let expr = resolver.resolve_param(name, *default_value);
                let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({expr});");
            }
            ExprNode::Attribute(attr) => {
                let expr = resolver.resolve_attribute(attr);
                let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
            }
            ExprNode::Texture(tex) => {
                if tex.swizzle == TextureSwizzle::Rgb {
                    let expr = resolver.resolve_texture_vec3(tex);
                    let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
                } else {
                    let expr = resolver.resolve_texture_scalar(tex);
                    let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({expr});");
                }
            }
            ExprNode::Geometry(g) => {
                let expr = resolver.resolve_geometry(*g);
                let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
            }
            ExprNode::GeneratedPosition => {
                let expr = resolver.resolve_geometry(GeometryInput::ObjectPosition);
                let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
            }
            ExprNode::TexCoordReflection => {
                let n = resolver.resolve_geometry(GeometryInput::WorldNormal);
                let v = resolver.resolve_view_dir();
                let _ = writeln!(out, "    let {var}_n = {n};");
                let _ = writeln!(out, "    let {var}_v = {v};");
                let _ = writeln!(
                    out,
                    "    let {var}: vec3<f32> = 2.0 * dot({var}_n, {var}_v) * {var}_n - {var}_v;"
                );
            }
            ExprNode::TexCoordWindow => {
                let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>(0.0);");
            }
            ExprNode::BumpNormal {
                base_normal,
                height,
                strength,
                distance,
                invert,
            } => {
                let sign = if *invert { "-1.0" } else { "1.0" };
                let pos = resolver.resolve_geometry(GeometryInput::WorldPosition);
                let _ = writeln!(
                    out,
                    "    let {var} = openpbr_bump_world_normal({pos}, {}, {}, {} * {sign}, {});",
                    vref(*base_normal),
                    sref(*height),
                    sref(*distance),
                    sref(*strength)
                );
            }
            ExprNode::TangentNormalMap { color, strength } => {
                let rgb = vref(*color);
                let weight = sref(*strength);
                let n = resolver.resolve_geometry(GeometryInput::WorldNormal);
                let _ = writeln!(
                    out,
                    "    let {var}_mapped = bbn_tangent_to_world(in, pbr_in, is_front, {rgb} * 2.0 - vec3<f32>(1.0));"
                );
                let _ = writeln!(
                    out,
                    "    let {var} = normalize(mix({n}, vec3<f32>({var}_mapped.x, -{var}_mapped.z, {var}_mapped.y), max({weight}, 0.0)));"
                );
            }
            other => emit_expr_node_wgsl(&mut out, &var, other, var_prefix, resolver),
        }
    }

    out
}

/// Emits the unary vector operation for a named vector in either shader stage.
pub fn emit_vec_unary_wgsl(op: VecUnaryOp, v: &str) -> String {
    match op {
        VecUnaryOp::Normalize => {
            format!("select(vec3<f32>(0.0), normalize({v}), dot({v}, {v}) > 1e-16)")
        }
        VecUnaryOp::Floor => format!("floor({v})"),
        VecUnaryOp::Round => format!("floor({v} + vec3<f32>(0.5))"),
        VecUnaryOp::Sign => format!("sign({v})"),
        VecUnaryOp::Ceil => format!("ceil({v})"),
        VecUnaryOp::Fract => format!("({v} - floor({v}))"),
        VecUnaryOp::Abs => format!("abs({v})"),
        VecUnaryOp::Negate => format!("(-{v})"),
        VecUnaryOp::Sin => format!("sin({v})"),
        VecUnaryOp::Cos => format!("cos({v})"),
        VecUnaryOp::Tan => format!("tan({v})"),
    }
}

/// Emits the binary vector operation for named vectors in either shader stage.
pub fn emit_vec_binary_wgsl(op: VecBinaryOp, a: &str, b: &str) -> String {
    match op {
        VecBinaryOp::Add => format!("({a} + {b})"),
        VecBinaryOp::Subtract => format!("({a} - {b})"),
        VecBinaryOp::Multiply => format!("({a} * {b})"),
        VecBinaryOp::Divide => {
            format!("select(vec3<f32>(0.0), {a} / {b}, abs({b}) > vec3<f32>(1e-12))")
        }
        VecBinaryOp::Cross => format!("cross({a}, {b})"),
        VecBinaryOp::Project => {
            format!(
                "select(vec3<f32>(0.0), {b} * (dot({a}, {b}) / max(1e-12, dot({b}, {b}))), dot({b}, {b}) > 1e-12)"
            )
        }
        VecBinaryOp::Reflect => {
            format!("reflect({a}, select(vec3<f32>(0.0), normalize({b}), dot({b}, {b}) > 0.0))")
        }
        VecBinaryOp::Minimum => format!("min({a}, {b})"),
        VecBinaryOp::Maximum => format!("max({a}, {b})"),
        VecBinaryOp::Snap => {
            format!("(floor({a} / select({b}, vec3<f32>(1.0), {b} == vec3<f32>(0.0))) * {b})")
        }
        VecBinaryOp::Power => {
            // WGSL pow is undefined on negative bases. Restore the sign for odd exponents.
            let zero = "vec3<f32>(0.0)";
            let one = "vec3<f32>(1.0)";
            let base = format!("select(abs({a}), {one}, {a} == {zero})");
            let magnitude = format!(
                "select(pow({base}, {b}), select({zero}, {one}, {b} == {zero}), {a} == {zero})"
            );
            let sign = format!("select({one}, -{one}, fract({b} * 0.5) != {zero})");
            let negative = format!("select({zero}, {sign}, trunc({b}) == {b})");
            format!("({magnitude} * select({one}, {negative}, {a} < {zero}))")
        }
        VecBinaryOp::Modulo => {
            format!(
                "select(vec3<f32>(0.0), {a} - {b} * trunc({a} / {b}), abs({b}) > vec3<f32>(1e-12))"
            )
        }
    }
}

/// Emits a three-input vector operation. The refraction ratio is stored in `c.x`.
pub fn emit_vec_ternary_wgsl(op: VecTernaryOp, a: &str, b: &str, c: &str) -> String {
    match op {
        VecTernaryOp::Mix { clamp_factor } => {
            if clamp_factor {
                format!("mix({a}, {b}, clamp({c}, vec3<f32>(0.0), vec3<f32>(1.0)))")
            } else {
                format!("mix({a}, {b}, {c})")
            }
        }
        VecTernaryOp::Wrap => {
            let range = format!("({b} - {c})");
            let safe_range = format!("select({range}, vec3<f32>(1.0), {range} == vec3<f32>(0.0))");
            format!(
                "select(({a}) - ({range}) * floor((({a}) - ({c})) / {safe_range}), {c}, {range} == vec3<f32>(0.0))"
            )
        }
        VecTernaryOp::Faceforward => format!("faceForward({a}, {b}, {c})"),
        VecTernaryOp::Refract => {
            let normal = emit_vec_unary_wgsl(VecUnaryOp::Normalize, b);
            format!("refract({a}, {normal}, {c}.x)")
        }
    }
}

fn emit_expr_node_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::ScalarUnary {
            op,
            input,
            clamp_01,
        } => {
            let val = maybe_clamp_scalar(&emit_scalar_unary_wgsl(*op, &sref(*input)), *clamp_01);
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({val});");
        }
        ExprNode::ScalarBinary {
            op,
            lhs,
            rhs,
            clamp_01,
        } => {
            let val = maybe_clamp_scalar(
                &emit_scalar_binary_wgsl(*op, &sref(*lhs), &sref(*rhs)),
                *clamp_01,
            );
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({val});");
        }
        ExprNode::ScalarTernary {
            op,
            a,
            b,
            c,
            clamp_01,
        } => {
            let val = maybe_clamp_scalar(
                &emit_scalar_ternary_wgsl(*op, &sref(*a), &sref(*b), &sref(*c)),
                *clamp_01,
            );
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({val});");
        }
        ExprNode::VecUnary { op, input } => {
            let expr = emit_vec_unary_wgsl(*op, &vref(*input));
            let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
        }
        ExprNode::VecBinary { op, lhs, rhs } => {
            let expr = emit_vec_binary_wgsl(*op, &vref(*lhs), &vref(*rhs));
            let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
        }
        ExprNode::VecTernary { op, a, b, c } => {
            let expr = emit_vec_ternary_wgsl(*op, &vref(*a), &vref(*b), &vref(*c));
            let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
        }
        ExprNode::VecScale { vec, scale } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = ({}) * ({});",
                vref(*vec),
                sref(*scale)
            );
        }
        ExprNode::VecToScalar { op, lhs, rhs } => {
            let a = vref(*lhs);
            let b = vref(*rhs);
            let s = match op {
                VecToScalarOp::Dot => format!("dot({a}, {b})"),
                VecToScalarOp::Distance => format!("distance({a}, {b})"),
                VecToScalarOp::Length => format!("length({a})"),
            };
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({s});");
        }
        ExprNode::Smoothstep { edge0, edge1, x } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>(smoothstep({}, {}, {}));",
                sref(*edge0),
                sref(*edge1),
                sref(*x)
            );
        }
        other => emit_expr_node_advanced_wgsl(out, var, other, var_prefix, resolver),
    }
}

/// Emit one channel of Blender Map Range in a vertex or material shader.
#[allow(clippy::too_many_arguments)]
pub fn emit_map_range_wgsl(
    out: &mut String,
    var: &str,
    val: &str,
    f0: &str,
    f1: &str,
    t0: &str,
    t1: &str,
    st: &str,
    interp: MapRangeInterp,
    clamp: bool,
) {
    let _ = writeln!(out, "    let {var}_span = {f1} - {f0};");
    let clamp_t = matches!(
        interp,
        MapRangeInterp::Smoothstep | MapRangeInterp::Smootherstep
    );
    let ratio = format!("(({val} - {f0}) / select({var}_span, 1.0, {var}_span == 0.0))");
    let ratio = if clamp_t {
        format!("clamp({ratio}, 0.0, 1.0)")
    } else {
        ratio
    };
    let _ = writeln!(
        out,
        "    let {var}_t = select(0.0, {ratio}, {var}_span != 0.0);"
    );
    let mapped = match interp {
        MapRangeInterp::Linear => format!("{var}_t"),
        MapRangeInterp::Stepped => format!(
            "select(0.0, floor({var}_t * ({st} + 1.0)) / select({st}, 1.0, {st} == 0.0), {st} != 0.0)"
        ),
        MapRangeInterp::Smoothstep => format!("({var}_t * {var}_t * (3.0 - 2.0 * {var}_t))"),
        MapRangeInterp::Smootherstep => {
            format!("({var}_t * {var}_t * {var}_t * ({var}_t * ({var}_t * 6.0 - 15.0) + 10.0))")
        }
    };
    let raw = format!("({t0} + ({mapped}) * ({t1} - {t0}))");
    let fin = if clamp {
        format!("clamp({raw}, min({t0}, {t1}), max({t0}, {t1}))")
    } else {
        raw
    };
    let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({fin});");
}

fn emit_expr_node_advanced_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            interp,
            clamp,
        } => emit_map_range_wgsl(
            out,
            var,
            &sref(*value),
            &sref(*from_min),
            &sref(*from_max),
            &sref(*to_min),
            &sref(*to_max),
            &sref(*steps),
            *interp,
            *clamp,
        ),
        ExprNode::ColorRamp {
            factor,
            stops,
            interp,
        } => emit_color_ramp_wgsl(out, var, &sref(*factor), stops, *interp),
        ExprNode::FloatCurve {
            factor,
            value,
            points,
            table,
        } => {
            if let Some(lut) = table {
                lut.emit_wesl(out, var, &sref(*factor), &sref(*value));
            } else {
                emit_float_curve_wgsl(out, var, &sref(*factor), &sref(*value), points);
            }
        }
        ExprNode::HueSaturationValue {
            hue,
            saturation,
            value,
            factor,
            color,
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_hsv_adjust({}, {}, {}, {}, {});",
                vref(*color),
                sref(*hue),
                sref(*saturation),
                sref(*value),
                sref(*factor)
            );
        }
        ExprNode::BrightContrast {
            color,
            bright,
            contrast,
        } => {
            let c = vref(*color);
            let b = sref(*bright);
            let k = sref(*contrast);
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = max(vec3<f32>(0.0), {c} * (1.0 + {k}) + vec3<f32>({b} - {k} * 0.5));"
            );
        }
        ExprNode::Gamma { color, gamma } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = select({rgb}, pow(select(vec3<f32>(1.0), {rgb}, {rgb} > vec3<f32>(0.0)), vec3<f32>({power})), {rgb} > vec3<f32>(0.0));",
                rgb = vref(*color),
                power = sref(*gamma)
            );
        }
        ExprNode::Fresnel { .. }
        | ExprNode::LayerWeightFresnel { .. }
        | ExprNode::LayerWeightFacing { .. }
        | ExprNode::CombineColor { .. }
        | ExprNode::SeparateColor { .. } => {
            emit_fresnel_or_color_space_wgsl(out, var, node, var_prefix, resolver);
        }
        other => emit_expr_mix_and_normal_wgsl(out, var, other, var_prefix, resolver),
    }
}

fn emit_fresnel_or_color_space_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::Fresnel { ior } => {
            let ndotv = resolver.resolve_ndotv();
            let back = resolver.resolve_geometry(GeometryInput::Backfacing);
            let _ = writeln!(out, "    let {var}_raw_eta = max(1e-5, {});", sref(*ior));
            let _ = writeln!(
                out,
                "    let {var}_eta = select({var}_raw_eta, 1.0 / {var}_raw_eta, ({back}).x > 0.5);"
            );
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>(openpbr_fresnel_dielectric_cos({ndotv}, {var}_eta));"
            );
        }
        ExprNode::LayerWeightFresnel { blend } => {
            let ndotv = resolver.resolve_ndotv();
            let back = resolver.resolve_geometry(GeometryInput::Backfacing);
            let _ = writeln!(
                out,
                "    let {var}_raw_eta = max(1e-5, 1.0 - ({}));",
                sref(*blend)
            );
            let _ = writeln!(
                out,
                "    let {var}_eta = select(1.0 / {var}_raw_eta, {var}_raw_eta, ({back}).x > 0.5);"
            );
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>(openpbr_fresnel_dielectric_cos({ndotv}, {var}_eta));"
            );
        }
        ExprNode::LayerWeightFacing { blend } => {
            let ndotv = resolver.resolve_ndotv();
            let b = sref(*blend);
            let _ = writeln!(out, "    let {var}_b = clamp({b}, 0.0, 0.99999);");
            let _ = writeln!(
                out,
                "    let {var}_exp = select(0.5 / (1.0 - {var}_b), 2.0 * {var}_b, {var}_b < 0.5);"
            );
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>(1.0 - pow({ndotv}, {var}_exp));"
            );
        }
        ExprNode::CombineColor { mode, a, b, c } => {
            let vec = format!("vec3<f32>({}, {}, {})", sref(*a), sref(*b), sref(*c));
            let expr = match mode {
                ColorSpaceMode::Rgb => vec,
                ColorSpaceMode::Hsv => format!("openpbr_hsv_to_rgb({vec})"),
                ColorSpaceMode::Hsl => format!("openpbr_hsl_to_rgb({vec})"),
            };
            let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
        }
        ExprNode::SeparateColor {
            mode,
            color,
            channel,
        } => {
            let src = match mode {
                ColorSpaceMode::Rgb => vref(*color),
                ColorSpaceMode::Hsv => format!("openpbr_rgb_to_hsv({})", vref(*color)),
                ColorSpaceMode::Hsl => format!("openpbr_rgb_to_hsl({})", vref(*color)),
            };
            let comp = match channel {
                0 => "x",
                1 => "y",
                _ => "z",
            };
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>(({src}).{comp});");
        }
        _ => {}
    }
}

fn emit_expr_mix_and_normal_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::UvMapping {
            vector,
            location,
            rotation,
            scale,
        } => {
            let m = Mat3::from_euler(EulerRot::ZYX, rotation[2], rotation[1], rotation[0]);
            let [c0, c1, c2] = [m.x_axis, m.y_axis, m.z_axis].map(|c| vec3_literal(c.to_array()));
            let offset = vec3_literal(*location);
            let scale = vec3_literal(*scale);
            let vector = vref(*vector);
            let _ = writeln!(out, "    let {var}_sc = ({vector}) * {scale};");
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = mat3x3<f32>({c0}, {c1}, {c2}) * {var}_sc + {offset};"
            );
        }
        ExprNode::MixScalar {
            factor,
            a,
            b,
            mode,
            clamp_01,
        } => {
            let t = format!("clamp({}, 0.0, 1.0)", sref(*factor));
            let av = format!("vec3<f32>({})", sref(*a));
            let bv = format!("vec3<f32>({})", sref(*b));
            let val = emit_blend_rgb_wesl(&av, &bv, &t, *mode, *clamp_01);
            let _ = writeln!(out, "    let {var}: vec3<f32> = {val};");
        }
        ExprNode::MixVec3 {
            factor,
            a,
            b,
            mode,
            clamp_01,
            unclamped_factor,
        } => {
            let mut t = sref(*factor);
            if !unclamped_factor {
                t = format!("clamp({t}, 0.0, 1.0)");
            }
            let val = emit_blend_rgb_wesl(&vref(*a), &vref(*b), &t, *mode, *clamp_01);
            let _ = writeln!(out, "    let {var}: vec3<f32> = {val};");
        }
        ExprNode::CombineVec3 { x, y, z } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>({}, {}, {});",
                sref(*x),
                sref(*y),
                sref(*z)
            );
        }
        ExprNode::ExtractComponent { vec, index } => {
            let comp = match index {
                0 => "x",
                1 => "y",
                _ => "z",
            };
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>({}.{comp});",
                vref(*vec)
            );
        }
        ExprNode::SplatVec3(s) => {
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({});", sref(*s));
        }
        ExprNode::ReorientedNormal { base, detail } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_rnm({}, {});",
                vref(*base),
                vref(*detail)
            );
        }
        ExprNode::AxisMix { a, b, factor } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_axis_mix({}, {}, {});",
                vref(*a),
                vref(*b),
                sref(*factor)
            );
        }
        other => emit_procedural_tex_wgsl(out, var, other, var_prefix, resolver),
    }
}

fn emit_procedural_tex_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::Noise3d {
            vector,
            scale,
            detail,
            roughness,
            lacunarity,
            color_output,
        } => {
            let (p, sc, det, rgh, lac) = (
                vref(*vector),
                sref(*scale),
                sref(*detail),
                sref(*roughness),
                sref(*lacunarity),
            );
            let expr = if *color_output {
                format!(
                    "vec3<f32>(openpbr_fbm_3d({p}, {sc}, {det}, {rgh}, {lac}, 0), openpbr_fbm_3d({p}, {sc}, {det}, {rgh}, {lac}, 1319), openpbr_fbm_3d({p}, {sc}, {det}, {rgh}, {lac}, 3571))"
                )
            } else {
                format!("vec3<f32>(openpbr_fbm_3d({p}, {sc}, {det}, {rgh}, {lac}, 0))")
            };
            let _ = writeln!(out, "    let {var}: vec3<f32> = {expr};");
        }
        ExprNode::Voronoi3dF1 {
            vector,
            scale,
            randomness,
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>(openpbr_voronoi_f1_3d({}, {}, {}));",
                vref(*vector),
                sref(*scale),
                sref(*randomness)
            );
        }
        ExprNode::Wave3d {
            vector,
            scale,
            distortion,
            detail,
            kind,
            profile,
        } => {
            let _ = writeln!(
                out,
                "    let {var}_p = ({}) * ({});",
                vref(*vector),
                sref(*scale)
            );
            let coord = match kind {
                WaveKind::Bands => format!("(({var}_p.x + {var}_p.y + {var}_p.z) * 10.0)"),
                WaveKind::Rings => format!("(length({var}_p) * 20.0)"),
            };
            let _ = writeln!(
                out,
                "    let {var}_ph = {coord} + ({}) * (openpbr_fbm_3d({var}_p, 1.0, {}, 0.5, 2.0, 17) * 2.0 - 1.0);",
                sref(*distortion),
                sref(*detail)
            );
            let wave = match profile {
                WaveProfile::Sine => format!("(0.5 + 0.5 * sin({var}_ph))"),
                WaveProfile::Saw => format!("fract({var}_ph / OPENPBR_TAU)"),
                WaveProfile::Triangle => format!("abs(2.0 * fract({var}_ph / OPENPBR_TAU) - 1.0)"),
            };
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({wave});");
        }
        ExprNode::Gradient3d { vector, kind } => {
            let p = vref(*vector);
            let g = match kind {
                GradientKind::Linear => format!("clamp({p}.x, 0.0, 1.0)"),
                GradientKind::Quadratic => {
                    format!("clamp(max(0.0, {p}.x) * max(0.0, {p}.x), 0.0, 1.0)")
                }
                GradientKind::Easing => format!("smoothstep(0.0, 1.0, {p}.x)"),
                GradientKind::Diagonal => format!("clamp(({p}.x + {p}.y) * 0.5, 0.0, 1.0)"),
                GradientKind::Spherical => format!("clamp(0.999999 - length({p}), 0.0, 1.0)"),
                GradientKind::QuadraticSphere => {
                    format!(
                        "clamp(max(0.0, 0.999999 - length({p})) * max(0.0, 0.999999 - length({p})), 0.0, 1.0)"
                    )
                }
                GradientKind::Radial => format!(
                    "clamp(select(atan2({p}.y, {p}.x), 0.0, {p}.x == 0.0 && {p}.y == 0.0) / OPENPBR_TAU + 0.5, 0.0, 1.0)"
                ),
            };
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({g});");
        }
        other => emit_checker_tex_wgsl(out, var, other, var_prefix, resolver),
    }
}

fn emit_checker_tex_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::Checker3d {
            vector,
            color1,
            color2,
            scale,
        } => {
            let _ = writeln!(
                out,
                "    let {var}_c = floor(((({}) * ({})) + vec3<f32>(0.000001)) * 0.999999);",
                vref(*vector),
                sref(*scale)
            );
            let _ = writeln!(
                out,
                "    let {var}_xi = abs(i32({var}_c.x)) % 2;\n    let {var}_yi = abs(i32({var}_c.y)) % 2;\n    let {var}_zi = abs(i32({var}_c.z)) % 2;"
            );
            let _ = writeln!(
                out,
                "    let {var}_is_c1 = select(0, 1, {var}_xi == {var}_yi) == {var}_zi;"
            );
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = select({}, {}, {var}_is_c1);",
                vref(*color2),
                vref(*color1)
            );
        }
        ExprNode::Checkerboard2d {
            color1,
            color2,
            uv_tiling,
            uv_offset,
        } => {
            let uv_expr = resolver.resolve_geometry(GeometryInput::Uv0);
            let _ = writeln!(
                out,
                "    let {var}_uv = floor(({uv_expr}).xy * vec2<f32>({:?}, {:?}) - vec2<f32>({:?}, {:?}));",
                uv_tiling[0], uv_tiling[1], uv_offset[0], uv_offset[1]
            );
            let _ = writeln!(
                out,
                "    let {var}_p = ((i32({var}_uv.x) + i32({var}_uv.y)) % 2 + 2) % 2;"
            );
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = select({}, {}, {var}_p == 0);",
                vref(*color2),
                vref(*color1)
            );
        }
        _ => {
            let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>(0.0);");
        }
    }
}

fn emit_color_ramp_wgsl(
    out: &mut String,
    var: &str,
    fac: &str,
    stops: &[ColorRampStop],
    interp: RampInterp,
) {
    if stops.is_empty() {
        let _ = writeln!(
            out,
            "    let {var}: vec3<f32> = vec3<f32>(clamp({fac}, 0.0, 1.0));"
        );
        return;
    }
    let first = &stops[0];
    let _ = writeln!(out, "    let {var}_t = clamp({fac}, 0.0, 1.0);");
    let _ = writeln!(
        out,
        "    var {var}_acc: vec3<f32> = vec3<f32>({:?}, {:?}, {:?});",
        first.color[0], first.color[1], first.color[2]
    );
    for win in stops.windows(2) {
        let a = &win[0];
        let b = &win[1];
        if interp == RampInterp::Constant || (b.position - a.position).abs() < 1e-12 {
            let _ = writeln!(
                out,
                "    if {var}_t >= {:?} {{ {var}_acc = vec3<f32>({:?}, {:?}, {:?}); }}",
                b.position, b.color[0], b.color[1], b.color[2]
            );
        } else {
            let inv_span = 1.0 / (b.position - a.position);
            let u_expr = if interp == RampInterp::Ease {
                format!("smoothstep({:?}, {:?}, {var}_t)", a.position, b.position)
            } else {
                format!(
                    "clamp(({var}_t - {:?}) * {inv_span:?}, 0.0, 1.0)",
                    a.position
                )
            };
            let _ = writeln!(
                out,
                "    if {var}_t > {:?} {{ {var}_acc = mix(vec3<f32>({:?}, {:?}, {:?}), vec3<f32>({:?}, {:?}, {:?}), {u_expr}); }}",
                a.position, a.color[0], a.color[1], a.color[2], b.color[0], b.color[1], b.color[2]
            );
        }
    }
    let _ = writeln!(out, "    let {var}: vec3<f32> = {var}_acc;");
}

/// Emit the point-based fallback for old exports without sampled curves.
pub fn emit_float_curve_wgsl(
    out: &mut String,
    var: &str,
    fac: &str,
    val: &str,
    points: &[[f32; 2]],
) {
    if points.is_empty() {
        let _ = writeln!(out, "    let {var}: vec3<f32> = vec3<f32>({val});");
        return;
    }
    let _ = writeln!(out, "    let {var}_x = {val};");
    let _ = writeln!(out, "    var {var}_y: f32 = {:?};", points[0][1]);
    for win in points.windows(2) {
        let dx = win[1][0] - win[0][0];
        if dx.abs() > 1e-12 {
            let inv_dx = 1.0 / dx;
            let _ = writeln!(
                out,
                "    if {var}_x > {:?} {{ {var}_y = mix({:?}, {:?}, clamp(({var}_x - {:?}) * {inv_dx:?}, 0.0, 1.0)); }}",
                win[0][0], win[0][1], win[1][1], win[0][0]
            );
        }
    }
    let _ = writeln!(
        out,
        "    let {var}: vec3<f32> = vec3<f32>(mix({var}_x, {var}_y, {fac}));"
    );
}

fn resolve_f32_input(inp: &Input<f32>, resolver: &dyn WeslBindingResolver) -> String {
    match inp {
        Input::Constant(v) => format!("{v:?}"),
        Input::Texture(tex) => resolver.resolve_texture_scalar(tex),
        Input::Attribute(attr) => format!("{}.x", resolver.resolve_attribute(attr)),
        Input::Expression(ExprId(i)) => format!("e{i}.x"),
    }
}

fn vec3_literal([x, y, z]: [f32; 3]) -> String {
    format!("vec3<f32>({x:?}, {y:?}, {z:?})")
}

fn resolve_vec3_input(inp: &Input<[f32; 3]>, resolver: &dyn WeslBindingResolver) -> String {
    match inp {
        Input::Constant(v) => vec3_literal(*v),
        Input::Texture(tex) => resolver.resolve_texture_vec3(tex),
        Input::Attribute(attr) => resolver.resolve_attribute(attr),
        Input::Expression(ExprId(i)) => format!("e{i}"),
    }
}

fn emit_pbr_lobe_assignments(
    out: &mut String,
    surface: &OpenPbrSurface,
    resolver: &dyn WeslBindingResolver,
) {
    let f32_in = |inp: &Input<f32>| resolve_f32_input(inp, resolver);
    let vec3_in = |inp: &Input<[f32; 3]>| resolve_vec3_input(inp, resolver);
    let _ = writeln!(
        out,
        "    pbr_input.material.base_color = vec4<f32>(opbr_base, pbr_input.material.base_color.a * clamp({}, 0.0, 1.0));",
        f32_in(&surface.geometry_opacity)
    );
    let _ = writeln!(
        out,
        "    pbr_input.material.perceptual_roughness = clamp(openpbr_coat_roughness(clamp({}, 0.045, 1.0), opbr_coat_r, opbr_coat_w), 0.045, 1.0);",
        f32_in(&surface.specular_roughness)
    );
    let _ = writeln!(
        out,
        "    pbr_input.material.metallic = clamp({}, 0.0, 1.0);",
        f32_in(&surface.base_metalness)
    );
    let _ = writeln!(
        out,
        "    let opbr_ior = clamp({}, 1.0, 3.0);\n    pbr_input.material.ior = opbr_ior;",
        f32_in(&surface.specular_ior)
    );
    let _ = writeln!(
        out,
        "    let opbr_f0 = openpbr_thin_film(vec3<f32>(openpbr_normal_reflectance(opbr_ior)), opbr_ndotv, {}, {}, {});",
        f32_in(&surface.thin_film_weight),
        f32_in(&surface.thin_film_thickness),
        f32_in(&surface.thin_film_ior)
    );
    let _ = writeln!(
        out,
        "    pbr_input.material.reflectance = sqrt(max(vec3<f32>(0.0), opbr_f0 / 0.16));"
    );
    let _ = writeln!(
        out,
        "    pbr_input.material.clearcoat = opbr_coat_w;\n    pbr_input.material.clearcoat_perceptual_roughness = opbr_coat_r;\n    pbr_input.material.diffuse_transmission = opbr_sss_w;"
    );
    let _ = writeln!(
        out,
        "    pbr_input.material.specular_transmission = clamp({}, 0.0, 1.0);",
        f32_in(&surface.transmission_weight)
    );
    let _ = writeln!(
        out,
        "    pbr_input.material.emissive = vec4<f32>(({}) * max(0.0, {}), 1.0);",
        vec3_in(&surface.emission_color),
        f32_in(&surface.emission_luminance)
    );
    let _ = writeln!(
        out,
        "    pbr_input.diffuse_occlusion = pbr_input.diffuse_occlusion * clamp({}, 0.0, 1.0);",
        f32_in(&surface.ambient_occlusion)
    );
}

fn fragment_nodes(surface: &OpenPbrSurface, graph: &ExprGraph) -> BTreeSet<ExprId> {
    let mut roots = BTreeSet::new();
    for input in [
        &surface.geometry_normal,
        &surface.geometry_coat_normal,
        &surface.base_color,
        &surface.subsurface_color,
        &surface.coat_color,
        &surface.fuzz_color,
        &surface.emission_color,
    ] {
        if let Input::Expression(id) = input {
            collect_reachable(graph, *id, &mut roots);
        }
    }
    for input in [
        &surface.coat_height,
        &surface.ambient_occlusion,
        &surface.geometry_opacity,
        &surface.specular_roughness,
        &surface.coat_roughness,
        &surface.base_metalness,
        &surface.specular_ior,
        &surface.thin_film_weight,
        &surface.thin_film_thickness,
        &surface.thin_film_ior,
        &surface.transmission_weight,
        &surface.emission_luminance,
        &surface.subsurface_weight,
        &surface.coat_weight,
        &surface.coat_ior,
        &surface.coat_darkening,
        &surface.fuzz_weight,
        &surface.fuzz_roughness,
    ] {
        if let Input::Expression(id) = input {
            collect_reachable(graph, *id, &mut roots);
        }
    }
    roots
}

fn emit_surface_normals(
    out: &mut String,
    surface: &OpenPbrSurface,
    resolver: &dyn WeslBindingResolver,
) {
    for (field, input, space) in [
        ("N", &surface.geometry_normal, surface.geometry_normal_space),
        (
            "clearcoat_N",
            &surface.geometry_coat_normal,
            surface.geometry_coat_normal_space,
        ),
    ] {
        if space == crate::NormalSpace::Tangent
            && (matches!(input, Input::Constant([0.0, 0.0, 1.0]))
                || (field == "N"
                    && matches!(input, Input::Texture(tex) if resolver.standard_normal_applied(tex))))
        {
            continue;
        }
        let v = resolve_vec3_input(input, resolver);
        let expr = match space {
            crate::NormalSpace::BlenderWorld => {
                format!("normalize(vec3<f32>(({v}).x, ({v}).z, -({v}).y))")
            }
            crate::NormalSpace::Tangent => {
                format!("bbn_tangent_to_world(in, pbr_in, is_front, {v})")
            }
        };
        let _ = writeln!(out, "    pbr_input.{field} = {expr};");
    }
    if !matches!(surface.coat_height, Input::Constant(_)) {
        let h = resolve_f32_input(&surface.coat_height, resolver);
        let _ = writeln!(
            out,
            "    pbr_input.clearcoat_N = openpbr_bump_world_normal(in.world_position.xyz, pbr_input.clearcoat_N, {h}, 1.0, 1.0);"
        );
    }
}

/// Emits SSA WGSL variable bindings for `graph` and assigns the evaluated [`OpenPbrSurface`]
/// ports onto Bevy `0.20.1`'s `pbr_input` inside a fragment shader.
pub fn emit_openpbr_pbr_input_body(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    resolver: &dyn WeslBindingResolver,
) -> String {
    let reachable = fragment_nodes(surface, graph);
    let mut out = emit_expr_ssa_bindings(graph, Some(&reachable), "e", resolver);
    emit_surface_normals(&mut out, surface, resolver);
    let f32_in = |inp: &Input<f32>| resolve_f32_input(inp, resolver);
    let vec3_in = |inp: &Input<[f32; 3]>| resolve_vec3_input(inp, resolver);

    let ndotv_expr = resolver.resolve_ndotv();
    let _ = writeln!(out, "    let opbr_ndotv = {ndotv_expr};");
    let _ = writeln!(out, "    var opbr_base = {};", vec3_in(&surface.base_color));
    let _ = writeln!(
        out,
        "    let opbr_sss_w = clamp({}, 0.0, 1.0);",
        f32_in(&surface.subsurface_weight)
    );
    let _ = writeln!(
        out,
        "    if opbr_sss_w > 0.0 {{ opbr_base = mix(opbr_base, {}, opbr_sss_w * 0.35); }}",
        vec3_in(&surface.subsurface_color)
    );
    let _ = writeln!(
        out,
        "    let opbr_coat_w = clamp({}, 0.0, 1.0);\n    let opbr_coat_r = clamp({}, 0.045, 1.0);\n    let opbr_coat_ior = clamp({}, 1.0, 3.0);",
        f32_in(&surface.coat_weight),
        f32_in(&surface.coat_roughness),
        f32_in(&surface.coat_ior)
    );
    let _ = writeln!(
        out,
        "    opbr_base = openpbr_coat_substrate(opbr_base, opbr_coat_ior, opbr_coat_w, {}, {});",
        f32_in(&surface.coat_darkening),
        vec3_in(&surface.coat_color)
    );
    let _ = writeln!(
        out,
        "    let opbr_fuzz_w = clamp({}, 0.0, 1.0);",
        f32_in(&surface.fuzz_weight)
    );
    let _ = writeln!(
        out,
        "    if opbr_fuzz_w > 0.0 {{\n        let opbr_fuzz_r = clamp({}, 0.0, 1.0);\n        let opbr_edge = pow(1.0 - opbr_ndotv, 2.5) + 0.22 * opbr_fuzz_r * opbr_fuzz_r;\n        opbr_base = opbr_base * (1.0 - 0.4 * opbr_fuzz_w * opbr_edge) + ({}) * (opbr_fuzz_w * opbr_edge);\n    }}",
        f32_in(&surface.fuzz_roughness),
        vec3_in(&surface.fuzz_color)
    );

    emit_pbr_lobe_assignments(&mut out, surface, resolver);

    out
}

fn maybe_clamp_scalar(raw: &str, clamp_01: bool) -> String {
    if clamp_01 {
        format!("clamp({raw}, 0.0, 1.0)")
    } else {
        raw.to_string()
    }
}

fn emit_scalar_unary_wgsl(op: ScalarUnaryOp, x: &str) -> String {
    match op {
        ScalarUnaryOp::Abs => format!("abs({x})"),
        ScalarUnaryOp::Floor => format!("floor({x})"),
        ScalarUnaryOp::Ceil => format!("ceil({x})"),
        ScalarUnaryOp::Round => format!("floor(({x}) + 0.5)"),
        ScalarUnaryOp::Trunc => format!("trunc({x})"),
        ScalarUnaryOp::Fract => format!("(({x}) - floor({x}))"),
        ScalarUnaryOp::Sqrt => format!("sqrt(max(0.0, {x}))"),
        ScalarUnaryOp::InverseSqrt => {
            format!("select(0.0, inverseSqrt(max(1e-20, {x})), ({x}) > 0.0)")
        }
        ScalarUnaryOp::Exp => format!("exp({x})"),
        ScalarUnaryOp::Ln => format!("select(0.0, log(max(1e-20, {x})), ({x}) > 0.0)"),
        ScalarUnaryOp::Sin => format!("sin({x})"),
        ScalarUnaryOp::Cos => format!("cos({x})"),
        ScalarUnaryOp::Tan => format!("tan({x})"),
        ScalarUnaryOp::Asin => format!("asin(clamp({x}, -1.0, 1.0))"),
        ScalarUnaryOp::Acos => format!("acos(clamp({x}, -1.0, 1.0))"),
        ScalarUnaryOp::Atan => format!("atan({x})"),
        ScalarUnaryOp::Sinh => format!("sinh({x})"),
        ScalarUnaryOp::Cosh => format!("cosh({x})"),
        ScalarUnaryOp::Tanh => format!("tanh({x})"),
        ScalarUnaryOp::Sign => format!("sign({x})"),
        ScalarUnaryOp::Radians => format!("radians({x})"),
        ScalarUnaryOp::Degrees => format!("degrees({x})"),
        ScalarUnaryOp::Saturate => format!("clamp({x}, 0.0, 1.0)"),
        ScalarUnaryOp::Negate => format!("(-({x}))"),
        ScalarUnaryOp::Invert01 => format!("(1.0 - ({x}))"),
    }
}

fn emit_scalar_binary_wgsl(op: ScalarBinaryOp, a: &str, b: &str) -> String {
    match op {
        ScalarBinaryOp::Add => format!("({a} + {b})"),
        ScalarBinaryOp::Subtract => format!("({a} - {b})"),
        ScalarBinaryOp::Multiply => format!("({a} * {b})"),
        ScalarBinaryOp::Divide => format!("select(0.0, {a} / {b}, abs({b}) > 1e-12)"),
        ScalarBinaryOp::Power => format!("pow(max(0.0, {a}), {b})"),
        ScalarBinaryOp::Logarithm => {
            format!(
                "select(0.0, log(max(1e-20, {a})) / log(max(1e-20, {b})), ({a} > 0.0) && ({b} > 0.0) && (abs({b} - 1.0) > 1e-6))"
            )
        }
        ScalarBinaryOp::Minimum => format!("min({a}, {b})"),
        ScalarBinaryOp::Maximum => format!("max({a}, {b})"),
        ScalarBinaryOp::Modulo => {
            format!("select(0.0, {a} - {b} * trunc({a} / {b}), abs({b}) > 1e-12)")
        }
        ScalarBinaryOp::FlooredModulo => {
            format!("select(0.0, {a} - {b} * floor({a} / {b}), abs({b}) > 1e-12)")
        }
        ScalarBinaryOp::Snap => format!("select(0.0, floor({a} / {b}) * {b}, abs({b}) > 1e-12)"),
        ScalarBinaryOp::PingPong => {
            format!(
                "select(0.0, abs(fract(({a} - {b}) / (2.0 * {b}) + 1000.0) * 2.0 - 1.0) * {b}, abs({b}) > 1e-12)"
            )
        }
        ScalarBinaryOp::Atan2 => format!("atan2({a}, {b})"),
        ScalarBinaryOp::GreaterThan => format!("select(0.0, 1.0, {a} > {b})"),
        ScalarBinaryOp::LessThan => format!("select(0.0, 1.0, {a} < {b})"),
    }
}

fn emit_scalar_ternary_wgsl(op: ScalarTernaryOp, a: &str, b: &str, c: &str) -> String {
    match op {
        ScalarTernaryOp::MultiplyAdd => format!("(({a}) * ({b}) + ({c}))"),
        ScalarTernaryOp::Compare => {
            format!("select(0.0, 1.0, abs(({a}) - ({b})) <= max(1e-5, {c}))")
        }
        ScalarTernaryOp::SmoothMin => {
            format!(
                "(min({a}, {b}) - select(0.0, pow(max(0.0, ({c}) - abs(({a}) - ({b}))) / max(1e-6, abs({c})), 3.0) * ({c}) / 6.0, ({c}) != 0.0))"
            )
        }
        ScalarTernaryOp::SmoothMax => {
            format!(
                "(max({a}, {b}) + select(0.0, pow(max(0.0, ({c}) - abs(({a}) - ({b}))) / max(1e-6, abs({c})), 3.0) * ({c}) / 6.0, ({c}) != 0.0))"
            )
        }
        ScalarTernaryOp::Wrap => {
            format!(
                "select({c}, ({a}) - (({b}) - ({c})) * floor((({a}) - ({c})) / select(({b}) - ({c}), 1.0, (({b}) - ({c})) == 0.0)), (({b}) - ({c})) != 0.0)"
            )
        }
        ScalarTernaryOp::ClampMinMax | ScalarTernaryOp::ClampRange => {
            format!("clamp({a}, min({b}, {c}), max({b}, {c}))")
        }
    }
}

/// Emit the same RGB blend for material expressions and geometry vertex fields.
/// The factor expression must already include any requested factor clamp.
pub fn emit_blend_rgb_wesl(
    a: &str,
    b: &str,
    t: &str,
    mode: ColorBlendMode,
    clamp_result: bool,
) -> String {
    use ColorBlendMode as M;
    let one = "vec3<f32>(1.0)";
    let zero = "vec3<f32>(0.0)";
    let raw = match mode {
        M::Mix => format!("mix({a}, {b}, {t})"),
        M::Multiply => format!("({a} * mix({one}, {b}, {t}))"),
        M::Add => format!("({a} + {t} * {b})"),
        M::Screen => format!("({one} - ({one} - {a}) * ({one} - {t} * {b}))"),
        M::Subtract => format!("({a} - {t} * {b})"),
        M::Overlay => format!(
            "mix({a}, select({one} - 2.0 * ({one} - {a}) * ({one} - {b}), 2.0 * {a} * {b}, {a} < vec3<f32>(0.5)), {t})"
        ),
        M::Darken => format!("mix({a}, min({a}, {b}), {t})"),
        M::Lighten => format!("mix({a}, max({a}, {b}), {t})"),
        M::Divide => format!("mix({a}, {a} / select({b}, {one}, {b} == {zero}), {t})"),
        M::Difference => format!("mix({a}, abs({a} - {b}), {t})"),
        M::Exclusion => format!("max({zero}, mix({a}, {a} + {b} - 2.0 * {a} * {b}, {t}))"),
        M::SoftLight => format!("mix({a}, {a} * ({a} + 2.0 * {b} * ({one} - {a})), {t})"),
        M::LinearLight => format!("({a} + {t} * (2.0 * {b} - {one}))"),
        M::Dodge => format!("openpbr_dodge({a}, {b}, {t})"),
        M::Burn => format!("openpbr_burn({a}, {b}, {t})"),
        M::Hue => format!("openpbr_blend_hsv({a}, {b}, {t}, 0u)"),
        M::Saturation => format!("openpbr_blend_hsv({a}, {b}, {t}, 1u)"),
        M::Color => format!("openpbr_blend_hsv({a}, {b}, {t}, 2u)"),
        M::Value => format!("openpbr_blend_hsv({a}, {b}, {t}, 3u)"),
    };
    if clamp_result {
        format!("clamp({raw}, {zero}, {one})")
    } else {
        raw
    }
}
