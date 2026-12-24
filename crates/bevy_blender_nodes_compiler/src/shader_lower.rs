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

#[path = "shader_lower/bsdf.rs"]
mod bsdf;
mod cie;
mod inputs;
mod lobes;
mod math;
mod nodes;
mod tex;
mod zones;

use crate::sockets::{self, ShaderDriver, ShaderDrivers};
use bevy_blender_nodes_core::{BlenderMathOp, BlenderVecMathOp};
use bevy_blender_nodes_ir::{
    AlphaModeIr, AssetInputIr, ColorRampIr, CompilerDiagnostic, DiagnosticSeverity,
    DirectionalOcclusion, DisplacementMethodIr, DriverBinOp, DriverCmpOp, DriverExprIr, DriverFunc,
    GraphNodeIr, MaterialIr, MaterialTextureSlotIr, NodeSocketIr, RawShaderTreeIr, SocketValue,
};
use openpbr_core::{
    AttributeBinding, BakedRgba8Image, Input, OpenPbrSurface, TextureBinding, TextureEncoding,
    TextureSwizzle, WrapMode,
    cycles::{cycles_principled_socket_to_openpbr, cycles_thin_film_nm_to_openpbr_um},
    expr::{
        ColorBlendMode, ColorRampStop, ColorSpaceMode, CoordinateSpace, ExprGraph, ExprId,
        ExprNode, GeometryInput, GradientKind, RampInterp, ScalarBinaryOp, ScalarTernaryOp,
        ScalarUnaryOp, TexProjectionKind, TransformKind, VecBinaryOp, VecTernaryOp, VecToScalarOp,
        VecUnaryOp,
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
    /// Source expression in [`LoweredBlenderMaterial::expressions`] replaced by this bake.
    pub source_expr: ExprId,
}

/// How the vertex shader displaces the surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplacementSpace {
    /// Offset the world position along the transformed unit normal.
    #[default]
    World,
    /// Offset along the local normal before applying the object's linear transform.
    Object,
    /// `ShaderNodeVectorDisplacement`: add a Z-up world-space offset.
    Vector {
        /// The offset in [`LoweredBlenderMaterial::expressions`].
        offset: ExprId,
    },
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
    /// Additional visibility query for an explicitly non-local, fixed-normal AO node.
    pub directional_ao: Option<DirectionalOcclusion>,
    /// Coordinate space of the material's displacement output.
    pub displacement_space: DisplacementSpace,
    /// Diagnostics emitted during lowering and compile-time baking.
    pub diagnostics: Vec<CompilerDiagnostic>,
}

/// Lowers a [`MaterialIr`] (and any referenced `ShaderNodeGroup`s) into OpenPBR `1.1.2`.
pub fn lower_blender_material(
    mat: &MaterialIr,
    groups: &BTreeMap<String, RawShaderTreeIr>,
) -> LoweredBlenderMaterial {
    lower_material_with_clock(mat, groups, None)
}

pub(crate) fn lower_material_with_clock(
    mat: &MaterialIr,
    groups: &BTreeMap<String, RawShaderTreeIr>,
    clock: Option<&AssetInputIr>,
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
            directional_ao: None,
            displacement_space: DisplacementSpace::World,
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
            directional_ao: None,
            displacement_space: DisplacementSpace::World,
            diagnostics,
        };
    };

    let mut ctx = LowerCtx {
        clock,
        active_groups: std::collections::BTreeSet::new(),
        mat_textures: &mat.textures,
        groups,
        graph: &mut graph,
        directional_ao: None,
        displacement_space: None,
        diagnostics: &mut diagnostics,
    };

    lower_material_output(
        tree,
        out_node,
        mat.displacement_method,
        &mut ctx,
        &mut surface,
    );
    lobes::diagnose_unsupported(&tree.name, &surface, ctx.diagnostics);
    let directional_ao = ctx.directional_ao;
    let displacement_space = ctx.displacement_space.unwrap_or_default();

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
        directional_ao,
        displacement_space,
        diagnostics,
    }
}

struct LowerCtx<'a> {
    clock: Option<&'a AssetInputIr>,
    active_groups: std::collections::BTreeSet<String>,
    mat_textures: &'a [MaterialTextureSlotIr],
    groups: &'a BTreeMap<String, RawShaderTreeIr>,
    graph: &'a mut ExprGraph,
    directional_ao: Option<DirectionalOcclusion>,
    // Set on entry to the final, displacement-only traversal of the graph.
    displacement_space: Option<DisplacementSpace>,
    diagnostics: &'a mut Vec<CompilerDiagnostic>,
}

struct ScopeEnv<'a> {
    tree: &'a RawShaderTreeIr,
    drivers: ShaderDrivers<'a>,
    resolving: std::collections::BTreeSet<(String, String)>,
    group_inputs: BTreeMap<String, ExprId>,
    shader_group_inputs: BTreeMap<String, OpenPbrSurface>,
    menu_inputs: BTreeMap<String, String>,
    memo: BTreeMap<(String, String), ExprId>,
    /// Outputs of zone input nodes while their body is being unrolled or inlined.
    zone_values: BTreeMap<(String, String), zones::ZoneValue>,
}

impl<'a> ScopeEnv<'a> {
    fn new(
        tree: &'a RawShaderTreeIr,
        group_inputs: BTreeMap<String, ExprId>,
        ctx: &mut LowerCtx<'_>,
    ) -> Self {
        sockets::validate(&tree.name, &tree.nodes, &tree.links, ctx.diagnostics);
        Self {
            tree,
            group_inputs,
            shader_group_inputs: BTreeMap::new(),
            menu_inputs: BTreeMap::new(),
            drivers: sockets::shader_drivers(tree, ctx.diagnostics),
            memo: BTreeMap::new(),
            zone_values: BTreeMap::new(),
            resolving: std::collections::BTreeSet::new(),
        }
    }

    fn driver(&self, node: &GraphNodeIr, socket: &NodeSocketIr) -> Option<ShaderDriver<'a>> {
        self.drivers
            .get(&(node.name.as_str(), socket.identifier.as_str()))
            .copied()
    }
}

fn find_node<'a>(tree: &'a RawShaderTreeIr, name: &str) -> Option<&'a GraphNodeIr> {
    tree.nodes.iter().find(|n| n.name == name)
}

