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

const OPENPBR_WESL_LIBRARY: &str = concat!(
    include_str!("wesl_library_head.wgsl"),
    include_str!("wesl_procedural.wgsl"),
    "\n",
    include_str!("wesl_sky.wgsl"),
    include_str!("wesl_patterns.wgsl"),
    "\n",
    include_str!("wesl_library_bump.wgsl"),
);

fn identity_matrix() -> String {
    "mat4x4<f32>(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)"
        .to_string()
}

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
    /// Object-to-world `mat4x4<f32>` in Bevy axes.
    fn resolve_object_matrix(&self) -> String {
        identity_matrix()
    }

    /// World-to-view `mat4x4<f32>` in Bevy axes.
    fn resolve_view_matrix(&self) -> String {
        identity_matrix()
    }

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

    /// Resolves a texture sample at an arbitrary Bevy-space `vec2<f32>` UV expression.
    fn resolve_texture_at_uv(&self, tex: &TextureBinding, bevy_uv_wgsl: &str) -> String {
        let mut probe = tex.clone();
        probe.uv_scale = [0.0, 0.0];
        probe.uv_offset = [0.0, 0.0];
        let raw = if probe.swizzle == TextureSwizzle::Rgb {
            self.resolve_texture_vec3(&probe)
        } else {
            format!("vec3<f32>({})", self.resolve_texture_scalar(&probe))
        };
        raw.replace(
            "vec2<f32>(frag_uv0.x * 0.0 + 0.0, 1.0 - ((1.0 - frag_uv0.y) * 0.0 + 0.0))",
            bevy_uv_wgsl,
        )
        .replace(
            "vec2<f32>(v_uv0.x * 0.0 + 0.0, 1.0 - ((1.0 - v_uv0.y) * 0.0 + 0.0))",
            bevy_uv_wgsl,
        )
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
                emit_tangent_normal_ssa_wgsl(
                    &mut out,
                    &var,
                    &vref(*color),
                    &sref(*strength),
                    resolver,
                );
            }
            other => emit_expr_node_wgsl(&mut out, &var, other, var_prefix, resolver),
        }
    }

    out
}

fn emit_tangent_normal_ssa_wgsl(
    out: &mut String,
    var: &str,
    rgb: &str,
    weight: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let n = resolver.resolve_geometry(GeometryInput::WorldNormal);
    let _ = writeln!(out, "    let {var}_raw = {rgb} * 2.0 - vec3<f32>(1.0);");
    let _ = writeln!(
        out,
        "    let {var}_ts = vec3<f32>({var}_raw.x * ({weight}), {var}_raw.y * ({weight}), mix(1.0, {var}_raw.z, clamp({weight}, 0.0, 1.0)));"
    );
    let _ = writeln!(
        out,
        "    let {var}_mapped = bbn_tangent_to_world(in, pbr_in, is_front, {var}_ts);"
    );
    let _ = writeln!(
        out,
        "    let {var}_wn = vec3<f32>({var}_mapped.x, -{var}_mapped.z, {var}_mapped.y);"
    );
    let _ = writeln!(
        out,
        "    let {var} = select({n}, normalize({var}_wn), dot({var}_wn, {var}_wn) > 1e-16);"
    );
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
        other => emit_blender_tex_wgsl(out, var, other, var_prefix, resolver),
    }
}

