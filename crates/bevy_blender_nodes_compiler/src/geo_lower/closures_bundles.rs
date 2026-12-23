//! Lowering for Geometry Nodes closures, lists, bundles, and the dynamic values they carry.
//!
//! Closures are lowered by *inlining*: a `NodeClosureOutput` produces a compile-time closure value
//! ([`CbInstr::ClosureValue`]) that remembers the defining tree scope, and every
//! `NodeEvaluateClosure` that resolves to such a value re-lowers the closure body in a fresh body
//! scope whose `NodeClosureInput` sockets are bound to the evaluate node's argument registers.
//! Fields, anonymous attributes and geometry therefore flow through a closure exactly like through
//! an ordinary node group. Runtime-sized loops (`GeometryNodeClosureToList`) reuse the zone body
//! machinery of [`super::zones_vol`].

mod bundles;
mod emit;
mod imports;
mod lists;
mod runtime;

use super::zones_vol::{self, ZonesVolInstr};
use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GeoTreeIr, GraphNodeIr, NodeSocketIr, TreeScope,
    eval_geo_socket, find_geo_node, node_error,
};
use bevy_blender_nodes_core::volume::DynType;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) use emit::{emit_rust_field_instr, emit_rust_geo_instr, infer_kind, rust_field_expr};
pub(crate) use runtime::{eval_dyn_mut, eval_dyn_readonly, eval_field_val, eval_geo, prewarm};

/// Blender's default `geometry_nodes_stack_limit` (100 compute contexts, the modifier's own
/// included): an `Evaluate Closure` nested inside this many closure and group contexts becomes
/// pass-through.
const STACK_LIMIT: usize = 100 - 1;

