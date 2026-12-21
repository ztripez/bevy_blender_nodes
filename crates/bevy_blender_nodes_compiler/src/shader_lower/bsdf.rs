use super::{
    LowerCtx, ScopeEnv, assign_openpbr_port, emission_surface, eval_node_output, eval_socket,
    eval_socket_in, lobes, lower_principled_bsdf, lower_surface, shader_error,
    simplify_scalar_input, simplify_vec3_input,
};
use bevy_blender_nodes_ir::{GraphNodeIr, NodeSocketIr, SocketValue};
use openpbr_core::{
    Input, NormalSpace, OpenPbrSurface,
    expr::{
        ColorBlendMode, ExprGraph, ExprId, ExprNode, GeometryInput, ScalarBinaryOp, VecBinaryOp,
    },
};

fn vbin(g: &mut ExprGraph, op: VecBinaryOp, lhs: ExprId, rhs: ExprId) -> ExprId {
    g.push(ExprNode::VecBinary { op, lhs, rhs })
}

fn vscale(g: &mut ExprGraph, vec: ExprId, scale: ExprId) -> ExprId {
    g.push(ExprNode::VecScale { vec, scale })
}

fn is_socket_connected(node: &GraphNodeIr, sock: &NodeSocketIr, env: &ScopeEnv<'_>) -> bool {
    env.driver(node, sock).is_some()
        || env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == sock.identifier)
}

pub(super) fn black_closure_surface(name: &str) -> OpenPbrSurface {
    let mut s = OpenPbrSurface::new(name);
    s.base_color = Input::Constant([0.0, 0.0, 0.0]);
    s.specular_ior = Input::Constant(1.0);
    s.specular_roughness = Input::Constant(0.0);
    s
}

/// Lowers any supported surface closure (`Principled`, single BSDFs, `MixShader`, `AddShader`).
pub(super) fn lower_bsdf_surface(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    match node.bl_idname.as_str() {
        "ShaderNodeBsdfPrincipled" => lower_principled_bsdf(node, env, ctx, surface, depth),
        "ShaderNodeEmission"
        | "ShaderNodeBsdfDiffuse"
        | "ShaderNodeBsdfGlossy"
        | "ShaderNodeBsdfAnisotropic"
        | "ShaderNodeBsdfGlass"
        | "ShaderNodeBsdfRefraction"
        | "ShaderNodeBsdfTranslucent"
        | "ShaderNodeBsdfSheen"
        | "ShaderNodeSubsurfaceScattering"
        | "ShaderNodeBsdfToon" => lower_single_lobe(node, env, ctx, surface, depth),
        "ShaderNodeBsdfMetallic" => lower_metallic_bsdf(node, env, ctx, surface, depth),
        "ShaderNodeBsdfTransparent" => lower_transparent_bsdf(node, env, ctx, surface, depth),
        "ShaderNodeHoldout" => {
            *surface = black_closure_surface(&surface.name);
            surface.geometry_opacity = Input::Constant(0.0);
        }
        "ShaderNodeEeveeSpecular" => lower_eevee_specular_bsdf(node, env, ctx, surface, depth),
        "ShaderNodeBsdfHair" => {
            super::hair_volume::lower_hair_bsdf(node, env, ctx, surface, depth);
        }
        "ShaderNodeBsdfHairPrincipled" => {
            super::hair_volume::lower_principled_hair_bsdf(node, env, ctx, surface, depth);
        }
        "ShaderNodeBsdfRayPortal" => {
            super::hair_volume::lower_ray_portal_bsdf(node, env, ctx, surface, depth);
        }
        kind if super::hair_volume::is_volume_closure_node(kind) => shader_error(
            ctx,
            env.tree,
            node,
            "volume shader closure cannot be connected to a surface shader input",
        ),
        "ShaderNodeMixShader" => lower_mix_shader(node, env, ctx, surface, depth),
        "ShaderNodeAddShader" => lower_add_shader(node, env, ctx, surface, depth),
        _ => shader_error(ctx, env.tree, node, "unsupported material surface closure"),
    }
}