fn active_output<'a>(tree: &'a RawShaderTreeIr, kind: &str) -> Option<&'a GraphNodeIr> {
    if kind == "ShaderNodeOutputMaterial" {
        // Match Blender `ntreeShaderOutputNode(ntree, SHD_OUTPUT_CYCLES)`:
        // prefer CYCLES (active, then inactive) over ALL (active, then inactive),
        // falling back to an active EEVEE output only when no CYCLES/ALL exists.
        for (target, require_active) in [
            ("CYCLES", true),
            ("CYCLES", false),
            ("ALL", true),
            ("ALL", false),
            ("EEVEE", true),
        ] {
            let mut candidates = tree.nodes.iter().filter(|n| {
                n.bl_idname == kind
                    && (!require_active
                        || n.properties
                            .get("is_active_output")
                            .is_none_or(SocketValue::as_bool))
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
        return None;
    }
    // Group outputs require a single active node per target engine.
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
    method: Option<DisplacementMethodIr>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
) {
    let mut env = ScopeEnv::new(tree, BTreeMap::new(), ctx);
    let source = |name| {
        let socket = sockets::input(output, name)?;
        tree.links
            .iter()
            .find(|l| l.to_node == output.name && l.to_socket == socket.identifier)
            .and_then(|l| find_node(tree, &l.from_node))
    };
    if source("Surface").is_some() {
        lower_surface(output, "Surface", &mut env, ctx, surface, 0);
    } else {
        // Without a surface closure Cycles and EEVEE shade the object black.
        emission_surface(surface);
        surface.emission_color = Input::Constant([0.; 3]);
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
        let height = lower_material_displacement_socket(disp, &mut env, ctx, surface);
        apply_displacement_method(disp, method, height, tree, ctx, surface);
    }
}

/// Follow closure links separately from numeric expressions. A numeric socket
/// connected to a shader input is an implicit unit-strength emission in Cycles.
fn lower_surface(
    target: &GraphNodeIr,
    socket: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let tree = env.tree;
    let Some(link) = tree
        .links
        .iter()
        .find(|link| link.to_node == target.name && link.to_socket == socket)
    else {
        shader_error(
            ctx,
            tree,
            target,
            format!("missing connected surface at {socket}"),
        );
        return;
    };
    let Some(node) = find_node(tree, &link.from_node) else {
        return;
    };
    let Some(port) = node
        .outputs
        .iter()
        .find(|port| port.identifier == link.from_socket)
    else {
        return;
    };
    if depth > 128 {
        shader_error(ctx, tree, node, "recursive or excessively nested surface");
        return;
    }
    if matches!(
        port.bl_idname.as_str(),
        "NodeSocketColor"
            | "NodeSocketVector"
            | "NodeSocketFloat"
            | "NodeSocketFloatFactor"
            | "NodeSocketBool"
            | "NodeSocketInt"
    ) {
        bsdf::eval_implicit_emission(node, &port.identifier, env, ctx, surface, depth);
        return;
    }
    match node.bl_idname.as_str() {
        "NodeReroute" => lower_surface(node, "Input", env, ctx, surface, depth + 1),
        "NodeGroupInput" => {
            if let Some(bound) = env
                .shader_group_inputs
                .get(&port.identifier)
                .or_else(|| env.shader_group_inputs.get(&port.name))
            {
                let target_name = surface.name.clone();
                *surface = bound.clone();
                surface.name = target_name;
            } else {
                shader_error(
                    ctx,
                    tree,
                    node,
                    format!("unbound shader group input socket {:?}", port.identifier),
                );
            }
        }
        "ShaderNodeGroup" => {
            lower_group_surface(node, port, env, ctx, surface, depth);
        }
        "GeometryNodeMenuSwitch" if port.identifier == "Output" => {
            match resolve_shader_menu_item(node, env) {
                Ok(sel) => {
                    let has_link = tree
                        .links
                        .iter()
                        .any(|l| l.to_node == node.name && l.to_socket == sel.identifier);
                    if has_link {
                        lower_surface(node, &sel.identifier, env, ctx, surface, depth + 1);
                    } else {
                        *surface = bsdf::black_closure_surface(&surface.name);
                    }
                }
                Err(msg) => shader_error(ctx, tree, node, msg),
            }
        }
        kind if zones::is_zone_output(kind)
            || env
                .zone_values
                .contains_key(&(node.name.clone(), port.identifier.clone())) =>
        {
            lower_zone_surface(node, &port.identifier, env, ctx, surface, depth);
        }
        _ => bsdf::lower_bsdf_surface(node, env, ctx, surface, depth),
    }
}

fn lower_zone_surface(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let bound = env
        .zone_values
        .get(&(node.name.clone(), output.to_owned()))
        .cloned();
    let value = match bound {
        Some(value) => value,
        None => zones::evaluate(node, output, env, ctx, depth + 1),
    };
    match value {
        zones::ZoneValue::Surface(found) => {
            let name = std::mem::take(&mut surface.name);
            *surface = *found;
            surface.name = name;
        }
        zones::ZoneValue::Value(_) => {
            shader_error(ctx, env.tree, node, "expected a shader from this output");
        }
    }
}

fn lower_group_surface(
    node: &GraphNodeIr,
    port: &NodeSocketIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    let tree = env.tree;
    let name = node
        .properties
        .get("node_tree")
        .and_then(SocketValue::as_str)
        .unwrap_or_default();
    let Some(group) = ctx.groups.get(name) else {
        shader_error(ctx, tree, node, format!("missing shader group {name:?}"));
        return;
    };
    let Some(out) = active_output(group, "NodeGroupOutput") else {
        shader_error(ctx, tree, node, "expected one active shader group output");
        return;
    };
    if !ctx.active_groups.insert(name.to_owned()) {
        shader_error(ctx, tree, node, format!("recursive shader group {name:?}"));
        return;
    }
    let (sub_inputs, sub_shaders, sub_menus) = collect_group_args(node, env, ctx, depth + 1);
    let mut sub = ScopeEnv::new(group, sub_inputs, ctx);
    sub.shader_group_inputs = sub_shaders;
    sub.menu_inputs = sub_menus;
    lower_surface(out, &port.identifier, &mut sub, ctx, surface, depth + 1);
    ctx.active_groups.remove(name);
}

fn collect_group_args(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> (
    BTreeMap<String, ExprId>,
    BTreeMap<String, OpenPbrSurface>,
    BTreeMap<String, String>,
) {
    let mut inputs = BTreeMap::new();
    let mut shaders = BTreeMap::new();
    let mut menus = BTreeMap::new();
    for s in &node.inputs {
        if s.bl_idname == "NodeSocketShader" {
            let linked = env
                .tree
                .links
                .iter()
                .any(|l| l.to_node == node.name && l.to_socket == s.identifier);
            let mut bound = bsdf::black_closure_surface(&node.name);
            if linked {
                bound = OpenPbrSurface::new(node.name.clone());
                lower_surface(node, &s.identifier, env, ctx, &mut bound, depth + 1);
            }
            shaders.insert(s.identifier.clone(), bound.clone());
            shaders.insert(s.name.clone(), bound);
        } else if s.bl_idname == "NodeSocketMenu" {
            if let Ok(choice) = resolve_menu_label(node, s, env) {
                menus.insert(s.identifier.clone(), choice.clone());
                menus.insert(s.name.clone(), choice);
            }
        } else {
            let val = eval_socket(node, s, env, ctx, depth + 1);
            inputs.insert(s.identifier.clone(), val);
            inputs.entry(s.name.clone()).or_insert(val);
        }
    }
    (inputs, shaders, menus)
}

fn resolve_menu_label(
    start_node: &GraphNodeIr,
    menu_sock: &NodeSocketIr,
    env: &ScopeEnv<'_>,
) -> Result<String, &'static str> {
    let mut name = &start_node.name;
    let mut key = menu_sock.identifier.as_str();
    let mut visited = std::collections::BTreeSet::new();
    loop {
        if !visited.insert(name) {
            return Err("cyclic menu source");
        }
        let Some(link) = env
            .tree
            .links
            .iter()
            .find(|l| &l.to_node == name && l.to_socket == key)
        else {
            if name != &start_node.name {
                return Err("unconnected menu reroute");
            }
            return menu_sock
                .default_value
                .as_ref()
                .and_then(SocketValue::as_str)
                .map(str::to_owned)
                .ok_or("missing menu selection");
        };
        let source = env
            .tree
            .nodes
            .iter()
            .find(|n| n.name == link.from_node)
            .ok_or("missing menu source")?;
        match source.bl_idname.as_str() {
            "FunctionNodeInputMenu" => {
                return source
                    .properties
                    .get("value")
                    .and_then(SocketValue::as_str)
                    .or_else(|| {
                        source
                            .outputs
                            .iter()
                            .find(|s| s.identifier == link.from_socket)?
                            .default_value
                            .as_ref()?
                            .as_str()
                    })
                    .map(str::to_owned)
                    .ok_or("missing FunctionNodeInputMenu value");
            }
            "NodeGroupInput" => {
                if let Some(val) = env.menu_inputs.get(&link.from_socket) {
                    return Ok(val.clone());
                }
                return Err("unbound menu group input");
            }
            "NodeReroute" => {
                name = &source.name;
                key = "Input";
            }
            _ => return Err("Menu Switch requires a constant menu selection"),
        }
    }
}

fn resolve_shader_menu_item<'a>(
    node: &'a GraphNodeIr,
    env: &ScopeEnv<'_>,
) -> Result<&'a NodeSocketIr, &'static str> {
    let menu = node
        .inputs
        .iter()
        .find(|s| s.identifier == "Menu" || s.name == "Menu")
        .ok_or("missing Menu socket")?;
    let choice = resolve_menu_label(node, menu, env)?;
    if let Some(item) = node
        .dynamic_items
        .iter()
        .find(|item| item.name == choice)
        .or_else(|| {
            node.dynamic_items
                .iter()
                .find(|item| item.identifier == choice)
        })
    {
        return node
            .inputs
            .iter()
            .find(|s| s.identifier == item.identifier)
            .ok_or("missing selected menu input");
    }
    node.inputs
        .iter()
        .skip(1)
        .find(|s| s.name == choice || s.identifier == choice)
        .ok_or("Menu Switch requires a valid selected item")
}

fn emission_surface(surface: &mut OpenPbrSurface) {
    surface.base_color = Input::Constant([0.; 3]);
    surface.specular_ior = Input::Constant(1.);
    surface.emission_luminance = Input::Constant(1.);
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

fn shader_warning(
    ctx: &mut LowerCtx<'_>,
    tree: &RawShaderTreeIr,
    node: &GraphNodeIr,
    message: impl Into<String>,
) {
    let message = message.into();
    // One output is often read several times.
    if ctx
        .diagnostics
        .iter()
        .any(|d| d.node == node.name && d.message == message)
    {
        return;
    }
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Warning,
        tree: tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message,
    });
}

