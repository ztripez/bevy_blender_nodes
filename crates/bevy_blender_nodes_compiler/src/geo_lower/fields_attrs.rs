//! Lowering for attribute operations, field evaluations, spatial queries, and instance ops.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue,
    TransferPatternsSource, TreeScope, collections, eval_geo_socket, eval_geo_socket_in,
    eval_geo_socket_optional, find_geo_node, has_incoming_link, node_error, node_prop_str,
    parse_attr_storage_type, parse_domain, sockets, strings, unsupported_operation,
};
use bevy_blender_nodes_core::{
    AccumulateMode, AttributeFilterSpec, FieldStatOp, FieldValueType, RenameAttrMode,
    TransferPatternMode,
};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, NodeLinkIr};

/// Result of attempting to lower a node inside [`lower`].
pub(super) enum LowerOutcome {
    /// Node `bl_idname` belongs to another lowering group.
    Unhandled,
    /// Node was handled here (producing `Some(reg)` or `None` after pushing a diagnostic).
    Handled(Option<GeoReg>),
}

pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> LowerOutcome {
    let reg = match node.bl_idname.as_str() {
        "GeometryNodeInputNamedAttribute" => {
            lower_input_named_attribute(node, out_name, scope, ctx)
        }
        "GeometryNodeCaptureAttribute" => {
            Some(lower_capture_attribute(node, out_name, scope, ctx, depth))
        }
        "GeometryNodeBlurAttribute" => Some(lower_blur_attribute(node, scope, ctx, depth)),
        "GeometryNodeRenameAttribute" => lower_rename_attribute(node, scope, ctx, depth),
        "GeometryNodeTransferAttributes" => {
            lower_transfer_attributes(node, out_name, scope, ctx, depth)
        }
        "GeometryNodeGetAttributeNames" => unsupported_operation(
            "Get Attribute Names produces a list; connect it to Transfer Attributes",
            node,
            scope,
            ctx,
        ),
        "GeometryNodeSampleNearest" => Some(lower_sample_nearest(node, scope, ctx, depth)),
        "GeometryNodeSetID" => Some(lower_set_id(node, scope, ctx, depth)),
        "GeometryNodeReplaceMaterial" => lower_replace_material(node, scope, ctx, depth),
        "GeometryNodeAccumulateField" => {
            Some(lower_accumulate_field(node, out_name, scope, ctx, depth))
        }
        "GeometryNodeFieldAtIndex" => Some(lower_field_at_index(node, scope, ctx, depth)),
        "GeometryNodeFieldOnDomain" => Some(lower_field_on_domain(node, scope, ctx, depth)),
        "GeometryNodeFieldAverage" => Some(lower_field_stat(
            node,
            out_name,
            scope,
            ctx,
            depth,
            if out_name == "Median" {
                FieldStatOp::Median
            } else {
                FieldStatOp::Mean
            },
        )),
        "GeometryNodeFieldMinAndMax" => Some(lower_field_stat(
            node,
            out_name,
            scope,
            ctx,
            depth,
            if out_name == "Max" {
                FieldStatOp::Max
            } else {
                FieldStatOp::Min
            },
        )),
        "GeometryNodeFieldVariance" => Some(lower_field_stat(
            node,
            out_name,
            scope,
            ctx,
            depth,
            if out_name == "Variance" {
                FieldStatOp::Variance
            } else {
                FieldStatOp::StdDev
            },
        )),
        "GeometryNodeMergePoints" => Some(lower_merge_points(node, scope, ctx, depth)),
        "GeometryNodeMergeByDistance" => Some(lower_merge_by_distance(node, scope, ctx, depth)),
        _ => return LowerOutcome::Unhandled,
    };
    LowerOutcome::Handled(reg)
}

