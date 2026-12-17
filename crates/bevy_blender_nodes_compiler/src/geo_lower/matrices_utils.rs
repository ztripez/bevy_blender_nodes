//! Lowering and operand queries for Track 5 geometry nodes:
//! 4x4 matrices, rotations, hashing, inputs, procedural/image textures, strings, and scene info.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, MatrixSvdOut, SeparateTransformOut, TreeScope,
    eval_geo_socket_in, node_prop_str, unsupported_operation,
};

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
        .or_else(|| {
            let _ = node_prop_str;
            None
        })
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
        _ => Vec::new(),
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
            Some(
                ctx.prog
                    .push(GeoInstr::SeparateMatrix { matrix, col, row }),
            )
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
            Some(ctx.prog.push(GeoInstr::TransformPoint { vector, transform }))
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
