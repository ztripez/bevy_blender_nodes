//! Lowers Blender `ShaderNodeTree` graphs (including nested `ShaderNodeGroup` calls, F-Curve
//! socket drivers, image texture bindings, and compile-time UV procedural texture/normal baking)
//! into the shared [`OpenPbrSurface`] (`1.1.2`) + [`ExprGraph`] representation.
//!
//! Enforces the `bevy_blender_nodes` shader boundary contract:
//! - Compiles material subgraphs up to `Principled BSDF` inputs, `Displacement` (`base_height`),
//!   and `Bump` / `Normal Map`.
//! - Folds constants and bakes parameter-free UV procedural subgraphs (`Static surface noise` ->
//!   baked RGBA8 texture; `Static bump height` -> baked tangent-space normal map) with
//!   [`DiagnosticSeverity::StaticBakeInfo`].
//! - Maps static `ShaderNodeAmbientOcclusion` surface queries to [`GeometryInput::BakedAmbientOcclusion`]
//!   with [`DiagnosticSeverity::StaticBakeInfo`].
//! - Emits [`DiagnosticSeverity::Error`] on any unsupported or dynamic Cycles raytracing node.

use bevy_blender_nodes_core::{BlenderMathOp, BlenderVecMathOp};
use bevy_blender_nodes_ir::{
    AlphaModeIr, ColorRampIr, CompilerDiagnostic, DiagnosticSeverity, DriverBinOp, DriverCmpOp,
    DriverExprIr, DriverFunc, GraphNodeIr, MaterialIr, MaterialTextureSlotIr, RawShaderTreeIr,
    SocketValue,
};
use openpbr_core::{
    AttributeBinding, BakedRgba8Image, Input, OpenPbrSurface, TextureBinding, TextureEncoding,
    TextureSwizzle, WrapMode,
    cycles::{cycles_principled_socket_to_openpbr, cycles_thin_film_nm_to_openpbr_um},
    expr::{
        ColorBlendMode, ColorRampStop, ExprGraph, ExprId, ExprNode, GeometryInput, GradientKind,
        MapRangeInterp, RampInterp, ScalarBinaryOp, ScalarTernaryOp, ScalarUnaryOp, VecBinaryOp,
        VecToScalarOp, VecUnaryOp, WaveKind, WaveProfile,
    },
    math::{bake_uv_expression_rgba8, bake_uv_height_to_normal_rgba8},
};
use std::collections::BTreeMap;

/// Compile-time baked 2D texture synthesized from a static UV procedural shader subgraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledBakedTexture {
    /// Unique texture slot identifier referenced by [`TextureBinding::slot_name`].
    pub slot_name: String,
    /// Relative PNG filename written when emitting an asset pack.
    pub relative_path: String,
    /// `true` when encoded as sRGB; `false` for linear / tangent-normal data.
    pub is_srgb: bool,
    /// Rasterized RGBA8 texels.
    pub image: BakedRgba8Image,
}

/// Result of lowering a [`MaterialIr`] into OpenPBR `1.1.2`.
#[derive(Debug, Clone)]
pub struct LoweredBlenderMaterial {
    /// Lowered OpenPBR `1.1.2` surface definition.
    pub surface: OpenPbrSurface,
    /// Procedural expression DAG referenced by `Input::Expression` ports on [`Self::surface`].
    pub expressions: ExprGraph,
    /// Compile-time baked RGBA8 textures synthesized from static UV procedural subgraphs.
    pub baked_textures: Vec<CompiledBakedTexture>,
    /// Diagnostics emitted during lowering and compile-time baking.
    pub diagnostics: Vec<CompilerDiagnostic>,
}

/// Lowers a [`MaterialIr`] (and any referenced `ShaderNodeGroup`s) into OpenPBR `1.1.2`.
pub fn lower_blender_material(
    mat: &MaterialIr,
    groups: &BTreeMap<String, RawShaderTreeIr>,
) -> LoweredBlenderMaterial {
    let mut diagnostics = Vec::new();
    let mut graph = ExprGraph::new();
    let mut surface = OpenPbrSurface::new(&mat.name);
    surface.double_sided = mat.double_sided;
    if let AlphaModeIr::Mask { cutoff } = mat.alpha_mode {
        surface.alpha_cutout = Some(cutoff);
    }

    let Some(tree) = &mat.raw_blender_tree else {
        return LoweredBlenderMaterial {
            surface,
            expressions: graph,
            baked_textures: Vec::new(),
            diagnostics,
        };
    };

    let Some(out_node) = active_output(tree, "ShaderNodeOutputMaterial") else {
        diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: tree.name.clone(),
            node: "<root>".to_string(),
            bl_idname: "ShaderNodeOutputMaterial".to_string(),
            message: "expected one active Material Output for the target render engine".to_string(),
        });
        return LoweredBlenderMaterial {
            surface,
            expressions: graph,
            baked_textures: Vec::new(),
            diagnostics,
        };
    };

    let mut ctx = LowerCtx {
        active_groups: std::collections::BTreeSet::new(),
        mat_textures: &mat.textures,
        groups,
        graph: &mut graph,
        diagnostics: &mut diagnostics,
    };

    lower_material_output(tree, out_node, &mut ctx, &mut surface);

    let baked_textures = bake_static_uv_ports(
        &mat.name,
        &tree.name,
        &mut surface,
        &graph,
        &mut diagnostics,
    );

    LoweredBlenderMaterial {
        surface,
        expressions: graph,
        baked_textures,
        diagnostics,
    }
}

struct LowerCtx<'a> {
    active_groups: std::collections::BTreeSet<String>,
    mat_textures: &'a [MaterialTextureSlotIr],
    groups: &'a BTreeMap<String, RawShaderTreeIr>,
    graph: &'a mut ExprGraph,
    diagnostics: &'a mut Vec<CompilerDiagnostic>,
}

struct ScopeEnv<'a> {
    tree: &'a RawShaderTreeIr,
    resolving: std::collections::BTreeSet<(String, String)>,
    group_inputs: BTreeMap<String, ExprId>,
    memo: BTreeMap<(String, String), ExprId>,
}

fn find_node<'a>(tree: &'a RawShaderTreeIr, name: &str) -> Option<&'a GraphNodeIr> {
    tree.nodes.iter().find(|n| n.name == name)
}

fn active_output<'a>(tree: &'a RawShaderTreeIr, kind: &str) -> Option<&'a GraphNodeIr> {
    // Blender allows independent active material outputs per render engine.
    // Generic materials and schema fixtures often carry only the ALL target.
    for target in ["CYCLES", "ALL", "EEVEE"] {
        let mut candidates = tree.nodes.iter().filter(|n| {
            n.bl_idname == kind
                && n.properties
                    .get("is_active_output")
                    .is_none_or(SocketValue::as_bool)
                && n.properties
                    .get("target")
                    .and_then(SocketValue::as_str)
                    .unwrap_or("ALL")
                    == target
        });
        if let Some(node) = candidates.next() {
            return candidates.next().is_none().then_some(node);
        }
    }
    None
}

fn lower_material_output(
    tree: &RawShaderTreeIr,
    output: &GraphNodeIr,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
) {
    let source = |name| {
        tree.links
            .iter()
            .find(|l| l.to_node == output.name && (l.to_socket == name || l.to_socket_name == name))
            .and_then(|l| find_node(tree, &l.from_node))
    };
    match source("Surface") {
        Some(bsdf) if bsdf.bl_idname == "ShaderNodeBsdfPrincipled" => {
            let mut env = ScopeEnv {
                tree,
                group_inputs: BTreeMap::new(),
                memo: BTreeMap::new(),
                resolving: std::collections::BTreeSet::new(),
            };
            lower_principled_bsdf(bsdf, &mut env, ctx, surface, 0);
        }
        other => {
            let node = other.unwrap_or(output);
            shader_error(
                ctx,
                tree,
                node,
                "active Material Output.Surface requires a connected Principled BSDF",
            );
        }
    }
    if let Some(volume) = source("Volume") {
        shader_error(
            ctx,
            tree,
            volume,
            "volumetric shading is outside the surface-material profile",
        );
    }
    if let Some(disp) = source("Displacement") {
        lower_material_displacement_socket(disp, tree, ctx, surface);
    }
}

fn shader_error(
    ctx: &mut LowerCtx<'_>,
    tree: &RawShaderTreeIr,
    node: &GraphNodeIr,
    message: impl Into<String>,
) {
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Error,
        tree: tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message: message.into(),
    });
}

fn has_shader_driver(
    tree: &RawShaderTreeIr,
    node: &GraphNodeIr,
    socket: &bevy_blender_nodes_ir::NodeSocketIr,
) -> bool {
    tree.drivers.iter().any(|d| {
        d.node_name == node.name
            && (d.socket_identifier == socket.identifier || d.socket_name == socket.name)
    }) || [socket.identifier.as_str(), &socket.name]
        .into_iter()
        .any(|key| {
            tree.driven_inputs
                .contains_key(&format!("{}.{key}", node.name))
        })
}

