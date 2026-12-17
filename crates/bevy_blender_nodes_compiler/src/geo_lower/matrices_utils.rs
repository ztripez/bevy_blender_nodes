//! Lowering and operand queries for Track 5 geometry nodes:
//! 4x4 matrices, rotations, hashing, inputs, procedural/image textures, strings, and scene info.

use super::{
    CompareOp, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, HashDataType, MatrixSvdOut,
    RadialTilingOut, SeparateTransformOut, SocketValue, TreeScope, eval_geo_socket,
    eval_geo_socket_in, has_incoming_link, node_prop_str, parse_switch_value_type, sockets,
    unsupported_operation,
};
use bevy_blender_nodes_core::menu_tag;

const MATRIX_INPUT_SOCKETS: [(&str, usize); 16] = [
    ("Column 1 Row 1", 0),
    ("Column 1 Row 2", 1),
    ("Column 1 Row 3", 2),
    ("Column 1 Row 4", 3),
    ("Column 2 Row 1", 4),
    ("Column 2 Row 2", 5),
    ("Column 2 Row 3", 6),
    ("Column 2 Row 4", 7),
    ("Column 3 Row 1", 8),
    ("Column 3 Row 2", 9),
    ("Column 3 Row 3", 10),
    ("Column 3 Row 4", 11),
    ("Column 4 Row 1", 12),
    ("Column 4 Row 2", 13),
    ("Column 4 Row 3", 14),
    ("Column 4 Row 4", 15),
];

pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    lower_matrix_construct_or_xf(node, out_name, scope, ctx, depth)
        .or_else(|| lower_matrix_linalg(node, out_name, scope, ctx, depth))
        .or_else(|| lower_rotation_util_nodes(node, out_name, scope, ctx, depth))
        .or_else(|| lower_hash_input_shader_nodes(node, out_name, scope, ctx, depth))
}

pub(super) fn operand_regs(instr: &GeoInstr) -> Vec<GeoReg> {
    match instr {
        GeoInstr::CombineMatrix(elems) => elems.to_vec(),
        GeoInstr::SeparateMatrix { matrix, .. }
        | GeoInstr::SeparateTransform {
            transform: matrix, ..
        }
        | GeoInstr::InvertMatrix { matrix, .. }
        | GeoInstr::TransposeMatrix(matrix)
        | GeoInstr::MatrixDeterminant(matrix)
        | GeoInstr::MatrixSvd { matrix, .. } => vec![*matrix],
        GeoInstr::CombineTransform {
            translation,
            rotation,
            scale,
        } => vec![*translation, *rotation, *scale],
        GeoInstr::MatrixMultiply { a, b } => vec![*a, *b],
        GeoInstr::TransformPoint {
            vector: vec,
            transform,
        }
        | GeoInstr::TransformDirection {
            direction: vec,
            transform,
        }
        | GeoInstr::ProjectPoint {
            vector: vec,
            transform,
        } => vec![*vec, *transform],
        GeoInstr::TransformGeometryMatrix { mesh, transform } => vec![*mesh, *transform],
        GeoInstr::AlignEulerToVector {
            rotation,
            factor,
            vector,
            ..
        } => vec![*rotation, *factor, *vector],
        GeoInstr::RotateEuler {
            rotation,
            rotate_by,
            axis,
            angle,
            ..
        } => vec![*rotation, *rotate_by, *axis, *angle],
        GeoInstr::QuaternionToRotation { w, x, y, z } => vec![*w, *x, *y, *z],
        GeoInstr::RotationToQuaternion { rotation, .. }
        | GeoInstr::RotationToAxisAngle { rotation, .. } => vec![*rotation],
        GeoInstr::HashValue {
            value, alpha, seed, ..
        } => {
            let mut v = vec![*value, *seed];
            if let Some(a) = alpha {
                v.push(*a);
            }
            v
        }
        GeoInstr::Blackbody { temperature } => vec![*temperature],
        GeoInstr::RadialTiling {
            vector,
            sides,
            roundness,
            ..
        } => vec![*vector, *sides, *roundness],
        _ => Vec::new(),
    }
}