/// Instructions owned by the closure / list / bundle / importer lowering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CbInstr {
    /// Compile-time closure handle produced by a `NodeClosureOutput`.
    ClosureValue {
        /// Index into the lowering-time closure table.
        id: u32,
    },
    /// Runs a closure body `count` times and collects one list per output item.
    ClosureListRun {
        /// Zone slot whose iteration counter holds the list index.
        slot: u32,
        /// Number of evaluations.
        count: GeoReg,
        /// Element type of every output list.
        out_tys: Vec<DynType>,
        /// First register of the inline body region.
        body_start: GeoReg,
        /// Last register of the inline body region.
        body_max_reg: GeoReg,
        /// Body register producing each output list element.
        out_regs: Vec<GeoReg>,
    },
    /// Extracts list `idx` from a [`CbInstr::ClosureListRun`].
    ListSlot {
        /// The run instruction.
        run: GeoReg,
        /// Output list index.
        idx: usize,
    },
    /// Evaluates `field` for `count` indices (`GeometryNodeFieldToList`).
    FieldToList {
        /// Number of list elements.
        count: GeoReg,
        /// Field evaluated per index.
        field: GeoReg,
        /// Element type.
        ty: DynType,
    },
    /// `GeometryNodeListLength`.
    ListLength {
        /// List operand.
        list: GeoReg,
    },
    /// `GeometryNodeListGetItem` for scalar / vector element types (field valued).
    ListGetItem {
        /// List operand.
        list: GeoReg,
        /// Item index (a field).
        index: GeoReg,
        /// Element type.
        ty: DynType,
    },
    /// `GeometryNodeListGetItem` for non-field element types (strings, matrices, bundles, ...).
    ListGetDyn {
        /// List operand.
        list: GeoReg,
        /// Item index.
        index: GeoReg,
    },
    /// `GeometryNodeListGetItem` for geometry elements.
    ListGetGeo {
        /// List operand.
        list: GeoReg,
        /// Item index.
        index: GeoReg,
    },
    /// `GeometryNodeFilterList` (`Selection` or `Inverted` output).
    FilterList {
        /// List operand.
        list: GeoReg,
        /// Boolean field or list; all-true when absent.
        selection: Option<GeoReg>,
        /// `true` for the `Inverted` output.
        inverted: bool,
    },
    /// `GeometryNodeSortList`.
    SortList {
        /// List operand.
        list: GeoReg,
        /// Participation selection (field or list).
        selection: Option<GeoReg>,
        /// Group id (field or list).
        group_id: Option<GeoReg>,
        /// Sort weight (field or list).
        weight: Option<GeoReg>,
    },
    /// `NodeCombineBundle`.
    CombineBundle {
        /// Item names (bundle keys).
        names: Vec<String>,
        /// Item value registers.
        regs: Vec<GeoReg>,
        /// Item types.
        tys: Vec<DynType>,
    },
    /// `NodeJoinBundle`.
    JoinBundle {
        /// Bundles to merge (earlier bundles win key conflicts).
        bundles: Vec<GeoReg>,
    },
    /// `NodeStoreBundleItem`.
    StoreBundleItem {
        /// Source bundle.
        bundle: GeoReg,
        /// `/`-separated item path.
        path: GeoReg,
        /// Stored value.
        value: GeoReg,
        /// Stored value type.
        ty: DynType,
    },
    /// Bundle item read for field-typed values (`NodeGetBundleItem` / `NodeSeparateBundle`).
    BundleItem {
        /// Source bundle.
        bundle: GeoReg,
        /// Item path.
        path: GeoReg,
        /// Item type.
        ty: DynType,
    },
    /// Bundle item read for non-field values.
    BundleItemDyn {
        /// Source bundle.
        bundle: GeoReg,
        /// Item path.
        path: GeoReg,
    },
    /// Bundle item read for geometry values.
    BundleItemGeo {
        /// Source bundle.
        bundle: GeoReg,
        /// Item path.
        path: GeoReg,
    },
    /// `Exists` output of `NodeGetBundleItem`.
    BundleExists {
        /// Source bundle.
        bundle: GeoReg,
        /// Item path.
        path: GeoReg,
    },
    /// `Bundle` output of `NodeGetBundleItem` with removal enabled.
    BundleRemove {
        /// Source bundle.
        bundle: GeoReg,
        /// Item path.
        path: GeoReg,
        /// Removes the item when true.
        remove: GeoReg,
    },
    /// `NodeGetNestedBundlePaths`.
    NestedBundlePaths {
        /// Source bundle.
        bundle: GeoReg,
        /// Filter mode.
        mode: bundles::PathMode,
        /// Data type filter for [`bundles::PathMode::DataType`].
        data_ty: Option<DynType>,
    },
    /// `Bundle` output of `GeometryNodeGetGeometryBundle`.
    GeoGetBundle {
        /// Source geometry.
        geo: GeoReg,
    },
    /// `Geometry` output of `GeometryNodeGetGeometryBundle` (optionally strips the bundle).
    GeoStripBundle {
        /// Source geometry.
        geo: GeoReg,
        /// Strip the bundle when true.
        remove: Option<GeoReg>,
    },
    /// `GeometryNodeSetGeometryBundle`.
    GeoSetBundle {
        /// Source geometry.
        geo: GeoReg,
        /// Bundle to attach.
        bundle: GeoReg,
    },
    /// `GeometryNodeImportCSV/OBJ/PLY/STL`.
    ImportGeo {
        /// File format.
        kind: imports::ImportKind,
        /// File path string register.
        path: GeoReg,
        /// CSV delimiter register.
        delimiter: Option<GeoReg>,
        /// Directory `//` paths are relative to.
        blend_dir: String,
    },
    /// `GeometryNodeImportText`.
    ImportText {
        /// File path string register.
        path: GeoReg,
        /// Directory `//` paths are relative to.
        blend_dir: String,
    },
    /// `GeometryNodeTagFilter`.
    TagFilter {
        /// Filter string (comma separated tags).
        filter: GeoReg,
        /// List of tag strings.
        tags: GeoReg,
    },
}