fn lower_principled_bsdf(
    bsdf: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    for (idx, sock) in bsdf.inputs.iter().enumerate() {
        let linked = env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == bsdf.name && l.to_socket == sock.identifier);
        let driven = has_shader_driver(env.tree, bsdf, sock);
        let Some(openpbr_port) = cycles_principled_socket_to_openpbr(&sock.name) else {
            if linked || driven {
                shader_error(
                    ctx,
                    env.tree,
                    bsdf,
                    format!(
                        "unsupported driven or linked Principled BSDF input {}",
                        sock.name
                    ),
                );
            }
            continue;
        };
        // An unconnected normal or tangent means Blender uses the mesh basis.
        if !linked
            && !driven
            && (sock.default_value.is_none()
                || matches!(sock.name.as_str(), "Normal" | "Coat Normal" | "Tangent"))
        {
            continue;
        }
        let expr = eval_socket_by_ident(bsdf, &sock.identifier, idx, env, ctx, depth + 1);
        assign_openpbr_port(surface, openpbr_port, expr, ctx.graph);
    }

    if let Some(ao_group) = env.tree.nodes.iter().find(|n| {
        n.bl_idname == "ShaderNodeGroup"
            && n.properties.get("node_tree").and_then(SocketValue::as_str)
                == Some("glTF Material Output")
    }) && let Some(occ_sock) = ao_group.inputs.iter().find(|s| s.name == "Occlusion")
    {
        let occ = eval_socket_by_ident(ao_group, &occ_sock.identifier, 0, env, ctx, depth + 1);
        surface.ambient_occlusion = simplify_scalar_input(occ, ctx.graph);
    }
}

fn assign_openpbr_port(
    surface: &mut OpenPbrSurface,
    port: &str,
    mut id: ExprId,
    graph: &mut ExprGraph,
) {
    if port == "thin_film_thickness" {
        if let Some(&ExprNode::ConstFloat(nm)) = graph.get(id) {
            id = graph.const_f32(cycles_thin_film_nm_to_openpbr_um(nm));
            if nm > 0.0 {
                surface.thin_film_weight = Input::Constant(1.0);
            }
        } else {
            let scale = graph.const_f32(0.001);
            id = graph.binary(ScalarBinaryOp::Multiply, id, scale, false);
            surface.thin_film_weight = Input::Constant(1.0);
        }
    }
    match port {
        "base_color" => surface.base_color = simplify_vec3_input(id, graph),
        "base_metalness" => surface.base_metalness = simplify_scalar_input(id, graph),
        "specular_roughness" => surface.specular_roughness = simplify_scalar_input(id, graph),
        "specular_ior" => surface.specular_ior = simplify_scalar_input(id, graph),
        "specular_roughness_anisotropy" => {
            surface.specular_roughness_anisotropy = simplify_scalar_input(id, graph);
        }
        "geometry_tangent" => surface.geometry_tangent = simplify_vec3_input(id, graph),
        "coat_weight" => surface.coat_weight = simplify_scalar_input(id, graph),
        "coat_color" => surface.coat_color = simplify_vec3_input(id, graph),
        "coat_roughness" => surface.coat_roughness = simplify_scalar_input(id, graph),
        "coat_ior" => surface.coat_ior = simplify_scalar_input(id, graph),
        "fuzz_weight" => surface.fuzz_weight = simplify_scalar_input(id, graph),
        "fuzz_color" => surface.fuzz_color = simplify_vec3_input(id, graph),
        "fuzz_roughness" => surface.fuzz_roughness = simplify_scalar_input(id, graph),
        "thin_film_thickness" => surface.thin_film_thickness = simplify_scalar_input(id, graph),
        "thin_film_ior" => surface.thin_film_ior = simplify_scalar_input(id, graph),
        "subsurface_weight" => surface.subsurface_weight = simplify_scalar_input(id, graph),
        "subsurface_radius" => surface.subsurface_radius = simplify_scalar_input(id, graph),
        "subsurface_radius_scale" => {
            surface.subsurface_radius_scale = simplify_vec3_input(id, graph);
        }
        "subsurface_scatter_anisotropy" => {
            surface.subsurface_scatter_anisotropy = simplify_scalar_input(id, graph);
        }
        "transmission_weight" => surface.transmission_weight = simplify_scalar_input(id, graph),
        "emission_color" => surface.emission_color = simplify_vec3_input(id, graph),
        "emission_luminance" => surface.emission_luminance = simplify_scalar_input(id, graph),
        "geometry_thin_walled" => {
            surface.geometry_thin_walled = match graph.get(id) {
                Some(ExprNode::ConstFloat(value)) => Input::Constant(*value > 0.5),
                _ => Input::Expression(id),
            };
        }
        "geometry_opacity" => surface.geometry_opacity = simplify_scalar_input(id, graph),
        "geometry_normal" => {
            surface.geometry_normal_space = openpbr_core::NormalSpace::BlenderWorld;
            surface.geometry_normal = simplify_vec3_input(id, graph);
        }
        "geometry_coat_normal" => {
            surface.geometry_coat_normal_space = openpbr_core::NormalSpace::BlenderWorld;
            surface.geometry_coat_normal = simplify_vec3_input(id, graph);
        }
        _ => {}
    }
}

fn simplify_scalar_input(id: ExprId, graph: &ExprGraph) -> Input<f32> {
    match graph.get(id) {
        Some(&ExprNode::ConstFloat(v)) => Input::Constant(v),
        Some(ExprNode::ConstVec3([x, _, _])) => Input::Constant(*x),
        Some(ExprNode::Texture(tex)) if tex.swizzle != TextureSwizzle::Rgb => {
            Input::Texture(tex.clone())
        }
        Some(ExprNode::Attribute(attr)) if attr.component.is_some() => {
            Input::Attribute(attr.clone())
        }
        _ => Input::Expression(id),
    }
}

fn simplify_vec3_input(id: ExprId, graph: &ExprGraph) -> Input<[f32; 3]> {
    match graph.get(id) {
        Some(&ExprNode::ConstVec3(v)) => Input::Constant(v),
        Some(&ExprNode::ConstFloat(v)) => Input::Constant([v, v, v]),
        Some(ExprNode::Texture(tex)) if tex.swizzle == TextureSwizzle::Rgb => {
            Input::Texture(tex.clone())
        }
        Some(ExprNode::Attribute(attr)) if attr.component.is_none() => {
            Input::Attribute(attr.clone())
        }
        _ => Input::Expression(id),
    }
}

fn eval_socket_in(
    node: &GraphNodeIr,
    socket_name: &str,
    fallback_idx: usize,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(sock) = node
        .inputs
        .iter()
        .find(|s| s.name == socket_name)
        .or_else(|| node.inputs.get(fallback_idx))
    {
        eval_socket_by_ident(node, &sock.identifier, fallback_idx, env, ctx, depth)
    } else {
        ctx.graph.const_f32(0.0)
    }
}

fn eval_socket_by_ident(
    node: &GraphNodeIr,
    sock_ident: &str,
    fallback_idx: usize,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(link) = env
        .tree
        .links
        .iter()
        .find(|l| l.to_node == node.name && l.to_socket == sock_ident)
    {
        return eval_node_output(
            &link.from_node,
            &link.from_socket,
            &link.from_socket_name,
            env,
            ctx,
            depth + 1,
        );
    }

    let sock_opt = node
        .inputs
        .iter()
        .find(|s| s.identifier == sock_ident)
        .or_else(|| node.inputs.get(fallback_idx));

    if let Some(sock) = sock_opt {
        if let Some(drv) = env.tree.drivers.iter().find(|d| {
            d.node_name == node.name
                && (d.socket_identifier == sock.identifier || d.socket_name == sock.name)
        }) {
            return lower_driver_expr_to_shader(&drv.expr, &drv.variables, ctx.graph);
        }
        let dkey_name = format!("{}.{}", node.name, sock.name);
        let dkey_ident = format!("{}.{}", node.name, sock.identifier);
        if let Some(param_name) = env
            .tree
            .driven_inputs
            .get(&dkey_name)
            .or_else(|| env.tree.driven_inputs.get(&dkey_ident))
        {
            let def_f32 = sock.default_value.as_ref().map_or(0.0, SocketValue::as_f32);
            return ctx.graph.param(param_name.clone(), def_f32);
        }
        if let Some(def) = &sock.default_value {
            return socket_value_to_expr(def, &sock.bl_idname, ctx.graph);
        }
    }
    ctx.graph.const_f32(0.0)
}

fn socket_value_to_expr(val: &SocketValue, bl_idname: &str, graph: &mut ExprGraph) -> ExprId {
    if bl_idname.contains("Color") || bl_idname.contains("Vector") {
        graph.const_vec3(val.as_vec3())
    } else {
        graph.const_f32(val.as_f32())
    }
}

