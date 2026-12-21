//! Lowering of `ShaderNodeShaderToRGB`, Hair/RayPortal BSDF approximations (`ShaderNodeBsdfHair`,
//! `ShaderNodeBsdfHairPrincipled`, `ShaderNodeBsdfRayPortal`), and interior volume closures
//! (`ShaderNodeVolumePrincipled`, `ShaderNodeVolumeAbsorption`, `ShaderNodeVolumeScatter`,
//! `ShaderNodeVolumeCoefficients`) connected to `Material Output.Volume` alongside a `Surface`.

use super::{
    LowerCtx, ScopeEnv, active_output, assign_openpbr_port, bsdf, eval_socket, eval_socket_in,
    find_node, lobes, lower_surface, math::Math, shader_error, shader_warning,
    simplify_scalar_input, simplify_vec3_input, sockets,
};
use bevy_blender_nodes_ir::{GraphNodeIr, NodeSocketIr, SocketValue};
use openpbr_core::{
    Input, OpenPbrSurface,
    expr::{ExprGraph, ExprId, ExprNode, ScalarBinaryOp, ScalarUnaryOp, VecBinaryOp, VecUnaryOp},
};
use std::collections::BTreeMap;

fn is_connected(node: &GraphNodeIr, sock: &NodeSocketIr, env: &ScopeEnv<'_>) -> bool {
    env.driver(node, sock).is_some()
        || env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == sock.identifier)
}

fn eval_named_or_const_f32(
    node: &GraphNodeIr,
    name: &str,
    default: f32,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(sock) = sockets::input(node, name) {
        eval_socket(node, sock, env, ctx, depth)
    } else {
        ctx.graph.const_f32(default)
    }
}

fn eval_named_or_const_vec3(
    node: &GraphNodeIr,
    name: &str,
    default: [f32; 3],
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(sock) = sockets::input(node, name) {
        eval_socket(node, sock, env, ctx, depth)
    } else {
        ctx.graph.const_vec3(default)
    }
}

/// Lowers `ShaderNodeShaderToRGB` (`Color` and `Alpha` outputs).
pub(super) fn lower_shader_to_rgb(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    shader_warning(
        ctx,
        env.tree,
        node,
        "Shader to RGB cannot evaluate dynamic scene lighting before OpenPBR shading; \
         approximating with unlit closure color and opacity",
    );
    let mut sub = OpenPbrSurface::new("ShaderToRGB");
    let linked = sockets::input(node, "Shader").and_then(|s| {
        env.tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == s.identifier)
            .then(|| s.identifier.clone())
    });
    if let Some(sock_id) = linked {
        lower_surface(node, &sock_id, env, ctx, &mut sub, depth + 1);
    } else {
        sub = bsdf::black_closure_surface("ShaderToRGB");
    }
    if output == "Alpha" {
        return bsdf::input_scalar_to_expr(&sub.geometry_opacity, ctx.graph);
    }
    let base = bsdf::input_vec3_to_expr(&sub.base_color, ctx.graph);
    let tr_w = bsdf::input_scalar_to_expr(&sub.transmission_weight, ctx.graph);
    let em_c = bsdf::input_vec3_to_expr(&sub.emission_color, ctx.graph);
    let em_l = bsdf::input_scalar_to_expr(&sub.emission_luminance, ctx.graph);
    let mut m = Math(ctx.graph);
    let one = m.k(1.0);
    let opaque_w = m.0.binary(ScalarBinaryOp::Subtract, one, tr_w, true);
    let unlit_base = m.scale(base, opaque_w);
    let emissive = m.scale(em_c, em_l);
    m.vadd(unlit_base, emissive)
}