fn lower_principled_bsdf(
    bsdf: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    for sock in &bsdf.inputs {
        let linked = env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == bsdf.name && l.to_socket == sock.identifier);
        let driven = env.driver(bsdf, sock).is_some();
        let Some(openpbr_port) = cycles_principled_socket_to_openpbr(&sock.identifier)
            .or_else(|| cycles_principled_socket_to_openpbr(&sock.name))
        else {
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
            } else if sock.identifier == "Specular IOR Level"
                && sock
                    .default_value
                    .as_ref()
                    .is_some_and(|v| (v.as_f32() - 0.5).abs() > 1e-6)
            {
                shader_warning(
                    ctx,
                    env.tree,
                    bsdf,
                    "Specular IOR Level is ignored: reflection follows IOR as if it were 0.5",
                );
            }
            continue;
        };
        // An unconnected normal or tangent means Blender uses the mesh basis.
        if !linked
            && !driven
            && (sock.default_value.is_none()
                || matches!(
                    openpbr_port,
                    "geometry_normal" | "geometry_coat_normal" | "geometry_tangent"
                ))
        {
            continue;
        }
        let expr = eval_socket(bsdf, sock, env, ctx, depth + 1);
        assign_openpbr_port(surface, openpbr_port, expr, ctx.graph);
    }
    lobes::finish_principled(bsdf, env, ctx, surface, depth);

    if let Some(ao_group) = env.tree.nodes.iter().find(|n| {
        n.bl_idname == "ShaderNodeGroup"
            && n.properties.get("node_tree").and_then(SocketValue::as_str)
                == Some("glTF Material Output")
    }) && let Some(occ_sock) = sockets::input(ao_group, "Occlusion")
    {
        let occ = eval_socket(ao_group, occ_sock, env, ctx, depth + 1);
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
        "specular_color" => surface.specular_color = simplify_vec3_input(id, graph),
        "specular_roughness_anisotropy" => {
            surface.specular_roughness_anisotropy = simplify_scalar_input(id, graph);
        }
        // Kept as an expression: a constant `[1, 0, 0]` means "use the mesh tangent".
        "geometry_tangent" => surface.geometry_tangent = Input::Expression(id),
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
        "subsurface_color" => surface.subsurface_color = simplify_vec3_input(id, graph),
        "subsurface_radius" => surface.subsurface_radius = simplify_scalar_input(id, graph),
        "subsurface_radius_scale" => {
            surface.subsurface_radius_scale = simplify_vec3_input(id, graph);
        }
        "subsurface_scatter_anisotropy" => {
            surface.subsurface_scatter_anisotropy = simplify_scalar_input(id, graph);
        }
        "transmission_color" => surface.transmission_color = simplify_vec3_input(id, graph),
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
    if let Some(sock) = sockets::input(node, socket_name).or_else(|| node.inputs.get(fallback_idx))
    {
        eval_socket(node, sock, env, ctx, depth)
    } else {
        ctx.graph.const_f32(0.0)
    }
}