fn lower_driver_expr_to_shader(
    expr: &DriverExprIr,
    variables: &BTreeMap<String, String>,
    graph: &mut ExprGraph,
) -> ExprId {
    match expr {
        DriverExprIr::Literal(v) => graph.const_f32(*v),
        DriverExprIr::Var(v) => {
            let pname = variables.get(v).cloned().unwrap_or_else(|| v.clone());
            graph.param(pname, 0.0)
        }
        DriverExprIr::UnaryNeg(inner) => {
            let x = lower_driver_expr_to_shader(inner, variables, graph);
            graph.unary(ScalarUnaryOp::Negate, x, false)
        }
        DriverExprIr::Binary { op, lhs, rhs } => {
            let a = lower_driver_expr_to_shader(lhs, variables, graph);
            let b = lower_driver_expr_to_shader(rhs, variables, graph);
            let bop = match op {
                DriverBinOp::Add => ScalarBinaryOp::Add,
                DriverBinOp::Sub => ScalarBinaryOp::Subtract,
                DriverBinOp::Mul => ScalarBinaryOp::Multiply,
                DriverBinOp::Div => ScalarBinaryOp::Divide,
                DriverBinOp::Rem => ScalarBinaryOp::Modulo,
                DriverBinOp::Pow => ScalarBinaryOp::Power,
            };
            graph.binary(bop, a, b, false)
        }
        DriverExprIr::Call { func, args } => {
            lower_driver_call_to_shader(*func, args, variables, graph)
        }
        DriverExprIr::Select {
            cond_op,
            lhs,
            rhs,
            if_true,
            if_false,
        } => {
            let a = lower_driver_expr_to_shader(lhs, variables, graph);
            let b = lower_driver_expr_to_shader(rhs, variables, graph);
            let t = lower_driver_expr_to_shader(if_true, variables, graph);
            let f = lower_driver_expr_to_shader(if_false, variables, graph);
            let cond = match cond_op {
                DriverCmpOp::Gt => graph.binary(ScalarBinaryOp::GreaterThan, a, b, false),
                DriverCmpOp::Lt => graph.binary(ScalarBinaryOp::LessThan, a, b, false),
                DriverCmpOp::Ge => {
                    let lt = graph.binary(ScalarBinaryOp::LessThan, a, b, false);
                    graph.unary(ScalarUnaryOp::Invert01, lt, false)
                }
                DriverCmpOp::Le => {
                    let gt = graph.binary(ScalarBinaryOp::GreaterThan, a, b, false);
                    graph.unary(ScalarUnaryOp::Invert01, gt, false)
                }
                DriverCmpOp::Eq => {
                    let eps = graph.const_f32(1e-5);
                    graph.ternary(ScalarTernaryOp::Compare, a, b, eps, false)
                }
                DriverCmpOp::Ne => {
                    let eps = graph.const_f32(1e-5);
                    let eq = graph.ternary(ScalarTernaryOp::Compare, a, b, eps, false);
                    graph.unary(ScalarUnaryOp::Invert01, eq, false)
                }
            };
            graph.push(ExprNode::MixScalar {
                factor: cond,
                a: f,
                b: t,
                mode: ColorBlendMode::Mix,
                clamp_01: false,
            })
        }
    }
}

fn lower_driver_call_to_shader(
    func: DriverFunc,
    args: &[DriverExprIr],
    variables: &BTreeMap<String, String>,
    graph: &mut ExprGraph,
) -> ExprId {
    let mut lowered = Vec::with_capacity(args.len());
    for a in args {
        lowered.push(lower_driver_expr_to_shader(a, variables, graph));
    }
    let arg =
        |i: usize, g: &mut ExprGraph| lowered.get(i).copied().unwrap_or_else(|| g.const_f32(0.0));
    match func {
        DriverFunc::Min => lowered
            .into_iter()
            .reduce(|acc, x| graph.binary(ScalarBinaryOp::Minimum, acc, x, false))
            .unwrap_or_else(|| graph.const_f32(0.0)),
        DriverFunc::Max => lowered
            .into_iter()
            .reduce(|acc, x| graph.binary(ScalarBinaryOp::Maximum, acc, x, false))
            .unwrap_or_else(|| graph.const_f32(0.0)),
        DriverFunc::Clamp => {
            let x = arg(0, graph);
            let lo = arg(1, graph);
            let hi = arg(2, graph);
            graph.ternary(ScalarTernaryOp::ClampMinMax, x, lo, hi, false)
        }
        DriverFunc::Lerp => {
            let a = arg(0, graph);
            let b = arg(1, graph);
            let t = arg(2, graph);
            graph.push(ExprNode::MixScalar {
                factor: t,
                a,
                b,
                mode: ColorBlendMode::Mix,
                clamp_01: false,
            })
        }
        DriverFunc::Abs => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Abs, x, false)
        }
        DriverFunc::Sin => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Sin, x, false)
        }
        DriverFunc::Cos => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Cos, x, false)
        }
        DriverFunc::Tan => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Tan, x, false)
        }
        DriverFunc::Sqrt => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Sqrt, x, false)
        }
        DriverFunc::Floor => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Floor, x, false)
        }
        DriverFunc::Ceil => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Ceil, x, false)
        }
        DriverFunc::Round => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Round, x, false)
        }
        DriverFunc::Exp => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Exp, x, false)
        }
        DriverFunc::Log => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Ln, x, false)
        }
        DriverFunc::Radians => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Radians, x, false)
        }
        DriverFunc::Degrees => {
            let x = arg(0, graph);
            graph.unary(ScalarUnaryOp::Degrees, x, false)
        }
    }
}

fn eval_node_output(
    node_name: &str,
    out_sock_ident: &str,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let memo_key = (node_name.to_string(), out_sock_ident.to_string());
    if let Some(&cached) = env.memo.get(&memo_key) {
        return cached;
    }
    let Some(node) = find_node(env.tree, node_name) else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node_name.into(),
            bl_idname: "NodeLink".into(),
            message: format!("missing source for socket {out_sock_ident:?}"),
        });
        return ctx.graph.const_f32(0.0);
    };
    if !env.resolving.insert(memo_key.clone()) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node_name.into(),
            bl_idname: node.bl_idname.clone(),
            message: format!("cyclic socket link {out_sock_ident:?}"),
        });
        return ctx.graph.const_f32(0.0);
    }

    let result = if let Some(id) =
        lower_shader_io_or_texture_node(node, out_sock_ident, out_sock_name, env, ctx, depth)
    {
        id
    } else if let Some(id) = lower_shader_math_or_color_node(node, out_sock_name, env, ctx, depth) {
        id
    } else if let Some(id) =
        lower_shader_procedural_or_normal_node(node, out_sock_name, env, ctx, depth)
    {
        id
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!(
                "unsupported Shader Node `{}` in 0.1.0 profile",
                node.bl_idname
            ),
        });
        ctx.graph.const_f32(0.0)
    };

    env.resolving.remove(&memo_key);
    env.memo.insert(memo_key, result);
    result
}

fn lower_material_displacement_socket(
    disp: &GraphNodeIr,
    tree: &RawShaderTreeIr,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
) {
    if disp.bl_idname == "ShaderNodeDisplacement" {
        let mut env = ScopeEnv {
            tree,
            group_inputs: BTreeMap::new(),
            memo: BTreeMap::new(),
            resolving: std::collections::BTreeSet::new(),
        };
        let h = eval_socket_in(disp, "Height", 0, &mut env, ctx, 0);
        let mid = eval_socket_in(disp, "Midlevel", 1, &mut env, ctx, 0);
        let sc = eval_socket_in(disp, "Scale", 2, &mut env, ctx, 0);
        let diff = ctx.graph.binary(ScalarBinaryOp::Subtract, h, mid, false);
        let meters = ctx.graph.binary(ScalarBinaryOp::Multiply, diff, sc, false);
        surface.base_height = simplify_scalar_input(meters, ctx.graph);
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: tree.name.clone(),
            node: disp.name.clone(),
            bl_idname: disp.bl_idname.clone(),
            message: format!(
                "expected `ShaderNodeDisplacement` feeding Material Output.Displacement, found `{}`",
                disp.bl_idname
            ),
        });
    }
}

