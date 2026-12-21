//! Converter and vector nodes composed from expression graph operations.

use super::{LowerCtx, ScopeEnv, cie::CIE_COLOR_MATCH, eval_socket_in, math::Math, shader_error};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::{
    ColorRampStop, ExprId, ExprNode, RampInterp, ScalarBinaryOp, ScalarUnaryOp, VecBinaryOp,
};

mod radial_tiling;

pub(super) fn property<'a>(node: &'a GraphNodeIr, name: &str, default: &'a str) -> &'a str {
    node.properties
        .get(name)
        .and_then(SocketValue::as_str)
        .unwrap_or(default)
}

/// Lowers one output of a converter node, or `None` for nodes handled elsewhere.
pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    let depth = depth + 1;
    Some(match node.bl_idname.as_str() {
        "ShaderNodeSqueeze" => squeeze(node, env, ctx, depth),
        "ShaderNodeNormal" => normal(node, output, env, ctx, depth),
        "ShaderNodeVectorRotate" => vector_rotate(node, env, ctx, depth),
        "ShaderNodeBlackbody" => {
            let temperature = eval_socket_in(node, "Temperature", 0, env, ctx, depth);
            ctx.graph.push(ExprNode::Blackbody { temperature })
        }
        "ShaderNodeWavelength" => wavelength(node, env, ctx, depth),
        "ShaderNodeShaderToRGB" => {
            super::hair_volume::lower_shader_to_rgb(node, output, env, ctx, depth)
        }
        "ShaderNodeRadialTiling" => radial_tiling::lower(node, output, env, ctx, depth),
        _ => return super::inputs::lower(node, output, env, ctx, depth),
    })
}

fn squeeze(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let value = eval_socket_in(node, "Value", 0, env, ctx, depth);
    let width = eval_socket_in(node, "Width", 1, env, ctx, depth);
    let center = eval_socket_in(node, "Center", 2, env, ctx, depth);
    let mut math = Math(ctx.graph);
    let offset = math.sub(center, value);
    let exponent = math.mul(offset, width);
    let power = math.un(ScalarUnaryOp::Exp, exponent);
    let one = math.k(1.0);
    let denominator = math.add(one, power);
    math.div(one, denominator)
}

fn normal(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let stored = node
        .outputs
        .iter()
        .find(|socket| socket.identifier == "Normal")
        .and_then(|socket| socket.default_value.as_ref())
        .map_or([0.0, 0.0, 1.0], SocketValue::as_vec3);
    let input = eval_socket_in(node, "Normal", 0, env, ctx, depth);
    let mut math = Math(ctx.graph);
    let stored = math.0.const_vec3(stored);
    let direction = math.normalize(stored);
    if output == "Dot" {
        let input = math.normalize(input);
        return math.dot(direction, input);
    }
    direction
}

fn vector_rotate(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let mode = property(node, "rotation_type", "AXIS_ANGLE");
    let invert = node
        .properties
        .get("invert")
        .is_some_and(SocketValue::as_bool);
    let sign = if invert { -1.0 } else { 1.0 };
    let vector = eval_socket_in(node, "Vector", 0, env, ctx, depth);
    let center = eval_socket_in(node, "Center", 1, env, ctx, depth);
    if mode == "EULER_XYZ" {
        let rotation = eval_socket_in(node, "Rotation", 4, env, ctx, depth);
        let mut math = Math(ctx.graph);
        let mut local = math.vsub(vector, center);
        // Blender applies X, then Y, then Z; inverting reverses the order.
        let order: [u8; 3] = if invert { [2, 1, 0] } else { [0, 1, 2] };
        for index in order {
            let mut unit = [0.0; 3];
            unit[usize::from(index)] = 1.0;
            let axis = math.0.const_vec3(unit);
            let angle = math.component(rotation, index);
            let signed = math.k(sign);
            let angle = math.mul(angle, signed);
            local = math.rotate(local, axis, angle);
        }
        return math.vadd(local, center);
    }
    let axis = match mode {
        "X_AXIS" => ctx.graph.const_vec3([1.0, 0.0, 0.0]),
        "Y_AXIS" => ctx.graph.const_vec3([0.0, 1.0, 0.0]),
        "Z_AXIS" => ctx.graph.const_vec3([0.0, 0.0, 1.0]),
        _ => eval_socket_in(node, "Axis", 2, env, ctx, depth),
    };
    let angle = eval_socket_in(node, "Angle", 3, env, ctx, depth);
    let mut math = Math(ctx.graph);
    let signed = math.k(sign);
    let angle = math.mul(angle, signed);
    let local = math.vsub(vector, center);
    let unit = math.normalize(axis);
    let turned = math.rotate(local, unit, angle);
    let turned = math.vadd(turned, center);
    // A zero axis leaves the vector unchanged.
    let length = math.length(axis);
    let zero = math.k(0.0);
    let usable = math.bin(ScalarBinaryOp::GreaterThan, length, zero);
    math.0.mix_vec3(
        usable,
        vector,
        turned,
        openpbr_core::expr::ColorBlendMode::Mix,
        false,
    )
}

/// Cycles' CIE XYZ table as linear Rec.709, sampled as a ramp over 380 to 780 nm.
fn wavelength(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let lambda = eval_socket_in(node, "Wavelength", 0, env, ctx, depth);
    let stops = CIE_COLOR_MATCH
        .iter()
        .enumerate()
        .map(|(index, &[x, y, z])| ColorRampStop {
            position: index as f32 / 80.0,
            color: [
                (3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z) / 2.52,
                (-0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z) / 2.52,
                (0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z) / 2.52,
            ],
            alpha: 1.0,
        })
        .collect();
    let mut math = Math(ctx.graph);
    let start = math.k(380.0);
    let span = math.k(400.0);
    let offset = math.sub(lambda, start);
    let factor = math.div(offset, span);
    let ramp = math.0.push(ExprNode::ColorRamp {
        factor,
        stops,
        interp: RampInterp::Linear,
    });
    // Outside the table Cycles returns black.
    let end = math.k(780.0);
    let above = math.bin(ScalarBinaryOp::LessThan, start, lambda);
    let below = math.bin(ScalarBinaryOp::LessThan, lambda, end);
    let inside = math.mul(above, below);
    let visible = math.scale(ramp, inside);
    let black = math.0.const_vec3([0.0; 3]);
    math.vbin(VecBinaryOp::Maximum, visible, black)
}

/// Reports a node input the composition cannot express and returns black.
pub(super) fn reject(
    node: &GraphNodeIr,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    message: &str,
) -> ExprId {
    shader_error(ctx, env.tree, node, message);
    ctx.graph.const_f32(0.0)
}