impl CbInstr {
    /// Returns `true` when this instruction produces a geometry stream.
    #[must_use]
    pub const fn produces_geometry(&self) -> bool {
        matches!(
            self,
            Self::ListGetGeo { .. }
                | Self::BundleItemGeo { .. }
                | Self::GeoStripBundle { .. }
                | Self::GeoSetBundle { .. }
                | Self::ImportGeo { .. }
        )
    }

    /// Returns `true` when this instruction anchors the CPU creation stage.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(
            self,
            Self::ClosureListRun { .. }
                | Self::FieldToList { .. }
                | Self::ImportGeo { .. }
                | Self::ImportText { .. }
        )
    }

    /// Returns `true` when the value is a [`bevy_blender_nodes_core::volume::DynamicVal`] rather
    /// than a per-element field value.
    #[must_use]
    pub const fn is_dyn_valued(&self) -> bool {
        matches!(
            self,
            Self::ClosureValue { .. }
                | Self::ClosureListRun { .. }
                | Self::ListSlot { .. }
                | Self::FieldToList { .. }
                | Self::ListGetDyn { .. }
                | Self::FilterList { .. }
                | Self::SortList { .. }
                | Self::CombineBundle { .. }
                | Self::JoinBundle { .. }
                | Self::StoreBundleItem { .. }
                | Self::BundleItemDyn { .. }
                | Self::BundleRemove { .. }
                | Self::NestedBundlePaths { .. }
                | Self::GeoGetBundle { .. }
                | Self::ImportText { .. }
        )
    }

    /// Returns all upstream SSA registers read by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::ClosureValue { .. } => Vec::new(),
            Self::ClosureListRun {
                count, out_regs, ..
            } => {
                let mut regs = vec![*count];
                regs.extend_from_slice(out_regs);
                regs
            }
            Self::ListSlot { run, .. } => vec![*run],
            Self::FieldToList { count, field, .. } => vec![*count, *field],
            Self::ListLength { list } => vec![*list],
            Self::ListGetItem { list, index, .. }
            | Self::ListGetDyn { list, index }
            | Self::ListGetGeo { list, index } => vec![*list, *index],
            Self::FilterList {
                list, selection, ..
            } => {
                let mut regs = vec![*list];
                regs.extend(selection.iter().copied());
                regs
            }
            Self::SortList {
                list,
                selection,
                group_id,
                weight,
            } => {
                let mut regs = vec![*list];
                regs.extend(selection.iter().copied());
                regs.extend(group_id.iter().copied());
                regs.extend(weight.iter().copied());
                regs
            }
            Self::CombineBundle { regs, .. } => regs.clone(),
            Self::JoinBundle { bundles } => bundles.clone(),
            Self::StoreBundleItem {
                bundle,
                path,
                value,
                ..
            } => vec![*bundle, *path, *value],
            Self::BundleItem { bundle, path, .. }
            | Self::BundleItemDyn { bundle, path }
            | Self::BundleItemGeo { bundle, path }
            | Self::BundleExists { bundle, path } => vec![*bundle, *path],
            Self::BundleRemove {
                bundle,
                path,
                remove,
            } => vec![*bundle, *path, *remove],
            Self::NestedBundlePaths { bundle, .. } => vec![*bundle],
            Self::GeoGetBundle { geo } => vec![*geo],
            Self::GeoStripBundle { geo, remove } => {
                let mut regs = vec![*geo];
                regs.extend(remove.iter().copied());
                regs
            }
            Self::GeoSetBundle { geo, bundle } => vec![*geo, *bundle],
            Self::TagFilter { filter, tags } => vec![*filter, *tags],
            Self::ImportGeo {
                path, delimiter, ..
            } => {
                let mut regs = vec![*path];
                regs.extend(delimiter.iter().copied());
                regs
            }
            Self::ImportText { path, .. } => vec![*path],
        }
    }

    /// Returns `(body_start, body_max_reg)` when this instruction owns an inline body region.
    #[must_use]
    pub const fn zone_body_range(&self) -> Option<(GeoReg, GeoReg)> {
        match self {
            Self::ClosureListRun {
                body_start,
                body_max_reg,
                ..
            } => Some((*body_start, *body_max_reg)),
            _ => None,
        }
    }
}

