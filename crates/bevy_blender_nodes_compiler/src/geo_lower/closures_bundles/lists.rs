//! Lowering for list nodes: `FieldToList`, `ListLength`, `ListGetItem`, `FilterList`, `SortList`,
//! and `ClosureToList`.

use super::{CbInstr, closure_body_scope, default_reg, is_item_socket, push_cb, resolve_closure};
use crate::geo_lower::zones_vol::{self, ZonesVolInstr};
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket, eval_geo_socket_in,
    eval_geo_socket_optional, find_geo_node, node_error, node_prop_str,
};
use bevy_blender_nodes_core::volume::DynType;
use bevy_blender_nodes_ir::NodeSocketIr;
use std::collections::BTreeMap;

/// Maps a Blender `socket_type` enum string (`FLOAT`, `GEOMETRY`, ...) to a [`DynType`].
pub(super) fn dyn_type_from_enum(s: &str) -> DynType {
    match s {
        "INT" => DynType::Int,
        "BOOLEAN" => DynType::Bool,
        "VECTOR" => DynType::Vec3,
        "RGBA" => DynType::Color,
        "ROTATION" => DynType::Rotation,
        "MATRIX" => DynType::Matrix,
        "STRING" => DynType::String,
        "GEOMETRY" => DynType::Geometry,
        "OBJECT" => DynType::Object,
        "COLLECTION" => DynType::Collection,
        "MATERIAL" => DynType::Material,
        "IMAGE" => DynType::Image,
        "MENU" => DynType::Menu,
        "BUNDLE" => DynType::Bundle,
        "CLOSURE" => DynType::Closure,
        _ => DynType::Float,
    }
}

/// Returns `true` when `ty` values flow through per-element field evaluation.
pub(super) const fn is_field_type(ty: &DynType) -> bool {
    matches!(
        ty,
        DynType::Float
            | DynType::Int
            | DynType::Bool
            | DynType::Vec3
            | DynType::Color
            | DynType::Rotation
    )
}

pub(super) fn intercept_list_node(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeFieldToList" => {
            let suffix = out_ident.strip_prefix("List_")?;
            let in_ident = format!("Field_{suffix}");
            let field_sock = node.inputs.iter().find(|s| s.identifier == in_ident)?;
            let count = eval_geo_socket_in(node, "Count", 0, scope, ctx, depth + 1);
            let field = eval_geo_socket(node, field_sock, scope, ctx, depth + 1);
            let ty = zones_vol::dyn_type_from_socket(&field_sock.bl_idname);
            Some(push_cb(ctx, CbInstr::FieldToList { count, field, ty }))
        }
        "GeometryNodeListLength" => {
            let list = eval_geo_socket_in(node, "List", 0, scope, ctx, depth + 1);
            Some(push_cb(ctx, CbInstr::ListLength { list }))
        }
        "GeometryNodeListGetItem" => {
            let ty = dyn_type_from_enum(node_prop_str(node, "socket_type", "FLOAT"));
            let list = eval_geo_socket_in(node, "List", 0, scope, ctx, depth + 1);
            let index = eval_geo_socket_in(node, "Index", 1, scope, ctx, depth + 1);
            let instr = if ty == DynType::Geometry {
                CbInstr::ListGetGeo { list, index }
            } else if is_field_type(&ty) {
                CbInstr::ListGetItem { list, index, ty }
            } else {
                CbInstr::ListGetDyn { list, index }
            };
            Some(push_cb(ctx, instr))
        }
        "GeometryNodeFilterList" => {
            let list = eval_geo_socket_in(node, "List", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            Some(push_cb(
                ctx,
                CbInstr::FilterList {
                    list,
                    selection,
                    inverted: out_ident == "Inverted",
                },
            ))
        }
        "GeometryNodeSortList" => {
            let list = eval_geo_socket_in(node, "List", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let group_id = eval_geo_socket_optional(node, "Group ID", scope, ctx, depth + 1);
            let weight = eval_geo_socket_optional(node, "Sort Weight", scope, ctx, depth + 1);
            Some(push_cb(
                ctx,
                CbInstr::SortList {
                    list,
                    selection,
                    group_id,
                    weight,
                },
            ))
        }
        _ => None,
    }
}