fn configure_lobe_defaults(kind: &str, surface: &mut OpenPbrSurface) -> &'static str {
    match kind {
        "ShaderNodeEmission" => {
            emission_surface(surface);
            "emission_color"
        }
        "ShaderNodeBsdfDiffuse" | "ShaderNodeBsdfToon" => {
            surface.specular_ior = Input::Constant(1.0);
            "base_color"
        }
        "ShaderNodeBsdfTranslucent" | "ShaderNodeSubsurfaceScattering" => {
            surface.specular_ior = Input::Constant(1.0);
            surface.subsurface_weight = Input::Constant(1.0);
            "base_color"
        }
        "ShaderNodeBsdfGlossy" | "ShaderNodeBsdfAnisotropic" => {
            surface.base_metalness = Input::Constant(1.0);
            "base_color"
        }
        "ShaderNodeBsdfSheen" => {
            surface.base_color = Input::Constant([0.0; 3]);
            surface.specular_ior = Input::Constant(1.0);
            surface.fuzz_weight = Input::Constant(1.0);
            "fuzz_color"
        }
        _ => {
            surface.transmission_weight = Input::Constant(1.0);
            surface.base_color = Input::Constant([1.0; 3]);
            "transmission_color"
        }
    }
}

fn lower_single_lobe(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let kind = node.bl_idname.as_str();
    let color_port = configure_lobe_defaults(kind, surface);
    let mut rotation = None;
    for sock in &node.inputs {
        let connected = is_socket_connected(node, sock, env);
        if !connected
            && (sock.default_value.is_none()
                || matches!(sock.identifier.as_str(), "Normal" | "Tangent"))
        {
            continue;
        }
        let port = match sock.identifier.as_str() {
            "Color" => color_port,
            "Strength" => "emission_luminance",
            "Roughness" if kind == "ShaderNodeBsdfSheen" => "fuzz_roughness",
            "Roughness" => "specular_roughness",
            "Size" if kind == "ShaderNodeBsdfToon" => "specular_roughness",
            "Scale" if kind == "ShaderNodeSubsurfaceScattering" => "subsurface_radius",
            "Radius" if kind == "ShaderNodeSubsurfaceScattering" => "subsurface_radius_scale",
            "Anisotropy" if kind == "ShaderNodeSubsurfaceScattering" => {
                "subsurface_scatter_anisotropy"
            }
            "IOR" if kind == "ShaderNodeSubsurfaceScattering" => continue,
            "IOR" => "specular_ior",
            "Normal" => "geometry_normal",
            "Tangent" => "geometry_tangent",
            "Anisotropy" => "specular_roughness_anisotropy",
            "Thin Film Thickness" => "thin_film_thickness",
            "Thin Film IOR" => "thin_film_ior",
            "Smooth" | "Weight" => continue,
            "Rotation" => {
                if !lobes::is_zero(sock, connected) {
                    rotation = Some(eval_socket(node, sock, env, ctx, depth + 1));
                }
                continue;
            }
            other => {
                shader_error(
                    ctx,
                    env.tree,
                    node,
                    format!("unsupported surface socket {other}"),
                );
                continue;
            }
        };
        let id = eval_socket(node, sock, env, ctx, depth + 1);
        assign_openpbr_port(surface, port, id, ctx.graph);
        if matches!(
            kind,
            "ShaderNodeBsdfTranslucent" | "ShaderNodeSubsurfaceScattering"
        ) && sock.identifier == "Color"
        {
            assign_openpbr_port(surface, "subsurface_color", id, ctx.graph);
        }
        // Keeps the base color of a mixed glass lobe from washing out to white.
        if color_port == "transmission_color" && sock.identifier == "Color" {
            assign_openpbr_port(surface, "base_color", id, ctx.graph);
        }
    }
    if let Some(angle) = rotation {
        lobes::rotate_tangent(surface, angle, ctx.graph);
    }
}

