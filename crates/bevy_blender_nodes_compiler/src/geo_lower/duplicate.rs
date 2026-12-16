//! Lower both Duplicate Elements outputs to one geometry operation per call.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket,
    eval_geo_socket_in, eval_geo_socket_optional, node_prop_str, parse_domain, sockets,
};

pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let geometry = if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        existing
    } else {
        let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
        let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
        let amount = if let Some(socket) = sockets::input(node, "Amount") {
            eval_geo_socket(node, socket, scope, ctx, depth + 1)
        } else {
            ctx.prog.push(GeoInstr::ConstInt(1))
        };
        // Blender spells the spline domain SPLINE on Duplicate Elements
        // and CURVE on field consumers such as Store Named Attribute.
        let domain = match node_prop_str(node, "domain", "POINT") {
            "SPLINE" => super::AttrDomainIr::Curve,
            other => parse_domain(other),
        };
        let geo = super::collections::editable_input(geo, domain, node, scope, ctx);
        let register = ctx.prog.push(GeoInstr::DuplicateElements {
            geo,
            domain,
            selection,
            amount,
            index_name: None,
        });
        scope.node_primary_geo.insert(node.name.clone(), register);
        register
    };
    if output == "Geometry" {
        return geometry;
    }

    // A NUL prefix cannot collide with a Blender-authored name. The register
    // distinguishes identical node names across nested group invocations.
    let name = format!("\0duplicate_{}", geometry.0);
    if let GeoInstr::DuplicateElements { index_name, .. } =
        &mut ctx.prog.instructions[geometry.0 as usize]
    {
        *index_name = Some(name.clone());
    }
    ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name,
        domain: None,
        ty: AttrStorageType::Int,
    })
}
