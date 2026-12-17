//! Lowering for Tier 1, Tier 2, and Tier 3 Blender Geometry Nodes curve operations.

use super::{
    AttrDomainIr, AttrStorageType, CurveResampleMode, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr,
    SampleCurveOutput, SocketValue, TreeScope, eval_geo_socket_in, eval_geo_socket_optional,
    node_prop_str, unsupported_operation,
};
use crate::sockets;
use bevy_blender_nodes_core::{CurveType, FillMode, FillRule, FilletMode, QuadMode};

fn menu_socket_or_prop<'a>(
    node: &'a GraphNodeIr,
    socket_name: &str,
    prop_name: &str,
    default: &'a str,
) -> &'a str {
    sockets::input(node, socket_name)
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .unwrap_or_else(|| node_prop_str(node, prop_name, default))
}

fn parse_sample_curve_type(node: &GraphNodeIr) -> AttrStorageType {
    if let Some(dt) = node
        .properties
        .get("data_type")
        .and_then(SocketValue::as_str)
    {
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
        "GeometryNodeCurveToPoints" => {
            Some(lower_curve_to_points(node, out_name, scope, ctx, depth))
        }
        "GeometryNodeCurveSplineType" => Some(lower_spline_type(node, scope, ctx, depth)),
        "GeometryNodeSubdivideCurve" => Some(lower_subdivide_curve(node, scope, ctx, depth)),
        "GeometryNodeFilletCurve" => Some(lower_fillet_curve(node, scope, ctx, depth)),
        "GeometryNodeFillCurve" => Some(lower_fill_curve(node, scope, ctx, depth)),
        "GeometryNodePointsToCurves" => Some(lower_points_to_curves(node, scope, ctx, depth)),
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
            let count =
                if mode == CurveResampleMode::Count && sockets::input(node, "Count").is_some() {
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

fn lower_spline_type(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let spline_type = CurveType::from_blender_str(node_prop_str(node, "spline_type", "POLY"));
    ctx.prog.push(GeoInstr::SetSplineType {
        curves,
        selection,
        spline_type,
    })
}

fn lower_subdivide_curve(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
    let cuts = if sockets::input(node, "Cuts").is_some() {
        eval_geo_socket_in(node, "Cuts", 1, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstInt(1))
    };
    ctx.prog.push(GeoInstr::SubdivideCurve { curves, cuts })
}

fn lower_fillet_curve(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
    let radius = if sockets::input(node, "Radius").is_some() {
        eval_geo_socket_in(node, "Radius", 1, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(0.25))
    };
    let limit_radius = if sockets::input(node, "Limit Radius").is_some() {
        eval_geo_socket_in(node, "Limit Radius", 2, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstBool(false))
    };
    let mode_s = menu_socket_or_prop(node, "Mode", "mode", "BEZIER");
    let mode = if mode_s.eq_ignore_ascii_case("POLY") {
        FilletMode::Poly
    } else {
        FilletMode::Bezier
    };
    let count = if mode == FilletMode::Poly && sockets::input(node, "Count").is_some() {
        eval_geo_socket_in(node, "Count", 4, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstInt(1))
    };
    ctx.prog.push(GeoInstr::FilletCurve {
        curves,
        mode,
        radius,
        limit_radius,
        count,
    })
}

fn lower_fill_curve(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
    let group_id = if sockets::input(node, "Group ID").is_some() {
        eval_geo_socket_in(node, "Group ID", 1, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstInt(0))
    };
    let mode_s = menu_socket_or_prop(node, "Mode", "mode", "TRIANGLES");
    let mode = if mode_s.eq_ignore_ascii_case("NGONS") || mode_s.eq_ignore_ascii_case("N-gons") {
        FillMode::Ngons
    } else {
        FillMode::Triangles
    };
    let rule_s = menu_socket_or_prop(node, "Fill Rule", "fill_rule", "EVEN_ODD");
    let fill_rule =
        if rule_s.eq_ignore_ascii_case("NON_ZERO") || rule_s.eq_ignore_ascii_case("Non-Zero") {
            FillRule::NonZero
        } else {
            FillRule::EvenOdd
        };
    ctx.prog.push(GeoInstr::FillCurve {
        curves,
        group_id,
        mode,
        fill_rule,
    })
}

fn lower_points_to_curves(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let points = eval_geo_socket_in(node, "Points", 0, scope, ctx, depth + 1);
    let group_id = if sockets::input(node, "Curve Group ID").is_some() {
        eval_geo_socket_in(node, "Curve Group ID", 1, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstInt(0))
    };
    let weight = if sockets::input(node, "Weight").is_some() {
        eval_geo_socket_in(node, "Weight", 2, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    };
    ctx.prog.push(GeoInstr::PointsToCurves {
        points,
        group_id,
        weight,
    })
}