fn eval_socket(
    node: &GraphNodeIr,
    sock: &NodeSocketIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if let Some(link) = env
        .tree
        .links
        .iter()
        .find(|l| l.to_node == node.name && l.to_socket == sock.identifier)
    {
        return eval_node_output(&link.from_node, &link.from_socket, env, ctx, depth + 1);
    }

    match env.driver(node, sock) {
        Some(ShaderDriver::Expression(drv)) => {
            lower_driver_expr_to_shader(&drv.expr, &drv.variables, ctx.graph)
        }
        Some(ShaderDriver::Channels(channels)) => {
            let defaults = sock
                .default_value
                .as_ref()
                .map_or([0.; 3], SocketValue::as_vec3);
            let [x, y, z] = std::array::from_fn(|i| match channels[i] {
                Some(drv) => lower_driver_expr_to_shader(&drv.expr, &drv.variables, ctx.graph),
                None => ctx.graph.const_f32(defaults[i]),
            });
            ctx.graph.push(ExprNode::CombineVec3 { x, y, z })
        }
        Some(ShaderDriver::Parameter(param)) => {
            let default = sock.default_value.as_ref().map_or(0.0, SocketValue::as_f32);
            ctx.graph.param(param.to_owned(), default)
        }
        None => match &sock.default_value {
            Some(def) => socket_value_to_expr(def, &sock.bl_idname, ctx.graph),
            None => ctx.graph.const_f32(0.0),
        },
    }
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
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let memo_key = (node_name.to_string(), out_sock_ident.to_string());
    if let Some(zones::ZoneValue::Value(bound)) = env.zone_values.get(&memo_key) {
        return *bound;
    }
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
    let Some(output) = node.outputs.iter().find(|s| s.identifier == out_sock_ident) else {
        // The socket validation pass already reported the dangling edge.
        return ctx.graph.const_f32(0.0);
    };
    let out_sock_name = output.name.as_str();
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
    } else if let Some(id) =
        lower_shader_math_or_color_node(node, out_sock_ident, out_sock_name, env, ctx, depth)
    {
        id
    } else if let Some(id) =
        lower_shader_procedural_or_normal_node(node, out_sock_ident, out_sock_name, env, ctx, depth)
    {
        id
    } else if let Some(id) = nodes::lower(node, out_sock_ident, env, ctx, depth) {
        id
    } else if zones::is_zone_output(&node.bl_idname) {
        match zones::evaluate(node, out_sock_ident, env, ctx, depth + 1) {
            zones::ZoneValue::Value(id) => id,
            zones::ZoneValue::Surface(_) => {
                shader_error(ctx, env.tree, node, "a shader cannot be used as a value");
                ctx.graph.const_f32(0.0)
            }
        }
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!(
                "unsupported Shader Node `{}` in the supported profile",
                node.bl_idname
            ),
        });
        ctx.graph.const_f32(0.0)
    };

    env.resolving.remove(&memo_key);
    env.memo.insert(memo_key, result);
    result
}

/// Lowers the displacement and returns its height in meters along the normal, for a
/// Displacement node.
fn lower_material_displacement_socket(
    disp: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
) -> Option<ExprId> {
    // Cycles evaluates true displacement before the scene is available for ray
    // queries. A branch shared with the surface must be lowered again in this mode.
    if ctx
        .graph
        .nodes
        .contains(&ExprNode::Geometry(GeometryInput::BakedAmbientOcclusion))
    {
        env.memo.clear();
    }
    if disp.bl_idname == "ShaderNodeVectorDisplacement" {
        let offset = inputs::vector_displacement(disp, env, ctx);
        ctx.displacement_space = Some(DisplacementSpace::Vector { offset });
        None
    } else if disp.bl_idname == "ShaderNodeDisplacement" {
        ctx.displacement_space = Some(
            match disp.properties.get("space").and_then(SocketValue::as_str) {
                Some("OBJECT") => DisplacementSpace::Object,
                _ => DisplacementSpace::World,
            },
        );
        let h = eval_socket_in(disp, "Height", 0, env, ctx, 0);
        let mid = eval_socket_in(disp, "Midlevel", 1, env, ctx, 0);
        let sc = eval_socket_in(disp, "Scale", 2, env, ctx, 0);
        let diff = ctx.graph.binary(ScalarBinaryOp::Subtract, h, mid, false);
        let meters = ctx.graph.binary(ScalarBinaryOp::Multiply, diff, sc, false);
        surface.base_height = simplify_scalar_input(meters, ctx.graph);
        Some(meters)
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: disp.name.clone(),
            bl_idname: disp.bl_idname.clone(),
            message: format!(
                "expected a Displacement node feeding Material Output.Displacement, found `{}`",
                disp.bl_idname
            ),
        });
        None
    }
}

/// The vertex shader moves displaced vertices but keeps their normals.
const KEPT_NORMALS: &str =
    "displaced vertices keep their undisplaced normals, so only the outline shows the displacement";

/// Applies the material's Displacement Method. `Bump Only`, Blender's default, keeps the
/// vertices and bumps the shading normal instead: Cycles' bump from displacement feeds the
/// height along the normal to a Bump with Distance and Strength 1, on every unlinked normal.
fn apply_displacement_method(
    disp: &GraphNodeIr,
    method: Option<DisplacementMethodIr>,
    height: Option<ExprId>,
    tree: &RawShaderTreeIr,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
) {
    let mut warn = |message: &str| {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Warning,
            tree: tree.name.clone(),
            node: disp.name.clone(),
            bl_idname: disp.bl_idname.clone(),
            message: message.to_string(),
        });
    };
    match (method, height) {
        (Some(DisplacementMethodIr::Displacement), _) => warn(KEPT_NORMALS),
        (None, _) => warn(&format!(
            "the export does not record the material's Displacement Method, so the vertices are displaced (re-export to use Blender's setting); {KEPT_NORMALS}"
        )),
        (Some(DisplacementMethodIr::Both), _) => warn(&format!(
            "Displacement and Bump only displaces the vertices, without the bump; {KEPT_NORMALS}"
        )),
        (Some(DisplacementMethodIr::Bump), None) => warn(&format!(
            "Bump Only is not supported for Vector Displacement, so the vertices are displaced; {KEPT_NORMALS}"
        )),
        (Some(DisplacementMethodIr::Bump), Some(height)) => {
            surface.base_height = Input::Constant(0.0);
            ctx.displacement_space = None;
            if !bump_unlinked_normals(height, ctx.graph, surface) {
                warn(
                    "Bump Only does not reach a closure Normal that is linked: only unlinked normals are bumped",
                );
            }
        }
    }
}