pub(super) fn lower_dynamic_menu_switch(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    if let Some(item) = node.dynamic_items.iter().find(|i| i.identifier == out_name) {
        let menu_reg = eval_geo_socket_in(node, "Menu", 0, scope, ctx, depth + 1);
        let tag = ctx.prog.push(GeoInstr::ConstInt(menu_tag(&item.name)));
        return Some(ctx.prog.push(GeoInstr::CompareInt {
            op: CompareOp::Equal,
            a: menu_reg,
            b: tag,
        }));
    }
    if out_name != "Output" || node.dynamic_items.is_empty() {
        return None;
    }
    let menu_reg = eval_geo_socket_in(node, "Menu", 0, scope, ctx, depth + 1);
    let dt = node_prop_str(node, "data_type", "FLOAT");
    let first = sockets::input(node, &node.dynamic_items[0].identifier)?;
    let mut acc = eval_geo_socket(node, first, scope, ctx, depth + 1);
    for item in node.dynamic_items.iter().skip(1) {
        let Some(sock) = sockets::input(node, &item.identifier) else {
            continue;
        };
        let branch = eval_geo_socket(node, sock, scope, ctx, depth + 1);
        let tag = ctx.prog.push(GeoInstr::ConstInt(menu_tag(&item.name)));
        let cond = ctx.prog.push(GeoInstr::CompareInt {
            op: CompareOp::Equal,
            a: menu_reg,
            b: tag,
        });
        acc = if dt == "GEOMETRY" {
            ctx.prog.push(GeoInstr::SwitchGeometry {
                cond,
                if_false: acc,
                if_true: branch,
            })
        } else {
            ctx.prog.push(GeoInstr::SwitchValue {
                ty: parse_switch_value_type(dt),
                cond,
                if_false: acc,
                if_true: branch,
            })
        };
    }
    Some(acc)
}

fn lower_rotation_util_nodes(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeAlignEulerToVector" => {
            let axis = match node_prop_str(node, "axis", "X") {
                "X" => 0,
                "Y" => 1,
                _ => 2,
            };
            let pivot = match node_prop_str(node, "pivot_axis", "AUTO") {
                "X" => 1,
                "Y" => 2,
                "Z" => 3,
                _ => 0,
            };
            let rotation = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            let factor = eval_geo_socket_in(node, "Factor", 1, scope, ctx, depth + 1);
            let vector = eval_geo_socket_in(node, "Vector", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::AlignEulerToVector {
                rotation,
                factor,
                vector,
                axis,
                pivot,
            }))
        }
        "FunctionNodeRotateEuler" => {
            let is_axis_angle = node_prop_str(node, "rotation_type", "EULER") == "AXIS_ANGLE";
            let is_local = node_prop_str(node, "space", "OBJECT") == "LOCAL";
            let rotation = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            let (rotate_by, axis, angle) = if is_axis_angle {
                let z = ctx.prog.push(GeoInstr::ConstVec3([0.0; 3]));
                let ax = eval_geo_socket_in(node, "Axis", 1, scope, ctx, depth + 1);
                let ang = eval_geo_socket_in(node, "Angle", 2, scope, ctx, depth + 1);
                (z, ax, ang)
            } else {
                let rb = eval_geo_socket_in(node, "Rotate By", 1, scope, ctx, depth + 1);
                let z = ctx.prog.push(GeoInstr::ConstVec3([0.0, 0.0, 1.0]));
                let ang = ctx.prog.push(GeoInstr::ConstFloat(0.0));
                (rb, z, ang)
            };
            Some(ctx.prog.push(GeoInstr::RotateEuler {
                rotation,
                rotate_by,
                axis,
                angle,
                is_axis_angle,
                is_local,
            }))
        }
        "FunctionNodeQuaternionToRotation" => {
            let w = eval_geo_socket_in(node, "W", 0, scope, ctx, depth + 1);
            let x = eval_geo_socket_in(node, "X", 1, scope, ctx, depth + 1);
            let y = eval_geo_socket_in(node, "Y", 2, scope, ctx, depth + 1);
            let z = eval_geo_socket_in(node, "Z", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::QuaternionToRotation { w, x, y, z }))
        }
        "FunctionNodeRotationToQuaternion" => {
            let rotation = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            let comp = match out_name {
                "W" => 0,
                "X" => 1,
                "Y" => 2,
                "Z" => 3,
                _ => return unsupported_operation(out_name, node, scope, ctx),
            };
            Some(
                ctx.prog
                    .push(GeoInstr::RotationToQuaternion { rotation, comp }),
            )
        }
        "FunctionNodeRotationToAxisAngle" => {
            let rotation = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            let want_angle = match out_name {
                "Axis" => false,
                "Angle" => true,
                _ => return unsupported_operation(out_name, node, scope, ctx),
            };
            Some(ctx.prog.push(GeoInstr::RotationToAxisAngle {
                rotation,
                want_angle,
            }))
        }
        _ => None,
    }
}

