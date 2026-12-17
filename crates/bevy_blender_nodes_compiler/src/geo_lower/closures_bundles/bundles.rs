//! Lowering for bundle nodes: `CombineBundle`, `SeparateBundle`, `StoreBundleItem`,
//! `GetBundleItem`, `JoinBundle`, `GetNestedBundlePaths`, `Get/SetGeometryBundle`, `TagFilter`.

use super::lists::{dyn_type_from_enum, is_field_type};
use super::{CbInstr, default_reg, is_item_socket, push_cb};
use crate::geo_lower::zones_vol::{self, ZonesVolInstr};
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket, eval_geo_socket_in,
    eval_geo_socket_optional, has_incoming_link, node_error, node_prop_str,
};
use bevy_blender_nodes_core::volume::DynType;
use bevy_blender_nodes_ir::SocketValue;

/// Which paths `NodeGetNestedBundlePaths` reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PathMode {
    /// All nested leaf items.
    All,
    /// Paths to bundles of a given type (unsupported: yields an empty list).
    BundleType,
    /// Paths to values of a given data type.
    DataType,
}

fn const_string(ctx: &mut GeoLowerCtx<'_>, s: &str) -> GeoReg {
    ctx.prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
            s.to_string(),
        ))))
}

fn item_instr(bundle: GeoReg, path: GeoReg, ty: DynType) -> CbInstr {
    if ty == DynType::Geometry {
        CbInstr::BundleItemGeo { bundle, path }
    } else if is_field_type(&ty) {
        CbInstr::BundleItem { bundle, path, ty }
    } else {
        CbInstr::BundleItemDyn { bundle, path }
    }
}

/// Reads the selected entry of a menu socket as a lowercase identifier without separators.
fn menu_key(node: &GraphNodeIr, socket: &str) -> String {
    node.inputs
        .iter()
        .find(|s| s.identifier == socket || s.name == socket)
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .map(|s| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        })
        .unwrap_or_default()
}

fn lower_combine(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mut names = Vec::new();
    let mut regs = Vec::new();
    let mut tys = Vec::new();
    for sock in node.inputs.iter().filter(|s| is_item_socket(s)) {
        names.push(sock.name.clone());
        regs.push(eval_geo_socket(node, sock, scope, ctx, depth + 1));
        tys.push(zones_vol::dyn_type_from_socket(&sock.bl_idname));
    }
    push_cb(ctx, CbInstr::CombineBundle { names, regs, tys })
}

pub(super) fn intercept_bundle_node(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "NodeCombineBundle" => Some(lower_combine(node, scope, ctx, depth)),
        "NodeSeparateBundle" => {
            let out = node.outputs.iter().find(|s| s.identifier == out_ident)?;
            let bundle = eval_geo_socket_in(node, "Bundle", 0, scope, ctx, depth + 1);
            let path = const_string(ctx, &out.name);
            let ty = zones_vol::dyn_type_from_socket(&out.bl_idname);
            Some(push_cb(ctx, item_instr(bundle, path, ty)))
        }
        "NodeJoinBundle" => {
            let sock = node.inputs.iter().find(|s| s.identifier == "Bundle")?;
            let mut links: Vec<_> = scope
                .tree
                .links
                .iter()
                .filter(|l| l.to_node == node.name && l.to_socket == sock.identifier)
                .cloned()
                .collect();
            links.sort_by_key(|l| l.multi_input_sort_id);
            let bundles = links
                .iter()
                .map(|l| {
                    crate::geo_lower::eval_geo_node_out(
                        &l.from_node,
                        &l.from_socket,
                        scope,
                        ctx,
                        depth + 1,
                    )
                })
                .collect();
            Some(push_cb(ctx, CbInstr::JoinBundle { bundles }))
        }
        "NodeStoreBundleItem" => {
            let bundle = eval_geo_socket_in(node, "Bundle", 0, scope, ctx, depth + 1);
            let path = eval_geo_socket_in(node, "Path", 1, scope, ctx, depth + 1);
            let item = node.inputs.iter().find(|s| s.identifier == "Item")?;
            let ty = zones_vol::dyn_type_from_socket(&item.bl_idname);
            let value = eval_geo_socket(node, item, scope, ctx, depth + 1);
            Some(push_cb(
                ctx,
                CbInstr::StoreBundleItem {
                    bundle,
                    path,
                    value,
                    ty,
                },
            ))
        }
        "NodeGetBundleItem" => Some(lower_get_item(node, out_ident, scope, ctx, depth)),
        "NodeGetNestedBundlePaths" => {
            let bundle = eval_geo_socket_in(node, "Bundle", 0, scope, ctx, depth + 1);
            let mode = match menu_key(node, "Mode").as_str() {
                "bundletype" => {
                    // Bundles carry no type name at run time, so this list would be empty.
                    let message = "unsupported Nested Bundle Paths `Mode` `Bundle Type`";
                    node_error(message.to_string(), node, scope, ctx);
                    PathMode::BundleType
                }
                "datatype" => PathMode::DataType,
                _ => PathMode::All,
            };
            let data_ty = menu_data_type(&menu_key(node, "Data Type"));
            Some(push_cb(
                ctx,
                CbInstr::NestedBundlePaths {
                    bundle,
                    mode,
                    data_ty,
                },
            ))
        }
        "GeometryNodeGetGeometryBundle" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            if out_ident == "Bundle" {
                Some(push_cb(ctx, CbInstr::GeoGetBundle { geo }))
            } else {
                let remove = eval_geo_socket_optional(node, "Remove", scope, ctx, depth + 1);
                Some(push_cb(ctx, CbInstr::GeoStripBundle { geo, remove }))
            }
        }
        "GeometryNodeSetGeometryBundle" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let bundle = eval_geo_socket_in(node, "Bundle", 1, scope, ctx, depth + 1);
            Some(push_cb(ctx, CbInstr::GeoSetBundle { geo, bundle }))
        }
        "GeometryNodeTagFilter" => {
            let filter = eval_geo_socket_in(node, "Tag Filter", 0, scope, ctx, depth + 1);
            let tags = eval_geo_socket_in(node, "Tags", 1, scope, ctx, depth + 1);
            Some(push_cb(ctx, CbInstr::TagFilter { filter, tags }))
        }
        _ => None,
    }
}