/// Lowers `ShaderNodeBsdfHair` (`Reflection` and `Transmission` components).
pub(super) fn lower_hair_bsdf(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    shader_warning(
        ctx,
        env.tree,
        node,
        "Hair BSDF Marschner strand scattering is approximated as an anisotropic OpenPBR surface",
    );
    let col = eval_named_or_const_vec3(node, "Color", [0.8, 0.8, 0.8], env, ctx, depth + 1);
    surface.base_color = simplify_vec3_input(col, ctx.graph);
    let comp = node
        .properties
        .get("component")
        .and_then(SocketValue::as_str)
        .unwrap_or("Reflection");
    if comp == "Transmission" {
        surface.subsurface_weight = Input::Constant(1.0);
        surface.subsurface_color = surface.base_color.clone();
    }
    let ru = eval_named_or_const_f32(node, "RoughnessU", 0.1, env, ctx, depth + 1);
    let rv = eval_named_or_const_f32(node, "RoughnessV", 1.0, env, ctx, depth + 1);
    surface.specular_roughness = simplify_scalar_input(ru, ctx.graph);
    let diff = ctx.graph.binary(ScalarBinaryOp::Subtract, rv, ru, false);
    let aniso = ctx.graph.unary(ScalarUnaryOp::Abs, diff, true);
    surface.specular_roughness_anisotropy = simplify_scalar_input(aniso, ctx.graph);
    if let Some(t_sock) = sockets::input(node, "Tangent")
        && is_connected(node, t_sock, env)
    {
        let t_id = eval_socket(node, t_sock, env, ctx, depth + 1);
        assign_openpbr_port(surface, "geometry_tangent", t_id, ctx.graph);
    }
    if let Some(off_sock) = sockets::input(node, "Offset")
        && !lobes::is_zero(off_sock, is_connected(node, off_sock, env))
    {
        let off_rad = eval_socket(node, off_sock, env, ctx, depth + 1);
        let tau = ctx.graph.const_f32(std::f32::consts::TAU);
        let turns = ctx
            .graph
            .binary(ScalarBinaryOp::Divide, off_rad, tau, false);
        lobes::rotate_tangent(surface, turns, ctx.graph);
    }
}

fn melanin_albedo_expr(
    melanin: ExprId,
    redness: ExprId,
    tint: ExprId,
    graph: &mut ExprGraph,
) -> ExprId {
    let mut m = Math(graph);
    let one = m.k(1.0);
    let k99 = m.k(0.99);
    let eps = m.k(1e-4);
    let m_clamped = m.0.unary(ScalarUnaryOp::Saturate, melanin, true);
    let r_clamped = m.0.unary(ScalarUnaryOp::Saturate, redness, true);
    let scaled = m.mul(m_clamped, k99);
    let rem = m.sub(one, scaled);
    let safe_rem = m.bin(ScalarBinaryOp::Maximum, rem, eps);
    let ln_rem = m.un(ScalarUnaryOp::Ln, safe_rem);
    let qty = m.un(ScalarUnaryOp::Negate, ln_rem);
    let one_minus_r = m.sub(one, r_clamped);
    let eu = m.mul(qty, one_minus_r);
    let pheo = m.mul(qty, r_clamped);
    let eu_c = m.0.const_vec3([0.506, 0.841, 1.653]);
    let ph_c = m.0.const_vec3([0.343, 0.733, 1.924]);
    let s1 = m.scale(eu_c, eu);
    let s2 = m.scale(ph_c, pheo);
    let sigma = m.vadd(s1, s2);
    let neg_two = m.k(-2.0);
    let neg_2sigma = m.scale(sigma, neg_two);
    let exp_v = vector_exp(m.0, neg_2sigma);
    let zero_v = m.0.const_vec3([0.0; 3]);
    let one_v = m.0.const_vec3([1.0; 3]);
    let t_hi = m.vbin(VecBinaryOp::Maximum, tint, zero_v);
    let t_clamped = m.vbin(VecBinaryOp::Minimum, t_hi, one_v);
    m.vbin(VecBinaryOp::Multiply, exp_v, t_clamped)
}

fn vector_exp(graph: &mut ExprGraph, v: ExprId) -> ExprId {
    let mut m = Math(graph);
    let x = m.component(v, 0);
    let y = m.component(v, 1);
    let z = m.component(v, 2);
    let ex = m.un(ScalarUnaryOp::Exp, x);
    let ey = m.un(ScalarUnaryOp::Exp, y);
    let ez = m.un(ScalarUnaryOp::Exp, z);
    m.combine(ex, ey, ez)
}