fn lower_input_named_attribute(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<GeoReg> {
    let attr_name = match strings::input(scope.tree, node, "Name") {
        Ok(name) => name,
        Err(message) => return unsupported_operation(&message, node, scope, ctx),
    };
    if out_name == "Exists" {
        return Some(
            ctx.prog
                .push(GeoInstr::FieldAttributeExists { name: attr_name }),
        );
    }
    let ty = parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
    Some(ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name: attr_name,
        domain: None,
        ty,
    }))
}

fn lower_capture_attribute(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let val_inputs: Vec<_> = node
        .inputs
        .iter()
        .filter(|s| {
            !matches!(
                s.identifier.as_str(),
                "Geometry" | "Selection" | "__extend__"
            )
        })
        .collect();
    let val_outputs: Vec<_> = node
        .outputs
        .iter()
        .filter(|s| {
            !matches!(
                s.identifier.as_str(),
                "Geometry" | "Selection" | "__extend__"
            )
        })
        .collect();
    let item_ty = |k: usize| {
        let dt = node.dynamic_items.get(k).map_or_else(
            || node_prop_str(node, "data_type", "FLOAT"),
            |d| d.data_type.as_str(),
        );
        parse_attr_storage_type(dt)
    };

    let geo_reg = if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        existing
    } else {
        let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
        let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
        let captured_vals: Vec<(GeoReg, AttrStorageType)> = val_inputs
            .iter()
            .enumerate()
            .map(|(k, s)| (eval_geo_socket(node, s, scope, ctx, depth + 1), item_ty(k)))
            .collect();
        let has_sel_out = node.outputs.iter().any(|s| s.identifier == "Selection");
        let sel_val_reg = has_sel_out
            .then(|| selection.unwrap_or_else(|| ctx.prog.push(GeoInstr::ConstBool(true))));
        let total_stores = captured_vals.len() + usize::from(has_sel_out);
        let r = if total_stores == 0 {
            geo
        } else {
            let final_idx = ctx.prog.instructions.len() as u32 + total_stores as u32 - 1;
            let mut cur = geo;
            for (k, (val, ty)) in captured_vals.into_iter().enumerate() {
                cur = ctx.prog.push(GeoInstr::StoreNamedAttribute {
                    geo: cur,
                    domain,
                    selection,
                    name: format!("_cap_{final_idx}_{k}_{}", node.name),
                    value: val,
                    ty,
                });
            }
            if let Some(sel_val) = sel_val_reg {
                cur = ctx.prog.push(GeoInstr::StoreNamedAttribute {
                    geo: cur,
                    domain,
                    selection: None,
                    name: format!("_cap_{final_idx}_sel_{}", node.name),
                    value: sel_val,
                    ty: AttrStorageType::Bool,
                });
            }
            cur
        };
        scope.node_primary_geo.insert(node.name.clone(), r);
        r
    };

    if out_name == "Geometry" {
        return geo_reg;
    }
    if out_name == "Selection" {
        return ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("_cap_{}_sel_{}", geo_reg.0, node.name),
            domain: Some(domain),
            ty: AttrStorageType::Bool,
        });
    }
    let k = val_outputs
        .iter()
        .position(|s| s.identifier == out_name)
        .or_else(|| val_outputs.iter().position(|s| s.name == out_name))
        .unwrap_or(0);
    ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name: format!("_cap_{}_{k}_{}", geo_reg.0, node.name),
        domain: Some(domain),
        ty: item_ty(k),
    })
}

fn lower_blur_attribute(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let ty = parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
    let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
    let iterations = eval_geo_socket_in(node, "Iterations", 1, scope, ctx, depth + 1);
    let weight = eval_geo_socket_in(node, "Weight", 2, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::BlurAttribute {
        value,
        iterations,
        weight,
        ty,
    })
}