fn lower_metallic_bsdf(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    surface.base_metalness = Input::Constant(1.0);
    let fresnel_type = node
        .properties
        .get("fresnel_type")
        .and_then(SocketValue::as_str)
        .unwrap_or("F82");
    if fresnel_type == "PHYSICAL_CONDUCTOR" {
        let n = eval_socket_in(node, "IOR", 2, env, ctx, depth + 1);
        let k = eval_socket_in(node, "Extinction", 3, env, ctx, depth + 1);
        let one = ctx.graph.const_vec3([1.0; 3]);
        let nm1 = vbin(ctx.graph, VecBinaryOp::Subtract, n, one);
        let np1 = vbin(ctx.graph, VecBinaryOp::Add, n, one);
        let nm1_sq = vbin(ctx.graph, VecBinaryOp::Multiply, nm1, nm1);
        let np1_sq = vbin(ctx.graph, VecBinaryOp::Multiply, np1, np1);
        let k_sq = vbin(ctx.graph, VecBinaryOp::Multiply, k, k);
        let num = vbin(ctx.graph, VecBinaryOp::Add, nm1_sq, k_sq);
        let den = vbin(ctx.graph, VecBinaryOp::Add, np1_sq, k_sq);
        let f0 = vbin(ctx.graph, VecBinaryOp::Divide, num, den);
        surface.base_color = simplify_vec3_input(f0, ctx.graph);
    } else if let Some(sock) = node.inputs.iter().find(|s| s.identifier == "Base Color") {
        let id = eval_socket(node, sock, env, ctx, depth + 1);
        surface.base_color = simplify_vec3_input(id, ctx.graph);
    }
    for sock in &node.inputs {
        let connected = is_socket_connected(node, sock, env);
        if !connected
            && (sock.default_value.is_none()
                || matches!(sock.identifier.as_str(), "Normal" | "Tangent"))
        {
            continue;
        }
        let port = match sock.identifier.as_str() {
            "Roughness" => "specular_roughness",
            "Anisotropy" => "specular_roughness_anisotropy",
            "Normal" => "geometry_normal",
            "Tangent" => "geometry_tangent",
            "Thin Film Thickness" => "thin_film_thickness",
            "Thin Film IOR" => "thin_film_ior",
            "Base Color" | "Edge Tint" | "IOR" | "Extinction" | "Rotation" | "Weight" => continue,
            other => {
                shader_error(
                    ctx,
                    env.tree,
                    node,
                    format!("unsupported metallic socket {other}"),
                );
                continue;
            }
        };
        let id = eval_socket(node, sock, env, ctx, depth + 1);
        assign_openpbr_port(surface, port, id, ctx.graph);
    }
    if let Some(sock) = node.inputs.iter().find(|s| s.identifier == "Rotation")
        && !lobes::is_zero(sock, is_socket_connected(node, sock, env))
    {
        let angle = eval_socket(node, sock, env, ctx, depth + 1);
        lobes::rotate_tangent(surface, angle, ctx.graph);
    }
}

fn lower_transparent_bsdf(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    surface.specular_ior = Input::Constant(1.0);
    surface.transmission_weight = Input::Constant(1.0);
    surface.specular_roughness = Input::Constant(0.0);
    surface.geometry_thin_walled = Input::Constant(true);
    surface.geometry_opacity = Input::Constant(0.0);
    if let Some(sock) = node.inputs.iter().find(|s| s.identifier == "Color") {
        let id = eval_socket(node, sock, env, ctx, depth + 1);
        surface.base_color = simplify_vec3_input(id, ctx.graph);
        surface.transmission_color = simplify_vec3_input(id, ctx.graph);
    } else {
        surface.base_color = Input::Constant([1.0; 3]);
    }
}

fn lower_eevee_specular_bsdf(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    for sock in &node.inputs {
        let connected = is_socket_connected(node, sock, env);
        if !connected
            && (sock.default_value.is_none()
                || matches!(sock.identifier.as_str(), "Normal" | "Clear Coat Normal"))
        {
            continue;
        }
        match sock.identifier.as_str() {
            "Base Color" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                surface.base_color = simplify_vec3_input(id, ctx.graph);
            }
            "Roughness" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                surface.specular_roughness = simplify_scalar_input(id, ctx.graph);
            }
            "Emissive Color" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                surface.emission_color = simplify_vec3_input(id, ctx.graph);
                let is_zero = matches!(ctx.graph.get(id), Some(ExprNode::ConstVec3([x, y, z])) if *x == 0.0 && *y == 0.0 && *z == 0.0);
                if connected || !is_zero {
                    surface.emission_luminance = Input::Constant(1.0);
                }
            }
            "Transparency" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                let one = ctx.graph.const_f32(1.0);
                let op = ctx.graph.binary(ScalarBinaryOp::Subtract, one, id, true);
                surface.geometry_opacity = simplify_scalar_input(op, ctx.graph);
            }
            "Clear Coat" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                surface.coat_weight = simplify_scalar_input(id, ctx.graph);
            }
            "Clear Coat Roughness" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                surface.coat_roughness = simplify_scalar_input(id, ctx.graph);
            }
            "Clear Coat Normal" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                assign_openpbr_port(surface, "geometry_coat_normal", id, ctx.graph);
            }
            "Normal" => {
                let id = eval_socket(node, sock, env, ctx, depth + 1);
                assign_openpbr_port(surface, "geometry_normal", id, ctx.graph);
            }
            "Specular" | "Weight" => {}
            other => shader_error(
                ctx,
                env.tree,
                node,
                format!("unsupported EEVEE specular socket {other}"),
            ),
        }
    }
}