/// Lowers `ShaderNodeBsdfHairPrincipled` across `COLOR`, `MELANIN`, and `ABSORPTION` modes.
pub(super) fn lower_principled_hair_bsdf(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    shader_warning(
        ctx,
        env.tree,
        node,
        "Principled Hair BSDF multiple scattering is approximated as an anisotropic OpenPBR surface",
    );
    let param = node
        .properties
        .get("parametrization")
        .and_then(SocketValue::as_str)
        .unwrap_or("COLOR");
    let color_expr = match param {
        "MELANIN" | "MELANIN_CONCENTRATION" => {
            let mel = eval_named_or_const_f32(node, "Melanin", 0.8, env, ctx, depth + 1);
            let red = eval_named_or_const_f32(node, "Melanin Redness", 1.0, env, ctx, depth + 1);
            let tint = eval_named_or_const_vec3(node, "Tint", [1.0; 3], env, ctx, depth + 1);
            melanin_albedo_expr(mel, red, tint, ctx.graph)
        }
        "ABSORPTION" | "ABSORPTION_COEFFICIENT" => {
            let sigma = eval_named_or_const_vec3(
                node,
                "Absorption Coefficient",
                [0.245_531, 0.52, 1.365],
                env,
                ctx,
                depth + 1,
            );
            let zero_v = ctx.graph.const_vec3([0.0; 3]);
            let pos = ctx.graph.push(ExprNode::VecBinary {
                op: VecBinaryOp::Maximum,
                lhs: sigma,
                rhs: zero_v,
            });
            let neg_two = ctx.graph.const_f32(-2.0);
            let arg = ctx.graph.push(ExprNode::VecScale {
                vec: pos,
                scale: neg_two,
            });
            vector_exp(ctx.graph, arg)
        }
        _ => eval_named_or_const_vec3(
            node,
            "Color",
            [0.017_513, 0.005_763, 0.002_059],
            env,
            ctx,
            depth + 1,
        ),
    };
    surface.base_color = simplify_vec3_input(color_expr, ctx.graph);
    let r = eval_named_or_const_f32(node, "Roughness", 0.3, env, ctx, depth + 1);
    let rr = eval_named_or_const_f32(node, "Radial Roughness", 0.3, env, ctx, depth + 1);
    let ior = eval_named_or_const_f32(node, "IOR", 1.55, env, ctx, depth + 1);
    let coat = eval_named_or_const_f32(node, "Coat", 0.0, env, ctx, depth + 1);
    surface.specular_roughness = simplify_scalar_input(r, ctx.graph);
    surface.specular_ior = simplify_scalar_input(ior, ctx.graph);
    surface.coat_weight = simplify_scalar_input(coat, ctx.graph);
    let diff = ctx.graph.binary(ScalarBinaryOp::Subtract, rr, r, false);
    let aniso = ctx.graph.unary(ScalarUnaryOp::Abs, diff, true);
    surface.specular_roughness_anisotropy = simplify_scalar_input(aniso, ctx.graph);
    let one = ctx.graph.const_f32(1.0);
    let coat_clamped = ctx.graph.unary(ScalarUnaryOp::Saturate, coat, true);
    let one_m_coat = ctx
        .graph
        .binary(ScalarBinaryOp::Subtract, one, coat_clamped, true);
    let coat_r = ctx
        .graph
        .binary(ScalarBinaryOp::Multiply, r, one_m_coat, true);
    surface.coat_roughness = simplify_scalar_input(coat_r, ctx.graph);
    if let Some(off_sock) = sockets::input(node, "Offset")
        && !lobes::is_zero(off_sock, is_connected(node, off_sock, env))
    {
        let off_rad = eval_socket(node, off_sock, env, ctx, depth + 1);
        let tau = ctx.graph.const_f32(std::f32::consts::TAU);
        let turns = ctx
            .graph
            .binary(ScalarBinaryOp::Divide, off_rad, tau, false);
        lobes::rotate_tangent(surface, turns, ctx.graph);
    }
}

/// Lowers `ShaderNodeBsdfRayPortal` matching Blender EEVEE's tinted transparency fallback.
pub(super) fn lower_ray_portal_bsdf(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    for aux in ["Position", "Direction"] {
        if let Some(s) = sockets::input(node, aux)
            && is_connected(node, s, env)
        {
            let _ = eval_socket(node, s, env, ctx, depth + 1);
        }
    }
    shader_warning(
        ctx,
        env.tree,
        node,
        "Ray Portal BSDF cannot teleport rays in rasterized Bevy PBR; approximated as tinted transparency",
    );
    surface.specular_ior = Input::Constant(1.0);
    surface.transmission_weight = Input::Constant(1.0);
    surface.specular_roughness = Input::Constant(0.0);
    surface.geometry_thin_walled = Input::Constant(true);
    surface.geometry_opacity = Input::Constant(0.0);
    let col = eval_named_or_const_vec3(node, "Color", [1.0, 1.0, 1.0], env, ctx, depth + 1);
    surface.base_color = simplify_vec3_input(col, ctx.graph);
    surface.transmission_color = simplify_vec3_input(col, ctx.graph);
}

/// Returns `true` for the four Blender volume closure node types.
pub(super) fn is_volume_closure_node(bl_idname: &str) -> bool {
    matches!(
        bl_idname,
        "ShaderNodeVolumePrincipled"
            | "ShaderNodeVolumeAbsorption"
            | "ShaderNodeVolumeScatter"
            | "ShaderNodeVolumeCoefficients"
    )
}