/// Bumps each surface normal that no link sets by `height`. Returns whether every normal was.
fn bump_unlinked_normals(
    height: ExprId,
    graph: &mut ExprGraph,
    surface: &mut OpenPbrSurface,
) -> bool {
    let base_normal = graph.push(ExprNode::Geometry(GeometryInput::WorldNormal));
    let one = graph.const_f32(1.0);
    let bumped = graph.push(ExprNode::BumpNormal {
        base_normal,
        height,
        strength: one,
        distance: one,
        invert: false,
    });
    let mut all = true;
    for (normal, space) in [
        (
            &mut surface.geometry_normal,
            &mut surface.geometry_normal_space,
        ),
        (
            &mut surface.geometry_coat_normal,
            &mut surface.geometry_coat_normal_space,
        ),
    ] {
        if *space == openpbr_core::NormalSpace::Tangent
            && *normal == Input::Constant([0.0, 0.0, 1.0])
        {
            *space = openpbr_core::NormalSpace::BlenderWorld;
            *normal = Input::Expression(bumped);
        } else {
            all = false;
        }
    }
    all
}

fn lower_scene_time_node(
    node: &GraphNodeIr,
    out_sock_ident: &str,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    let prop = |name, default| {
        node.properties
            .get(name)
            .map_or(default, SocketValue::as_f32)
    };
    let (name, default) = ctx
        .clock
        .map_or(("Scene Frame", prop("scene_frame", 1.)), |input| {
            (input.name.as_str(), input.default_value.as_f32())
        });
    let frame = ctx.graph.param(name, default);
    let rate = prop("scene_fps", 24.);
    match out_sock_ident {
        "Frame" => frame,
        "Seconds" if rate.is_finite() && rate > 0. => {
            let fps = ctx.graph.const_f32(rate);
            ctx.graph.binary(ScalarBinaryOp::Divide, frame, fps, false)
        }
        _ => {
            shader_error(
                ctx,
                env.tree,
                node,
                "Scene Time requires Frame or Seconds and a positive frame rate",
            );
            frame
        }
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
        "GeometryNodeInputSceneTime" => Some(lower_scene_time_node(node, out_sock_ident, env, ctx)),
        "GeometryNodeMenuSwitch" => match resolve_shader_menu_item(node, env) {
            Ok(s) if out_sock_ident == "Output" => Some(eval_socket(node, s, env, ctx, depth + 1)),
            Ok(s)
                if node
                    .dynamic_items
                    .iter()
                    .any(|i| i.identifier == out_sock_ident)
                    || node
                        .inputs
                        .iter()
                        .skip(1)
                        .any(|i| i.identifier == out_sock_ident) =>
            {
                Some(
                    ctx.graph
                        .const_f32(f32::from(s.identifier == out_sock_ident)),
                )
            }
            item => {
                shader_error(
                    ctx,
                    env.tree,
                    node,
                    item.err().unwrap_or("invalid menu output"),
                );
                Some(ctx.graph.const_f32(0.))
            }
        },
        "NodeGroupInput" => Some(
            env.group_inputs
                .get(out_sock_ident)
                .copied()
                .unwrap_or_else(|| {
                    shader_error(
                        ctx,
                        env.tree,
                        node,
                        format!("unbound shader group input socket {out_sock_ident:?}"),
                    );
                    ctx.graph.const_f32(0.0)
                }),
        ),
        "NodeReroute" => Some(eval_socket_in(node, "Input", 0, env, ctx, depth + 1)),
        "FunctionNodeInputBool" | "FunctionNodeInputInt" => {
            let value = crate::sockets::function_literal(node)?;
            Some(ctx.graph.const_f32(value.as_f32()))
        }
        "FunctionNodeInputVector" => {
            let value = crate::sockets::function_literal(node)?;
            Some(ctx.graph.const_vec3(value.as_vec3()))
        }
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
        "ShaderNodeGroup" => Some(lower_shader_group_value(
            node,
            out_sock_ident,
            env,
            ctx,
            depth,
        )),
        "ShaderNodeTexImage" => Some(lower_tex_image_node(node, out_sock_ident, env, ctx, depth)),
        _ => {
            lower_shader_geometry_or_attr_node(node, out_sock_ident, out_sock_name, env, ctx, depth)
        }
    }
}

fn lower_shader_group_value(
    node: &GraphNodeIr,
    out_sock_ident: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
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
        return ctx.graph.const_f32(0.0);
    };
    let mut sub_inputs = BTreeMap::new();
    let mut sub_menus = BTreeMap::new();
    for sock in &node.inputs {
        if sock.bl_idname == "NodeSocketShader" {
            continue;
        }
        if sock.bl_idname == "NodeSocketMenu" {
            if let Ok(choice) = resolve_menu_label(node, sock, env) {
                sub_menus.insert(sock.identifier.clone(), choice.clone());
                sub_menus.insert(sock.name.clone(), choice);
            }
            continue;
        }
        let val = eval_socket(node, sock, env, ctx, depth + 1);
        sub_inputs.insert(sock.identifier.clone(), val);
    }
    let Some(group_out) = active_output(sub_tree, "NodeGroupOutput") else {
        shader_error(
            ctx,
            env.tree,
            node,
            format!("shader group {group_name:?} requires one active Group Output"),
        );
        return ctx.graph.const_f32(0.0);
    };
    let Some(target) = group_out
        .inputs
        .iter()
        .find(|s| s.identifier == out_sock_ident)
    else {
        shader_error(
            ctx,
            sub_tree,
            group_out,
            format!("missing shader group output socket {out_sock_ident:?}"),
        );
        return ctx.graph.const_f32(0.0);
    };
    let mut sub_env = ScopeEnv::new(sub_tree, sub_inputs, ctx);
    sub_env.menu_inputs = sub_menus;
    if !ctx.active_groups.insert(group_name.to_owned()) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!("recursive shader group {group_name:?}"),
        });
        return ctx.graph.const_f32(0.0);
    }
    let result = eval_socket(group_out, target, &mut sub_env, ctx, depth + 1);
    ctx.active_groups.remove(group_name);
    result
}

/// Outputs of the Attribute node: `Color`/`Vector` read RGB, `Fac` averages it and
/// `Alpha` reads the fourth channel.
fn lower_attribute_output(ctx: &mut LowerCtx<'_>, name: &str, socket: &str) -> ExprId {
    match socket {
        "Alpha" => ctx
            .graph
            .push(ExprNode::Attribute(AttributeBinding::channel(name, 3))),
        "Fac" => {
            let rgb = ctx
                .graph
                .push(ExprNode::Attribute(AttributeBinding::vec3(name)));
            let third = ctx.graph.const_vec3([1.0 / 3.0; 3]);
            ctx.graph.push(ExprNode::VecToScalar {
                op: VecToScalarOp::Dot,
                lhs: rgb,
                rhs: third,
            })
        }
        _ => ctx
            .graph
            .push(ExprNode::Attribute(AttributeBinding::vec3(name))),
    }
}