/// Lowers `GeometryNodeClosureToList`: the closure body becomes an inline region re-run per index.
pub(super) fn lower_closure_to_list(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let count = eval_geo_socket_in(node, "Count", 0, scope, ctx, depth + 1);
    let items: Vec<_> = node
        .outputs
        .iter()
        .filter(|s| is_item_socket(s))
        .cloned()
        .collect();
    let out_tys: Vec<DynType> = items
        .iter()
        .map(|s| zones_vol::dyn_type_from_socket(&s.bl_idname))
        .collect();
    let closure_reg = node
        .inputs
        .iter()
        .find(|s| s.identifier == "Closure")
        .filter(|s| crate::geo_lower::has_incoming_link(scope.tree, &node.name, &s.identifier))
        .map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
    let resolved = closure_reg.and_then(|r| resolve_closure(ctx, r));
    let Some((def, tree)) = resolved else {
        if closure_reg.is_some() {
            let message = "the linked closure cannot be resolved at compile time";
            node_error(message.to_string(), node, scope, ctx);
        }
        let zero = ctx.prog.push(GeoInstr::ConstInt(0));
        let field = ctx.prog.push(GeoInstr::ConstFloat(0.0));
        return push_cb(
            ctx,
            CbInstr::FieldToList {
                count: zero,
                field,
                ty: DynType::Float,
            },
        );
    };
    let Some(out_node) = find_geo_node(tree, &def.out_node) else {
        return default_reg(ctx, "NodeSocketFloat");
    };
    let in_node = zones_vol::find_paired_input(tree, "NodeClosureInput", out_node);
    let slot = ctx.zones_vol.alloc_slot();

    let mut tmp_scope = closure_body_scope(&def, tree, None, out_node, &BTreeMap::new());
    tmp_scope.memo = def.memo.clone();
    let mut body_scope = match in_node {
        Some(i) => {
            let in_body = zones_vol::collect_zone_body_nodes(tree, &i.name, &out_node.name, false);
            zones_vol::prepare_zone_body_scope(
                &in_body,
                &i.name,
                &out_node.name,
                &mut tmp_scope,
                ctx,
                depth,
            )
        }
        None => tmp_scope,
    };
    let body_start = GeoReg(u32::try_from(ctx.prog.instructions.len()).unwrap_or(u32::MAX));
    let idx_reg = ctx
        .prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ZoneIteration {
            slot,
        })));
    if let Some(i) = in_node {
        for sock in i.outputs.iter().filter(|s| is_item_socket(s)) {
            let reg = if sock.name == "Index" {
                idx_reg
            } else {
                default_reg(ctx, &sock.bl_idname)
            };
            body_scope
                .memo
                .insert((i.name.clone(), sock.identifier.clone()), reg);
        }
    }
    let mut out_regs = Vec::with_capacity(items.len());
    for item in &items {
        let target = out_node
            .inputs
            .iter()
            .find(|s| is_item_socket(s) && s.name == item.name);
        let reg = match target {
            Some(t) => eval_geo_socket(out_node, t, &mut body_scope, ctx, depth + 1),
            None => default_reg(ctx, &item.bl_idname),
        };
        out_regs.push(reg);
    }
    let body_max_reg =
        GeoReg(u32::try_from(ctx.prog.instructions.len().saturating_sub(1)).unwrap_or(u32::MAX));
    let run = push_cb(
        ctx,
        CbInstr::ClosureListRun {
            slot,
            count,
            out_tys,
            body_start,
            body_max_reg,
            out_regs,
        },
    );
    publish_list_slots(node, out_ident, &items, run, scope, ctx)
}

/// Memoizes one `ListSlot` per item socket; returns the `out_ident` slot, or `run` if absent.
fn publish_list_slots(
    node: &GraphNodeIr,
    out_ident: &str,
    items: &[NodeSocketIr],
    run: GeoReg,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let mut requested = None;
    for (idx, item) in items.iter().enumerate() {
        let reg = push_cb(ctx, CbInstr::ListSlot { run, idx });
        scope
            .memo
            .insert((node.name.clone(), item.identifier.clone()), reg);
        if item.identifier == out_ident {
            requested = Some(reg);
        }
    }
    requested.unwrap_or(run)
}