fn lower_rename_attribute(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let geo = collections::editable_input(geo, AttrDomainIr::Point, node, scope, ctx);
    let mode_str = match resolve_menu_literal(scope.tree, node, "Mode", "mode", "Single") {
        Ok(m) => m,
        Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
    };
    let mode = match mode_str.to_ascii_uppercase().as_str() {
        "SINGLE" => RenameAttrMode::Single,
        "PREFIX" => RenameAttrMode::Prefix,
        _ => {
            return unsupported_operation(
                &format!("unsupported Rename Attribute mode `{mode_str}`"),
                node,
                scope,
                ctx,
            );
        }
    };
    let old_name = match strings::input(scope.tree, node, "Old") {
        Ok(s) => s,
        Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
    };
    let new_name = match strings::input(scope.tree, node, "New") {
        Ok(s) => s,
        Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
    };
    let overwrite = eval_geo_socket_in(node, "Overwrite", 4, scope, ctx, depth + 1);
    Some(ctx.prog.push(GeoInstr::RenameAttribute {
        geo,
        mode,
        old_name,
        new_name,
        overwrite,
    }))
}

fn lower_transfer_attributes(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    if out_name != "Target" {
        return unsupported_operation(
            "Transfer Attributes Transferred Names output is unsupported",
            node,
            scope,
            ctx,
        );
    }
    let target_raw = eval_geo_socket_in(node, "Target", 0, scope, ctx, depth + 1);
    let target = collections::editable_input(target_raw, AttrDomainIr::Point, node, scope, ctx);
    let source = eval_geo_socket_in(node, "Source", 7, scope, ctx, depth + 1);

    let target_id_names = [
        "Target Point ID",
        "Target Edge ID",
        "Target Face ID",
        "Target Corner ID",
        "Target Curve ID",
        "Target Instance ID",
    ];
    let source_id_names = [
        "Source Point ID",
        "Source Edge ID",
        "Source Face ID",
        "Source Corner ID",
        "Source Curve ID",
        "Source Instance ID",
    ];
    let target_ids =
        target_id_names.map(|name| eval_geo_socket_optional(node, name, scope, ctx, depth + 1));
    let source_ids =
        source_id_names.map(|name| eval_geo_socket_optional(node, name, scope, ctx, depth + 1));

    let pmode_str =
        match resolve_menu_literal(scope.tree, node, "Pattern Mode", "pattern_mode", "Wildcard") {
            Ok(m) => m,
            Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
        };
    let mode = match pmode_str.to_ascii_uppercase().as_str() {
        "EXACT" => TransferPatternMode::Exact,
        "WILDCARD" => TransferPatternMode::Wildcard,
        _ => {
            return unsupported_operation(
                &format!("unsupported Transfer Attributes Pattern Mode `{pmode_str}`"),
                node,
                scope,
                ctx,
            );
        }
    };
    let patterns = match resolve_transfer_patterns(node, scope, ctx, depth + 1) {
        Ok(p) => p,
        Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
    };
    let exclude_names = eval_geo_socket_in(node, "Exclude Names", 16, scope, ctx, depth + 1);

    Some(ctx.prog.push(GeoInstr::TransferAttributes {
        target,
        source,
        mode,
        patterns,
        exclude_names,
        target_ids,
        source_ids,
    }))
}

fn lower_sample_nearest(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let target_geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let sample_position = eval_geo_socket_optional(node, "Sample Position", scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::SampleNearest {
        target_geo,
        domain,
        sample_position,
    })
}

fn lower_set_id(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let geo = collections::editable_input(geo, AttrDomainIr::Point, node, scope, ctx);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let id = eval_geo_socket_optional(node, "ID", scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::SetId { geo, selection, id })
}

fn lower_replace_material(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let geo = collections::editable_input(geo, AttrDomainIr::Point, node, scope, ctx);
    let old_name = match resolve_material_name(scope.tree, node, "Old") {
        Ok(name) => name,
        Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
    };
    let new_name = match resolve_material_name(scope.tree, node, "New") {
        Ok(name) => name,
        Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
    };
    let old_index = if old_name.is_empty() {
        Some(0)
    } else {
        ctx.project
            .materials
            .iter()
            .position(|m| m.name == old_name)
            .map(|i| i as u16)
    };
    let new_index = material_named(&new_name, node, scope, ctx);
    Some(ctx.prog.push(GeoInstr::ReplaceMaterial {
        geo,
        old_index,
        new_index,
    }))
}

