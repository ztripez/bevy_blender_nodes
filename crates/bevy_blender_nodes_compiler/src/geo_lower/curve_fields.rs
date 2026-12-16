//! Curve built-ins and topology fields. The Point Index socket has an implicit
//! Index field even though Blender serializes an integer default of zero.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket_in,
    eval_geo_socket_optional,
};

pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let builtin = |name: &str, ty| GeoInstr::FieldNamedAttribute {
        name: name.to_string(),
        domain: None,
        ty,
    };
    let instr = match node.bl_idname.as_str() {
        "GeometryNodeInputCurveTilt" => builtin("tilt", AttrStorageType::Float),
        "GeometryNodeInputSplineCyclic" => builtin("cyclic", AttrStorageType::Bool),
        "GeometryNodeInputSplineResolution" => builtin("resolution", AttrStorageType::Int),
        "GeometryNodeCurveEndpointSelection" => GeoInstr::CurveEndpointSelection {
            start: eval_geo_socket_in(node, "Start Size", 0, scope, ctx, depth + 1),
            end: eval_geo_socket_in(node, "End Size", 1, scope, ctx, depth + 1),
        },
        "GeometryNodeCurveOfPoint" | "GeometryNodeOffsetPointInCurve" => {
            let point = eval_geo_socket_optional(node, "Point Index", scope, ctx, depth + 1)
                .unwrap_or_else(|| ctx.prog.push(GeoInstr::FieldIndex));
            if node.bl_idname == "GeometryNodeCurveOfPoint" {
                GeoInstr::CurveOfPoint {
                    point,
                    local: output == "Index in Curve",
                }
            } else {
                GeoInstr::OffsetPointInCurve {
                    point,
                    offset: eval_geo_socket_in(node, "Offset", 1, scope, ctx, depth + 1),
                    validity: output == "Is Valid Offset",
                }
            }
        }
        _ => return None,
    };
    Some(ctx.prog.push(instr))
}