fn lower_hash_rgba_alpha(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let val_sock = sockets::input(node, "Value")?;
    if !has_incoming_link(scope.tree, &node.name, &val_sock.identifier) {
        if let Some(SocketValue::Vec4(c)) = val_sock.default_value {
            return Some(ctx.prog.push(GeoInstr::ConstFloat(c[3])));
        }
        return None;
    }
    let link = scope
        .tree
        .links
        .iter()
        .find(|l| l.to_node == node.name && l.to_socket == val_sock.identifier)?;
    let src = scope.tree.nodes.iter().find(|n| n.name == link.from_node)?;
    if src.bl_idname == "FunctionNodeCombineColor" {
        Some(eval_geo_socket_in(src, "Alpha", 3, scope, ctx, depth + 1))
    } else if src.bl_idname == "FunctionNodeInputColor" {
        let a = src
            .properties
            .get("value")
            .and_then(|v| match v {
                SocketValue::Vec4(c) => Some(c[3]),
                _ => None,
            })
            .unwrap_or(1.0);
        Some(ctx.prog.push(GeoInstr::ConstFloat(a)))
    } else {
        None
    }
}

fn lower_hash_input_shader_nodes(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeHashValue" => {
            let data_type = match node_prop_str(node, "data_type", "INT") {
                "FLOAT" => HashDataType::Float,
                "VECTOR" => HashDataType::Vector,
                "RGBA" => HashDataType::Color,
                "ROTATION" => HashDataType::Rotation,
                "MATRIX" => HashDataType::Matrix,
                "STRING" => HashDataType::String,
                _ => HashDataType::Int,
            };
            let seed = eval_geo_socket_in(node, "Seed", 1, scope, ctx, depth + 1);
            let (value, alpha, string_val) = if data_type == HashDataType::String {
                let s = match super::strings::input(scope.tree, node, "Value") {
                    Ok(v) => v,
                    Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
                };
                (ctx.prog.push(GeoInstr::ConstInt(0)), None, Some(s))
            } else {
                let alpha = if data_type == HashDataType::Color {
                    lower_hash_rgba_alpha(node, scope, ctx, depth + 1)
                } else {
                    None
                };
                (
                    eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1),
                    alpha,
                    None,
                )
            };
            Some(ctx.prog.push(GeoInstr::HashValue {
                data_type,
                value,
                alpha,
                string_val,
                seed,
            }))
        }
        "FunctionNodeInputIntVector" => {
            let dims_2 = matches!(
                node.properties.get("vector_dimensions"),
                Some(SocketValue::Int(2))
            ) || node_prop_str(node, "vector_dimensions", "3") == "2D";
            let v = node
                .properties
                .get("vector")
                .or_else(|| node.outputs.first().and_then(|o| o.default_value.as_ref()))
                .map_or([0.0; 3], SocketValue::as_vec3);
            let z = if dims_2 { 0.0 } else { v[2] };
            Some(ctx.prog.push(GeoInstr::ConstVec3([v[0], v[1], z])))
        }
        "FunctionNodeInputMenu" => {
            let val = node
                .properties
                .get("value")
                .and_then(SocketValue::as_str)
                .or_else(|| {
                    node.outputs
                        .first()
                        .and_then(|o| o.default_value.as_ref())
                        .and_then(SocketValue::as_str)
                });
            Some(
                ctx.prog
                    .push(GeoInstr::ConstInt(menu_tag(val.unwrap_or("")))),
            )
        }
        "ShaderNodeBlackbody" => {
            let temperature = eval_geo_socket_in(node, "Temperature", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::Blackbody { temperature }))
        }
        "ShaderNodeRadialTiling" => {
            let normalize = node
                .properties
                .get("normalize")
                .is_some_and(SocketValue::as_bool);
            let vector = eval_geo_socket_in(node, "Vector", 0, scope, ctx, depth + 1);
            let sides = eval_geo_socket_in(node, "Sides", 1, scope, ctx, depth + 1);
            let roundness = eval_geo_socket_in(node, "Roundness", 2, scope, ctx, depth + 1);
            let output = match out_name {
                "Segment Coordinates" => RadialTilingOut::SegmentCoordinates,
                "Segment ID" => RadialTilingOut::SegmentId,
                "Segment Width" => RadialTilingOut::SegmentWidth,
                "Segment Rotation" => RadialTilingOut::SegmentRotation,
                _ => return unsupported_operation(out_name, node, scope, ctx),
            };
            Some(ctx.prog.push(GeoInstr::RadialTiling {
                vector,
                sides,
                roundness,
                normalize,
                output,
            }))
        }
        _ => None,
    }
}

