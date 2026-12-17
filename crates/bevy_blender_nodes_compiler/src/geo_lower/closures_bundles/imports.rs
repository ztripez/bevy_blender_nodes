//! Lowering for file import nodes (`Import CSV/Text/OBJ/PLY/STL`).

use super::{CbInstr, push_cb};
use crate::geo_lower::zones_vol::ZonesVolInstr;
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket_in, has_incoming_link,
    node_prop_str,
};
use serde::{Deserialize, Serialize};

/// File format read by [`CbInstr::ImportGeo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportKind {
    /// Comma separated values as a point cloud.
    Csv,
    /// Wavefront OBJ as instances.
    Obj,
    /// Stanford PLY mesh.
    Ply,
    /// STL mesh.
    Stl,
}

/// Evaluates a string-typed (possibly file-path subtyped) input, using its literal when unlinked.
fn string_input(
    node: &GraphNodeIr,
    name: &str,
    idx: usize,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let sock = node.inputs.iter().find(|s| s.identifier == name);
    match sock {
        Some(s) if !has_incoming_link(scope.tree, &node.name, &s.identifier) => {
            let text = s
                .default_value
                .as_ref()
                .and_then(bevy_blender_nodes_ir::SocketValue::as_str)
                .unwrap_or("")
                .to_string();
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
                    text,
                ))))
        }
        _ => eval_geo_socket_in(node, name, idx, scope, ctx, depth + 1),
    }
}

pub(super) fn intercept_import_node(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let kind = match node.bl_idname.as_str() {
        "GeometryNodeImportCSV" => Some(ImportKind::Csv),
        "GeometryNodeImportOBJ" => Some(ImportKind::Obj),
        "GeometryNodeImportPLY" => Some(ImportKind::Ply),
        "GeometryNodeImportSTL" => Some(ImportKind::Stl),
        "GeometryNodeImportText" => None,
        _ => return None,
    };
    let path = string_input(node, "Path", 0, scope, ctx, depth);
    let blend_dir = node_prop_str(node, "bbn_blend_dir", ".").to_string();
    let Some(kind) = kind else {
        return Some(push_cb(ctx, CbInstr::ImportText { path, blend_dir }));
    };
    let delimiter =
        (kind == ImportKind::Csv).then(|| string_input(node, "Delimiter", 1, scope, ctx, depth));
    Some(push_cb(
        ctx,
        CbInstr::ImportGeo {
            kind,
            path,
            delimiter,
            blend_dir,
        },
    ))
}