fn emit_blender_tex_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
        ExprNode::VectorMapping {
            vector,
            location,
            rotation,
            scale,
            kind,
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_vector_mapping({}, {}, {}, {}, {}u);",
                vref(*vector),
                vref(*location),
                vref(*rotation),
                vref(*scale),
                *kind as u32
            );
        }
        ExprNode::SpaceTransform {
            vector,
            from,
            to,
            kind,
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_space_transform({}, {}, {}, {}u, {}u, {}u);",
                vref(*vector),
                resolver.resolve_object_matrix(),
                resolver.resolve_view_matrix(),
                *from as u32,
                *to as u32,
                *kind as u32
            );
        }
        ExprNode::Blackbody { temperature } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_blackbody({}.x);",
                vref(*temperature)
            );
        }
        ExprNode::TexProjection { coord, kind } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_tex_projection({}, {}u);",
                vref(*coord),
                *kind as u32
            );
        }
        ExprNode::ImageSample {
            binding,
            vector,
            box_blend,
            ..
        } => emit_image_sample_wgsl(out, var, binding, &vref(*vector), *box_blend, resolver),
        ExprNode::SkyTexture { vector, params } => {
            emit_sky_texture_wgsl(out, var, &vref(*vector), params);
        }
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
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_blender_noise({}, {}, {}, {}, {}, {}, {}, {}, {}, {dimensions}u, {}u, {normalize}, {output_color});",
                vref(*vector),
                sref(*w),
                sref(*scale),
                sref(*detail),
                sref(*roughness),
                sref(*lacunarity),
                sref(*offset),
                sref(*gain),
                sref(*distortion),
                *noise_type as u32
            );
        }
        other => emit_blender_wave_voronoi_wgsl(out, var, other, var_prefix, resolver),
    }
}

fn emit_blender_wave_voronoi_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    match node {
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
        } => {
            let dir = match kind {
                WaveKind::Bands => *bands_dir as u32,
                WaveKind::Rings => *rings_dir as u32,
            };
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = vec3<f32>(openpbr_blender_wave({}, {}, {}, {}, {}, {}, {}, {}u, {dir}u, {}u));",
                vref(*vector),
                sref(*scale),
                sref(*distortion),
                sref(*detail),
                sref(*detail_scale),
                sref(*detail_roughness),
                sref(*phase_offset),
                *kind as u32,
                *profile as u32
            );
        }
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
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_blender_voronoi({}, {}, {}, {}, {}, {}, {}, {}, {}, {dimensions}u, {}u, {}u, {normalize}, {}u);",
                vref(*vector),
                sref(*w),
                sref(*scale),
                sref(*detail),
                sref(*roughness),
                sref(*lacunarity),
                sref(*smoothness),
                sref(*exponent),
                sref(*randomness),
                *feature as u32,
                *metric as u32,
                *output as u32
            );
        }
        other => emit_pattern_tex_wgsl(out, var, other, var_prefix, resolver),
    }
}

fn emit_pattern_tex_wgsl(
    out: &mut String,
    var: &str,
    node: &ExprNode,
    var_prefix: &str,
    resolver: &dyn WeslBindingResolver,
) {
    let vref = |id: ExprId| format!("{var_prefix}{}", id.0);
    let sref = |id: ExprId| format!("{var_prefix}{}.x", id.0);

    let call = match *node {
        ExprNode::WhiteNoise {
            vector,
            w,
            dimensions,
            output_color,
        } => format!(
            "openpbr_white_noise(vec4<f32>({}, {}), {dimensions}u, {output_color})",
            vref(vector),
            sref(w)
        ),
        ExprNode::Magic {
            vector,
            scale,
            distortion,
            depth,
            output_color,
        } => format!(
            "openpbr_magic({}, {}, {}, {depth}u, {output_color})",
            vref(vector),
            sref(scale),
            sref(distortion)
        ),
        ExprNode::Gabor {
            vector,
            scale,
            frequency,
            anisotropy,
            orientation,
            three_d,
            output,
        } => format!(
            "openpbr_gabor({}, {}, {}, {}, {}, {three_d}, {}u)",
            vref(vector),
            sref(scale),
            sref(frequency),
            sref(anisotropy),
            vref(orientation),
            output as u32
        ),
        ExprNode::Brick {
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
        } => format!(
            "openpbr_brick({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {:?}, {}i, {:?}, {}i, {output_fac})",
            vref(vector),
            vref(color1),
            vref(color2),
            vref(mortar),
            sref(scale),
            sref(mortar_size),
            sref(mortar_smooth),
            sref(bias),
            sref(brick_width),
            sref(row_height),
            layout.offset,
            layout.offset_frequency,
            layout.squash,
            layout.squash_frequency
        ),
        _ => return emit_checker_tex_wgsl(out, var, node, var_prefix, resolver),
    };
    let _ = writeln!(out, "    let {var}: vec3<f32> = {call};");
}