fn lower_shader_io_or_texture_node(
    node: &GraphNodeIr,
    out_sock_ident: &str,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "NodeGroupInput" => Some(
            env.group_inputs
                .get(out_sock_name)
                .or_else(|| env.group_inputs.get(out_sock_ident))
                .copied()
                .unwrap_or_else(|| ctx.graph.const_f32(0.0)),
        ),
        "NodeReroute" => Some(eval_socket_in(node, "Input", 0, env, ctx, depth + 1)),
        "ShaderNodeValue" => {
            let v = node
                .outputs
                .first()
                .and_then(|s| s.default_value.as_ref())
                .map_or(0.0, SocketValue::as_f32);
            Some(ctx.graph.const_f32(v))
        }
        "ShaderNodeRGB" => {
            let c = node
                .outputs
                .first()
                .and_then(|s| s.default_value.as_ref())
                .map_or([0.5, 0.5, 0.5], SocketValue::as_vec3);
            Some(ctx.graph.const_vec3(c))
        }
        "ShaderNodeGroup" => {
            let group_name = node
                .properties
                .get("node_tree")
                .and_then(SocketValue::as_str)
                .unwrap_or("");
            let Some(sub_tree) = ctx.groups.get(group_name) else {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: env.tree.name.clone(),
                    node: node.name.clone(),
                    bl_idname: node.bl_idname.clone(),
                    message: format!("missing ShaderNodeGroup `{group_name}`"),
                });
                return Some(ctx.graph.const_f32(0.0));
            };
            let mut sub_inputs = BTreeMap::new();
            for (idx, sock) in node.inputs.iter().enumerate() {
                let val = eval_socket_by_ident(node, &sock.identifier, idx, env, ctx, depth + 1);
                sub_inputs.insert(sock.name.clone(), val);
                sub_inputs.insert(sock.identifier.clone(), val);
            }
            let Some(group_out) = active_output(sub_tree, "NodeGroupOutput") else {
                shader_error(
                    ctx,
                    env.tree,
                    node,
                    format!("shader group {group_name:?} requires one active Group Output"),
                );
                return Some(ctx.graph.const_f32(0.0));
            };
            let mut sub_env = ScopeEnv {
                tree: sub_tree,
                group_inputs: sub_inputs,
                memo: BTreeMap::new(),
                resolving: std::collections::BTreeSet::new(),
            };
            if !ctx.active_groups.insert(group_name.to_owned()) {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: env.tree.name.clone(),
                    node: node.name.clone(),
                    bl_idname: node.bl_idname.clone(),
                    message: format!("recursive shader group {group_name:?}"),
                });
                return Some(ctx.graph.const_f32(0.0));
            }
            let result =
                eval_socket_by_ident(group_out, out_sock_ident, 0, &mut sub_env, ctx, depth + 1);
            ctx.active_groups.remove(group_name);
            Some(result)
        }
        "ShaderNodeTexImage" => Some(lower_tex_image_node(node, out_sock_name, env, ctx, depth)),
        _ => lower_shader_geometry_or_attr_node(node, out_sock_name, env, ctx, depth),
    }
}

fn lower_shader_geometry_or_attr_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeAttribute" => {
            let mode = node
                .properties
                .get("attribute_type")
                .and_then(SocketValue::as_str)
                .unwrap_or("GEOMETRY");
            if mode != "GEOMETRY" {
                shader_error(
                    ctx,
                    env.tree,
                    node,
                    format!("unsupported Attribute lookup source {mode}; use a Geometry attribute"),
                );
                return Some(ctx.graph.const_f32(0.0));
            }
            let attr_name = node
                .properties
                .get("attribute_name")
                .and_then(SocketValue::as_str)
                .unwrap_or("Col");
            let binding = match out_sock_name {
                "Fac" => AttributeBinding::channel(attr_name, 0),
                "Alpha" => AttributeBinding::channel(attr_name, 3),
                _ => AttributeBinding::vec3(attr_name),
            };
            Some(ctx.graph.push(ExprNode::Attribute(binding)))
        }
        "ShaderNodeVertexColor" => {
            let layer = node
                .properties
                .get("layer_name")
                .and_then(SocketValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Col");
            let binding = if out_sock_name == "Alpha" {
                AttributeBinding {
                    name: layer.to_string(),
                    component: Some(3),
                }
            } else {
                AttributeBinding::vec3(layer)
            };
            Some(ctx.graph.push(ExprNode::Attribute(binding)))
        }
        "ShaderNodeUVMap" => Some(ctx.graph.push(ExprNode::Geometry(GeometryInput::Uv0))),
        "ShaderNodeTexCoord" => {
            let g = match out_sock_name {
                "Normal" => GeometryInput::WorldNormal,
                "UV" => GeometryInput::Uv0,
                _ => GeometryInput::ObjectPosition,
            };
            Some(ctx.graph.push(ExprNode::Geometry(g)))
        }
        "ShaderNodeMapping" => {
            let vec = eval_socket_in(node, "Vector", 0, env, ctx, depth + 1);
            let loc = eval_socket_const_vec3(node, "Location", 1, [0.0; 3], env, ctx, depth + 1);
            let rot = eval_socket_const_vec3(node, "Rotation", 2, [0.0; 3], env, ctx, depth + 1);
            let sc = eval_socket_const_vec3(node, "Scale", 3, [1.0; 3], env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::UvMapping {
                vector: vec,
                location: loc,
                rotation: rot,
                scale: sc,
            }))
        }
        "ShaderNodeNewGeometry" => {
            let g = match out_sock_name {
                "Normal" | "True Normal" | "Tangent" => GeometryInput::WorldNormal,
                "Backfacing" => GeometryInput::Backfacing,
                _ => GeometryInput::WorldPosition,
            };
            Some(ctx.graph.push(ExprNode::Geometry(g)))
        }
        "ShaderNodeFresnel" => {
            let ior = eval_socket_in(node, "IOR", 0, env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::Fresnel { ior }))
        }
        "ShaderNodeLayerWeight" => {
            let blend = eval_socket_in(node, "Blend", 0, env, ctx, depth + 1);
            if out_sock_name == "Fresnel" {
                let one = ctx.graph.const_f32(1.01);
                let two = ctx.graph.const_f32(2.5);
                let ior = ctx.graph.push(ExprNode::MixScalar {
                    factor: blend,
                    a: one,
                    b: two,
                    mode: ColorBlendMode::Mix,
                    clamp_01: false,
                });
                Some(ctx.graph.push(ExprNode::Fresnel { ior }))
            } else {
                Some(ctx.graph.push(ExprNode::LayerWeightFacing { blend }))
            }
        }
        _ => None,
    }
}

fn eval_socket_const_vec3(
    node: &GraphNodeIr,
    name: &str,
    idx: usize,
    fallback: [f32; 3],
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> [f32; 3] {
    let id = eval_socket_in(node, name, idx, env, ctx, depth);
    match ctx.graph.get(id) {
        Some(&ExprNode::ConstVec3(v)) => v,
        Some(&ExprNode::ConstFloat(v)) => [v, v, v],
        _ => fallback,
    }
}

fn lower_tex_image_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let slot_meta = ctx
        .mat_textures
        .iter()
        .find(|t| t.node_name == node.name)
        .or_else(|| {
            let img_prop = node
                .properties
                .get("image_name")
                .and_then(SocketValue::as_str)?;
            ctx.mat_textures.iter().find(|t| t.image_name == img_prop)
        });

    let (slot_name, relative_path, is_srgb, wrap) = if let Some(meta) = slot_meta {
        (
            meta.node_name.clone(),
            Some(meta.relative_path.clone()),
            meta.is_srgb,
            meta.wrap,
        )
    } else {
        let cs = node
            .properties
            .get("colorspace")
            .and_then(SocketValue::as_str)
            .unwrap_or("sRGB");
        let ext = node
            .properties
            .get("extension")
            .and_then(SocketValue::as_str)
            .unwrap_or("REPEAT");
        let w = match ext {
            "EXTEND" | "CLIP" => WrapMode::Clamp,
            "MIRROR" => WrapMode::Mirror,
            _ => WrapMode::Periodic,
        };
        (
            node.name.clone(),
            None,
            !cs.eq_ignore_ascii_case("Non-Color") && !cs.eq_ignore_ascii_case("Raw"),
            w,
        )
    };

    let mut uv_scale = [1.0_f32, 1.0];
    let mut uv_offset = [0.0_f32, 0.0];
    if let Some(v_sock) = node.inputs.iter().find(|s| s.name == "Vector")
        && env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == v_sock.identifier)
    {
        let vec_id = eval_socket_by_ident(node, &v_sock.identifier, 0, env, ctx, depth + 1);
        if let Some(ExprNode::UvMapping {
            location, scale, ..
        }) = ctx.graph.get(vec_id)
        {
            uv_scale = [scale[0], scale[1]];
            uv_offset = [location[0], location[1]];
        }
    }

    let swizzle = if out_sock_name == "Alpha" {
        TextureSwizzle::A
    } else {
        TextureSwizzle::Rgb
    };
    let encoding = if is_srgb {
        TextureEncoding::Srgb
    } else {
        TextureEncoding::Linear
    };

    ctx.graph.push(ExprNode::Texture(TextureBinding {
        slot_name,
        relative_path,
        encoding,
        wrap,
        swizzle,
        uv_scale,
        uv_offset,
    }))
}

