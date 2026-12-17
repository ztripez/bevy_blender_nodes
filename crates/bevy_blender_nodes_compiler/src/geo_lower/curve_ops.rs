//! Lowering for Tier 1, Tier 2, and Tier 3 Blender Geometry Nodes curve operations.

use super::{
    AttrDomainIr, AttrStorageType, CurveResampleMode, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr,
    SampleCurveOutput, SocketValue, TreeScope, eval_geo_socket_in, eval_geo_socket_optional,
    node_prop_str, unsupported_operation,
};
use crate::sockets;
use bevy_blender_nodes_core::QuadMode;

fn parse_sample_curve_type(node: &GraphNodeIr) -> AttrStorageType {
    if let Some(dt) = node.properties.get("data_type").and_then(SocketValue::as_str) {
        return match dt {
            "INT" => AttrStorageType::Int,
            "BOOLEAN" => AttrStorageType::Bool,
            "FLOAT_VECTOR" | "FLOAT_COLOR" | "BYTE_COLOR" | "RGBA" => AttrStorageType::Vec3,
            _ => AttrStorageType::Float,
        };
    }
    let sock_ty = node
        .outputs
        .iter()
        .find(|s| s.name == "Value" || s.identifier == "Value")
        .map_or("", |s| s.bl_idname.as_str());
    if sock_ty.contains("Int") {
        AttrStorageType::Int
    } else if sock_ty.contains("Bool") {
        AttrStorageType::Bool
    } else if sock_ty.contains("Vector") || sock_ty.contains("Color") {
        AttrStorageType::Vec3
    } else {
        AttrStorageType::Float
    }
}

pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeCurvePrimitiveCircle" => Some(lower_circle(node, out_name, scope, ctx, depth)),
        "GeometryNodeCurvePrimitiveLine" => Some(lower_line(node, scope, ctx, depth)),
        "GeometryNodeCurvePrimitiveQuadrilateral" => lower_quad(node, scope, ctx, depth),
        "GeometryNodeSampleCurve" => Some(lower_sample_curve(node, out_name, scope, ctx, depth)),
        "GeometryNodeCurveToPoints" => Some(lower_curve_to_points(node, out_name, scope, ctx, depth)),
        _ => None,
    }
}

fn lower_circle(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mode = node_prop_str(node, "mode", "RADIUS");
    if mode == "POINTS" {
        let p1 = eval_geo_socket_in(node, "Point 1", 1, scope, ctx, depth + 1);
        let p2 = eval_geo_socket_in(node, "Point 2", 2, scope, ctx, depth + 1);
        let p3 = eval_geo_socket_in(node, "Point 3", 3, scope, ctx, depth + 1);
        if out_name == "Center" {
            return ctx.prog.push(GeoInstr::CurveCircleCenter { p1, p2, p3 });
        }
        let resolution = eval_geo_socket_in(node, "Resolution", 0, scope, ctx, depth + 1);
        return ctx.prog.push(GeoInstr::CurveCirclePoints {
            resolution,
            p1,
            p2,
            p3,
        });
    }
    if out_name == "Center" {
        return ctx.prog.push(GeoInstr::ConstVec3([0.0, 0.0, 0.0]));
    }
    let resolution = eval_geo_socket_in(node, "Resolution", 0, scope, ctx, depth + 1);
    let radius = eval_geo_socket_in(node, "Radius", 4, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::CurveCircle { resolution, radius })
}

fn lower_line(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let start = eval_geo_socket_in(node, "Start", 0, scope, ctx, depth + 1);
    if node_prop_str(node, "mode", "POINTS") == "DIRECTION" {
        let direction = eval_geo_socket_in(node, "Direction", 2, scope, ctx, depth + 1);
        let length = eval_geo_socket_in(node, "Length", 3, scope, ctx, depth + 1);
        return ctx.prog.push(GeoInstr::CurveLineDirection {
            start,
            direction,
            length,
        });
    }
    let end = eval_geo_socket_in(node, "End", 1, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::CurveLine { start, end })
}