fn lower_matrix_construct_or_xf(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeCombineMatrix" => {
            let mut elems = [GeoReg(0); 16];
            for (dst, (sock_name, idx)) in elems.iter_mut().zip(MATRIX_INPUT_SOCKETS) {
                *dst = eval_geo_socket_in(node, sock_name, idx, scope, ctx, depth + 1);
            }
            Some(ctx.prog.push(GeoInstr::CombineMatrix(elems)))
        }
        "FunctionNodeSeparateMatrix" => {
            let matrix = eval_geo_socket_in(node, "Matrix", 0, scope, ctx, depth + 1);
            let Some((col, row)) = MATRIX_INPUT_SOCKETS
                .iter()
                .position(|(name, _)| *name == out_name)
                .map(|flat| ((flat / 4) as u8, (flat % 4) as u8))
            else {
                return unsupported_operation(out_name, node, scope, ctx);
            };
            Some(ctx.prog.push(GeoInstr::SeparateMatrix { matrix, col, row }))
        }
        "FunctionNodeCombineTransform" => {
            let translation = eval_geo_socket_in(node, "Translation", 0, scope, ctx, depth + 1);
            let rotation = eval_geo_socket_in(node, "Rotation", 1, scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CombineTransform {
                translation,
                rotation,
                scale,
            }))
        }
        "FunctionNodeSeparateTransform" => {
            let transform = eval_geo_socket_in(node, "Transform", 0, scope, ctx, depth + 1);
            let output = match out_name {
                "Translation" => SeparateTransformOut::Translation,
                "Rotation" => SeparateTransformOut::Rotation,
                "Scale" => SeparateTransformOut::Scale,
                _ => return unsupported_operation(out_name, node, scope, ctx),
            };
            Some(
                ctx.prog
                    .push(GeoInstr::SeparateTransform { transform, output }),
            )
        }
        "FunctionNodeTransformPoint" => {
            let vector = eval_geo_socket_in(node, "Vector", 0, scope, ctx, depth + 1);
            let transform = eval_geo_socket_in(node, "Transform", 1, scope, ctx, depth + 1);
            Some(
                ctx.prog
                    .push(GeoInstr::TransformPoint { vector, transform }),
            )
        }
        "FunctionNodeTransformDirection" => {
            let direction = eval_geo_socket_in(node, "Direction", 0, scope, ctx, depth + 1);
            let transform = eval_geo_socket_in(node, "Transform", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::TransformDirection {
                direction,
                transform,
            }))
        }
        "FunctionNodeProjectPoint" => {
            let vector = eval_geo_socket_in(node, "Vector", 0, scope, ctx, depth + 1);
            let transform = eval_geo_socket_in(node, "Transform", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::ProjectPoint { vector, transform }))
        }
        _ => None,
    }
}

fn lower_matrix_linalg(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeMatrixMultiply" => {
            let a = eval_geo_socket_in(node, "Matrix", 0, scope, ctx, depth + 1);
            let b = eval_geo_socket_in(node, "Matrix_001", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MatrixMultiply { a, b }))
        }
        "FunctionNodeInvertMatrix" => {
            let matrix = eval_geo_socket_in(node, "Matrix", 0, scope, ctx, depth + 1);
            let want_invertible = match out_name {
                "Matrix" => false,
                "Invertible" => true,
                _ => return unsupported_operation(out_name, node, scope, ctx),
            };
            Some(ctx.prog.push(GeoInstr::InvertMatrix {
                matrix,
                want_invertible,
            }))
        }
        "FunctionNodeTransposeMatrix" => {
            let matrix = eval_geo_socket_in(node, "Matrix", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::TransposeMatrix(matrix)))
        }
        "FunctionNodeMatrixDeterminant" => {
            let matrix = eval_geo_socket_in(node, "Matrix", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MatrixDeterminant(matrix)))
        }
        "FunctionNodeMatrixSVD" => {
            let matrix = eval_geo_socket_in(node, "Matrix", 0, scope, ctx, depth + 1);
            let output = match out_name {
                "U" => MatrixSvdOut::U,
                "S" => MatrixSvdOut::S,
                "V" => MatrixSvdOut::V,
                _ => return unsupported_operation(out_name, node, scope, ctx),
            };
            Some(ctx.prog.push(GeoInstr::MatrixSvd { matrix, output }))
        }
        _ => None,
    }
}