fn lower_shader_math_or_color_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeMath" => Some(lower_shader_math_op(node, env, ctx, depth + 1)),
        "ShaderNodeVectorMath" => Some(lower_shader_vec_math_op(
            node,
            out_sock_name,
            env,
            ctx,
            depth + 1,
        )),
        "ShaderNodeClamp" => {
            let val = eval_socket_in(node, "Value", 0, env, ctx, depth + 1);
            let min = eval_socket_in(node, "Min", 1, env, ctx, depth + 1);
            let max = eval_socket_in(node, "Max", 2, env, ctx, depth + 1);
            let op = if node
                .properties
                .get("clamp_type")
                .and_then(SocketValue::as_str)
                == Some("RANGE")
            {
                ScalarTernaryOp::ClampRange
            } else {
                ScalarTernaryOp::ClampMinMax
            };
            Some(ctx.graph.ternary(op, val, min, max, false))
        }
        "ShaderNodeMapRange" => {
            let value = eval_socket_in(node, "Value", 0, env, ctx, depth + 1);
            let from_min = eval_socket_in(node, "From Min", 1, env, ctx, depth + 1);
            let from_max = eval_socket_in(node, "From Max", 2, env, ctx, depth + 1);
            let to_min = eval_socket_in(node, "To Min", 3, env, ctx, depth + 1);
            let to_max = eval_socket_in(node, "To Max", 4, env, ctx, depth + 1);
            let steps = eval_socket_in(node, "Steps", 5, env, ctx, depth + 1);
            let interp = match node
                .properties
                .get("interpolation_type")
                .and_then(SocketValue::as_str)
                .unwrap_or("LINEAR")
            {
                "STEPPED" => MapRangeInterp::Stepped,
                "SMOOTHSTEP" => MapRangeInterp::Smoothstep,
                "SMOOTHERSTEP" => MapRangeInterp::Smootherstep,
                _ => MapRangeInterp::Linear,
            };
            let clamp = node
                .properties
                .get("clamp")
                .is_none_or(SocketValue::as_bool);
            Some(ctx.graph.push(ExprNode::MapRange {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                interp,
                clamp,
            }))
        }
        "ShaderNodeMix" | "ShaderNodeMixRGB" => Some(lower_mix_node(node, env, ctx, depth + 1)),
        "ShaderNodeValToRGB" => {
            let fac = eval_socket_in(node, "Fac", 0, env, ctx, depth + 1);
            if let Some(ramp) = &node.color_ramp {
                let (stops, interp) = convert_color_ramp(ramp);
                Some(ctx.graph.push(ExprNode::ColorRamp {
                    factor: fac,
                    stops,
                    interp,
                }))
            } else {
                Some(ctx.graph.push(ExprNode::SplatVec3(fac)))
            }
        }
        "ShaderNodeFloatCurve" | "ShaderNodeRGBCurve" => {
            let factor = eval_socket_in(node, "Factor", 0, env, ctx, depth + 1);
            let value = if node.bl_idname == "ShaderNodeRGBCurve" {
                eval_socket_in(node, "Color", 1, env, ctx, depth + 1)
            } else {
                eval_socket_in(node, "Value", 1, env, ctx, depth + 1)
            };
            let pts = node
                .curve_map
                .as_ref()
                .and_then(|c| c.curves.first())
                .cloned()
                .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]);
            Some(ctx.graph.push(ExprNode::FloatCurve {
                factor,
                value,
                points: pts,
            }))
        }
        _ => lower_shader_color_grade_node(node, out_sock_name, env, ctx, depth),
    }
}

fn lower_shader_color_grade_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeHueSaturation" => {
            let hue = eval_socket_in(node, "Hue", 0, env, ctx, depth + 1);
            let saturation = eval_socket_in(node, "Saturation", 1, env, ctx, depth + 1);
            let value = eval_socket_in(node, "Value", 2, env, ctx, depth + 1);
            let factor = eval_socket_in(node, "Fac", 3, env, ctx, depth + 1);
            let color = eval_socket_in(node, "Color", 4, env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::HueSaturationValue {
                hue,
                saturation,
                value,
                factor,
                color,
            }))
        }
        "ShaderNodeBrightContrast" => {
            let color = eval_socket_in(node, "Color", 0, env, ctx, depth + 1);
            let bright = eval_socket_in(node, "Bright", 1, env, ctx, depth + 1);
            let contrast = eval_socket_in(node, "Contrast", 2, env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::BrightContrast {
                color,
                bright,
                contrast,
            }))
        }
        "ShaderNodeGamma" => {
            let color = eval_socket_in(node, "Color", 0, env, ctx, depth + 1);
            let gamma = eval_socket_in(node, "Gamma", 1, env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::Gamma { color, gamma }))
        }
        "ShaderNodeInvert" => {
            let fac = eval_socket_in(node, "Fac", 0, env, ctx, depth + 1);
            let col = eval_socket_in(node, "Color", 1, env, ctx, depth + 1);
            let one = ctx.graph.const_vec3([1.0, 1.0, 1.0]);
            let inv = ctx.graph.push(ExprNode::VecBinary {
                op: VecBinaryOp::Subtract,
                lhs: one,
                rhs: col,
            });
            Some(
                ctx.graph
                    .mix_vec3(fac, col, inv, ColorBlendMode::Mix, false),
            )
        }
        "ShaderNodeRGBToBW" => {
            let col = eval_socket_in(node, "Color", 0, env, ctx, depth + 1);
            let weights = ctx.graph.const_vec3([0.2126, 0.7152, 0.0722]);
            Some(ctx.graph.push(ExprNode::VecToScalar {
                op: VecToScalarOp::Dot,
                lhs: col,
                rhs: weights,
            }))
        }
        "ShaderNodeSeparateColor" | "ShaderNodeSeparateRGB" | "ShaderNodeSeparateXYZ" => Some(
            lower_separate_node(node, out_sock_name, env, ctx, depth + 1),
        ),
        "ShaderNodeCombineColor" | "ShaderNodeCombineRGB" | "ShaderNodeCombineXYZ" => {
            let x = eval_idx(node, 0, env, ctx, depth + 1);
            let y = eval_idx(node, 1, env, ctx, depth + 1);
            let z = eval_idx(node, 2, env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::CombineVec3 { x, y, z }))
        }
        _ => None,
    }
}

fn convert_color_ramp(ramp: &ColorRampIr) -> (Vec<ColorRampStop>, RampInterp) {
    let interp = match ramp.interpolation.as_str() {
        "CONSTANT" => RampInterp::Constant,
        "EASE" | "B_SPLINE" | "CARDINAL" => RampInterp::Ease,
        _ => RampInterp::Linear,
    };
    let stops = ramp
        .stops
        .iter()
        .map(|s| ColorRampStop {
            position: s.position,
            color: [s.color[0], s.color[1], s.color[2]],
            alpha: s.color[3],
        })
        .collect();
    (stops, interp)
}

fn lower_separate_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let src = eval_idx(node, 0, env, ctx, depth);
    let comp = match out_sock_name {
        "Red" | "R" | "X" => 0,
        "Green" | "G" | "Y" => 1,
        _ => 2,
    };
    if let Some(ExprNode::Texture(tex)) = ctx.graph.get(src).cloned() {
        let sw = match comp {
            0 => TextureSwizzle::R,
            1 => TextureSwizzle::G,
            _ => TextureSwizzle::B,
        };
        return ctx
            .graph
            .push(ExprNode::Texture(TextureBinding { swizzle: sw, ..tex }));
    }
    if let Some(ExprNode::Attribute(attr)) = ctx.graph.get(src).cloned() {
        return ctx.graph.push(ExprNode::Attribute(AttributeBinding {
            name: attr.name,
            component: Some(comp),
        }));
    }
    ctx.graph.push(ExprNode::ExtractComponent {
        vec: src,
        index: comp,
    })
}

fn lower_shader_procedural_or_normal_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeTexNoise" => {
            let vector = eval_coord_or_default(node, "Vector", env, ctx, depth + 1);
            let scale = eval_socket_in(node, "Scale", 2, env, ctx, depth + 1);
            let detail = eval_socket_in(node, "Detail", 3, env, ctx, depth + 1);
            let roughness = eval_socket_in(node, "Roughness", 4, env, ctx, depth + 1);
            let lacunarity = eval_socket_in(node, "Lacunarity", 5, env, ctx, depth + 1);
            let color_output = out_sock_name == "Color";
            Some(ctx.graph.push(ExprNode::Noise3d {
                vector,
                scale,
                detail,
                roughness,
                lacunarity,
                color_output,
            }))
        }
        "ShaderNodeTexVoronoi" => {
            Some(lower_voronoi_distance(node, out_sock_name, env, ctx, depth))
        }
        "ShaderNodeTexWave" => {
            let vector = eval_coord_or_default(node, "Vector", env, ctx, depth + 1);
            let scale = eval_socket_in(node, "Scale", 1, env, ctx, depth + 1);
            let distortion = eval_socket_in(node, "Distortion", 2, env, ctx, depth + 1);
            let detail = eval_socket_in(node, "Detail", 3, env, ctx, depth + 1);
            let kind = match node
                .properties
                .get("wave_type")
                .and_then(SocketValue::as_str)
                .unwrap_or("BANDS")
            {
                "RINGS" => WaveKind::Rings,
                _ => WaveKind::Bands,
            };
            let profile = match node
                .properties
                .get("wave_profile")
                .and_then(SocketValue::as_str)
                .unwrap_or("SIN")
            {
                "SAW" => WaveProfile::Saw,
                "TRI" => WaveProfile::Triangle,
                _ => WaveProfile::Sine,
            };
            Some(ctx.graph.push(ExprNode::Wave3d {
                vector,
                scale,
                distortion,
                detail,
                kind,
                profile,
            }))
        }
        _ => lower_shader_gradient_or_checker_node(node, out_sock_name, env, ctx, depth),
    }
}