/// Lowering-time record of one closure definition.
#[derive(Debug, Clone)]
pub(crate) struct ClosureDef {
    tree: String,
    out_node: String,
    inputs: BTreeMap<String, GeoReg>,
    memo: BTreeMap<(String, String), GeoReg>,
    primary: BTreeMap<String, GeoReg>,
}

/// Per-lowering state owned by this module.
#[derive(Debug, Default)]
pub(crate) struct CbLower {
    closures: Vec<ClosureDef>,
    eval_stack: Vec<(String, String)>,
    /// Lowered closure bodies by closure, evaluate node and argument registers, so every
    /// output of one evaluation reads the same body (and the same anonymous attributes).
    bodies: BTreeMap<BodyKey, BodyMemo>,
    /// Node groups being lowered around the current node (each is a compute context).
    group_depth: usize,
}

/// Counts a node group's compute context while its tree is lowered.
pub(super) fn enter_group(ctx: &mut GeoLowerCtx<'_>) {
    ctx.zones_vol.cb.group_depth += 1;
}

/// Ends a node group context opened by [`enter_group`].
pub(super) fn exit_group(ctx: &mut GeoLowerCtx<'_>) {
    ctx.zones_vol.cb.group_depth = ctx.zones_vol.cb.group_depth.saturating_sub(1);
}

/// Identifies one evaluation of a closure: closure id, evaluate node and argument registers.
type BodyKey = (u32, String, String, Vec<GeoReg>);
/// The lowered nodes of a closure body: socket memo and primary geometry registers.
type BodyMemo = (BTreeMap<(String, String), GeoReg>, BTreeMap<String, GeoReg>);

pub(super) fn push_cb(ctx: &mut GeoLowerCtx<'_>, instr: CbInstr) -> GeoReg {
    ctx.prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::Cb(Box::new(
            instr,
        )))))
}

/// Pushes the default (empty / zero) value for a socket of Blender type `bl_idname`.
pub(super) fn default_reg(ctx: &mut GeoLowerCtx<'_>, bl_idname: &str) -> GeoReg {
    match bl_idname {
        "NodeSocketGeometry" => ctx.prog.push(GeoInstr::JoinGeometry { inputs: Vec::new() }),
        "NodeSocketCollection" => ctx.prog.push(GeoInstr::ConstCollection(None)),
        "NodeSocketObject" => ctx.prog.push(GeoInstr::ConstObject(None)),
        "NodeSocketString" => {
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ConstString(
                    String::new(),
                ))))
        }
        s if s.contains("Int") || s.contains("Menu") => ctx.prog.push(GeoInstr::ConstInt(0)),
        s if s.contains("Bool") => ctx.prog.push(GeoInstr::ConstBool(false)),
        s if s.contains("Vector") || s.contains("Rotation") || s.contains("Color") => {
            ctx.prog.push(GeoInstr::ConstVec3([0.0; 3]))
        }
        _ => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
    }
}

pub(super) fn is_item_socket(s: &NodeSocketIr) -> bool {
    s.identifier != "__extend__"
}

/// Dispatches closure / list / bundle nodes. Returns `None` when `node` is not owned here.
pub(super) fn intercept_node(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "NodeClosureOutput" if out_ident == "Closure" => Some(define_closure(node, scope, ctx)),
        "NodeClosureInput" => {
            let bl = node
                .outputs
                .iter()
                .find(|s| s.identifier == out_ident)
                .map_or("NodeSocketFloat", |s| s.bl_idname.as_str());
            Some(default_reg(ctx, bl))
        }
        "NodeEvaluateClosure" => Some(lower_evaluate_closure(node, out_ident, scope, ctx, depth)),
        "GeometryNodeClosureToList" => Some(lists::lower_closure_to_list(
            node, out_ident, scope, ctx, depth,
        )),
        _ => imports::intercept_import_node(node, scope, ctx, depth)
            .or_else(|| lists::intercept_list_node(node, out_ident, scope, ctx, depth))
            .or_else(|| bundles::intercept_bundle_node(node, out_ident, scope, ctx, depth)),
    }
}

