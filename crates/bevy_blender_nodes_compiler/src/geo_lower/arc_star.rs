//! Lower Blender Arc and Star with the same socket identifiers as the exporter.

use super::{
    ArcDefinition, ArcMeasurement, AttrDomainIr, AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg,
    GraphNodeIr, TreeScope, eval_geo_socket_in, node_prop_str, unsupported_operation,
};

pub(super) fn star(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    // Anonymous (`\0`-prefixed), like Blender's anonymous attributes: never visible on the output.
    let key = |id| format!("\0star_outer_{id}");
    let geo = if let Some(&geo) = scope.node_primary_geo.get(&node.name) {
        geo
    } else {
        let points = eval_geo_socket_in(node, "Points", 0, scope, ctx, depth);
        let inner = eval_geo_socket_in(node, "Inner Radius", 1, scope, ctx, depth);
        let outer = eval_geo_socket_in(node, "Outer Radius", 2, scope, ctx, depth);
        let twist = eval_geo_socket_in(node, "Twist", 3, scope, ctx, depth);
        let linked = scope
            .tree
            .links
            .iter()
            .any(|link| link.from_node == node.name && link.from_socket == "Outer Points");
        let selection = if linked {
            key(ctx.prog.instructions.len() as u32)
        } else {
            String::new()
        };
        let geo = ctx.prog.push(GeoInstr::CurveStar {
            points,
            inner,
            outer,
            twist,
            selection,
        });
        scope.node_primary_geo.insert(node.name.clone(), geo);
        geo
    };
    if output == "Outer Points" {
        ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: key(geo.0),
            domain: Some(AttrDomainIr::Point),
            ty: AttrStorageType::Bool,
        })
    } else {
        geo
    }
}

pub(super) fn arc(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let mut socket = |name, index| eval_geo_socket_in(node, name, index, scope, ctx, depth);
    let resolution = socket("Resolution", 0);
    let definition = match node_prop_str(node, "mode", "RADIUS") {
        "RADIUS" if output == "Curve" => ArcDefinition::Radius(
            socket("Radius", 1),
            socket("Start Angle", 2),
            socket("Sweep Angle", 3),
        ),
        "POINTS" => {
            let points = [socket("Start", 1), socket("Middle", 2), socket("End", 3)];
            if output != "Curve" {
                let output = match output {
                    "Center" => ArcMeasurement::Center,
                    "Normal" => ArcMeasurement::Normal,
                    "Radius" => ArcMeasurement::Radius,
                    _ => return unsupported_operation(output, node, scope, ctx),
                };
                return Some(ctx.prog.push(GeoInstr::ArcMeasure {
                    resolution,
                    points,
                    output,
                }));
            }
            ArcDefinition::Points(points, socket("Offset Angle", 4))
        }
        mode => return unsupported_operation(mode, node, scope, ctx),
    };
    let index = if matches!(definition, ArcDefinition::Radius(..)) {
        4
    } else {
        5
    };
    let connect = socket("Connect Center", index);
    let invert = socket("Invert Arc", index + 1);
    Some(ctx.prog.push(GeoInstr::CurveArc {
        resolution,
        definition,
        connect,
        invert,
    }))
}