fn lower_shader_geometry_or_attr_node(
    node: &GraphNodeIr,
    out_sock_ident: &str,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    let sock_key = if out_sock_ident.is_empty() {
        out_sock_name
    } else {
        out_sock_ident
    };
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
            Some(lower_attribute_output(ctx, attr_name, sock_key))
        }
        "ShaderNodeVertexColor" => {
            let layer = node
                .properties
                .get("layer_name")
                .and_then(SocketValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Col");
            let binding = if sock_key == "Alpha" {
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
        "ShaderNodeTexCoord" => Some(inputs::texture_coordinate(node, sock_key, env, ctx)),
        "ShaderNodeNewGeometry" => Some(inputs::geometry(node, sock_key, env, ctx)),
        _ => lower_shader_view_weight_node(node, sock_key, env, ctx, depth),
    }
}

fn lower_shader_view_weight_node(
    node: &GraphNodeIr,
    sock_key: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeFresnel" => {
            let ior = eval_socket_in(node, "IOR", 0, env, ctx, depth + 1);
            Some(ctx.graph.push(ExprNode::Fresnel { ior }))
        }
        "ShaderNodeLayerWeight" => {
            let blend = eval_socket_in(node, "Blend", 0, env, ctx, depth + 1);
            if sock_key == "Fresnel" {
                Some(ctx.graph.push(ExprNode::LayerWeightFresnel { blend }))
            } else {
                Some(ctx.graph.push(ExprNode::LayerWeightFacing { blend }))
            }
        }
        _ => None,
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
    let tex = TextureBinding {
        slot_name,
        relative_path,
        encoding,
        wrap,
        swizzle,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
    };
    let image = ImageSampling::read(node, env, ctx);
    let vector = sockets::input(node, "Vector")
        .filter(|v_sock| {
            env.tree
                .links
                .iter()
                .any(|l| l.to_node == node.name && l.to_socket == v_sock.identifier)
        })
        .map(|v_sock| eval_socket(node, v_sock, env, ctx, depth + 1));
    // The mesh UV, or a constant Point mapping of it without rotation, samples like Bevy's
    // own texture lookup; anything else samples at the computed coordinate.
    let uv_transform = match vector.and_then(|id| ctx.graph.get(id)) {
        None => Some(([1.0, 1.0], [0.0, 0.0])),
        Some(&ExprNode::UvMapping {
            location,
            rotation,
            scale,
            ..
        }) if rotation.iter().all(|angle| angle.abs() <= f32::EPSILON) => {
            Some(([scale[0], scale[1]], [location[0], location[1]]))
        }
        Some(_) => None,
    };
    if let (Some((uv_scale, uv_offset)), ImageProjection::Flat, false) =
        (uv_transform, image.projection, image.closest)
    {
        return ctx.graph.push(ExprNode::Texture(TextureBinding {
            uv_scale,
            uv_offset,
            ..tex
        }));
    }
    let co = vector.unwrap_or_else(|| ctx.graph.push(ExprNode::Geometry(GeometryInput::Uv0)));
    project_image(tex, &image, co, ctx)
}

/// Samples `tex` at the coordinate `co` through the node's projection.
fn project_image(
    tex: TextureBinding,
    image: &ImageSampling,
    co: ExprId,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    let closest = image.closest;
    let uv = match image.projection {
        ImageProjection::Flat => co,
        ImageProjection::Sphere => ctx.graph.push(ExprNode::TexProjection {
            coord: co,
            kind: TexProjectionKind::Sphere,
        }),
        ImageProjection::Tube => ctx.graph.push(ExprNode::TexProjection {
            coord: co,
            kind: TexProjectionKind::Tube,
        }),
        ImageProjection::Box { blend } => {
            // Cycles weights the projections by the shading normal in object space.
            let world = ctx
                .graph
                .push(ExprNode::Geometry(GeometryInput::WorldNormal));
            let normal = ctx.graph.push(ExprNode::SpaceTransform {
                vector: world,
                from: CoordinateSpace::World,
                to: CoordinateSpace::Object,
                kind: TransformKind::Normal,
            });
            return ctx.graph.push(ExprNode::ImageBox {
                tex,
                position: co,
                normal,
                blend,
                closest,
            });
        }
    };
    ctx.graph.push(ExprNode::ImageTexture { tex, uv, closest })
}

/// `ShaderNodeTexImage` projection.
#[derive(Clone, Copy)]
enum ImageProjection {
    Flat,
    Box { blend: f32 },
    Sphere,
    Tube,
}

/// The projection and interpolation of an Image Texture node.
struct ImageSampling {
    projection: ImageProjection,
    closest: bool,
}

impl ImageSampling {
    fn read(node: &GraphNodeIr, env: &ScopeEnv<'_>, ctx: &mut LowerCtx<'_>) -> Self {
        let prop = |name: &str| node.properties.get(name).and_then(SocketValue::as_str);
        let projection = match prop("projection").unwrap_or("FLAT") {
            "BOX" => ImageProjection::Box {
                blend: node
                    .properties
                    .get("projection_blend")
                    .map_or(0.0, SocketValue::as_f32)
                    .clamp(0.0, 1.0),
            },
            "SPHERE" => ImageProjection::Sphere,
            "TUBE" => ImageProjection::Tube,
            _ => ImageProjection::Flat,
        };
        let interpolation = prop("interpolation").unwrap_or("Linear");
        if matches!(interpolation, "Cubic" | "Smart") {
            shader_warning(
                ctx,
                env.tree,
                node,
                format!("Image Texture `{interpolation}` interpolation is sampled as Linear"),
            );
        }
        Self {
            projection,
            closest: interpolation == "Closest",
        }
    }
}