fn define_closure(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let id = u32::try_from(ctx.zones_vol.cb.closures.len()).unwrap_or(u32::MAX);
    ctx.zones_vol.cb.closures.push(ClosureDef {
        tree: scope.tree.name.clone(),
        out_node: node.name.clone(),
        inputs: scope.inputs.clone(),
        memo: scope.memo.clone(),
        primary: scope.node_primary_geo.clone(),
    });
    push_cb(ctx, CbInstr::ClosureValue { id })
}

/// Resolves the compile-time closure id carried by `reg`, if any.
pub(super) fn closure_id_of(ctx: &GeoLowerCtx<'_>, reg: GeoReg) -> Option<u32> {
    let GeoInstr::ZonesVol(zv) = ctx.prog.instructions.get(reg.0 as usize)? else {
        return None;
    };
    let ZonesVolInstr::Cb(cb) = zv.as_ref() else {
        return None;
    };
    match cb.as_ref() {
        CbInstr::ClosureValue { id } => Some(*id),
        _ => None,
    }
}

/// Passes the evaluate node's matching input (by item name) through to `out`, or yields a default.
fn pass_through(
    node: &GraphNodeIr,
    out: &NodeSocketIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let src = node
        .inputs
        .iter()
        .find(|s| s.identifier != "Closure" && is_item_socket(s) && s.name == out.name);
    match src {
        Some(s) => eval_geo_socket(node, s, scope, ctx, depth + 1),
        None => default_reg(ctx, &out.bl_idname),
    }
}

fn lower_evaluate_closure(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let Some(out_sock) = node.outputs.iter().find(|s| s.identifier == out_ident) else {
        return ctx.prog.push(GeoInstr::ConstFloat(0.0));
    };
    let closure_reg = node
        .inputs
        .iter()
        .find(|s| s.identifier == "Closure")
        .filter(|s| super::has_incoming_link(scope.tree, &node.name, &s.identifier))
        .map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
    let Some(id) = closure_reg.and_then(|r| closure_id_of(ctx, r)) else {
        if closure_reg.is_some() {
            let message = "the linked closure cannot be resolved at compile time";
            node_error(message.to_string(), node, scope, ctx);
        }
        return pass_through(node, out_sock, scope, ctx, depth);
    };
    let key = (scope.tree.name.clone(), node.name.clone());
    let cb = &ctx.zones_vol.cb;
    if cb.eval_stack.len() + cb.group_depth >= STACK_LIMIT {
        return pass_through(node, out_sock, scope, ctx, depth);
    }
    let Some(def) = ctx.zones_vol.cb.closures.get(id as usize).cloned() else {
        return pass_through(node, out_sock, scope, ctx, depth);
    };
    ctx.zones_vol.cb.eval_stack.push(key);
    let reg = inline_closure_output(node, out_sock, (id, &def), scope, ctx, depth);
    ctx.zones_vol.cb.eval_stack.pop();
    reg
}

/// Builds the body scope of `def` with its closure inputs bound to `args` (by item name).
pub(super) fn closure_body_scope<'a>(
    def: &ClosureDef,
    tree: &'a GeoTreeIr,
    in_node: Option<&GraphNodeIr>,
    out_node: &GraphNodeIr,
    args: &BTreeMap<String, GeoReg>,
) -> TreeScope<'a> {
    let body: BTreeSet<String> = in_node.map_or_else(BTreeSet::new, |i| {
        zones_vol::collect_zone_body_nodes(tree, &i.name, &out_node.name, false)
    });
    let mut memo = def.memo.clone();
    memo.retain(|(n, _), _| !body.contains(n) && in_node.is_none_or(|i| *n != i.name));
    let mut primary = def.primary.clone();
    primary.retain(|n, _| !body.contains(n));
    if let Some(i) = in_node {
        for sock in i.outputs.iter().filter(|s| is_item_socket(s)) {
            if let Some(&reg) = args.get(&sock.name) {
                memo.insert((i.name.clone(), sock.identifier.clone()), reg);
            }
        }
    }
    TreeScope {
        tree,
        inputs: def.inputs.clone(),
        memo,
        node_primary_geo: primary,
        resolving: BTreeSet::new(),
    }
}