fn emit_image_sample_wgsl(
    out: &mut String,
    var: &str,
    binding: &TextureBinding,
    co_expr: &str,
    box_blend: Option<f32>,
    resolver: &dyn WeslBindingResolver,
) {
    if let Some(blend) = box_blend {
        let wn = resolver.resolve_geometry(GeometryInput::WorldNormal);
        let obj_m = resolver.resolve_object_matrix();
        let view_m = resolver.resolve_view_matrix();
        let _ = writeln!(
            out,
            "    let {var}_sn = openpbr_space_transform({wn}, {obj_m}, {view_m}, 0u, 1u, 2u);"
        );
        let _ = writeln!(
            out,
            "    let {var}_w = openpbr_box_weights({var}_sn, {blend:?});"
        );
        let _ = writeln!(
            out,
            "    let {var}_ux = vec2<f32>(select({co_expr}.y, 1.0 - {co_expr}.y, {var}_sn.x < 0.0), 1.0 - {co_expr}.z);"
        );
        let _ = writeln!(
            out,
            "    let {var}_uy = vec2<f32>(select({co_expr}.x, 1.0 - {co_expr}.x, {var}_sn.y > 0.0), 1.0 - {co_expr}.z);"
        );
        let _ = writeln!(
            out,
            "    let {var}_uz = vec2<f32>(select({co_expr}.y, 1.0 - {co_expr}.y, {var}_sn.z > 0.0), 1.0 - {co_expr}.x);"
        );
        let sx = resolver.resolve_texture_at_uv(binding, &format!("{var}_ux"));
        let sy = resolver.resolve_texture_at_uv(binding, &format!("{var}_uy"));
        let sz = resolver.resolve_texture_at_uv(binding, &format!("{var}_uz"));
        let _ = writeln!(
            out,
            "    let {var}: vec3<f32> = {var}_w.x * ({sx}) + {var}_w.y * ({sy}) + {var}_w.z * ({sz});"
        );
    } else {
        let _ = writeln!(
            out,
            "    let {var}_uv = vec2<f32>({co_expr}.x, 1.0 - {co_expr}.y);"
        );
        let sampled = resolver.resolve_texture_at_uv(binding, &format!("{var}_uv"));
        let _ = writeln!(out, "    let {var}: vec3<f32> = {sampled};");
    }
}

fn fmt_vec4(s: &[f32]) -> String {
    format!("vec4<f32>({:?}, {:?}, {:?}, {:?})", s[0], s[1], s[2], s[3])
}