fn eval_shader_branch(
    node: &GraphNodeIr,
    socket: &str,
    fallback_idx: usize,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface_name: &str,
    depth: usize,
) -> (bool, OpenPbrSurface) {
    let sock_id = node
        .inputs
        .iter()
        .find(|s| s.identifier == socket)
        .or_else(|| node.inputs.get(fallback_idx))
        .map_or(socket, |s| s.identifier.as_str());
    let linked = env
        .tree
        .links
        .iter()
        .any(|l| l.to_node == node.name && l.to_socket == sock_id);
    if !linked {
        return (false, black_closure_surface(surface_name));
    }
    let mut sub = OpenPbrSurface::new(surface_name);
    lower_surface(node, sock_id, env, ctx, &mut sub, depth + 1);
    (true, sub)
}

fn mix_scalar_port(a: &Input<f32>, b: &Input<f32>, t: ExprId, graph: &mut ExprGraph) -> Input<f32> {
    if a == b {
        return a.clone();
    }
    let ea = input_scalar_to_expr(a, graph);
    let eb = input_scalar_to_expr(b, graph);
    let mixed = graph.push(ExprNode::MixScalar {
        factor: t,
        a: ea,
        b: eb,
        mode: ColorBlendMode::Mix,
        clamp_01: true,
    });
    simplify_scalar_input(mixed, graph)
}

fn mix_vec3_port(
    a: &Input<[f32; 3]>,
    b: &Input<[f32; 3]>,
    t: ExprId,
    graph: &mut ExprGraph,
) -> Input<[f32; 3]> {
    if a == b {
        return a.clone();
    }
    let ea = input_vec3_to_expr(a, graph);
    let eb = input_vec3_to_expr(b, graph);
    // `clamp_01` clamps the result, which would cut HDR colors and negative normal axes.
    let mixed = graph.mix_vec3(t, ea, eb, ColorBlendMode::Mix, false);
    simplify_vec3_input(mixed, graph)
}

pub(super) fn input_scalar_to_expr(input: &Input<f32>, graph: &mut ExprGraph) -> ExprId {
    match input {
        Input::Constant(v) => graph.const_f32(*v),
        Input::Texture(tex) => graph.push(ExprNode::Texture(tex.clone())),
        Input::Attribute(attr) => graph.push(ExprNode::Attribute(attr.clone())),
        Input::Expression(id) => *id,
    }
}

pub(super) fn input_vec3_to_expr(input: &Input<[f32; 3]>, graph: &mut ExprGraph) -> ExprId {
    match input {
        Input::Constant(v) => graph.const_vec3(*v),
        Input::Texture(tex) => graph.push(ExprNode::Texture(tex.clone())),
        Input::Attribute(attr) => graph.push(ExprNode::Attribute(attr.clone())),
        Input::Expression(id) => *id,
    }
}

/// Mixes a lobe tint, ignoring the unused tint of a side whose lobe is off.
fn mix_lobe_color(
    a: (&Input<f32>, &Input<[f32; 3]>),
    b: (&Input<f32>, &Input<[f32; 3]>),
    t: ExprId,
    graph: &mut ExprGraph,
) -> Input<[f32; 3]> {
    match (lobes::is_off(a.0), lobes::is_off(b.0)) {
        (true, false) => b.1.clone(),
        (false, true) => a.1.clone(),
        _ => mix_vec3_port(a.1, b.1, t, graph),
    }
}

fn world_normal_expr(
    input: &Input<[f32; 3]>,
    space: NormalSpace,
    graph: &mut ExprGraph,
) -> Input<[f32; 3]> {
    if space == NormalSpace::BlenderWorld {
        return input.clone();
    }
    if matches!(input, Input::Constant([0.0, 0.0, 1.0])) {
        return Input::Expression(graph.push(ExprNode::Geometry(GeometryInput::WorldNormal)));
    }
    input.clone()
}