/// Resolves a closure definition and its tree nodes for `closure_reg`.
pub(super) fn resolve_closure<'a>(
    ctx: &GeoLowerCtx<'a>,
    closure_reg: GeoReg,
) -> Option<(ClosureDef, &'a GeoTreeIr)> {
    let id = closure_id_of(ctx, closure_reg)?;
    let def = ctx.zones_vol.cb.closures.get(id as usize)?.clone();
    let project = ctx.project;
    let tree = project.geo_trees.get(&def.tree)?;
    Some((def, tree))
}

fn inline_closure_output(
    node: &GraphNodeIr,
    out_sock: &NodeSocketIr,
    (id, def): (u32, &ClosureDef),
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let project = ctx.project;
    let Some(tree) = project.geo_trees.get(&def.tree) else {
        return pass_through(node, out_sock, scope, ctx, depth);
    };
    let Some(out_node) = find_geo_node(tree, &def.out_node) else {
        return pass_through(node, out_sock, scope, ctx, depth);
    };
    let in_node = zones_vol::find_paired_input(tree, "NodeClosureInput", out_node);
    let mut args = BTreeMap::new();
    if let Some(i) = in_node {
        for isock in i.outputs.iter().filter(|s| is_item_socket(s)) {
            let provided = node
                .inputs
                .iter()
                .find(|s| s.identifier != "Closure" && is_item_socket(s) && s.name == isock.name);
            let reg = match provided {
                Some(s) => eval_geo_socket(node, s, scope, ctx, depth + 1),
                None => default_reg(ctx, &isock.bl_idname),
            };
            args.insert(isock.name.clone(), reg);
        }
    }
    let Some(target) = out_node
        .inputs
        .iter()
        .find(|s| is_item_socket(s) && s.name == out_sock.name)
    else {
        return default_reg(ctx, &out_sock.bl_idname);
    };
    let live = live_definition(def, scope);
    let mut body_scope = closure_body_scope(&live, tree, in_node, out_node, &args);
    let body_key: BodyKey = (
        id,
        scope.tree.name.clone(),
        node.name.clone(),
        args.values().copied().collect(),
    );
    if let Some((memo, primary)) = ctx.zones_vol.cb.bodies.get(&body_key) {
        body_scope
            .memo
            .extend(memo.iter().map(|(k, &v)| (k.clone(), v)));
        body_scope
            .node_primary_geo
            .extend(primary.iter().map(|(k, &v)| (k.clone(), v)));
    }
    let reg = eval_geo_socket(out_node, target, &mut body_scope, ctx, depth + 1);
    ctx.zones_vol
        .cb
        .bodies
        .insert(body_key, (body_scope.memo, body_scope.node_primary_geo));
    reg
}

/// The closure definition as seen from `scope`. A closure evaluated in the tree instance that
/// defined it sees every node lowered there since the definition (for example a Capture
/// Attribute feeding both the body and the evaluated geometry), so those nodes are shared
/// instead of lowered again with fresh anonymous attribute names.
fn live_definition(def: &ClosureDef, scope: &TreeScope<'_>) -> ClosureDef {
    let mut live = def.clone();
    if scope.tree.name == def.tree && scope.inputs == def.inputs {
        for (key, &reg) in &scope.memo {
            live.memo.entry(key.clone()).or_insert(reg);
        }
        for (name, &reg) in &scope.node_primary_geo {
            live.primary.entry(name.clone()).or_insert(reg);
        }
    }
    live
}