fn lower_voronoi_distance(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let supports_settings = [
        ("feature", "F1"),
        ("distance", "EUCLIDEAN"),
        ("voronoi_dimensions", "3D"),
    ]
    .into_iter()
    .all(|(key, value)| {
        node.properties
            .get(key)
            .and_then(SocketValue::as_str)
            .is_none_or(|s| s == value)
    });
    let detail = node.inputs.iter().find(|s| s.name == "Detail");
    let fractal = detail.is_some_and(|s| {
        s.default_value.as_ref().is_some_and(|v| v.as_f32() != 0.0)
            || has_shader_driver(env.tree, node, s)
            || env
                .tree
                .links
                .iter()
                .any(|l| l.to_node == node.name && l.to_socket == s.identifier)
    });
    let has_coords = node
        .inputs
        .iter()
        .find(|s| s.name == "Vector")
        .is_some_and(|s| {
            env.tree
                .links
                .iter()
                .any(|l| l.to_node == node.name && l.to_socket == s.identifier)
        });
    if output != "Distance" || !supports_settings || fractal || !has_coords {
        shader_error(
            ctx,
            env.tree,
            node,
            "Voronoi requires 3D Euclidean F1 Distance, zero Detail and an explicit Vector input",
        );
        return ctx.graph.const_f32(0.0);
    }
    let vector = eval_socket_in(node, "Vector", 0, env, ctx, depth + 1);
    let scale = eval_socket_in(node, "Scale", 2, env, ctx, depth + 1);
    let randomness = eval_socket_in(node, "Randomness", 5, env, ctx, depth + 1);
    let distance = ctx.graph.push(ExprNode::Voronoi3dF1 {
        vector,
        scale,
        randomness,
    });
    if node
        .properties
        .get("normalize")
        .is_some_and(SocketValue::as_bool)
    {
        let zero = ctx.graph.const_f32(0.0);
        let one = ctx.graph.const_f32(1.0);
        let r = ctx
            .graph
            .ternary(ScalarTernaryOp::ClampMinMax, randomness, zero, one, false);
        let diameter = ctx.graph.binary(ScalarBinaryOp::Add, one, r, false);
        let half_diagonal = ctx.graph.const_f32(3.0_f32.sqrt() * 0.5);
        let maximum = ctx
            .graph
            .binary(ScalarBinaryOp::Multiply, diameter, half_diagonal, false);
        ctx.graph
            .binary(ScalarBinaryOp::Divide, distance, maximum, false)
    } else {
        distance
    }
}

fn lower_shader_gradient_or_checker_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeTexGradient" => {
            let vector = eval_coord_or_default(node, "Vector", env, ctx, depth + 1);
            let kind = match node
                .properties
                .get("gradient_type")
                .and_then(SocketValue::as_str)
                .unwrap_or("LINEAR")
            {
                "QUADRATIC" => GradientKind::Quadratic,
                "EASING" => GradientKind::Easing,
                "DIAGONAL" => GradientKind::Diagonal,
                "SPHERICAL" => GradientKind::Spherical,
                "QUADRATIC_SPHERE" => GradientKind::QuadraticSphere,
                "RADIAL" => GradientKind::Radial,
                _ => GradientKind::Linear,
            };
            Some(ctx.graph.push(ExprNode::Gradient3d { vector, kind }))
        }
        "ShaderNodeTexChecker" => {
            let vector = eval_coord_or_default(node, "Vector", env, ctx, depth + 1);
            let color1 = eval_socket_in(node, "Color1", 1, env, ctx, depth + 1);
            let color2 = eval_socket_in(node, "Color2", 2, env, ctx, depth + 1);
            let scale = eval_socket_in(node, "Scale", 3, env, ctx, depth + 1);
            let c = ctx.graph.push(ExprNode::Checker3d {
                vector,
                color1,
                color2,
                scale,
            });
            if out_sock_name == "Fac" {
                let z = ctx.graph.const_f32(0.0);
                let o = ctx.graph.const_f32(1.0);
                Some(ctx.graph.push(ExprNode::Checker3d {
                    vector,
                    color1: o,
                    color2: z,
                    scale,
                }))
            } else {
                Some(c)
            }
        }
        _ => lower_shader_normal_or_ao_node(node, out_sock_name, env, ctx, depth),
    }
}

fn lower_shader_normal_or_ao_node(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeNormalMap" => {
            let space = node
                .properties
                .get("space")
                .and_then(SocketValue::as_str)
                .unwrap_or("TANGENT");
            let uv = node
                .properties
                .get("uv_map")
                .and_then(SocketValue::as_str)
                .unwrap_or("");
            if space != "TANGENT" || !uv.is_empty() {
                shader_error(
                    ctx,
                    env.tree,
                    node,
                    "Normal Map supports tangent space on the active UV map",
                );
            }
            let color = eval_socket_in(node, "Color", 1, env, ctx, depth + 1);
            let strength = eval_socket_in(node, "Strength", 0, env, ctx, depth + 1);
            Some(
                ctx.graph
                    .push(ExprNode::TangentNormalMap { color, strength }),
            )
        }
        "ShaderNodeBump" => {
            let strength = eval_socket_in(node, "Strength", 0, env, ctx, depth + 1);
            let distance = eval_socket_in(node, "Distance", 1, env, ctx, depth + 1);
            let height = eval_socket_in(node, "Height", 2, env, ctx, depth + 1);
            let base_normal = if node
                .inputs
                .iter()
                .find(|s| s.name == "Normal")
                .is_some_and(|s| {
                    env.tree
                        .links
                        .iter()
                        .any(|l| l.to_node == node.name && l.to_socket == s.identifier)
                }) {
                eval_socket_in(node, "Normal", 3, env, ctx, depth + 1)
            } else {
                ctx.graph
                    .push(ExprNode::Geometry(GeometryInput::WorldNormal))
            };
            let invert = node
                .properties
                .get("invert")
                .is_some_and(SocketValue::as_bool);
            Some(ctx.graph.push(ExprNode::BumpNormal {
                base_normal,
                height,
                strength,
                distance,
                invert,
            }))
        }
        "ShaderNodeAmbientOcclusion" => Some(lower_static_ao(node, out_sock_name, env, ctx, depth)),
        _ => None,
    }
}

fn lower_static_ao(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let dist = eval_socket_in(node, "Distance", 1, env, ctx, depth + 1);
    let col = eval_socket_in(node, "Color", 0, env, ctx, depth + 1);
    if !ctx.graph.dependencies(dist).params.is_empty()
        || !ctx.graph.dependencies(col).params.is_empty()
    {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: "dynamic ShaderNodeAmbientOcclusion cannot execute in real-time PBR; use static parameters so AO can be baked".to_string(),
        });
        return ctx.graph.const_f32(1.0);
    }
    if !node
        .properties
        .get("bbn_baked_ao")
        .is_some_and(SocketValue::as_bool)
    {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message:
                "AO requires an exported object-local bake for this material on every target mesh"
                    .into(),
        });
        return ctx.graph.const_f32(1.0);
    }
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::StaticBakeInfo,
        tree: env.tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message: "using exported object-local ambient occlusion from prototype corners".to_string(),
    });
    let ao = ctx
        .graph
        .push(ExprNode::Geometry(GeometryInput::BakedAmbientOcclusion));
    if out_sock_name == "Color" {
        ctx.graph.push(ExprNode::VecScale {
            vec: col,
            scale: ao,
        })
    } else {
        ao
    }
}

fn eval_coord_or_default(
    node: &GraphNodeIr,
    sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(s) = node.inputs.iter().find(|s| s.name == sock_name)
        && env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == s.identifier)
    {
        eval_socket_by_ident(node, &s.identifier, 0, env, ctx, depth)
    } else {
        ctx.graph
            .push(ExprNode::Geometry(GeometryInput::ObjectPosition))
    }
}

fn eval_idx(
    node: &GraphNodeIr,
    idx: usize,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(s) = node.inputs.get(idx) {
        eval_socket_by_ident(node, &s.identifier, idx, env, ctx, depth)
    } else {
        ctx.graph.const_f32(0.0)
    }
}