fn mix_surfaces(
    sa: &OpenPbrSurface,
    sb: &OpenPbrSurface,
    t: ExprId,
    graph: &mut ExprGraph,
) -> OpenPbrSurface {
    let mut out = sa.clone();
    out.base_color = mix_vec3_port(&sa.base_color, &sb.base_color, t, graph);
    out.base_metalness = mix_scalar_port(&sa.base_metalness, &sb.base_metalness, t, graph);
    out.specular_roughness =
        mix_scalar_port(&sa.specular_roughness, &sb.specular_roughness, t, graph);
    out.specular_ior = mix_scalar_port(&sa.specular_ior, &sb.specular_ior, t, graph);
    out.specular_roughness_anisotropy = mix_scalar_port(
        &sa.specular_roughness_anisotropy,
        &sb.specular_roughness_anisotropy,
        t,
        graph,
    );
    out.geometry_tangent = lobes::mix_tangent(sa, sb, t, graph);
    out.coat_weight = mix_scalar_port(&sa.coat_weight, &sb.coat_weight, t, graph);
    out.coat_color = mix_vec3_port(&sa.coat_color, &sb.coat_color, t, graph);
    out.coat_roughness = mix_scalar_port(&sa.coat_roughness, &sb.coat_roughness, t, graph);
    out.coat_ior = mix_scalar_port(&sa.coat_ior, &sb.coat_ior, t, graph);
    out.coat_darkening = mix_scalar_port(&sa.coat_darkening, &sb.coat_darkening, t, graph);
    out.fuzz_weight = mix_scalar_port(&sa.fuzz_weight, &sb.fuzz_weight, t, graph);
    out.fuzz_color = mix_vec3_port(&sa.fuzz_color, &sb.fuzz_color, t, graph);
    out.fuzz_roughness = mix_scalar_port(&sa.fuzz_roughness, &sb.fuzz_roughness, t, graph);
    out.thin_film_weight = mix_scalar_port(&sa.thin_film_weight, &sb.thin_film_weight, t, graph);
    out.thin_film_thickness =
        mix_scalar_port(&sa.thin_film_thickness, &sb.thin_film_thickness, t, graph);
    out.thin_film_ior = mix_scalar_port(&sa.thin_film_ior, &sb.thin_film_ior, t, graph);
    out.subsurface_weight = mix_scalar_port(&sa.subsurface_weight, &sb.subsurface_weight, t, graph);
    out.subsurface_color = mix_lobe_color(
        (&sa.subsurface_weight, &sa.subsurface_color),
        (&sb.subsurface_weight, &sb.subsurface_color),
        t,
        graph,
    );
    out.subsurface_radius = mix_scalar_port(&sa.subsurface_radius, &sb.subsurface_radius, t, graph);
    out.subsurface_radius_scale = mix_vec3_port(
        &sa.subsurface_radius_scale,
        &sb.subsurface_radius_scale,
        t,
        graph,
    );
    out.subsurface_scatter_anisotropy = mix_scalar_port(
        &sa.subsurface_scatter_anisotropy,
        &sb.subsurface_scatter_anisotropy,
        t,
        graph,
    );
    out.transmission_weight =
        mix_scalar_port(&sa.transmission_weight, &sb.transmission_weight, t, graph);
    out.transmission_color = mix_lobe_color(
        (&sa.transmission_weight, &sa.transmission_color),
        (&sb.transmission_weight, &sb.transmission_color),
        t,
        graph,
    );
    out.transmission_depth =
        mix_scalar_port(&sa.transmission_depth, &sb.transmission_depth, t, graph);
    out.emission_color = mix_vec3_port(&sa.emission_color, &sb.emission_color, t, graph);
    out.emission_luminance =
        mix_scalar_port(&sa.emission_luminance, &sb.emission_luminance, t, graph);
    out.geometry_opacity = mix_scalar_port(&sa.geometry_opacity, &sb.geometry_opacity, t, graph);
    if sa.geometry_normal_space == sb.geometry_normal_space {
        out.geometry_normal = mix_vec3_port(&sa.geometry_normal, &sb.geometry_normal, t, graph);
    } else {
        let na = world_normal_expr(&sa.geometry_normal, sa.geometry_normal_space, graph);
        let nb = world_normal_expr(&sb.geometry_normal, sb.geometry_normal_space, graph);
        out.geometry_normal_space = NormalSpace::BlenderWorld;
        out.geometry_normal = mix_vec3_port(&na, &nb, t, graph);
    }
    if sa.geometry_coat_normal_space == sb.geometry_coat_normal_space {
        out.geometry_coat_normal =
            mix_vec3_port(&sa.geometry_coat_normal, &sb.geometry_coat_normal, t, graph);
    } else {
        let ca = world_normal_expr(
            &sa.geometry_coat_normal,
            sa.geometry_coat_normal_space,
            graph,
        );
        let cb = world_normal_expr(
            &sb.geometry_coat_normal,
            sb.geometry_coat_normal_space,
            graph,
        );
        out.geometry_coat_normal_space = NormalSpace::BlenderWorld;
        out.geometry_coat_normal = mix_vec3_port(&ca, &cb, t, graph);
    }
    out
}