fn emit_sky_texture_wgsl(
    out: &mut String,
    var: &str,
    dir_expr: &str,
    params: &crate::sky::SkyModelParams,
) {
    match params {
        crate::sky::SkyModelParams::Preetham {
            sunphi,
            suntheta,
            radiance: [rx, ry, rz],
            config_x: cx,
            config_y: cy,
            config_z: cz,
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_sky_preetham({dir_expr}, {sunphi:?}, {suntheta:?}, vec3<f32>({rx:?}, {ry:?}, {rz:?}), {}, {:?}, {}, {:?}, {}, {:?});",
                fmt_vec4(&cx[..4]),
                cx[4],
                fmt_vec4(&cy[..4]),
                cy[4],
                fmt_vec4(&cz[..4]),
                cz[4]
            );
        }
        crate::sky::SkyModelParams::HosekWilkie {
            sunphi,
            suntheta,
            radiance: [rx, ry, rz],
            config_x: cx,
            config_y: cy,
            config_z: cz,
        } => {
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_sky_hosek({dir_expr}, {sunphi:?}, {suntheta:?}, vec3<f32>({rx:?}, {ry:?}, {rz:?}), {}, {}, {:?}, {}, {}, {:?}, {}, {}, {:?});",
                fmt_vec4(&cx[..4]),
                fmt_vec4(&cx[4..8]),
                cx[8],
                fmt_vec4(&cy[..4]),
                fmt_vec4(&cy[4..8]),
                cy[8],
                fmt_vec4(&cz[..4]),
                fmt_vec4(&cz[4..8]),
                cz[8]
            );
        }
        crate::sky::SkyModelParams::Nishita(n) => {
            let [bx, by, bz] = n.pixel_bottom;
            let [tx, ty, tz] = n.pixel_top;
            let sun_v = fmt_vec4(&[
                n.sun_elevation,
                n.sun_rotation,
                n.angular_diameter,
                n.sun_intensity,
            ]);
            let atmo_v = fmt_vec4(&[
                n.altitude_km,
                n.air_density,
                n.aerosol_density,
                n.ozone_density,
            ]);
            let _ = writeln!(
                out,
                "    let {var}: vec3<f32> = openpbr_sky_nishita({dir_expr}, {}, {sun_v}, {:?}, vec3<f32>({bx:?}, {by:?}, {bz:?}), vec3<f32>({tx:?}, {ty:?}, {tz:?}), {atmo_v});",
                n.multiple_scattering, n.earth_intersection_angle
            );
        }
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

fn emit_anisotropy_and_thin_wall(
    out: &mut String,
    surface: &OpenPbrSurface,
    resolver: &dyn WeslBindingResolver,
) {
    let strength = &surface.specular_roughness_anisotropy;
    if !matches!(strength, Input::Constant(s) if *s <= 0.0) {
        let tangent = match &surface.geometry_tangent {
            Input::Constant(_) => resolver.resolve_geometry(GeometryInput::WorldTangent),
            authored => resolve_vec3_input(authored, resolver),
        };
        let _ = writeln!(
            out,
            "    pbr_input.anisotropy_strength = clamp({}, 0.0, 1.0);",
            resolve_f32_input(strength, resolver)
        );
        let _ = writeln!(
            out,
            "    let opbr_t_zup = {tangent};\n    let opbr_t = vec3<f32>(opbr_t_zup.x, opbr_t_zup.z, -opbr_t_zup.y);\n    pbr_input.anisotropy_T = openpbr_unit_or_z(opbr_t - pbr_input.N * dot(pbr_input.N, opbr_t));\n    pbr_input.anisotropy_B = normalize(cross(pbr_input.N, pbr_input.anisotropy_T));"
        );
    }
    match &surface.geometry_thin_walled {
        Input::Constant(true) => {
            let _ = writeln!(out, "    pbr_input.material.thickness = 0.0;");
        }
        Input::Expression(ExprId(i)) => {
            let _ = writeln!(
                out,
                "    if e{i}.x > 0.5 {{ pbr_input.material.thickness = 0.0; }}"
            );
        }
        _ => {}
    }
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
        &surface.transmission_color,
        &surface.geometry_tangent,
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
        &surface.specular_roughness_anisotropy,
    ] {
        if let Input::Expression(id) = input {
            collect_reachable(graph, *id, &mut roots);
        }
    }
    if let Input::Expression(id) = surface.geometry_thin_walled {
        collect_reachable(graph, id, &mut roots);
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
    if !matches!(surface.transmission_weight, Input::Constant(w) if w <= 0.0) {
        // Bevy tints transmitted light with `base_color`.
        let _ = writeln!(
            out,
            "    opbr_base = mix(opbr_base, {}, clamp({}, 0.0, 1.0));",
            vec3_in(&surface.transmission_color),
            f32_in(&surface.transmission_weight)
        );
    }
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
    emit_anisotropy_and_thin_wall(&mut out, surface, resolver);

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
