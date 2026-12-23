//! Blender function nodes with type-dependent sockets.

use super::{
    CompareOp, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, IntegerMathOp, SocketValue, TreeScope,
    eval_geo_socket_in, has_incoming_link, node_prop_str, sockets, unsupported_operation,
};
use bevy_blender_nodes_core::math_ops::VectorCompareMode as Mode;

pub(super) fn bits(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let op = match node_prop_str(node, "operation", "AND") {
        "AND" => IntegerMathOp::BitAnd,
        "OR" => IntegerMathOp::BitOr,
        "XOR" => IntegerMathOp::BitXor,
        "NOT" => IntegerMathOp::BitNot,
        "SHIFT" => IntegerMathOp::BitShift,
        "ROTATE" => IntegerMathOp::BitRotate,
        op => return unsupported_operation(op, node, scope, ctx),
    };
    let a = eval_geo_socket_in(node, "A", 0, scope, ctx, depth);
    let c = ctx.prog.push(GeoInstr::ConstInt(0));
    let b = match op {
        IntegerMathOp::BitShift | IntegerMathOp::BitRotate => {
            eval_geo_socket_in(node, "Shift", 1, scope, ctx, depth)
        }
        IntegerMathOp::BitNot => c,
        _ => eval_geo_socket_in(node, "B", 1, scope, ctx, depth),
    };
    Some(ctx.prog.push(GeoInstr::IntegerMath { op, a, b, c }))
}

pub(super) fn compare(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let ty = node_prop_str(node, "data_type", "FLOAT");
    let operation = node_prop_str(node, "operation", "GREATER_THAN");
    let op = match (ty, operation) {
        ("RGBA", "BRIGHTER") => CompareOp::GreaterThan,
        ("RGBA", "DARKER") => CompareOp::LessThan,
        _ => CompareOp::from_blender_str(operation)
            .or_else(|| unsupported_operation(operation, node, scope, ctx))?,
    };
    if ty == "STRING" {
        let read = |id| super::strings::input(scope.tree, node, id);
        let (Ok(a), Ok(b)) = (read("A"), read("B")) else {
            let not_equal = match op {
                CompareOp::Equal => false,
                CompareOp::NotEqual => true,
                _ => return unsupported_operation(operation, node, scope, ctx),
            };
            return Some(super::zones_vol::string_ops::lower_compare(
                node, not_equal, scope, ctx, depth,
            ));
        };
        return Some(ctx.prog.push(GeoInstr::ConstBool(match op {
            CompareOp::Equal => a == b,
            CompareOp::NotEqual => a != b,
            _ => return unsupported_operation(operation, node, scope, ctx),
        })));
    }
    if matches!(
        ty,
        "OBJECT" | "COLLECTION" | "IMAGE" | "MATERIAL" | "FONT" | "SOUND"
    ) {
        let literal = |id| {
            if matches!(ty, "IMAGE" | "MATERIAL") {
                return super::fields_attrs::datablock_name(scope.tree, node, id).ok();
            }
            let socket = sockets::input(node, id)?;
            if has_incoming_link(scope.tree, &node.name, &socket.identifier) {
                return None;
            }
            socket
                .default_value
                .as_ref()
                .and_then(SocketValue::as_str)
                .map(str::to_owned)
        };
        let (Some(a), Some(b)) = (literal("A"), literal("B")) else {
            return unsupported_operation(
                "Compare requires literal string or data-block operands",
                node,
                scope,
                ctx,
            );
        };
        let result = match op {
            CompareOp::Equal => a == b,
            CompareOp::NotEqual => a != b,
            _ => return unsupported_operation(operation, node, scope, ctx),
        };
        return Some(ctx.prog.push(GeoInstr::ConstBool(result)));
    }
    let a = eval_geo_socket_in(node, "A", 0, scope, ctx, depth);
    let b = eval_geo_socket_in(node, "B", 1, scope, ctx, depth);
    if ty == "INT" {
        return Some(ctx.prog.push(GeoInstr::CompareInt { op, a, b }));
    }
    let epsilon = eval_geo_socket_in(node, "Epsilon", 12, scope, ctx, depth);
    if ty == "FLOAT" {
        return Some(ctx.prog.push(GeoInstr::CompareScalar { op, a, b, epsilon }));
    }
    let mode = match ty {
        "RGBA" if matches!(operation, "BRIGHTER" | "DARKER") => Mode::Luminance,
        "RGBA" if matches!(op, CompareOp::Equal | CompareOp::NotEqual) => Mode::Element,
        "VECTOR" => match node_prop_str(node, "mode", "ELEMENT") {
            "ELEMENT" => Mode::Element,
            "LENGTH" => Mode::Length,
            "AVERAGE" => Mode::Average,
            "DOT_PRODUCT" => Mode::DotProduct,
            "DIRECTION" => Mode::Direction,
            other => return unsupported_operation(other, node, scope, ctx),
        },
        other => return unsupported_operation(other, node, scope, ctx),
    };
    let threshold = match mode {
        Mode::DotProduct => eval_geo_socket_in(node, "C", 2, scope, ctx, depth),
        Mode::Direction => eval_geo_socket_in(node, "Angle", 2, scope, ctx, depth),
        _ => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
    };
    Some(ctx.prog.push(GeoInstr::CompareVector {
        op,
        mode,
        a,
        b,
        threshold,
        epsilon,
    }))
}