fn menu_data_type(key: &str) -> Option<DynType> {
    Some(match key {
        "float" => DynType::Float,
        "integer" | "int" => DynType::Int,
        "boolean" | "bool" => DynType::Bool,
        "vector" => DynType::Vec3,
        "color" | "rgba" => DynType::Color,
        "rotation" => DynType::Rotation,
        "matrix" => DynType::Matrix,
        "string" => DynType::String,
        "geometry" => DynType::Geometry,
        "object" => DynType::Object,
        "collection" => DynType::Collection,
        "material" => DynType::Material,
        "image" => DynType::Image,
        "bundle" => DynType::Bundle,
        "closure" => DynType::Closure,
        _ => return None,
    })
}

fn lower_get_item(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let bundle = eval_geo_socket_in(node, "Bundle", 0, scope, ctx, depth + 1);
    let path = eval_geo_socket_in(node, "Path", 1, scope, ctx, depth + 1);
    match out_ident {
        "Exists" => push_cb(ctx, CbInstr::BundleExists { bundle, path }),
        "Bundle" => {
            let remove = if has_incoming_link(scope.tree, &node.name, "Remove") {
                Some(eval_geo_socket_in(node, "Remove", 2, scope, ctx, depth + 1))
            } else {
                let default_remove = node
                    .inputs
                    .iter()
                    .find(|s| s.identifier == "Remove")
                    .and_then(|s| s.default_value.as_ref())
                    .is_some_and(SocketValue::as_bool);
                default_remove.then(|| ctx.prog.push(GeoInstr::ConstBool(true)))
            };
            let Some(remove) = remove else {
                return bundle;
            };
            push_cb(
                ctx,
                CbInstr::BundleRemove {
                    bundle,
                    path,
                    remove,
                },
            )
        }
        _ => {
            let ty = dyn_type_from_enum(node_prop_str(node, "socket_type", "FLOAT"));
            let ty = if matches!(ty, DynType::Float)
                && node
                    .outputs
                    .iter()
                    .any(|s| s.identifier == out_ident && s.bl_idname != "NodeSocketFloat")
            {
                node.outputs
                    .iter()
                    .find(|s| s.identifier == out_ident)
                    .map_or(ty, |s| zones_vol::dyn_type_from_socket(&s.bl_idname))
            } else {
                ty
            };
            push_cb(ctx, item_instr(bundle, path, ty))
        }
    }
}

/// Default (empty) value for sockets that carry a bundle.
#[allow(dead_code)]
pub(super) fn empty_bundle(ctx: &mut GeoLowerCtx<'_>) -> GeoReg {
    push_cb(
        ctx,
        CbInstr::CombineBundle {
            names: Vec::new(),
            regs: Vec::new(),
            tys: Vec::new(),
        },
    )
}

/// Fallback used by callers that need a typed default without a bundle context.
#[allow(dead_code)]
pub(super) fn default_for(ctx: &mut GeoLowerCtx<'_>, bl_idname: &str) -> GeoReg {
    default_reg(ctx, bl_idname)
}