fn lower_quad(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let mode_str = node_prop_str(node, "mode", "RECTANGLE");
    if mode_str == "RECTANGLE" {
        let width = eval_geo_socket_in(node, "Width", 0, scope, ctx, depth + 1);
        let height = eval_geo_socket_in(node, "Height", 1, scope, ctx, depth + 1);
        return Some(
            ctx.prog
                .push(GeoInstr::CurveQuadrilateral { width, height }),
        );
    }
    let zero = ctx.prog.push(GeoInstr::ConstFloat(0.0));
    let (mode, a, b, c, d) = match mode_str {
        "PARALLELOGRAM" => (
            QuadMode::Parallelogram,
            eval_geo_socket_in(node, "Width", 0, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Height", 1, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Offset", 4, scope, ctx, depth + 1),
            zero,
        ),
        "TRAPEZOID" => (
            QuadMode::Trapezoid,
            eval_geo_socket_in(node, "Bottom Width", 2, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Top Width", 3, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Offset", 4, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Height", 1, scope, ctx, depth + 1),
        ),
        "KITE" => (
            QuadMode::Kite,
            eval_geo_socket_in(node, "Width", 0, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Bottom Height", 5, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Top Height", 6, scope, ctx, depth + 1),
            zero,
        ),
        "POINTS" => (
            QuadMode::Points,
            eval_geo_socket_in(node, "Point 1", 7, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Point 2", 8, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Point 3", 9, scope, ctx, depth + 1),
            eval_geo_socket_in(node, "Point 4", 10, scope, ctx, depth + 1),
        ),
        other => return unsupported_operation(other, node, scope, ctx),
    };
    Some(
        ctx.prog
            .push(GeoInstr::CurveQuadrilateralMode { mode, a, b, c, d }),
    )
}

fn lower_sample_curve(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let curves = eval_geo_socket_in(node, "Curves", 0, scope, ctx, depth + 1);
    let use_length = node_prop_str(node, "mode", "FACTOR") == "LENGTH";
    let use_all_curves = node
        .properties
        .get("use_all_curves")
        .is_some_and(SocketValue::as_bool);
    let param = if use_length {
        eval_geo_socket_in(node, "Length", 3, scope, ctx, depth + 1)
    } else {
        eval_geo_socket_in(node, "Factor", 2, scope, ctx, depth + 1)
    };
    let curve_index = eval_geo_socket_optional(node, "Curve Index", scope, ctx, depth + 1)
        .unwrap_or_else(|| ctx.prog.push(GeoInstr::ConstInt(0)));
    if out_name == "Value" {
        let value_field = eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1);
        if matches!(
            ctx.prog.instructions[value_field.0 as usize],
            GeoInstr::FieldRadius
        ) {
            return ctx.prog.push(GeoInstr::SampleCurve {
                curves,
                param,
                use_length,
                use_all_curves,
                curve_index,
                output: SampleCurveOutput::Radius,
            });
        }
        let ty = parse_sample_curve_type(node);
        return ctx.prog.push(GeoInstr::SampleCurveValue {
            curves,
            value_field,
            param,
            use_length,
            use_all_curves,
            curve_index,
            ty,
        });
    }
    let output = match out_name {
        "Tangent" => SampleCurveOutput::Tangent,
        "Normal" => SampleCurveOutput::Normal,
        _ => SampleCurveOutput::Position,
    };
    ctx.prog.push(GeoInstr::SampleCurve {
        curves,
        param,
        use_length,
        use_all_curves,
        curve_index,
        output,
    })
}

fn lower_curve_to_points(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let instr = match out_name {
        "Tangent" => GeoInstr::FieldNamedAttribute {
            name: "\0ctp_tangent".to_string(),
            domain: Some(AttrDomainIr::Point),
            ty: AttrStorageType::Vec3,
        },
        "Normal" => GeoInstr::FieldNamedAttribute {
            name: "\0ctp_normal".to_string(),
            domain: Some(AttrDomainIr::Point),
            ty: AttrStorageType::Vec3,
        },
        "Rotation" => GeoInstr::FieldNamedAttribute {
            name: "\0ctp_rotation".to_string(),
            domain: Some(AttrDomainIr::Point),
            ty: AttrStorageType::Vec3,
        },
        _ => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let mode = match node_prop_str(node, "mode", "COUNT") {
                "LENGTH" => CurveResampleMode::Length,
                "EVALUATED" => CurveResampleMode::Evaluated,
                _ => CurveResampleMode::Count,
            };
            let count = if mode == CurveResampleMode::Count && sockets::input(node, "Count").is_some()
            {
                eval_geo_socket_in(node, "Count", 1, scope, ctx, depth + 1)
            } else {
                ctx.prog.push(GeoInstr::ConstInt(10))
            };
            let length =
                if mode == CurveResampleMode::Length && sockets::input(node, "Length").is_some() {
                    eval_geo_socket_in(node, "Length", 2, scope, ctx, depth + 1)
                } else {
                    ctx.prog.push(GeoInstr::ConstFloat(0.1))
                };
            GeoInstr::CurveToPoints {
                curves,
                mode,
                count,
                length,
            }
        }
    };
    ctx.prog.push(instr)
}
