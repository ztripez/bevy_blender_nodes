//! `ShaderNodeRadialTiling` with sharp corners (`radial_tiling_shared.h`).

use super::{LowerCtx, ScopeEnv, reject};
use crate::shader_lower::{eval_socket_in, math::Math};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::{ExprId, ExprNode, ScalarBinaryOp, ScalarUnaryOp};
use std::f32::consts::{PI, TAU};

/// Lowers one Radial Tiling output; rounded corners are rejected.
pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let roundness = eval_socket_in(node, "Roundness", 2, env, ctx, depth);
    if !matches!(ctx.graph.get(roundness), Some(&ExprNode::ConstFloat(r)) if r <= 0.0) {
        return reject(
            node,
            env,
            ctx,
            "Radial Tiling is supported with constant zero Roundness only",
        );
    }
    let vector = eval_socket_in(node, "Vector", 0, env, ctx, depth);
    let sides = eval_socket_in(node, "Sides", 1, env, ctx, depth);
    let normalized = node
        .properties
        .get("normalize")
        .is_some_and(SocketValue::as_bool);
    let mut math = Math(ctx.graph);
    let two = math.k(2.0);
    let sides = math.bin(ScalarBinaryOp::Maximum, sides, two);
    let x = math.component(vector, 0);
    let y = math.component(vector, 1);
    let zero = math.k(0.0);
    let tau = math.k(TAU);
    let below = math.bin(ScalarBinaryOp::LessThan, y, zero);
    let atan = math.bin(ScalarBinaryOp::Atan2, y, x);
    if output == "Segment ID" {
        let turns = math.div(atan, tau);
        let turns = math.add(turns, below);
        let scaled = math.mul(sides, turns);
        return math.un(ScalarUnaryOp::Floor, scaled);
    }
    let wrap = math.mul(below, tau);
    let angle = math.add(atan, wrap);
    let pi = math.k(PI);
    let half = math.div(pi, sides);
    let divider = math.mul(two, half);
    let id = math.div(angle, divider);
    let id = math.un(ScalarUnaryOp::Floor, id);
    let start = math.mul(id, divider);
    let local = math.sub(angle, start);

    // A fractional side count leaves one narrower segment at the end.
    let whole = math.un(ScalarUnaryOp::Floor, sides);
    let used = math.mul(whole, half);
    let last_half = math.sub(pi, used);
    let last_span = math.mul(two, last_half);
    let limit = math.sub(tau, last_span);
    let fraction = math.sub(sides, whole);
    let fractional = math.bin(ScalarBinaryOp::GreaterThan, fraction, zero);
    let one = math.k(1.0);
    let before = math.bin(ScalarBinaryOp::LessThan, angle, limit);
    let past = math.sub(one, before);
    let irregular = math.mul(fractional, past);
    let bisector = math.select(irregular, last_half, half);
    let cos_half = math.un(ScalarUnaryOp::Cos, half);
    let cos_last = math.un(ScalarUnaryOp::Cos, last_half);
    let ratio = math.div(cos_half, cos_last);
    let ratio = math.select(irregular, ratio, one);

    let not_two = math.sub(sides, two);
    let not_two = math.bin(ScalarBinaryOp::GreaterThan, not_two, zero);
    let tangent = math.un(ScalarUnaryOp::Tan, bisector);
    if output == "Segment Width" {
        return math.mul(tangent, not_two);
    }
    if output == "Segment Rotation" {
        return math.add(start, bisector);
    }
    let x = math.k(0.0);
    let squared_x = math.component(vector, 0);
    let squared_x = math.mul(squared_x, squared_x);
    let squared_y = math.mul(y, y);
    let squared = math.add(squared_x, squared_y);
    let radius = math.un(ScalarUnaryOp::Sqrt, squared);
    let offset = math.sub(bisector, local);
    let cosine = math.un(ScalarUnaryOp::Cos, offset);
    let distance = math.mul(radius, cosine);
    let distance = math.mul(ratio, distance);
    let absolute = math.un(ScalarUnaryOp::Abs, offset);
    let slope = math.un(ScalarUnaryOp::Tan, absolute);
    let along = math.mul(distance, slope);
    let negative = math.un(ScalarUnaryOp::Negate, along);
    let first_half = math.bin(ScalarBinaryOp::LessThan, local, bisector);
    let mut along = math.select(first_half, negative, along);
    if normalized {
        let width = math.mul(distance, tangent);
        let scaled = math.div(along, width);
        along = math.select(not_two, scaled, along);
    }
    math.combine(along, distance, x)
}