/// Lowers `Material Output.Volume` when paired with a valid `Surface` closure, mapping homogeneous
/// volume density onto OpenPBR interior `transmission_depth` and warning about heterogeneous limits.
pub(super) fn lower_output_volume(
    target: &GraphNodeIr,
    socket: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    if depth > 64 {
        return;
    }
    let Some(link) = env
        .tree
        .links
        .iter()
        .find(|l| l.to_node == target.name && l.to_socket == socket)
    else {
        return;
    };
    let Some(node) = find_node(env.tree, &link.from_node) else {
        return;
    };
    match node.bl_idname.as_str() {
        "NodeReroute" => lower_output_volume(node, "Input", env, ctx, surface, depth + 1),
        "ShaderNodeMixShader" => {
            let _ = eval_socket_in(node, "Fac", 0, env, ctx, depth + 1);
            for s in node.inputs.iter().skip(1) {
                lower_output_volume(node, &s.identifier, env, ctx, surface, depth + 1);
            }
        }
        "ShaderNodeAddShader" => {
            for s in &node.inputs {
                lower_output_volume(node, &s.identifier, env, ctx, surface, depth + 1);
            }
        }
        "ShaderNodeGroup" => lower_group_volume(node, &link.from_socket, env, ctx, surface, depth),
        "ShaderNodeVolumePrincipled"
        | "ShaderNodeVolumeAbsorption"
        | "ShaderNodeVolumeScatter"
        | "ShaderNodeVolumeCoefficients"
        | "ShaderNodeEmission" => apply_volume_node(node, env, ctx, surface, depth),
        _ => shader_error(
            ctx,
            env.tree,
            node,
            "unsupported closure connected to Material Output.Volume",
        ),
    }
}

fn lower_group_volume(
    node: &GraphNodeIr,
    out_sock_ident: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let group_name = node
        .properties
        .get("node_tree")
        .and_then(SocketValue::as_str)
        .unwrap_or("");
    let Some(sub_tree) = ctx.groups.get(group_name) else {
        return;
    };
    let mut sub_inputs = BTreeMap::new();
    for sock in &node.inputs {
        if sock.bl_idname != "NodeSocketShader" && sock.bl_idname != "NodeSocketMenu" {
            sub_inputs.insert(
                sock.identifier.clone(),
                eval_socket(node, sock, env, ctx, depth + 1),
            );
        }
    }
    let Some(group_out) = active_output(sub_tree, "NodeGroupOutput") else {
        return;
    };
    let mut sub_env = ScopeEnv::new(sub_tree, sub_inputs, ctx);
    lower_output_volume(
        group_out,
        out_sock_ident,
        &mut sub_env,
        ctx,
        surface,
        depth + 1,
    );
}

fn apply_volume_node(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    shader_warning(
        ctx,
        env.tree,
        node,
        "volumetric shading on Material Output.Volume is approximated as OpenPBR interior \
         transmission attenuation; heterogeneous raymarching is not supported",
    );
    let mut density_expr = None;
    for sock in &node.inputs {
        if sock.bl_idname == "NodeSocketString" || sock.bl_idname == "NodeSocketShader" {
            continue;
        }
        let connected = is_connected(node, sock, env);
        if connected {
            let val = eval_socket(node, sock, env, ctx, depth + 1);
            if sock.identifier == "Density" {
                density_expr = Some(val);
            }
        } else if sock.identifier == "Density" {
            let d = sock.default_value.as_ref().map_or(1.0, SocketValue::as_f32);
            if d > 0.0 {
                density_expr = Some(ctx.graph.const_f32(d));
            }
        }
    }
    if node.bl_idname == "ShaderNodeVolumeCoefficients" {
        let abs_c = eval_named_or_const_vec3(
            node,
            "Absorption Coefficients",
            [1.0; 3],
            env,
            ctx,
            depth + 1,
        );
        let sct_c =
            eval_named_or_const_vec3(node, "Scatter Coefficients", [1.0; 3], env, ctx, depth + 1);
        let mut m = Math(ctx.graph);
        let total = m.vadd(abs_c, sct_c);
        let third = m.0.const_vec3([1.0 / 3.0; 3]);
        density_expr = Some(m.dot(total, third));
    }
    if matches!(surface.transmission_depth, Input::Constant(v) if v == 0.0)
        && let Some(d_id) = density_expr
    {
        let eps = ctx.graph.const_f32(1e-4);
        let one = ctx.graph.const_f32(1.0);
        let pos_d = ctx.graph.binary(ScalarBinaryOp::Maximum, d_id, eps, false);
        let inv_d = ctx.graph.binary(ScalarBinaryOp::Divide, one, pos_d, false);
        let zero = ctx.graph.const_f32(0.0);
        let active = ctx
            .graph
            .binary(ScalarBinaryOp::GreaterThan, d_id, zero, false);
        let depth_m = ctx
            .graph
            .binary(ScalarBinaryOp::Multiply, inv_d, active, false);
        surface.transmission_depth = simplify_scalar_input(depth_m, ctx.graph);
    }
    let _ = VecUnaryOp::Abs;
}