fn lower_shader_math_or_color_node(
    node: &GraphNodeIr,
    out_sock_ident: &str,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    match node.bl_idname.as_str() {
        "ShaderNodeMath" => Some(lower_shader_math_op(node, env, ctx, depth + 1)),
        "ShaderNodeVectorMath" => Some(lower_shader_vec_math_op(
            node,
            out_sock_ident,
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
            let map = match crate::map_range::MapRange::parse(node) {
                Ok(map) => map,
                Err(mode) => {
                    shader_error(
                        ctx,
                        env.tree,
                        node,
                        format!("unsupported Map Range mode {mode}"),
                    );
                    return None;
                }
            };
            let inputs =
                map.inputs(|id, index| eval_socket_in(node, id, index, env, ctx, depth + 1));
            Some(map.material(inputs, ctx.graph))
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
        "ShaderNodeFloatCurve" | "ShaderNodeRGBCurve" | "ShaderNodeVectorCurve" => {
            use crate::curves::CurveBuilder;
            let (fac, input) = match node.bl_idname.as_str() {
                "ShaderNodeFloatCurve" => ("Factor", "Value"),
                "ShaderNodeVectorCurve" => ("Fac", "Vector"),
                _ => ("Fac", "Color"),
            };
            let factor = eval_socket_in(node, fac, 0, env, ctx, depth + 1);
            let value = eval_socket_in(node, input, 1, env, ctx, depth + 1);
            Some(
                ctx.graph
                    .lower_curves(node, factor, value)
                    .unwrap_or_else(|message| {
                        shader_error(ctx, env.tree, node, message);
                        value
                    }),
            )
        }
        _ => lower_shader_color_grade_node(node, out_sock_ident, out_sock_name, env, ctx, depth),
    }
}

fn color_space_mode(node: &GraphNodeIr) -> ColorSpaceMode {
    match node.properties.get("mode").and_then(SocketValue::as_str) {
        Some("HSV") => ColorSpaceMode::Hsv,
        Some("HSL") => ColorSpaceMode::Hsl,
        _ => ColorSpaceMode::Rgb,
    }
}

fn lower_shader_color_grade_node(
    node: &GraphNodeIr,
    out_sock_ident: &str,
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
            Some(ctx.graph.push(ExprNode::MixVec3 {
                factor: fac,
                unclamped_factor: true,
                a: col,
                b: inv,
                mode: ColorBlendMode::Mix,
                clamp_01: false,
            }))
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
            lower_separate_node(node, out_sock_ident, out_sock_name, env, ctx, depth + 1),
        ),
        "ShaderNodeCombineColor" | "ShaderNodeCombineRGB" | "ShaderNodeCombineXYZ" => {
            let x = eval_idx(node, 0, env, ctx, depth + 1);
            let y = eval_idx(node, 1, env, ctx, depth + 1);
            let z = eval_idx(node, 2, env, ctx, depth + 1);
            let mode = if node.bl_idname == "ShaderNodeCombineColor" {
                color_space_mode(node)
            } else {
                ColorSpaceMode::Rgb
            };
            if mode == ColorSpaceMode::Rgb {
                Some(ctx.graph.push(ExprNode::CombineVec3 { x, y, z }))
            } else {
                Some(ctx.graph.push(ExprNode::CombineColor {
                    mode,
                    a: x,
                    b: y,
                    c: z,
                }))
            }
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
    out_sock_ident: &str,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let src = eval_idx(node, 0, env, ctx, depth);
    let key = if out_sock_ident.is_empty() {
        out_sock_name
    } else {
        out_sock_ident
    };
    let comp = match key {
        "Red" | "R" | "X" | "Hue" => 0,
        "Green" | "G" | "Y" | "Saturation" => 1,
        _ => 2,
    };
    let mode = if node.bl_idname == "ShaderNodeSeparateColor" {
        color_space_mode(node)
    } else {
        ColorSpaceMode::Rgb
    };
    if mode != ColorSpaceMode::Rgb {
        return ctx.graph.push(ExprNode::SeparateColor {
            mode,
            color: src,
            channel: comp,
        });
    }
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
    out_sock_ident: &str,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    let sock_key = if out_sock_ident.is_empty() {
        out_sock_name
    } else {
        out_sock_ident
    };
    tex::lower(node, sock_key, env, ctx, depth)
        .or_else(|| lower_shader_gradient_or_checker_node(node, sock_key, env, ctx, depth))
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
            let mut color = eval_socket_in(node, "Color", 1, env, ctx, depth + 1);
            if node
                .properties
                .get("convention")
                .and_then(SocketValue::as_str)
                == Some("DIRECTX")
            {
                // DirectX maps store green inverted: decoding `1 - g` negates the tangent Y.
                let flip = ctx.graph.const_vec3([1.0, -1.0, 1.0]);
                let shift = ctx.graph.const_vec3([0.0, 1.0, 0.0]);
                let flipped = ctx.graph.push(ExprNode::VecBinary {
                    op: VecBinaryOp::Multiply,
                    lhs: color,
                    rhs: flip,
                });
                color = ctx.graph.push(ExprNode::VecBinary {
                    op: VecBinaryOp::Add,
                    lhs: flipped,
                    rhs: shift,
                });
            }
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
            let base_normal = if sockets::input(node, "Normal").is_some_and(|s| {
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

// The exporter bakes self-occlusion on each prototype. A fixed world-space normal
// also lets us sample the same hemisphere against the assembled siblings.
fn directional_ao(
    node: &GraphNodeIr,
    distance: ExprId,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Result<Option<DirectionalOcclusion>, &'static str> {
    let Some(normal) = sockets::input(node, "Normal") else {
        return Ok(None);
    };
    if node
        .properties
        .get("only_local")
        .is_none_or(SocketValue::as_bool)
        || !env
            .tree
            .links
            .iter()
            .any(|link| link.to_node == node.name && link.to_socket == normal.identifier)
    {
        return Ok(None);
    }
    let normal = eval_socket(node, normal, env, ctx, depth + 1);
    if !ctx.graph.dependencies(normal).is_constant()
        || !ctx.graph.dependencies(distance).is_constant()
    {
        return Err("assembled ambient occlusion requires a constant normal and distance");
    }
    let defaults = openpbr_core::SurfaceSampleCtx::default();
    let evaluate = |id| openpbr_core::math::eval_expr_vec3(id, ctx.graph, &defaults);
    let mut direction = evaluate(normal)
        .try_normalize()
        .ok_or("ambient occlusion requires a nonzero normal")?;
    if node
        .properties
        .get("inside")
        .is_some_and(SocketValue::as_bool)
    {
        direction = -direction;
    }
    let distance = evaluate(distance).x;
    let samples = node
        .properties
        .get("samples")
        .map_or(8, SocketValue::as_i32);
    if !distance.is_finite() || distance <= 0.0 || samples <= 0 {
        return Err("ambient occlusion requires a positive distance and sample count");
    }
    Ok(Some(DirectionalOcclusion {
        direction: direction.to_array(),
        distance,
        samples: samples as u32,
    }))
}

fn lower_static_ao(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if ctx.displacement_space.is_some() {
        return if out_sock_name == "Color" {
            eval_socket_in(node, "Color", 0, env, ctx, depth + 1)
        } else {
            ctx.graph.const_f32(1.0)
        };
    }
    let dist = eval_socket_in(node, "Distance", 1, env, ctx, depth + 1);
    let col = eval_socket_in(node, "Color", 0, env, ctx, depth + 1);
    if node
        .properties
        .get("bbn_omitted_ao")
        .is_some_and(SocketValue::as_bool)
    {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Warning,
            tree: env.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: "exported without ambient occlusion: the material renders unoccluded".into(),
        });
        return if out_sock_name == "Color" {
            col
        } else {
            ctx.graph.const_f32(1.0)
        };
    }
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
    let baked = ExprNode::Geometry(GeometryInput::BakedAmbientOcclusion);
    let query = directional_ao(node, dist, env, ctx, depth).and_then(|query| {
        if ctx.directional_ao != query && ctx.graph.nodes.contains(&baked) {
            return Err("a material cannot share one AO bake between different occlusion queries");
        }
        Ok(query)
    });
    let (severity, message) = match query {
        Ok(query) => {
            ctx.directional_ao = query;
            let message = if query.is_some() {
                "using baked prototype AO and approximate visibility against placed siblings"
            } else {
                "using exported object-local ambient occlusion from prototype corners"
            };
            (DiagnosticSeverity::StaticBakeInfo, message)
        }
        Err(message) => (DiagnosticSeverity::Error, message),
    };
    ctx.diagnostics.push(CompilerDiagnostic {
        severity,
        tree: env.tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message: message.to_string(),
    });
    let ao = ctx.graph.push(baked);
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
    if let Some(s) = sockets::input(node, sock_name)
        && env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == s.identifier)
    {
        eval_socket(node, s, env, ctx, depth)
    } else {
        ctx.graph.push(ExprNode::GeneratedPosition)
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
        eval_socket(node, s, env, ctx, depth)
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

/// Shared lowering for material expressions and geometry fields hoisted to the vertex stage.
pub(crate) enum VectorOperation {
    Unary(VecUnaryOp),
    Binary(VecBinaryOp),
    Ternary(VecTernaryOp),
    Scalar(VecToScalarOp),
    MultiplyAdd,
    Scale,
}

impl From<BlenderVecMathOp> for VectorOperation {
    fn from(op: BlenderVecMathOp) -> Self {
        use BlenderVecMathOp as V;
        match op {
            V::Add => Self::Binary(VecBinaryOp::Add),
            V::Subtract => Self::Binary(VecBinaryOp::Subtract),
            V::Multiply => Self::Binary(VecBinaryOp::Multiply),
            V::Divide => Self::Binary(VecBinaryOp::Divide),
            V::Power => Self::Binary(VecBinaryOp::Power),
            V::CrossProduct => Self::Binary(VecBinaryOp::Cross),
            V::Project => Self::Binary(VecBinaryOp::Project),
            V::Reflect => Self::Binary(VecBinaryOp::Reflect),
            V::Minimum => Self::Binary(VecBinaryOp::Minimum),
            V::Maximum => Self::Binary(VecBinaryOp::Maximum),
            V::Snap => Self::Binary(VecBinaryOp::Snap),
            V::Modulo => Self::Binary(VecBinaryOp::Modulo),
            V::Normalize => Self::Unary(VecUnaryOp::Normalize),
            V::Floor => Self::Unary(VecUnaryOp::Floor),
            V::Ceil => Self::Unary(VecUnaryOp::Ceil),
            V::Fraction => Self::Unary(VecUnaryOp::Fract),
            V::Absolute => Self::Unary(VecUnaryOp::Abs),
            V::Sine => Self::Unary(VecUnaryOp::Sin),
            V::Cosine => Self::Unary(VecUnaryOp::Cos),
            V::Tangent => Self::Unary(VecUnaryOp::Tan),
            V::Sign => Self::Unary(VecUnaryOp::Sign),
            V::Round => Self::Unary(VecUnaryOp::Round),
            V::Wrap => Self::Ternary(VecTernaryOp::Wrap),
            V::Refract => Self::Ternary(VecTernaryOp::Refract),
            V::Faceforward => Self::Ternary(VecTernaryOp::Faceforward),
            V::Distance => Self::Scalar(VecToScalarOp::Distance),
            V::Length => Self::Scalar(VecToScalarOp::Length),
            V::DotProduct => Self::Scalar(VecToScalarOp::Dot),
            V::MultiplyAdd => Self::MultiplyAdd,
            V::Scale => Self::Scale,
        }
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

    let operation = VectorOperation::from(vop);
    if matches!(operation, VectorOperation::Scalar(_)) != (out_sock_name == "Value") {
        return ctx.graph.const_vec3([0.0; 3]);
    }
    match operation {
        VectorOperation::Scalar(op) => ctx.graph.push(ExprNode::VecToScalar { op, lhs: a, rhs: b }),
        VectorOperation::Unary(op) => ctx.graph.push(ExprNode::VecUnary { op, input: a }),
        VectorOperation::Binary(op) => ctx.graph.push(ExprNode::VecBinary { op, lhs: a, rhs: b }),
        VectorOperation::Ternary(op) => {
            let c = if op == VecTernaryOp::Refract {
                scale
            } else {
                c
            };
            ctx.graph.push(ExprNode::VecTernary { op, a, b, c })
        }
        VectorOperation::MultiplyAdd => {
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
        VectorOperation::Scale => ctx.graph.push(ExprNode::VecScale { vec: a, scale }),
    }
}

fn lower_mix_node(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    use crate::mix::{Mix, MixKind};
    let mix = match Mix::parse(node) {
        Ok(mix) => mix,
        Err(message) => {
            shader_error(ctx, env.tree, node, message);
            return ctx.graph.const_vec3([0.0; 3]);
        }
    };
    let [factor, first, second] = mix.ports;
    let mut fac = eval_socket_in(node, factor, 0, env, ctx, depth);
    let a = eval_socket_in(node, first, 1, env, ctx, depth);
    let b = eval_socket_in(node, second, 2, env, ctx, depth);
    let clamp_factor = mix.clamp_factor;
    let clamp_result = mix.clamp_result;
    let mode = match mix.kind {
        MixKind::Rotation => {
            shader_error(
                ctx,
                env.tree,
                node,
                "Blender material trees do not support Rotation Mix",
            );
            return ctx.graph.const_vec3([0.0; 3]);
        }
        MixKind::VectorFactor => {
            return ctx.graph.push(ExprNode::VecTernary {
                op: openpbr_core::expr::VecTernaryOp::Mix { clamp_factor },
                a,
                b,
                c: fac,
            });
        }
        MixKind::Color(mode) => mode,
        _ => ColorBlendMode::Mix,
    };
    if clamp_factor {
        fac = ctx.graph.unary(ScalarUnaryOp::Saturate, fac, false);
    }
    if !matches!(mix.kind, MixKind::Float) {
        if clamp_factor {
            ctx.graph.mix_vec3(fac, a, b, mode, clamp_result)
        } else {
            ctx.graph.push(ExprNode::MixVec3 {
                factor: fac,
                a,
                b,
                mode,
                clamp_01: clamp_result,
                unclamped_factor: true,
            })
        }
    } else if !clamp_factor {
        let delta = ctx.graph.binary(ScalarBinaryOp::Subtract, b, a, false);
        let offset = ctx
            .graph
            .binary(ScalarBinaryOp::Multiply, fac, delta, false);
        ctx.graph.binary(ScalarBinaryOp::Add, a, offset, false)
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
                source_expr: id,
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
        source_expr: id,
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
        source_expr: id,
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
