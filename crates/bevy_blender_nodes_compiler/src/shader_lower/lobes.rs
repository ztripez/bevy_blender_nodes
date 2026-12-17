//! Lobe data that needs more than a direct socket-to-port copy.

use super::{LowerCtx, ScopeEnv, assign_openpbr_port, eval_socket};
use bevy_blender_nodes_ir::{CompilerDiagnostic, DiagnosticSeverity, GraphNodeIr, NodeSocketIr};
use openpbr_core::{
    Input, OpenPbrSurface,
    expr::{
        ExprGraph, ExprId, ExprNode, GeometryInput, ScalarBinaryOp, ScalarUnaryOp, VecBinaryOp,
        VecToScalarOp, VecUnaryOp,
    },
};

/// Whether an input is unconnected and left at zero.
pub(super) fn is_zero(socket: &NodeSocketIr, connected: bool) -> bool {
    !connected
        && socket
            .default_value
            .as_ref()
            .is_none_or(|value| value.as_f32() == 0.0)
}

/// Whether a lobe weight is constant zero.
pub(super) fn is_off(weight: &Input<f32>) -> bool {
    matches!(weight, Input::Constant(w) if *w <= 0.0)
}

/// Applies the Principled inputs that derive from other ports.
pub(super) fn finish_principled(
    bsdf: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    surface: &mut OpenPbrSurface,
    depth: usize,
) {
    // Blender tints both subsurface scattering and transmission with `Base Color`.
    if !is_off(&surface.subsurface_weight) {
        surface.subsurface_color = surface.base_color.clone();
    }
    if !is_off(&surface.transmission_weight) {
        surface.transmission_color = surface.base_color.clone();
    }
    let Some(socket) = bsdf
        .inputs
        .iter()
        .find(|s| s.identifier == "Anisotropic Rotation")
    else {
        return;
    };
    let connected = env.driver(bsdf, socket).is_some()
        || env
            .tree
            .links
            .iter()
            .any(|l| l.to_node == bsdf.name && l.to_socket == socket.identifier);
    if !is_zero(socket, connected) {
        let angle = eval_socket(bsdf, socket, env, ctx, depth + 1);
        rotate_tangent(surface, angle, ctx.graph);
    }
}

/// The surface tangent as a world-space expression, falling back to the mesh tangent.
fn tangent_expr(input: &Input<[f32; 3]>, graph: &mut ExprGraph) -> ExprId {
    match input {
        Input::Expression(id) => *id,
        _ => graph.push(ExprNode::Geometry(GeometryInput::WorldTangent)),
    }
}

/// Mixes the tangents of two closures.
pub(super) fn mix_tangent(
    a: &OpenPbrSurface,
    b: &OpenPbrSurface,
    factor: ExprId,
    graph: &mut ExprGraph,
) -> Input<[f32; 3]> {
    if a.geometry_tangent == b.geometry_tangent {
        return a.geometry_tangent.clone();
    }
    let ea = tangent_expr(&a.geometry_tangent, graph);
    let eb = tangent_expr(&b.geometry_tangent, graph);
    let mixed = graph.mix_vec3(
        factor,
        ea,
        eb,
        openpbr_core::expr::ColorBlendMode::Mix,
        true,
    );
    Input::Expression(mixed)
}

/// Rotates `vector` around the unit `axis` by `angle` radians (Rodrigues' formula).
pub(super) fn rotate_around_axis(
    vector: ExprId,
    axis: ExprId,
    angle: ExprId,
    graph: &mut ExprGraph,
) -> ExprId {
    let cos = graph.unary(ScalarUnaryOp::Cos, angle, false);
    let sin = graph.unary(ScalarUnaryOp::Sin, angle, false);
    let one = graph.const_f32(1.0);
    let rest = graph.binary(ScalarBinaryOp::Subtract, one, cos, false);
    let along = graph.push(ExprNode::VecToScalar {
        op: VecToScalarOp::Dot,
        lhs: axis,
        rhs: vector,
    });
    let along_scale = graph.binary(ScalarBinaryOp::Multiply, along, rest, false);
    let turned = graph.push(ExprNode::VecBinary {
        op: VecBinaryOp::Cross,
        lhs: axis,
        rhs: vector,
    });
    let a = graph.push(ExprNode::VecScale {
        vec: vector,
        scale: cos,
    });
    let b = graph.push(ExprNode::VecScale {
        vec: turned,
        scale: sin,
    });
    let c = graph.push(ExprNode::VecScale {
        vec: axis,
        scale: along_scale,
    });
    let ab = graph.push(ExprNode::VecBinary {
        op: VecBinaryOp::Add,
        lhs: a,
        rhs: b,
    });
    graph.push(ExprNode::VecBinary {
        op: VecBinaryOp::Add,
        lhs: ab,
        rhs: c,
    })
}

/// Turns the anisotropy tangent around the normal; Blender's rotation is in full turns.
pub(super) fn rotate_tangent(surface: &mut OpenPbrSurface, turns: ExprId, graph: &mut ExprGraph) {
    let tangent = tangent_expr(&surface.geometry_tangent, graph);
    let normal = if surface.geometry_normal_space == openpbr_core::NormalSpace::BlenderWorld
        && let Input::Expression(id) = surface.geometry_normal
    {
        id
    } else {
        graph.push(ExprNode::Geometry(GeometryInput::WorldNormal))
    };
    let normal = graph.push(ExprNode::VecUnary {
        op: VecUnaryOp::Normalize,
        input: normal,
    });
    let tau = graph.const_f32(std::f32::consts::TAU);
    let angle = graph.binary(ScalarBinaryOp::Multiply, turns, tau, false);
    let rotated = rotate_around_axis(tangent, normal, angle, graph);
    assign_openpbr_port(surface, "geometry_tangent", rotated, graph);
}

fn warn(tree: &str, diagnostics: &mut Vec<CompilerDiagnostic>, message: &str) {
    diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Warning,
        tree: tree.to_owned(),
        node: "Material Output".to_owned(),
        bl_idname: "ShaderNodeOutputMaterial".to_owned(),
        message: message.to_owned(),
    });
}

/// Reports lobe data Bevy's lighting cannot express.
pub(super) fn diagnose_unsupported(
    tree: &str,
    surface: &OpenPbrSurface,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) {
    if !is_off(&surface.subsurface_weight) {
        warn(
            tree,
            diagnostics,
            "Subsurface radius, scale and anisotropy are ignored: Bevy has no scattering \
             distance, so subsurface becomes diffuse transmission and a color blend",
        );
    }
    if !is_off(&surface.specular_roughness_anisotropy)
        && !matches!(surface.geometry_tangent, Input::Expression(_))
    {
        warn(
            tree,
            diagnostics,
            "Anisotropy without a linked Tangent follows the mesh UV tangent; Blender's default \
             tangent is radial around the object Z axis",
        );
    }
    if !is_off(&surface.transmission_weight)
        && matches!(surface.geometry_thin_walled, Input::Constant(false))
    {
        warn(
            tree,
            diagnostics,
            "Solid refraction depth is not exported: set StandardMaterial::thickness on the \
             material to bend transmitted light",
        );
    }
}