fn lower_shader_math_op(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let op_str = node
        .properties
        .get("operation")
        .and_then(SocketValue::as_str)
        .unwrap_or("ADD");
    let clamp = node
        .properties
        .get("use_clamp")
        .is_some_and(SocketValue::as_bool);
    let a = eval_idx(node, 0, env, ctx, depth);
    let b = eval_idx(node, 1, env, ctx, depth);
    let c = eval_idx(node, 2, env, ctx, depth);

    let Some(bop) = BlenderMathOp::from_blender_str(op_str) else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!("unsupported ShaderNodeMath operation `{op_str}`"),
        });
        return ctx.graph.const_f32(0.0);
    };

    match bop {
        BlenderMathOp::Add => ctx.graph.binary(ScalarBinaryOp::Add, a, b, clamp),
        BlenderMathOp::Subtract => ctx.graph.binary(ScalarBinaryOp::Subtract, a, b, clamp),
        BlenderMathOp::Multiply => ctx.graph.binary(ScalarBinaryOp::Multiply, a, b, clamp),
        BlenderMathOp::Divide => ctx.graph.binary(ScalarBinaryOp::Divide, a, b, clamp),
        BlenderMathOp::Power => ctx.graph.binary(ScalarBinaryOp::Power, a, b, clamp),
        BlenderMathOp::Logarithm => ctx.graph.binary(ScalarBinaryOp::Logarithm, a, b, clamp),
        BlenderMathOp::Minimum => ctx.graph.binary(ScalarBinaryOp::Minimum, a, b, clamp),
        BlenderMathOp::Maximum => ctx.graph.binary(ScalarBinaryOp::Maximum, a, b, clamp),
        BlenderMathOp::Modulo => ctx.graph.binary(ScalarBinaryOp::Modulo, a, b, clamp),
        BlenderMathOp::FlooredModulo => {
            ctx.graph.binary(ScalarBinaryOp::FlooredModulo, a, b, clamp)
        }
        BlenderMathOp::Snap => ctx.graph.binary(ScalarBinaryOp::Snap, a, b, clamp),
        BlenderMathOp::PingPong => ctx.graph.binary(ScalarBinaryOp::PingPong, a, b, clamp),
        BlenderMathOp::Arctan2 => ctx.graph.binary(ScalarBinaryOp::Atan2, a, b, clamp),
        BlenderMathOp::GreaterThan => ctx.graph.binary(ScalarBinaryOp::GreaterThan, a, b, clamp),
        BlenderMathOp::LessThan => ctx.graph.binary(ScalarBinaryOp::LessThan, a, b, clamp),
        BlenderMathOp::MultiplyAdd => {
            ctx.graph
                .ternary(ScalarTernaryOp::MultiplyAdd, a, b, c, clamp)
        }
        BlenderMathOp::Compare => ctx.graph.ternary(ScalarTernaryOp::Compare, a, b, c, clamp),
        BlenderMathOp::SmoothMin => ctx
            .graph
            .ternary(ScalarTernaryOp::SmoothMin, a, b, c, clamp),
        BlenderMathOp::SmoothMax => ctx
            .graph
            .ternary(ScalarTernaryOp::SmoothMax, a, b, c, clamp),
        BlenderMathOp::Wrap => ctx.graph.ternary(ScalarTernaryOp::Wrap, a, b, c, clamp),
        BlenderMathOp::Round => ctx.graph.unary(ScalarUnaryOp::Round, a, clamp),
        BlenderMathOp::Floor => ctx.graph.unary(ScalarUnaryOp::Floor, a, clamp),
        BlenderMathOp::Ceil => ctx.graph.unary(ScalarUnaryOp::Ceil, a, clamp),
        BlenderMathOp::Trunc => ctx.graph.unary(ScalarUnaryOp::Trunc, a, clamp),
        BlenderMathOp::Fract => ctx.graph.unary(ScalarUnaryOp::Fract, a, clamp),
        BlenderMathOp::Sqrt => ctx.graph.unary(ScalarUnaryOp::Sqrt, a, clamp),
        BlenderMathOp::InverseSqrt => ctx.graph.unary(ScalarUnaryOp::InverseSqrt, a, clamp),
        BlenderMathOp::Absolute => ctx.graph.unary(ScalarUnaryOp::Abs, a, clamp),
        BlenderMathOp::Exponent => ctx.graph.unary(ScalarUnaryOp::Exp, a, clamp),
        BlenderMathOp::Sign => ctx.graph.unary(ScalarUnaryOp::Sign, a, clamp),
        BlenderMathOp::Radians => ctx.graph.unary(ScalarUnaryOp::Radians, a, clamp),
        BlenderMathOp::Degrees => ctx.graph.unary(ScalarUnaryOp::Degrees, a, clamp),
        BlenderMathOp::Sine => ctx.graph.unary(ScalarUnaryOp::Sin, a, clamp),
        BlenderMathOp::Cosine => ctx.graph.unary(ScalarUnaryOp::Cos, a, clamp),
        BlenderMathOp::Tangent => ctx.graph.unary(ScalarUnaryOp::Tan, a, clamp),
        BlenderMathOp::Arcsine => ctx.graph.unary(ScalarUnaryOp::Asin, a, clamp),
        BlenderMathOp::Arccosine => ctx.graph.unary(ScalarUnaryOp::Acos, a, clamp),
        BlenderMathOp::Arctangent => ctx.graph.unary(ScalarUnaryOp::Atan, a, clamp),
        BlenderMathOp::Sinh => ctx.graph.unary(ScalarUnaryOp::Sinh, a, clamp),
        BlenderMathOp::Cosh => ctx.graph.unary(ScalarUnaryOp::Cosh, a, clamp),
        BlenderMathOp::Tanh => ctx.graph.unary(ScalarUnaryOp::Tanh, a, clamp),
    }
}

fn lower_shader_vec_math_op(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let op_str = node
        .properties
        .get("operation")
        .and_then(SocketValue::as_str)
        .unwrap_or("ADD");
    let Some(vop) = BlenderVecMathOp::from_blender_str(op_str) else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!("unsupported ShaderNodeVectorMath operation `{op_str}`"),
        });
        return ctx.graph.const_vec3([0.0; 3]);
    };
    let a = eval_idx(node, 0, env, ctx, depth);
    let b = eval_idx(node, 1, env, ctx, depth);
    let c = eval_idx(node, 2, env, ctx, depth);
    let scale = eval_socket_in(node, "Scale", 3, env, ctx, depth);

    if out_sock_name == "Value" {
        let rop = match vop {
            BlenderVecMathOp::Distance => VecToScalarOp::Distance,
            BlenderVecMathOp::Length => VecToScalarOp::Length,
            _ => VecToScalarOp::Dot,
        };
        return ctx.graph.push(ExprNode::VecToScalar {
            op: rop,
            lhs: a,
            rhs: b,
        });
    }

    if let Some(bop) = match vop {
        BlenderVecMathOp::Add => Some(VecBinaryOp::Add),
        BlenderVecMathOp::Subtract => Some(VecBinaryOp::Subtract),
        BlenderVecMathOp::Multiply => Some(VecBinaryOp::Multiply),
        BlenderVecMathOp::Divide => Some(VecBinaryOp::Divide),
        BlenderVecMathOp::CrossProduct => Some(VecBinaryOp::Cross),
        BlenderVecMathOp::Project => Some(VecBinaryOp::Project),
        BlenderVecMathOp::Reflect => Some(VecBinaryOp::Reflect),
        BlenderVecMathOp::Minimum => Some(VecBinaryOp::Minimum),
        BlenderVecMathOp::Maximum => Some(VecBinaryOp::Maximum),
        BlenderVecMathOp::Snap => Some(VecBinaryOp::Snap),
        BlenderVecMathOp::Modulo | BlenderVecMathOp::Wrap => Some(VecBinaryOp::Modulo),
        _ => None,
    } {
        return ctx.graph.push(ExprNode::VecBinary {
            op: bop,
            lhs: a,
            rhs: b,
        });
    }
    if let Some(uop) = match vop {
        BlenderVecMathOp::Normalize => Some(VecUnaryOp::Normalize),
        BlenderVecMathOp::Floor => Some(VecUnaryOp::Floor),
        BlenderVecMathOp::Ceil => Some(VecUnaryOp::Ceil),
        BlenderVecMathOp::Fraction => Some(VecUnaryOp::Fract),
        BlenderVecMathOp::Absolute => Some(VecUnaryOp::Abs),
        BlenderVecMathOp::Sine => Some(VecUnaryOp::Sin),
        BlenderVecMathOp::Cosine => Some(VecUnaryOp::Cos),
        BlenderVecMathOp::Tangent => Some(VecUnaryOp::Tan),
        _ => None,
    } {
        return ctx.graph.push(ExprNode::VecUnary { op: uop, input: a });
    }
    match vop {
        BlenderVecMathOp::MultiplyAdd => {
            let ab = ctx.graph.push(ExprNode::VecBinary {
                op: VecBinaryOp::Multiply,
                lhs: a,
                rhs: b,
            });
            ctx.graph.push(ExprNode::VecBinary {
                op: VecBinaryOp::Add,
                lhs: ab,
                rhs: c,
            })
        }
        BlenderVecMathOp::Scale => ctx.graph.push(ExprNode::VecScale { vec: a, scale }),
        _ => a,
    }
}