fn resolve_transfer_patterns(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Result<TransferPatternsSource, String> {
    let Some(sock) = sockets::input(node, "Attribute Names") else {
        return Ok(TransferPatternsSource::Static(Vec::new()));
    };
    let Some((src_node, src_link)) =
        resolve_source_through_reroutes(scope.tree, node, &sock.identifier)
    else {
        let s = sock
            .default_value
            .as_ref()
            .and_then(SocketValue::as_str)
            .unwrap_or_default();
        return Ok(TransferPatternsSource::Static(if s.is_empty() {
            Vec::new()
        } else {
            vec![s.to_owned()]
        }));
    };
    match src_node.bl_idname.as_str() {
        "GeometryNodeFieldToList" => {
            if let Some(count_sock) = sockets::input(src_node, "Count")
                && has_incoming_link(scope.tree, &src_node.name, &count_sock.identifier)
            {
                return Err("linked Field to List Count is unsupported".to_owned());
            }
            let count = sockets::input(src_node, "Count")
                .and_then(|s| s.default_value.as_ref())
                .map_or(1, SocketValue::as_i32);
            if count <= 0 {
                return Ok(TransferPatternsSource::Static(Vec::new()));
            }
            let field_id = src_link
                .from_socket
                .strip_prefix("List_")
                .map_or_else(|| "Field_0".to_owned(), |idx| format!("Field_{idx}"));
            let pat = strings::input(scope.tree, src_node, &field_id)?;
            Ok(TransferPatternsSource::Static(if pat.is_empty() {
                Vec::new()
            } else {
                vec![pat]
            }))
        }
        "GeometryNodeGetAttributeNames" => {
            let src_geo = eval_geo_socket_in(src_node, "Geometry", 0, scope, ctx, depth + 1);
            let filter_data_type = resolve_bool_literal(scope.tree, src_node, "Filter Data Type")?;
            let data_type = if filter_data_type {
                let raw =
                    resolve_menu_literal(scope.tree, src_node, "Data Type", "data_type", "FLOAT")?;
                Some(normalize_attr_type_name(&raw))
            } else {
                None
            };
            let filter_domain = resolve_bool_literal(scope.tree, src_node, "Filter Domain")?;
            let domain = if filter_domain {
                let raw = resolve_menu_literal(scope.tree, src_node, "Domain", "domain", "POINT")?;
                Some(parse_attr_domain_menu(&raw)?)
            } else {
                None
            };
            Ok(TransferPatternsSource::FromGeoNames {
                geo: src_geo,
                filter: AttributeFilterSpec {
                    filter_data_type,
                    data_type,
                    filter_domain,
                    domain,
                },
            })
        }
        _ => {
            let s = strings::input(scope.tree, node, "Attribute Names")?;
            Ok(TransferPatternsSource::Static(if s.is_empty() {
                Vec::new()
            } else {
                vec![s]
            }))
        }
    }
}

fn resolve_source_through_reroutes<'a>(
    tree: &'a GeoTreeIr,
    mut node: &'a GraphNodeIr,
    mut in_ident: &'a str,
) -> Option<(&'a GraphNodeIr, &'a NodeLinkIr)> {
    for _ in 0..64 {
        let link = tree
            .links
            .iter()
            .find(|l| l.to_node == node.name && l.to_socket == in_ident)?;
        let src = find_geo_node(tree, &link.from_node)?;
        if src.bl_idname == "NodeReroute" {
            node = src;
            in_ident = src
                .inputs
                .first()
                .map_or("Input", |s| s.identifier.as_str());
            continue;
        }
        return Some((src, link));
    }
    None
}