fn lower_mix_shader(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let raw_t = eval_socket_in(node, "Fac", 0, env, ctx, depth + 1);
    if let Some(&ExprNode::ConstFloat(c)) = ctx.graph.get(raw_t) {
        let clamped = c.clamp(0.0, 1.0);
        if clamped <= 0.0 {
            let (_, sa) = eval_shader_branch(node, "Shader", 1, env, ctx, &surface.name, depth);
            *surface = sa;
            return;
        }
        if clamped >= 1.0 {
            let (_, sb) = eval_shader_branch(node, "Shader_001", 2, env, ctx, &surface.name, depth);
            *surface = sb;
            return;
        }
    }
    let zero = ctx.graph.const_f32(0.0);
    let t = ctx.graph.binary(ScalarBinaryOp::Add, raw_t, zero, true);
    let (_, sa) = eval_shader_branch(node, "Shader", 1, env, ctx, &surface.name, depth);
    let (_, sb) = eval_shader_branch(node, "Shader_001", 2, env, ctx, &surface.name, depth);
    *surface = mix_surfaces(&sa, &sb, t, ctx.graph);
}

fn add_scalar_clamped(
    a: &Input<f32>,
    b: &Input<f32>,
    clamp_01: bool,
    graph: &mut ExprGraph,
) -> Input<f32> {
    if matches!(b, Input::Constant(v) if *v == 0.0) {
        return a.clone();
    }
    if matches!(a, Input::Constant(v) if *v == 0.0) {
        return b.clone();
    }
    let ea = input_scalar_to_expr(a, graph);
    let eb = input_scalar_to_expr(b, graph);
    let sum = graph.binary(ScalarBinaryOp::Add, ea, eb, clamp_01);
    simplify_scalar_input(sum, graph)
}

fn lower_add_shader(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let (linked_a, sa) = eval_shader_branch(node, "Shader", 0, env, ctx, &surface.name, depth);
    let (linked_b, sb) = eval_shader_branch(node, "Shader_001", 1, env, ctx, &surface.name, depth);
    match (linked_a, linked_b) {
        (false, false) => {
            *surface = black_closure_surface(&surface.name);
        }
        (true, false) => *surface = sa,
        (false, true) => *surface = sb,
        (true, true) => {
            let mut out = sa.clone();
            let g = &mut *ctx.graph;
            let ba = input_vec3_to_expr(&sa.base_color, g);
            let bb = input_vec3_to_expr(&sb.base_color, g);
            let bsum = vbin(g, VecBinaryOp::Add, ba, bb);
            out.base_color = simplify_vec3_input(bsum, g);
            out.base_metalness =
                add_scalar_clamped(&sa.base_metalness, &sb.base_metalness, true, g);
            out.coat_weight = add_scalar_clamped(&sa.coat_weight, &sb.coat_weight, true, g);
            out.fuzz_weight = add_scalar_clamped(&sa.fuzz_weight, &sb.fuzz_weight, true, g);
            out.subsurface_weight =
                add_scalar_clamped(&sa.subsurface_weight, &sb.subsurface_weight, true, g);
            out.transmission_weight =
                add_scalar_clamped(&sa.transmission_weight, &sb.transmission_weight, true, g);
            out.geometry_opacity =
                add_scalar_clamped(&sa.geometry_opacity, &sb.geometry_opacity, true, g);
            let ea = {
                let ec = input_vec3_to_expr(&sa.emission_color, g);
                let el = input_scalar_to_expr(&sa.emission_luminance, g);
                vscale(g, ec, el)
            };
            let eb = {
                let ec = input_vec3_to_expr(&sb.emission_color, g);
                let el = input_scalar_to_expr(&sb.emission_luminance, g);
                vscale(g, ec, el)
            };
            let esum = vbin(g, VecBinaryOp::Add, ea, eb);
            out.emission_color = simplify_vec3_input(esum, g);
            out.emission_luminance = Input::Constant(1.0);
            *surface = out;
        }
    }
}

/// Implicit emission when any numeric/color socket feeds a `NodeSocketShader` input directly.
pub(super) fn eval_implicit_emission(
    node: &GraphNodeIr,
    port_id: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let color = eval_node_output(&node.name, port_id, env, ctx, depth + 1);
    emission_surface(surface);
    surface.emission_color = simplify_vec3_input(color, ctx.graph);
}