fn lower_mix_node(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let data_type = node
        .properties
        .get("data_type")
        .and_then(SocketValue::as_str)
        .unwrap_or(if node.bl_idname == "ShaderNodeMixRGB" {
            "RGBA"
        } else {
            "FLOAT"
        });
    let blend_str = node
        .properties
        .get("blend_type")
        .and_then(SocketValue::as_str)
        .unwrap_or("MIX");
    let mode = match blend_str {
        "MULTIPLY" => ColorBlendMode::Multiply,
        "ADD" => ColorBlendMode::Add,
        "SCREEN" => ColorBlendMode::Screen,
        "SUBTRACT" => ColorBlendMode::Subtract,
        "OVERLAY" => ColorBlendMode::Overlay,
        "DARKEN" => ColorBlendMode::Darken,
        "LIGHTEN" => ColorBlendMode::Lighten,
        _ => ColorBlendMode::Mix,
    };
    let clamp_result = node
        .properties
        .get("clamp_result")
        .or_else(|| node.properties.get("use_clamp"))
        .is_some_and(SocketValue::as_bool);
    let clamp_factor = node
        .properties
        .get("clamp_factor")
        .is_none_or(SocketValue::as_bool);

    let mut fac = if node.bl_idname == "ShaderNodeMixRGB" {
        eval_socket_in(node, "Fac", 0, env, ctx, depth)
    } else {
        eval_socket_in(node, "Factor", 0, env, ctx, depth)
    };
    if clamp_factor {
        fac = ctx.graph.unary(ScalarUnaryOp::Saturate, fac, false);
    }

    let (a, b) = if node.bl_idname == "ShaderNodeMixRGB" {
        (
            eval_socket_in(node, "Color1", 1, env, ctx, depth),
            eval_socket_in(node, "Color2", 2, env, ctx, depth),
        )
    } else {
        (
            eval_socket_in(node, "A", 1, env, ctx, depth),
            eval_socket_in(node, "B", 2, env, ctx, depth),
        )
    };

    if data_type == "RGBA" || data_type == "VECTOR" {
        ctx.graph.mix_vec3(fac, a, b, mode, clamp_result)
    } else {
        ctx.graph.push(ExprNode::MixScalar {
            factor: fac,
            a,
            b,
            mode,
            clamp_01: clamp_result,
        })
    }
}

fn sanitize_slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

fn bake_static_uv_ports(
    mat_name: &str,
    tree_name: &str,
    surface: &mut OpenPbrSurface,
    graph: &ExprGraph,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> Vec<CompiledBakedTexture> {
    const BAKE_RES: u32 = 256;
    let slug = sanitize_slug(mat_name);
    let mut baked = Vec::new();

    if let Input::Expression(id) = surface.geometry_normal
        && let Some(ExprNode::BumpNormal {
            height,
            strength,
            distance,
            invert,
            base_normal,
        }) = graph.get(id)
        && matches!(
            graph.get(*base_normal),
            Some(ExprNode::Geometry(GeometryInput::WorldNormal))
        )
    {
        let h_deps = graph.dependencies(*height);
        let s_const = match graph.get(*strength) {
            Some(&ExprNode::ConstFloat(v)) => Some(v),
            _ => None,
        };
        let d_const = match graph.get(*distance) {
            Some(&ExprNode::ConstFloat(v)) => Some(v),
            _ => None,
        };
        if h_deps.is_compile_time_bakeable()
            && h_deps.textures.is_empty()
            && h_deps.uses_uv
            && h_deps.node_count >= 2
            && let (Some(sv), Some(dv)) = (s_const, d_const)
        {
            let img =
                bake_uv_height_to_normal_rgba8(graph, *height, sv, dv, *invert, BAKE_RES, BAKE_RES);
            let slot_name = format!("_baked_{slug}_normal");
            let rel_path = format!("textures/{slot_name}.png");
            surface.geometry_normal_space = openpbr_core::NormalSpace::Tangent;
            surface.geometry_normal = Input::Texture(TextureBinding {
                slot_name: slot_name.clone(),
                relative_path: Some(rel_path.clone()),
                encoding: TextureEncoding::TangentNormal,
                wrap: WrapMode::Periodic,
                swizzle: TextureSwizzle::Rgb,
                uv_scale: [1.0, 1.0],
                uv_offset: [0.0, 0.0],
            });
            baked.push(CompiledBakedTexture {
                slot_name,
                relative_path: rel_path,
                is_srgb: false,
                image: img,
            });
            diagnostics.push(CompilerDiagnostic {
                severity: DiagnosticSeverity::StaticBakeInfo,
                tree: tree_name.to_string(),
                node: "Bump".to_string(),
                bl_idname: "ShaderNodeBump".to_string(),
                message: format!(
                    "rasterized static UV procedural bump graph into {BAKE_RES}x{BAKE_RES} tangent-space normal map"
                ),
            });
        }
    }

    maybe_bake_vec3_port(
        &slug,
        tree_name,
        "base_color",
        true,
        &mut surface.base_color,
        graph,
        &mut baked,
        diagnostics,
    );
    maybe_bake_scalar_port(
        &slug,
        tree_name,
        "roughness",
        &mut surface.specular_roughness,
        graph,
        &mut baked,
        diagnostics,
    );
    maybe_bake_scalar_port(
        &slug,
        tree_name,
        "metalness",
        &mut surface.base_metalness,
        graph,
        &mut baked,
        diagnostics,
    );

    baked
}

#[allow(clippy::too_many_arguments)]
fn maybe_bake_vec3_port(
    slug: &str,
    tree_name: &str,
    port_tag: &str,
    is_srgb: bool,
    port: &mut Input<[f32; 3]>,
    graph: &ExprGraph,
    baked: &mut Vec<CompiledBakedTexture>,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) {
    let Input::Expression(id) = *port else {
        return;
    };
    let deps = graph.dependencies(id);
    if !deps.is_compile_time_bakeable()
        || !deps.textures.is_empty()
        || !deps.uses_uv
        || deps.node_count < 2
    {
        return;
    }
    let img = bake_uv_expression_rgba8(graph, id, 256, 256, is_srgb);
    let slot_name = format!("_baked_{slug}_{port_tag}");
    let rel_path = format!("textures/{slot_name}.png");
    *port = Input::Texture(TextureBinding {
        slot_name: slot_name.clone(),
        relative_path: Some(rel_path.clone()),
        encoding: if is_srgb {
            TextureEncoding::Srgb
        } else {
            TextureEncoding::Linear
        },
        wrap: WrapMode::Periodic,
        swizzle: TextureSwizzle::Rgb,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
    });
    baked.push(CompiledBakedTexture {
        slot_name,
        relative_path: rel_path,
        is_srgb,
        image: img,
    });
    diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::StaticBakeInfo,
        tree: tree_name.to_string(),
        node: port_tag.to_string(),
        bl_idname: "OpenPbrPort".to_string(),
        message: format!(
            "rasterized static UV procedural `{port_tag}` graph into 256x256 RGBA8 texture"
        ),
    });
}

fn maybe_bake_scalar_port(
    slug: &str,
    tree_name: &str,
    port_tag: &str,
    port: &mut Input<f32>,
    graph: &ExprGraph,
    baked: &mut Vec<CompiledBakedTexture>,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) {
    let Input::Expression(id) = *port else {
        return;
    };
    let deps = graph.dependencies(id);
    if !deps.is_compile_time_bakeable()
        || !deps.textures.is_empty()
        || !deps.uses_uv
        || deps.node_count < 2
    {
        return;
    }
    let img = bake_uv_expression_rgba8(graph, id, 256, 256, false);
    let slot_name = format!("_baked_{slug}_{port_tag}");
    let rel_path = format!("textures/{slot_name}.png");
    *port = Input::Texture(TextureBinding {
        slot_name: slot_name.clone(),
        relative_path: Some(rel_path.clone()),
        encoding: TextureEncoding::Linear,
        wrap: WrapMode::Periodic,
        swizzle: TextureSwizzle::R,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
    });
    baked.push(CompiledBakedTexture {
        slot_name,
        relative_path: rel_path,
        is_srgb: false,
        image: img,
    });
    diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::StaticBakeInfo,
        tree: tree_name.to_string(),
        node: port_tag.to_string(),
        bl_idname: "OpenPbrPort".to_string(),
        message: format!(
            "rasterized static UV procedural `{port_tag}` graph into 256x256 linear texture"
        ),
    });
}