fn resolve_menu_literal(
    tree: &GeoTreeIr,
    node: &GraphNodeIr,
    sock_id: &str,
    prop_key: &str,
    default: &str,
) -> Result<String, String> {
    if let Some(sock) = sockets::input(node, sock_id) {
        if resolve_source_through_reroutes(tree, node, &sock.identifier).is_some() {
            return Err(format!("linked `{sock_id}` menu input is unsupported"));
        }
        if let Some(val) = sock.default_value.as_ref().and_then(SocketValue::as_str) {
            return Ok(val.to_owned());
        }
    }
    Ok(node_prop_str(node, prop_key, default).to_owned())
}

fn resolve_bool_literal(
    tree: &GeoTreeIr,
    node: &GraphNodeIr,
    sock_id: &str,
) -> Result<bool, String> {
    let Some(sock) = sockets::input(node, sock_id) else {
        return Ok(false);
    };
    if resolve_source_through_reroutes(tree, node, &sock.identifier).is_some() {
        return Err(format!("linked `{sock_id}` boolean input is unsupported"));
    }
    Ok(sock
        .default_value
        .as_ref()
        .is_some_and(SocketValue::as_bool))
}

/// The material assigned by Set Material, as an index into the project's materials.
pub(super) fn assigned_material(
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> u16 {
    match resolve_material_name(scope.tree, node, "Material") {
        Ok(name) => material_named(&name, node, scope, ctx),
        Err(message) => {
            node_error(message, node, scope, ctx);
            0
        }
    }
}

/// Index of material `name`. No material is index 0; an unknown name is an error.
fn material_named(
    name: &str,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> u16 {
    if name.is_empty() {
        return 0;
    }
    let position = ctx.project.materials.iter().position(|m| m.name == name);
    position.map_or_else(
        || {
            node_error(format!("unknown material `{name}`"), node, scope, ctx);
            0
        },
        |index| index as u16,
    )
}

fn resolve_material_name(
    tree: &GeoTreeIr,
    node: &GraphNodeIr,
    sock_id: &str,
) -> Result<String, String> {
    datablock_name(tree, node, sock_id)
}

/// Name of the material or image given to `sock_id`: its literal value, or the data-block of a
/// linked `Material` or `Image` input node (through reroutes). Other links are rejected.
pub(super) fn datablock_name(
    tree: &GeoTreeIr,
    node: &GraphNodeIr,
    sock_id: &str,
) -> Result<String, String> {
    let Some(sock) = sockets::input(node, sock_id) else {
        return Ok(String::new());
    };
    if let Some((src, _)) = resolve_source_through_reroutes(tree, node, &sock.identifier) {
        return match src.bl_idname.as_str() {
            "GeometryNodeInputMaterial" => Ok(node_prop_str(src, "material", "").to_owned()),
            "GeometryNodeInputImage" => Ok(node_prop_str(src, "image", "").to_owned()),
            other => Err(format!(
                "`{sock_id}` linked from {other} is unsupported (only a constant data-block)"
            )),
        };
    }
    Ok(sock
        .default_value
        .as_ref()
        .and_then(SocketValue::as_str)
        .unwrap_or_default()
        .to_owned())
}

fn normalize_attr_type_name(s: &str) -> String {
    match s.to_ascii_uppercase().replace(' ', "_").as_str() {
        "FLOAT" => "FLOAT".to_owned(),
        "INT" | "INTEGER" => "INT".to_owned(),
        "BOOLEAN" | "BOOL" => "BOOLEAN".to_owned(),
        "FLOAT_VECTOR" | "VECTOR" => "FLOAT_VECTOR".to_owned(),
        "FLOAT_COLOR" | "COLOR" => "FLOAT_COLOR".to_owned(),
        "BYTE_COLOR" => "BYTE_COLOR".to_owned(),
        "FLOAT2" | "2D_VECTOR" => "FLOAT2".to_owned(),
        "QUATERNION" => "QUATERNION".to_owned(),
        "FLOAT4X4" | "4X4_MATRIX" => "FLOAT4X4".to_owned(),
        other => other.to_owned(),
    }
}

fn parse_attr_domain_menu(s: &str) -> Result<AttrDomainIr, String> {
    match s.to_ascii_uppercase().replace(' ', "_").as_str() {
        "POINT" => Ok(AttrDomainIr::Point),
        "EDGE" => Ok(AttrDomainIr::Edge),
        "FACE" => Ok(AttrDomainIr::Face),
        "CORNER" | "FACE_CORNER" => Ok(AttrDomainIr::Corner),
        "CURVE" | "SPLINE" => Ok(AttrDomainIr::Curve),
        "INSTANCE" => Ok(AttrDomainIr::Instance),
        _ => Err(format!("unsupported attribute domain `{s}`")),
    }
}

fn parse_field_value_type(s: &str) -> FieldValueType {
    match s {
        "INT" => FieldValueType::Int,
        "BOOLEAN" => FieldValueType::Bool,
        "FLOAT_VECTOR" | "FLOAT_COLOR" | "BYTE_COLOR" | "FLOAT2" | "VECTOR" | "RGBA" => {
            FieldValueType::Vec3
        }
        "FLOAT4X4" | "MATRIX" => FieldValueType::Mat4,
        _ => FieldValueType::Float,
    }
}

fn lower_accumulate_field(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let ty = parse_field_value_type(node_prop_str(node, "data_type", "FLOAT"));
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
    let group_id = eval_geo_socket_in(node, "Group Index", 1, scope, ctx, depth + 1);
    let mode = match out_name {
        "Trailing" => AccumulateMode::Trailing,
        "Total" => AccumulateMode::Total,
        _ => AccumulateMode::Leading,
    };
    ctx.prog.push(GeoInstr::AccumulateField {
        value,
        group_id,
        domain,
        mode,
        ty,
    })
}

fn lower_field_at_index(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let ty = parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
    let index = eval_geo_socket_in(node, "Index", 1, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::FieldAtIndex {
        value,
        index,
        domain,
        ty,
    })
}

fn lower_field_on_domain(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let ty = match node_prop_str(node, "data_type", "FLOAT") {
        // Only this node carries color alpha across domains.
        "FLOAT_COLOR" | "BYTE_COLOR" | "RGBA" => FieldValueType::Color,
        other => parse_field_value_type(other),
    };
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::FieldOnDomain { value, domain, ty })
}

fn lower_field_stat(
    node: &GraphNodeIr,
    _out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
    op: FieldStatOp,
) -> GeoReg {
    let ty = parse_field_value_type(node_prop_str(node, "data_type", "FLOAT"));
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
    let group_id = eval_geo_socket_in(node, "Group Index", 1, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::FieldStat {
        value,
        group_id,
        domain,
        op,
        ty,
    })
}

fn lower_merge_points(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let merge_id = eval_geo_socket_optional(node, "Merge ID", scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::MergePoints {
        geo,
        selection,
        merge_id,
    })
}

fn lower_merge_by_distance(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let distance = eval_geo_socket_in(node, "Distance", 3, scope, ctx, depth + 1);
    let mode_str = crate::sockets::input(node, "Mode")
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .unwrap_or_else(|| node_prop_str(node, "mode", "ALL"));
    let mode = if mode_str.eq_ignore_ascii_case("connected") {
        bevy_blender_nodes_core::MergeDistanceMode::Connected
    } else {
        bevy_blender_nodes_core::MergeDistanceMode::All
    };
    ctx.prog.push(GeoInstr::MergeByDistance {
        mesh,
        selection,
        mode,
        distance,
    })
}
