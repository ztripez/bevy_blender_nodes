//! Lowering, interpreter execution, and Rust SSA codegen for Geometry Nodes zones,
//! dynamic strings/lists/bundles, importers, sparse voxel grids, Grease Pencil, and XPBD.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GeoSsaProgram, GraphNodeIr, SocketValue,
    TreeScope, eval_geo_node_out, eval_geo_socket, eval_geo_socket_in, eval_geo_socket_optional,
    node_prop_str, parse_attr_storage_type, parse_domain, scene_time, strings,
    unsupported_operation,
};
use crate::analysis::CompiledAssetBundle;
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::interpreter::{EvalContext, FieldVal, InterpState};
use bevy_blender_nodes_core::domain::{AttrColumn, GeoData};
use bevy_blender_nodes_core::volume::{self, DynType, DynamicVal, GeoList};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, NodeSocketIr};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

mod foreach_emit;
mod image_ops;
pub(super) mod string_ops;
mod text_ops;

pub use image_ops::ImageSampler;

pub use string_ops::StringOpKind;

/// Descriptor of one paired state item crossing a zone boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneItemDesc {
    /// Blender socket identifier (`Item_0`, `Item_1`, ...).
    pub socket_id: String,
    /// Socket display name.
    pub name: String,
    /// Runtime dynamic storage type.
    pub dyn_type: DynType,
    /// Geometry attribute domain used when capturing field items onto zone geometry.
    pub domain: AttrDomainIr,
    /// Internal anonymous attribute name allocated for per-element zone state capture.
    pub attr_name: String,
}

/// Generated geometry group descriptor inside a [`ZonesVolInstr::ForeachZoneRun`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeachGenFieldDesc {
    /// Output slot index inside the zone run result list.
    pub out_idx: usize,
    /// Anonymous attribute name stored onto each iteration's generated geometry.
    pub attr_name: String,
    /// Evaluation domain on generated geometry.
    pub domain: AttrDomainIr,
    /// Dynamic field storage type.
    pub dyn_type: DynType,
    /// Body register evaluating this field over the generated piece.
    pub field_reg: GeoReg,
}

/// One generated geometry stream plus its trailing attribute fields inside a Foreach zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeachGenGroup {
    /// Output slot index of the joined generated geometry in the zone run result list.
    pub geo_out_idx: usize,
    /// Body register producing each iteration's geometry piece.
    pub geo_reg: GeoReg,
    /// Trailing non-geometry generation fields captured onto `geo_reg` before join.
    pub fields: Vec<ForeachGenFieldDesc>,
}

/// SSA instructions handled by `zones_vol` and delegated via [`GeoInstr::ZonesVol`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ZonesVolInstr {
    /// UTF-8 string literal constant.
    ConstString(String),
    /// Loop-carried geometry item `item_idx` read inside zone `slot`.
    ZoneInputGeo { slot: u32, item_idx: usize },
    /// Loop-carried non-geometry item `item_idx` read inside zone `slot`.
    ZoneInputItem {
        slot: u32,
        item_idx: usize,
        attr_name: String,
        dyn_type: DynType,
    },
    /// Zero-based iteration counter inside a Repeat zone body.
    ZoneIteration { slot: u32 },
    /// Delta time inside a Simulation zone step (`0.0` at `frame_start`, `1.0 / fps` afterward).
    SimDeltaTime { slot: u32 },
    /// Scene time (`Frame` or `Seconds`) driven by Simulation zone step counter.
    SimSceneFrame {
        slot: u32,
        is_seconds: bool,
        fps: f32,
    },
    /// Multi-item bounded `RepeatZone` (`0..=1024` iterations).
    RepeatZoneRun {
        slot: u32,
        iterations: GeoReg,
        items: Vec<ZoneItemDesc>,
        init_regs: Vec<GeoReg>,
        body_start: GeoReg,
        body_out_regs: Vec<GeoReg>,
        body_max_reg: GeoReg,
    },
    /// Multi-item `SimulationZone` stepped over `start_frame..=end_frame`.
    SimulationZoneRun {
        slot: u32,
        start_frame: i32,
        end_frame_static: i32,
        end_frame_reg: Option<GeoReg>,
        fps: f32,
        items: Vec<ZoneItemDesc>,
        init_regs: Vec<GeoReg>,
        skip_reg: Option<GeoReg>,
        body_start: GeoReg,
        body_out_regs: Vec<GeoReg>,
        body_max_reg: GeoReg,
    },
    /// Extracts geometry output item `item_idx` from a zone run result list.
    ZoneExtractGeo { zone_run: GeoReg, item_idx: usize },
    /// Extracts non-geometry output item `item_idx` from a zone run result list (or context attr).
    ZoneExtractItem {
        zone_run: GeoReg,
        item_idx: usize,
        attr_name: String,
        dyn_type: DynType,
    },
    /// `FunctionNodeValueToString` (scalar float/int formatted to string).
    ValueToString {
        is_int: bool,
        value: GeoReg,
        a: GeoReg,
        b: GeoReg,
    },
    /// `GeometryNodeStringJoin` with dynamic string inputs.
    StringJoin {
        delimiter: GeoReg,
        strings: Vec<GeoReg>,
    },
    /// `FunctionNodeSplitString` or `FunctionNodeStringToValue`.
    StringOp {
        /// Operation and selected output.
        op: StringOpKind,
        /// Input string.
        text: GeoReg,
        /// Separator (split) or base (integer parse); unused for float parsing.
        arg: GeoReg,
    },
    /// Geometry `Image Texture` (`Color` or `Alpha` output).
    ImageTexture {
        /// Image and sampling settings.
        sampler: Box<ImageSampler>,
        /// Texture coordinate field.
        vector: GeoReg,
    },
    /// `FunctionNodeFormatString`.
    FormatString {
        format: GeoReg,
        item_names: Vec<String>,
        item_regs: Vec<GeoReg>,
    },
    /// `GeometryNodeStoreNamedAttribute` when `Name` is dynamically evaluated.
    StoreNamedAttributeDynName {
        geo: GeoReg,
        domain: AttrDomainIr,
        selection: Option<GeoReg>,
        name: GeoReg,
        value: GeoReg,
        ty: AttrStorageType,
    },
    /// `GeometryNodeSwitch` on dynamic values (`String`, `List`, `Bundle`, `Grid`, `Matrix`).
    SwitchDyn {
        cond: GeoReg,
        if_false: GeoReg,
        if_true: GeoReg,
    },
    /// `GeometryNodeIndexSwitch` on dynamic values.
    IndexSwitchDyn {
        index: GeoReg,
        branches: Vec<GeoReg>,
    },
    /// Element index inside a Foreach Geometry Element zone body.
    ForeachInputIndex { slot: u32 },
    /// Single-element geometry extracted for the active Foreach iteration.
    ForeachInputElementGeo { slot: u32 },
    /// Sampled per-element input field inside a Foreach zone body.
    ForeachInputFieldItem {
        slot: u32,
        item_idx: usize,
        dyn_type: DynType,
    },
    /// `GeometryNodeForeachGeometryElementInput` / `Output` zone execution.
    ForeachZoneRun {
        slot: u32,
        domain: AttrDomainIr,
        geo: GeoReg,
        selection: Option<GeoReg>,
        input_regs: Vec<GeoReg>,
        main_items: Vec<ZoneItemDesc>,
        main_out_regs: Vec<GeoReg>,
        gen_groups: Vec<ForeachGenGroup>,
        total_out_count: usize,
        body_start: GeoReg,
        body_max_reg: GeoReg,
    },
    /// `GeometryNodeIndexOfNearest` (`Index` output).
    IndexOfNearestIndex { position: GeoReg, group_id: GeoReg },
    /// `GeometryNodeIndexOfNearest` (`Has Neighbor` output).
    IndexOfNearestHasNeighbor { position: GeoReg, group_id: GeoReg },
    /// Closure, list, bundle, and importer instructions (see [`super::closures_bundles`]).
    Cb(Box<super::closures_bundles::CbInstr>),
    /// Runtime string and text instructions (see [`string_ops::StrInstr`]).
    Str(Box<string_ops::StrInstr>),
}

impl ZonesVolInstr {
    /// Returns `true` when this instruction produces a [`GeoData`] stream.
    #[must_use]
    pub const fn produces_geometry(&self) -> bool {
        matches!(
            self,
            Self::ZoneInputGeo { .. }
                | Self::ZoneExtractGeo { .. }
                | Self::StoreNamedAttributeDynName { .. }
                | Self::ForeachInputElementGeo { .. }
        ) || matches!(self, Self::Cb(c) if c.produces_geometry())
            || matches!(self, Self::Str(s) if s.produces_geometry())
    }

    /// Returns `true` when this instruction is a CPU creation stage anchor.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(
            self,
            Self::RepeatZoneRun { .. }
                | Self::SimulationZoneRun { .. }
                | Self::ForeachZoneRun { .. }
                | Self::IndexOfNearestIndex { .. }
                | Self::IndexOfNearestHasNeighbor { .. }
        ) || matches!(self, Self::Cb(c) if c.is_creation_anchor())
            || matches!(self, Self::Str(s) if s.produces_geometry())
    }

    /// Returns all upstream SSA registers read by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::ConstString(_)
            | Self::ZoneInputGeo { .. }
            | Self::ZoneInputItem { .. }
            | Self::ZoneIteration { .. }
            | Self::SimDeltaTime { .. }
            | Self::SimSceneFrame { .. }
            | Self::ForeachInputIndex { .. }
            | Self::ForeachInputElementGeo { .. }
            | Self::ForeachInputFieldItem { .. } => Vec::new(),
            Self::RepeatZoneRun {
                iterations,
                init_regs,
                body_out_regs,
                ..
            } => {
                let mut regs = vec![*iterations];
                regs.extend_from_slice(init_regs);
                regs.extend_from_slice(body_out_regs);
                regs
            }
            Self::SimulationZoneRun {
                end_frame_reg,
                init_regs,
                skip_reg,
                body_out_regs,
                ..
            } => simulation_zone_operand_regs(*end_frame_reg, *skip_reg, init_regs, body_out_regs),
            Self::ForeachZoneRun {
                geo,
                selection,
                input_regs,
                main_out_regs,
                gen_groups,
                ..
            } => foreach_zone_operand_regs(*geo, *selection, input_regs, main_out_regs, gen_groups),
            Self::ZoneExtractGeo { zone_run, .. } | Self::ZoneExtractItem { zone_run, .. } => {
                vec![*zone_run]
            }
            Self::ValueToString { value, a, b, .. } => vec![*value, *a, *b],
            Self::StringOp { text, arg, .. } => vec![*text, *arg],
            Self::ImageTexture { vector, .. } => vec![*vector],
            Self::StringJoin { delimiter, strings } => {
                let mut regs = vec![*delimiter];
                regs.extend_from_slice(strings);
                regs
            }
            Self::FormatString {
                format, item_regs, ..
            } => {
                let mut regs = vec![*format];
                regs.extend_from_slice(item_regs);
                regs
            }
            Self::StoreNamedAttributeDynName {
                geo,
                selection,
                name,
                value,
                ..
            } => {
                let mut regs = vec![*geo, *name, *value];
                if let Some(s) = selection {
                    regs.push(*s);
                }
                regs
            }
            Self::SwitchDyn {
                cond,
                if_false,
                if_true,
            } => vec![*cond, *if_false, *if_true],
            Self::IndexSwitchDyn { index, branches } => {
                let mut regs = vec![*index];
                regs.extend_from_slice(branches);
                regs
            }
            Self::IndexOfNearestIndex { position, group_id }
            | Self::IndexOfNearestHasNeighbor { position, group_id } => vec![*position, *group_id],
            Self::Cb(c) => c.operand_regs(),
            Self::Str(s) => s.operand_regs(),
        }
    }

    /// Returns `(body_start, body_max_reg)` if this instruction owns an inline zone body region.
    #[must_use]
    pub const fn zone_body_range(&self) -> Option<(GeoReg, GeoReg)> {
        match self {
            Self::RepeatZoneRun {
                body_start,
                body_max_reg,
                ..
            }
            | Self::SimulationZoneRun {
                body_start,
                body_max_reg,
                ..
            }
            | Self::ForeachZoneRun {
                body_start,
                body_max_reg,
                ..
            } => Some((*body_start, *body_max_reg)),
            Self::Cb(c) => c.zone_body_range(),
            _ => None,
        }
    }
}

fn simulation_zone_operand_regs(
    end_frame_reg: Option<GeoReg>,
    skip_reg: Option<GeoReg>,
    init_regs: &[GeoReg],
    body_out_regs: &[GeoReg],
) -> Vec<GeoReg> {
    let mut regs = Vec::new();
    if let Some(r) = end_frame_reg {
        regs.push(r);
    }
    if let Some(r) = skip_reg {
        regs.push(r);
    }
    regs.extend_from_slice(init_regs);
    regs.extend_from_slice(body_out_regs);
    regs
}

fn foreach_zone_operand_regs(
    geo: GeoReg,
    selection: Option<GeoReg>,
    input_regs: &[GeoReg],
    main_out_regs: &[GeoReg],
    gen_groups: &[ForeachGenGroup],
) -> Vec<GeoReg> {
    let mut regs = vec![geo];
    if let Some(s) = selection {
        regs.push(s);
    }
    regs.extend_from_slice(input_regs);
    regs.extend_from_slice(main_out_regs);
    for grp in gen_groups {
        regs.push(grp.geo_reg);
        for f in &grp.fields {
            regs.push(f.field_reg);
        }
    }
    regs
}

/// Per-lowering state extension attached to [`GeoLowerCtx`].
#[derive(Debug, Default)]
pub(crate) struct LowerExt {
    next_zone_slot: u32,
    sim_stack: Vec<(u32, f32)>,
    pub(super) cb: super::closures_bundles::CbLower,
}

impl LowerExt {
    pub(super) fn alloc_slot(&mut self) -> u32 {
        let s = self.next_zone_slot;
        self.next_zone_slot += 1;
        s
    }
}

/// Per-interpreter runtime state extension attached to [`InterpState`].
#[derive(Debug, Default)]
pub(crate) struct InterpExt {
    zone_items: BTreeMap<u32, Vec<DynamicVal>>,
    pub(super) zone_iter: BTreeMap<u32, i32>,
    sim_dt: BTreeMap<u32, f32>,
    sim_frame: BTreeMap<u32, f32>,
    foreach_elem: BTreeMap<u32, Arc<GeoData>>,
    pub(super) dyn_cache: BTreeMap<GeoReg, DynamicVal>,
}

/// Collects all SSA body registers owned by any `RepeatZone`, `RepeatZoneRun`, or `SimulationZoneRun`
/// within `region_regs` so outer regions skip emitting loop bodies inline.
#[must_use]
pub(crate) fn collect_owned_body_regs(
    prog: &GeoSsaProgram,
    region_regs: impl IntoIterator<Item = GeoReg>,
) -> BTreeSet<GeoReg> {
    let mut owned = BTreeSet::new();
    for r in region_regs {
        match prog.instructions.get(r.0 as usize) {
            Some(GeoInstr::RepeatZone {
                body_start,
                body_out_geo,
                ..
            }) => {
                for idx in body_start.0..=body_out_geo.0 {
                    owned.insert(GeoReg(idx));
                }
            }
            Some(GeoInstr::ZonesVol(zv)) => {
                if let Some((start, max)) = zv.zone_body_range()
                    && start.0 <= max.0
                {
                    for idx in start.0..=max.0 {
                        owned.insert(GeoReg(idx));
                    }
                }
            }
            _ => {}
        }
    }
    owned
}

/// Checks collection reachability across [`ZonesVolInstr`] operands.
pub(crate) fn may_reference_collection(zv: &ZonesVolInstr, prog: &GeoSsaProgram) -> bool {
    match zv {
        ZonesVolInstr::ZoneInputGeo { .. } | ZonesVolInstr::ForeachInputElementGeo { .. } => true,
        ZonesVolInstr::ZoneExtractGeo { zone_run, .. } => {
            if let Some(GeoInstr::ZonesVol(inner)) = prog.instructions.get(zone_run.0 as usize) {
                inner.operand_regs().into_iter().any(|r| {
                    prog.instructions
                        .get(r.0 as usize)
                        .is_some_and(GeoInstr::produces_geometry)
                })
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Converts a Blender socket `bl_idname` to [`DynType`].
#[must_use]
pub fn dyn_type_from_socket(bl_idname: &str) -> DynType {
    match bl_idname {
        "NodeSocketGeometry" => DynType::Geometry,
        "NodeSocketInt" => DynType::Int,
        "NodeSocketBool" => DynType::Bool,
        "NodeSocketVector" => DynType::Vec3,
        "NodeSocketColor" => DynType::Color,
        "NodeSocketRotation" => DynType::Rotation,
        "NodeSocketMatrix" => DynType::Matrix,
        "NodeSocketString" => DynType::String,
        "NodeSocketObject" => DynType::Object,
        "NodeSocketCollection" => DynType::Collection,
        "NodeSocketMaterial" => DynType::Material,
        "NodeSocketImage" => DynType::Image,
        "NodeSocketMenu" => DynType::Menu,
        "NodeSocketClosure" => DynType::Closure,
        "NodeSocketBundle" => DynType::Bundle,
        _ => DynType::Float,
    }
}

fn dyn_type_is_capturable(ty: &DynType) -> bool {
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

fn dyn_type_to_rust_kind(ty: &DynType) -> RustValKind {
    match ty {
        DynType::Geometry => RustValKind::Geo,
        DynType::Float => RustValKind::Float,
        DynType::Int | DynType::Menu => RustValKind::Int,
        DynType::Bool => RustValKind::Bool,
        DynType::Vec3 => RustValKind::Vec3,
        DynType::Rotation => RustValKind::Quat,
        _ => RustValKind::Dyn,
    }
}

fn is_dyn_instr(prog: &GeoSsaProgram, r: GeoReg) -> bool {
    matches!(
        prog.instructions.get(r.0 as usize),
        Some(GeoInstr::ZonesVol(zv)) if matches!(
            zv.as_ref(),
            ZonesVolInstr::ConstString(_)
                | ZonesVolInstr::ValueToString { .. }
                | ZonesVolInstr::StringJoin { .. }
                | ZonesVolInstr::FormatString { .. }
                | ZonesVolInstr::StringOp {
                    op: StringOpKind::Split,
                    ..
                }
                | ZonesVolInstr::SwitchDyn { .. }
                | ZonesVolInstr::IndexSwitchDyn { .. }
        ) || matches!(zv.as_ref(), ZonesVolInstr::Cb(cb) if cb.is_cached_dyn())
            || matches!(zv.as_ref(), ZonesVolInstr::Str(s) if !s.produces_geometry())
    )
}

// ============================================================================
// Lowering
// ============================================================================

/// Intercepts nodes owned by `zones_vol` during `eval_geo_node_out` (called after `options::validate`
/// and BEFORE `strings::query` so dynamic string inputs never trigger static string errors).
pub(super) fn intercept_node(
    node: &GraphNodeIr,
    out_ident: &str,
    _out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeInputSceneTime" => {
            let &(slot, fps) = ctx.zones_vol.sim_stack.last()?;
            Some(
                ctx.prog
                    .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::SimSceneFrame {
                        slot,
                        is_seconds: out_ident == "Seconds",
                        fps,
                    }))),
            )
        }
        "GeometryNodeRepeatInput" | "GeometryNodeSimulationInput" => {
            if let Some(sock) = node.inputs.iter().find(|s| s.identifier == out_ident) {
                Some(eval_geo_socket(node, sock, scope, ctx, depth + 1))
            } else if out_ident == "Iteration" {
                Some(ctx.prog.push(GeoInstr::ConstInt(0)))
            } else {
                Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)))
            }
        }
        "GeometryNodeRepeatOutput" => Some(lower_repeat_zone(node, out_ident, scope, ctx, depth)),
        "GeometryNodeSimulationOutput" => {
            Some(lower_simulation_zone(node, out_ident, scope, ctx, depth))
        }
        "GeometryNodeForeachGeometryElementInput" => {
            if let Some(sock) = node.inputs.iter().find(|s| s.identifier == out_ident) {
                Some(eval_geo_socket(node, sock, scope, ctx, depth + 1))
            } else if out_ident == "Index" {
                Some(ctx.prog.push(GeoInstr::ConstInt(0)))
            } else {
                Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)))
            }
        }
        "GeometryNodeForeachGeometryElementOutput" => {
            Some(lower_foreach_zone(node, out_ident, scope, ctx, depth))
        }
        _ => intercept_query_or_dyn_name(node, out_ident, scope, ctx, depth),
    }
}

fn intercept_query_or_dyn_name(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeIndexOfNearest" => {
            let position = eval_geo_socket_optional(node, "Position", scope, ctx, depth + 1)
                .unwrap_or_else(|| ctx.prog.push(GeoInstr::FieldPosition));
            let group_id = eval_geo_socket_optional(node, "Group ID", scope, ctx, depth + 1)
                .unwrap_or_else(|| ctx.prog.push(GeoInstr::ConstInt(0)));
            let instr = if out_ident == "Has Neighbor" {
                ZonesVolInstr::IndexOfNearestHasNeighbor { position, group_id }
            } else {
                ZonesVolInstr::IndexOfNearestIndex { position, group_id }
            };
            Some(ctx.prog.push(GeoInstr::ZonesVol(Box::new(instr))))
        }
        "GeometryNodeStoreNamedAttribute" => {
            if strings::input(scope.tree, node, "Name").is_ok() {
                return None;
            }
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let name = eval_geo_socket_in(node, "Name", 2, scope, ctx, depth + 1);
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let ty = parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
            let value = eval_geo_socket_in(node, "Value", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::ZonesVol(Box::new(
                ZonesVolInstr::StoreNamedAttributeDynName {
                    geo,
                    domain,
                    selection,
                    name,
                    value,
                    ty,
                },
            ))))
        }
        _ => intercept_string_or_switch(node, scope, ctx, depth)
            .or_else(|| string_ops::lower(node, out_ident, scope, ctx, depth))
            .or_else(|| string_ops::lower_str(node, scope, ctx, depth))
            .or_else(|| text_ops::lower(node, out_ident, scope, ctx, depth))
            .or_else(|| string_ops::lower_collection_children(node, out_ident, scope, ctx, depth))
            .or_else(|| string_ops::lower_import_vdb(node, scope, ctx))
            .or_else(|| image_ops::lower(node, out_ident, scope, ctx, depth))
            .or_else(|| {
                super::closures_bundles::intercept_node(node, out_ident, scope, ctx, depth)
            }),
    }
}

/// Lowers `FunctionNodeValueToString`.
fn lower_value_to_string(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let is_int = node_prop_str(node, "data_type", "FLOAT") == "INT"
        || node
            .inputs
            .first()
            .is_some_and(|s| s.bl_idname == "NodeSocketInt");
    let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
    let a = if is_int {
        eval_geo_socket_in(node, "Base", 2, scope, ctx, depth + 1)
    } else {
        eval_geo_socket_in(node, "Decimals", 1, scope, ctx, depth + 1)
    };
    let b = if is_int {
        eval_geo_socket_in(node, "Padding", 3, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::ConstInt(0))
    };
    // A list operand formats each of its items, giving a list of strings.
    let value_ty = if is_int { DynType::Int } else { DynType::Float };
    let mut operands = [(value, value_ty), (a, DynType::Int), (b, DynType::Int)];
    let count = super::list_broadcast::per_item_operands(ctx.prog, &mut operands);
    let [(value, _), (a, _), (b, _)] = operands;
    let text = ctx
        .prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ValueToString {
            is_int,
            value,
            a,
            b,
        })));
    count.map_or(text, |count| {
        super::list_broadcast::per_item_list(ctx.prog, count, text, DynType::String)
    })
}

fn intercept_string_or_switch(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeInputString" => Some(ctx.prog.push(GeoInstr::ZonesVol(Box::new(
            ZonesVolInstr::ConstString(node_prop_str(node, "string", "").to_string()),
        )))),
        "FunctionNodeValueToString" => Some(lower_value_to_string(node, scope, ctx, depth)),
        "GeometryNodeStringJoin" => {
            let delimiter = eval_geo_socket_in(node, "Delimiter", 0, scope, ctx, depth + 1);
            let mut joined = Vec::new();
            for sock in &node.inputs {
                if sock.identifier == "Delimiter" || sock.identifier == "__extend__" {
                    continue;
                }
                let mut links: Vec<_> = scope
                    .tree
                    .links
                    .iter()
                    .filter(|l| l.to_node == node.name && l.to_socket == sock.identifier)
                    .cloned()
                    .collect();
                links.sort_by_key(|l| l.multi_input_sort_id);
                if links.is_empty() {
                    joined.push(eval_geo_socket(node, sock, scope, ctx, depth + 1));
                } else {
                    for link in links {
                        joined.push(eval_geo_node_out(
                            &link.from_node,
                            &link.from_socket,
                            scope,
                            ctx,
                            depth + 1,
                        ));
                    }
                }
            }
            joined.push(delimiter);
            if string_ops::reject_lists(node, &joined, scope, ctx) {
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            }
            joined.pop();
            Some(
                ctx.prog
                    .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::StringJoin {
                        delimiter,
                        strings: joined,
                    }))),
            )
        }
        "FunctionNodeFormatString" => {
            let format = eval_geo_socket_in(node, "Format", 0, scope, ctx, depth + 1);
            let mut item_names = Vec::new();
            let mut item_regs = Vec::new();
            for sock in &node.inputs {
                if sock.identifier == "Format" || sock.identifier == "__extend__" {
                    continue;
                }
                item_names.push(sock.name.clone());
                item_regs.push(eval_geo_socket(node, sock, scope, ctx, depth + 1));
            }
            if string_ops::reject_lists(node, &item_regs, scope, ctx) {
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            }
            Some(
                ctx.prog
                    .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::FormatString {
                        format,
                        item_names,
                        item_regs,
                    }))),
            )
        }
        "GeometryNodeSwitch" => intercept_switch_dyn(node, scope, ctx, depth),
        "GeometryNodeIndexSwitch" => intercept_index_switch(node, scope, ctx, depth),
        _ => None,
    }
}

fn intercept_switch_dyn(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let ty_str = node_prop_str(node, "input_type", "GEOMETRY");
    if !matches!(ty_str, "STRING" | "MATRIX" | "BUNDLE" | "CLOSURE") {
        return None;
    }
    let cond = eval_geo_socket_in(node, "Switch", 0, scope, ctx, depth + 1);
    let fs = node
        .inputs
        .iter()
        .find(|s| s.identifier == "False")
        .or_else(|| node.inputs.get(1))?;
    let ts = node
        .inputs
        .iter()
        .find(|s| s.identifier == "True")
        .or_else(|| node.inputs.get(2))?;
    let if_false = eval_geo_socket(node, fs, scope, ctx, depth + 1);
    let if_true = eval_geo_socket(node, ts, scope, ctx, depth + 1);
    if ty_str == "STRING" || is_dyn_instr(ctx.prog, if_false) || is_dyn_instr(ctx.prog, if_true) {
        Some(
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::SwitchDyn {
                    cond,
                    if_false,
                    if_true,
                }))),
        )
    } else {
        None
    }
}

fn intercept_index_switch(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let ty_str = node_prop_str(node, "data_type", "GEOMETRY");
    if !matches!(ty_str, "STRING" | "MATRIX" | "BUNDLE" | "CLOSURE") {
        return None;
    }
    let index = eval_geo_socket_in(node, "Index", 0, scope, ctx, depth + 1);
    let mut branches = Vec::new();
    for sock in &node.inputs {
        if !matches!(sock.identifier.as_str(), "Index" | "__extend__") {
            branches.push(eval_geo_socket(node, sock, scope, ctx, depth + 1));
        }
    }
    Some(ctx.prog.push(GeoInstr::ZonesVol(Box::new(
        ZonesVolInstr::IndexSwitchDyn { index, branches },
    ))))
}

pub(super) fn find_paired_input<'a>(
    tree: &'a GeoTreeIr,
    input_idname: &str,
    zone_out: &GraphNodeIr,
) -> Option<&'a GraphNodeIr> {
    let inputs = tree.nodes.iter().filter(|n| n.bl_idname == input_idname);
    inputs
        .clone()
        .find(|n| n.paired_output_node.as_deref() == Some(zone_out.name.as_str()))
        .or_else(|| {
            let mut unpaired = inputs.filter(|n| n.paired_output_node.is_none());
            let first = unpaired.next()?;
            unpaired.next().is_none().then_some(first)
        })
}

/// Computes nodes inside `(zone_in .. zone_out)` reachable forward from `zone_in`, optionally
/// including upstream nodes feeding into that region that transitively depend on `SceneTime`.
pub(super) fn collect_zone_body_nodes(
    tree: &GeoTreeIr,
    zone_in_name: &str,
    zone_out_name: &str,
    include_scene_time: bool,
) -> BTreeSet<String> {
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut rev: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for link in &tree.links {
        adj.entry(link.from_node.as_str())
            .or_default()
            .push(link.to_node.as_str());
        rev.entry(link.to_node.as_str())
            .or_default()
            .push(link.from_node.as_str());
    }

    let mut fwd = BTreeSet::new();
    let mut queue = Vec::new();
    if let Some(nexts) = adj.get(zone_in_name) {
        for &n in nexts {
            if n != zone_out_name && fwd.insert(n.to_string()) {
                queue.push(n.to_string());
            }
        }
    }
    while let Some(u) = queue.pop() {
        if let Some(nexts) = adj.get(u.as_str()) {
            for &v in nexts {
                if v != zone_out_name && v != zone_in_name && fwd.insert(v.to_string()) {
                    queue.push(v.to_string());
                }
            }
        }
    }

    if !include_scene_time {
        return fwd;
    }

    // Mark every node transitively depending on `GeometryNodeInputSceneTime`.
    let mut time_deps = BTreeSet::new();
    let mut tq = Vec::new();
    for n in &tree.nodes {
        if n.bl_idname == "GeometryNodeInputSceneTime" && time_deps.insert(n.name.clone()) {
            tq.push(n.name.clone());
        }
    }
    while let Some(u) = tq.pop() {
        if let Some(nexts) = adj.get(u.as_str()) {
            for &v in nexts {
                if v != zone_out_name && time_deps.insert(v.to_string()) {
                    tq.push(v.to_string());
                }
            }
        }
    }
    if time_deps.is_empty() {
        return fwd;
    }

    // Walk backward from `fwd ∪ {zone_out}` and pull any external `time_deps` nodes into `fwd`.
    let mut backward = BTreeSet::new();
    let mut bq: Vec<String> = fwd.iter().cloned().collect();
    bq.push(zone_out_name.to_string());
    while let Some(v) = bq.pop() {
        if let Some(prevs) = rev.get(v.as_str()) {
            for &u in prevs {
                if u != zone_in_name && u != zone_out_name && backward.insert(u.to_string()) {
                    bq.push(u.to_string());
                }
            }
        }
    }
    for n in backward {
        if time_deps.contains(&n) {
            fwd.insert(n);
        }
    }
    fwd
}

/// Pre-lowers every link crossing from outside `in_body` into `in_body` (or `zone_out`) in outer
/// `scope` BEFORE emitting zone body instructions, then builds `body_scope` inheriting outer memos.
pub(super) fn prepare_zone_body_scope<'a>(
    in_body: &BTreeSet<String>,
    zone_in_name: &str,
    zone_out_name: &str,
    scope: &mut TreeScope<'a>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> TreeScope<'a> {
    let border_links: Vec<_> = scope
        .tree
        .links
        .iter()
        .filter(|l| {
            (in_body.contains(&l.to_node) || l.to_node == zone_out_name)
                && l.from_node != zone_in_name
                && !in_body.contains(&l.from_node)
                && l.from_node != zone_out_name
        })
        .cloned()
        .collect();
    for link in border_links {
        let _ = eval_geo_node_out(&link.from_node, &link.from_socket, scope, ctx, depth + 1);
    }

    let mut body_memo = BTreeMap::new();
    for ((n, s), &r) in &scope.memo {
        if !in_body.contains(n) && n != zone_in_name && n != zone_out_name {
            body_memo.insert((n.clone(), s.clone()), r);
        }
    }
    let mut body_primary = BTreeMap::new();
    for (n, &r) in &scope.node_primary_geo {
        if !in_body.contains(n) && n != zone_in_name && n != zone_out_name {
            body_primary.insert(n.clone(), r);
        }
    }
    TreeScope {
        tree: scope.tree,
        inputs: scope.inputs.clone(),
        memo: body_memo,
        node_primary_geo: body_primary,
        resolving: scope.resolving.clone(),
    }
}

fn collect_paired_items(
    zone_in: &GraphNodeIr,
    zone_out: &GraphNodeIr,
    skip_out_ids: &[&str],
    slot: u32,
) -> (Vec<ZoneItemDesc>, Vec<NodeSocketIr>, Vec<NodeSocketIr>) {
    let mut items = Vec::new();
    let mut in_socks = Vec::new();
    let mut out_socks = Vec::new();
    for out_sock in &zone_out.inputs {
        if out_sock.identifier == "__extend__"
            || skip_out_ids.contains(&out_sock.identifier.as_str())
        {
            continue;
        }
        let in_sock = zone_in
            .inputs
            .iter()
            .find(|s| s.identifier == out_sock.identifier)
            .cloned()
            .unwrap_or_else(|| out_sock.clone());
        let dom = AttrDomainIr::Point;
        let idx = items.len();
        items.push(ZoneItemDesc {
            socket_id: out_sock.identifier.clone(),
            name: out_sock.name.clone(),
            dyn_type: dyn_type_from_socket(&out_sock.bl_idname),
            domain: dom,
            attr_name: format!("_cap_zone_{slot}_{idx}"),
        });
        in_socks.push(in_sock);
        out_socks.push(out_sock.clone());
    }
    (items, in_socks, out_socks)
}

/// Gives grid and list items the type their initial values carry, and returns which items are
/// grids. A grid item travels like geometry, and a list item carries the whole list from one
/// iteration to the next.
fn mark_value_items(
    items: &mut [ZoneItemDesc],
    init_regs: &[GeoReg],
    prog: &GeoSsaProgram,
) -> Vec<bool> {
    let grid_items: Vec<bool> = init_regs
        .iter()
        .map(|&r| super::volume_ops::is_grid(prog, r))
        .collect();
    for ((item, &init), &grid) in items.iter_mut().zip(init_regs).zip(&grid_items) {
        if grid {
            item.dyn_type = DynType::Geometry;
        } else if super::list_broadcast::is_list(prog, init) {
            item.dyn_type = DynType::List(Box::new(item.dyn_type.clone()));
        }
    }
    grid_items
}

fn lower_repeat_zone(
    repeat_out: &GraphNodeIr,
    requested_out_id: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let Some(repeat_in) = find_paired_input(scope.tree, "GeometryNodeRepeatInput", repeat_out)
    else {
        return unsupported_operation(
            "Repeat Zone output missing paired Repeat Input",
            repeat_out,
            scope,
            ctx,
        )
        .unwrap_or_else(|| ctx.prog.push(GeoInstr::InputGeometry));
    };

    let slot = ctx.zones_vol.alloc_slot();
    let (mut items, in_socks, out_socks) = collect_paired_items(repeat_in, repeat_out, &[], slot);

    let iterations = eval_geo_socket_in(repeat_in, "Iterations", 0, scope, ctx, depth + 1);
    let init_regs: Vec<GeoReg> = in_socks
        .iter()
        .map(|s| eval_geo_socket(repeat_in, s, scope, ctx, depth + 1))
        .collect();
    let grid_items = mark_value_items(&mut items, &init_regs, ctx.prog);

    let in_body = collect_zone_body_nodes(scope.tree, &repeat_in.name, &repeat_out.name, false);
    let mut body_scope = prepare_zone_body_scope(
        &in_body,
        &repeat_in.name,
        &repeat_out.name,
        scope,
        ctx,
        depth,
    );

    let body_start = GeoReg(ctx.prog.instructions.len() as u32);
    let loop_iter = ctx
        .prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ZoneIteration {
            slot,
        })));
    body_scope
        .memo
        .insert((repeat_in.name.clone(), "Iteration".to_string()), loop_iter);
    for (idx, item) in items.iter().enumerate() {
        let reg = if item.dyn_type == DynType::Geometry {
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ZoneInputGeo {
                    slot,
                    item_idx: idx,
                })))
        } else {
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ZoneInputItem {
                    slot,
                    item_idx: idx,
                    attr_name: item.attr_name.clone(),
                    dyn_type: item.dyn_type.clone(),
                })))
        };
        if grid_items[idx] {
            ctx.prog.grid_regs.insert(reg);
        }
        body_scope
            .memo
            .insert((repeat_in.name.clone(), item.socket_id.clone()), reg);
    }

    let body_out_regs: Vec<GeoReg> = out_socks
        .iter()
        .map(|s| eval_geo_socket(repeat_out, s, &mut body_scope, ctx, depth + 1))
        .collect();
    let body_max_reg = GeoReg((ctx.prog.instructions.len().saturating_sub(1)) as u32);

    // Refine item domain if the feedback expression directly reads a captured attribute on a domain.
    for (idx, &br) in body_out_regs.iter().enumerate() {
        if let Some(GeoInstr::FieldNamedAttribute {
            domain: Some(dom), ..
        }) = ctx.prog.instructions.get(br.0 as usize)
            && repeat_out.dynamic_items.is_empty()
        {
            items[idx].domain = *dom;
        }
    }

    let zone_run = ctx
        .prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::RepeatZoneRun {
            slot,
            iterations,
            items: items.clone(),
            init_regs,
            body_start,
            body_out_regs,
            body_max_reg,
        })));

    let requested = cache_zone_outputs(repeat_out, requested_out_id, &items, zone_run, scope, ctx);
    for (item, _) in items.iter().zip(&grid_items).filter(|(_, g)| **g) {
        let key = (repeat_out.name.clone(), item.socket_id.clone());
        if let Some(&reg) = scope.memo.get(&key) {
            ctx.prog.grid_regs.insert(reg);
        }
    }
    requested
}

fn sim_zone_timing(
    sim_in: &GraphNodeIr,
    sim_out: &GraphNodeIr,
    ctx: &mut GeoLowerCtx<'_>,
) -> (i32, i32, f32, Option<GeoReg>) {
    let start_frame = sim_out
        .properties
        .get("scene_frame_start")
        .or_else(|| sim_in.properties.get("scene_frame_start"))
        .map_or(1, |v| v.as_f32().round() as i32);
    let end_frame_static = sim_out
        .properties
        .get("scene_frame")
        .or_else(|| sim_in.properties.get("scene_frame"))
        .map_or(1, |v| v.as_f32().round() as i32);
    let fps = sim_out
        .properties
        .get("scene_fps")
        .or_else(|| sim_in.properties.get("scene_fps"))
        .map_or(24.0, SocketValue::as_f32)
        .max(1.0e-4);
    let end_frame_reg = scene_time::frame_input(ctx.project).map(|input| {
        ctx.prog.push(GeoInstr::InputParam {
            name: input.name,
            rust_ident: input.rust_ident,
            default_value: input.default_value.as_f32(),
            is_int: false,
            is_bool: false,
        })
    });
    (start_frame, end_frame_static, fps, end_frame_reg)
}

fn lower_simulation_zone(
    sim_out: &GraphNodeIr,
    requested_out_id: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let Some(sim_in) = find_paired_input(scope.tree, "GeometryNodeSimulationInput", sim_out) else {
        return unsupported_operation(
            "Simulation Zone output missing paired Simulation Input",
            sim_out,
            scope,
            ctx,
        )
        .unwrap_or_else(|| ctx.prog.push(GeoInstr::InputGeometry));
    };

    let slot = ctx.zones_vol.alloc_slot();
    let (mut items, in_socks, out_socks) = collect_paired_items(sim_in, sim_out, &["Skip"], slot);
    let (start_frame, end_frame_static, fps, end_frame_reg) = sim_zone_timing(sim_in, sim_out, ctx);

    let init_regs: Vec<GeoReg> = in_socks
        .iter()
        .map(|s| eval_geo_socket(sim_in, s, scope, ctx, depth + 1))
        .collect();

    let in_body = collect_zone_body_nodes(scope.tree, &sim_in.name, &sim_out.name, true);
    let mut body_scope =
        prepare_zone_body_scope(&in_body, &sim_in.name, &sim_out.name, scope, ctx, depth);

    let body_start = GeoReg(ctx.prog.instructions.len() as u32);
    let dt_reg = ctx
        .prog
        .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::SimDeltaTime {
            slot,
        })));
    body_scope
        .memo
        .insert((sim_in.name.clone(), "Delta Time".to_string()), dt_reg);

    for (idx, item) in items.iter().enumerate() {
        let reg = if item.dyn_type == DynType::Geometry {
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ZoneInputGeo {
                    slot,
                    item_idx: idx,
                })))
        } else {
            ctx.prog
                .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ZoneInputItem {
                    slot,
                    item_idx: idx,
                    attr_name: item.attr_name.clone(),
                    dyn_type: item.dyn_type.clone(),
                })))
        };
        body_scope
            .memo
            .insert((sim_in.name.clone(), item.socket_id.clone()), reg);
    }

    ctx.zones_vol.sim_stack.push((slot, fps));
    let skip_reg = eval_geo_socket_optional(sim_out, "Skip", &mut body_scope, ctx, depth + 1);
    let body_out_regs: Vec<GeoReg> = out_socks
        .iter()
        .map(|s| eval_geo_socket(sim_out, s, &mut body_scope, ctx, depth + 1))
        .collect();
    ctx.zones_vol.sim_stack.pop();
    let body_max_reg = GeoReg((ctx.prog.instructions.len().saturating_sub(1)) as u32);

    for (idx, &br) in body_out_regs.iter().enumerate() {
        if let Some(GeoInstr::FieldNamedAttribute {
            domain: Some(dom), ..
        }) = ctx.prog.instructions.get(br.0 as usize)
        {
            items[idx].domain = *dom;
        }
    }

    let zone_run = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
        ZonesVolInstr::SimulationZoneRun {
            slot,
            start_frame,
            end_frame_static,
            end_frame_reg,
            fps,
            items: items.clone(),
            init_regs,
            skip_reg,
            body_start,
            body_out_regs,
            body_max_reg,
        },
    )));

    cache_zone_outputs(sim_out, requested_out_id, &items, zone_run, scope, ctx)
}

fn collect_foreach_io_descs(
    fe_in: &GraphNodeIr,
    fe_out: &GraphNodeIr,
    domain: AttrDomainIr,
    slot: u32,
) -> (
    Vec<ZoneItemDesc>,
    Vec<NodeSocketIr>,
    Vec<ZoneItemDesc>,
    Vec<NodeSocketIr>,
) {
    let mut input_items = Vec::new();
    let mut input_socks = Vec::new();
    for sock in &fe_in.inputs {
        if matches!(
            sock.identifier.as_str(),
            "Geometry" | "Selection" | "__extend__"
        ) {
            continue;
        }
        let idx = input_items.len();
        input_items.push(ZoneItemDesc {
            socket_id: sock.identifier.clone(),
            name: sock.name.clone(),
            dyn_type: dyn_type_from_socket(&sock.bl_idname),
            domain,
            attr_name: format!("_cap_fe_{slot}_in_{idx}"),
        });
        input_socks.push(sock.clone());
    }

    let mut main_items = Vec::new();
    let mut main_socks = Vec::new();
    for sock in &fe_out.inputs {
        if sock.identifier.starts_with("Main_") {
            let idx = main_items.len();
            main_items.push(ZoneItemDesc {
                socket_id: sock.identifier.clone(),
                name: sock.name.clone(),
                dyn_type: dyn_type_from_socket(&sock.bl_idname),
                domain,
                attr_name: format!("_cap_fe_{slot}_m_{idx}"),
            });
            main_socks.push(sock.clone());
        }
    }
    (input_items, input_socks, main_items, main_socks)
}

fn lower_foreach_zone(
    fe_out: &GraphNodeIr,
    requested_out_id: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let Some(fe_in) = find_paired_input(
        scope.tree,
        "GeometryNodeForeachGeometryElementInput",
        fe_out,
    ) else {
        return unsupported_operation(
            "Foreach Geometry Element output missing paired Input",
            fe_out,
            scope,
            ctx,
        )
        .unwrap_or_else(|| ctx.prog.push(GeoInstr::InputGeometry));
    };

    let slot = ctx.zones_vol.alloc_slot();
    let domain = parse_domain(node_prop_str(fe_out, "domain", "POINT"));
    let geo = eval_geo_socket_in(fe_in, "Geometry", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(fe_in, "Selection", scope, ctx, depth + 1);
    let (input_items, input_socks, main_items, main_socks) =
        collect_foreach_io_descs(fe_in, fe_out, domain, slot);
    let input_regs: Vec<GeoReg> = input_socks
        .iter()
        .map(|s| eval_geo_socket(fe_in, s, scope, ctx, depth + 1))
        .collect();

    let in_body = collect_zone_body_nodes(scope.tree, &fe_in.name, &fe_out.name, false);
    let mut body_scope =
        prepare_zone_body_scope(&in_body, &fe_in.name, &fe_out.name, scope, ctx, depth);

    let body_start = GeoReg(ctx.prog.instructions.len() as u32);
    seed_foreach_body(fe_in, slot, &input_items, &mut body_scope, ctx);

    let main_out_regs: Vec<GeoReg> = main_socks
        .iter()
        .map(|s| eval_geo_socket(fe_out, s, &mut body_scope, ctx, depth + 1))
        .collect();

    let gen_socks: Vec<NodeSocketIr> = fe_out
        .inputs
        .iter()
        .filter(|s| s.identifier.starts_with("Generation_"))
        .cloned()
        .collect();

    let total_out_count = 1 + main_items.len() + gen_socks.len();
    let ForeachGenerations {
        gen_groups,
        attached_gens,
        orphan_gens,
    } = lower_foreach_generations(
        ForeachGenSource {
            fe_out,
            slot,
            domain,
            first_out_idx: 1 + main_items.len(),
            gen_socks: &gen_socks,
            depth,
        },
        &mut body_scope,
        ctx,
    );

    let body_max_reg = GeoReg((ctx.prog.instructions.len().saturating_sub(1)) as u32);
    let zone_run = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
        ZonesVolInstr::ForeachZoneRun {
            slot,
            domain,
            geo,
            selection,
            input_regs,
            main_items: main_items.clone(),
            main_out_regs,
            gen_groups: gen_groups.clone(),
            total_out_count,
            body_start,
            body_max_reg,
        },
    )));

    cache_foreach_outputs(
        fe_out,
        requested_out_id,
        zone_run,
        &main_items,
        &gen_socks,
        &attached_gens,
        &orphan_gens,
        scope,
        ctx,
    )
}

/// Seeds the body scope memo with the per-element outputs of the zone input node.
fn seed_foreach_body(
    fe_in: &GraphNodeIr,
    slot: u32,
    input_items: &[ZoneItemDesc],
    body_scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) {
    let idx_reg = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
        ZonesVolInstr::ForeachInputIndex { slot },
    )));
    let elem_reg = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
        ZonesVolInstr::ForeachInputElementGeo { slot },
    )));
    body_scope
        .memo
        .insert((fe_in.name.clone(), "Index".to_string()), idx_reg);
    body_scope
        .memo
        .insert((fe_in.name.clone(), "Element".to_string()), elem_reg);
    for (i, item) in input_items.iter().enumerate() {
        let ir = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
            ZonesVolInstr::ForeachInputFieldItem {
                slot,
                item_idx: i,
                dyn_type: item.dyn_type.clone(),
            },
        )));
        body_scope
            .memo
            .insert((fe_in.name.clone(), item.socket_id.clone()), ir);
    }
}

struct ForeachGenerations {
    gen_groups: Vec<ForeachGenGroup>,
    attached_gens: Vec<(usize, String, DynType)>,
    orphan_gens: Vec<(usize, DynType)>,
}

/// Read-only description of a zone's generation sockets.
#[derive(Clone, Copy)]
struct ForeachGenSource<'a> {
    fe_out: &'a GraphNodeIr,
    slot: u32,
    domain: AttrDomainIr,
    first_out_idx: usize,
    gen_socks: &'a [NodeSocketIr],
    depth: usize,
}

/// Lowers the `Generation_*` sockets into geometry groups and their attached fields.
fn lower_foreach_generations(
    source: ForeachGenSource<'_>,
    body_scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> ForeachGenerations {
    let ForeachGenSource {
        fe_out,
        slot,
        domain,
        first_out_idx,
        gen_socks,
        depth,
    } = source;
    let gen_doms: Vec<AttrDomainIr> = node_prop_str(fe_out, "generation_domains", "")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(parse_domain)
        .collect();
    let mut gen_groups: Vec<ForeachGenGroup> = Vec::new();
    let mut gen_field_counter = 0usize;
    let mut orphan_gens: Vec<(usize, DynType)> = Vec::new();
    let mut attached_gens: Vec<(usize, String, DynType)> = Vec::new();

    for (gi, gs) in gen_socks.iter().enumerate() {
        let out_idx = first_out_idx + gi;
        let dyn_ty = dyn_type_from_socket(&gs.bl_idname);
        if dyn_ty == DynType::Geometry {
            let greg = eval_geo_socket(fe_out, gs, body_scope, ctx, depth + 1);
            gen_groups.push(ForeachGenGroup {
                geo_out_idx: out_idx,
                geo_reg: greg,
                fields: Vec::new(),
            });
        } else {
            let freg = eval_geo_socket(fe_out, gs, body_scope, ctx, depth + 1);
            let fdom = gen_doms.get(gi).copied().unwrap_or(domain);
            if let Some(last_grp) = gen_groups.last_mut() {
                let attr_name = format!("_cap_fe_{slot}_g_{gen_field_counter}");
                gen_field_counter += 1;
                attached_gens.push((out_idx, attr_name.clone(), dyn_ty.clone()));
                last_grp.fields.push(ForeachGenFieldDesc {
                    out_idx,
                    attr_name,
                    domain: fdom,
                    dyn_type: dyn_ty,
                    field_reg: freg,
                });
            } else {
                orphan_gens.push((gi, dyn_ty));
            }
        }
    }
    ForeachGenerations {
        gen_groups,
        attached_gens,
        orphan_gens,
    }
}

#[allow(clippy::too_many_arguments)]
fn cache_foreach_outputs(
    fe_out: &GraphNodeIr,
    requested_out_id: &str,
    zone_run: GeoReg,
    main_items: &[ZoneItemDesc],
    gen_socks: &[NodeSocketIr],
    attached_gens: &[(usize, String, DynType)],
    orphan_gens: &[(usize, DynType)],
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let mut requested_reg = None;
    let main_geo = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
        ZonesVolInstr::ZoneExtractGeo {
            zone_run,
            item_idx: 0,
        },
    )));
    scope
        .memo
        .insert((fe_out.name.clone(), "Geometry".to_string()), main_geo);
    if requested_out_id == "Geometry" {
        requested_reg = Some(main_geo);
    }
    for (m, item) in main_items.iter().enumerate() {
        let ext = ctx.prog.push(GeoInstr::ZonesVol(Box::new(
            ZonesVolInstr::ZoneExtractItem {
                zone_run,
                item_idx: 1 + m,
                attr_name: item.attr_name.clone(),
                dyn_type: item.dyn_type.clone(),
            },
        )));
        scope
            .memo
            .insert((fe_out.name.clone(), item.socket_id.clone()), ext);
        if item.socket_id == requested_out_id {
            requested_reg = Some(ext);
        }
    }
    for (gi, gs) in gen_socks.iter().enumerate() {
        let out_idx = 1 + main_items.len() + gi;
        let dyn_ty = dyn_type_from_socket(&gs.bl_idname);
        let ext = if dyn_ty == DynType::Geometry {
            ctx.prog.push(GeoInstr::ZonesVol(Box::new(
                ZonesVolInstr::ZoneExtractGeo {
                    zone_run,
                    item_idx: out_idx,
                },
            )))
        } else if let Some((_, attr_name, dty)) =
            attached_gens.iter().find(|(oi, _, _)| *oi == out_idx)
        {
            ctx.prog.push(GeoInstr::ZonesVol(Box::new(
                ZonesVolInstr::ZoneExtractItem {
                    zone_run,
                    item_idx: out_idx,
                    attr_name: attr_name.clone(),
                    dyn_type: dty.clone(),
                },
            )))
        } else {
            let _ = orphan_gens;
            match dyn_ty {
                DynType::Int => ctx.prog.push(GeoInstr::ConstInt(0)),
                DynType::Bool => ctx.prog.push(GeoInstr::ConstBool(false)),
                DynType::Vec3 | DynType::Color => ctx.prog.push(GeoInstr::ConstVec3([0.0; 3])),
                _ => ctx.prog.push(GeoInstr::ConstFloat(0.0)),
            }
        };
        scope
            .memo
            .insert((fe_out.name.clone(), gs.identifier.clone()), ext);
        if gs.identifier == requested_out_id {
            requested_reg = Some(ext);
        }
    }
    requested_reg.unwrap_or(main_geo)
}

fn cache_zone_outputs(
    zone_out: &GraphNodeIr,
    requested_out_id: &str,
    items: &[ZoneItemDesc],
    zone_run: GeoReg,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let mut requested_reg = None;
    for (idx, item) in items.iter().enumerate() {
        let ext = if item.dyn_type == DynType::Geometry {
            ctx.prog.push(GeoInstr::ZonesVol(Box::new(
                ZonesVolInstr::ZoneExtractGeo {
                    zone_run,
                    item_idx: idx,
                },
            )))
        } else {
            ctx.prog.push(GeoInstr::ZonesVol(Box::new(
                ZonesVolInstr::ZoneExtractItem {
                    zone_run,
                    item_idx: idx,
                    attr_name: item.attr_name.clone(),
                    dyn_type: item.dyn_type.clone(),
                },
            )))
        };
        scope
            .memo
            .insert((zone_out.name.clone(), item.socket_id.clone()), ext);
        if item.socket_id == requested_out_id {
            requested_reg = Some(ext);
        }
    }
    requested_reg.unwrap_or_else(|| ctx.prog.push(GeoInstr::InputGeometry))
}

// ============================================================================
// Interpreter
// ============================================================================

/// Prewarms any zone/dynamic dependencies referenced by a field expression so `eval_field` can read
/// cached results without requiring `&mut InterpState`.
pub(crate) fn prewarm_dyn(state: &mut InterpState<'_>, reg: GeoReg, zv: &ZonesVolInstr) {
    match zv {
        ZonesVolInstr::ZoneExtractGeo { zone_run, .. }
        | ZonesVolInstr::ZoneExtractItem { zone_run, .. } => {
            if let Some(GeoInstr::ZonesVol(run_zv)) =
                state.prog.instructions.get(zone_run.0 as usize).cloned()
            {
                prewarm_dyn(state, *zone_run, &run_zv);
            }
        }
        ZonesVolInstr::Cb(cb) => super::closures_bundles::prewarm(state, reg, cb),
        ZonesVolInstr::RepeatZoneRun { .. }
        | ZonesVolInstr::SimulationZoneRun { .. }
        | ZonesVolInstr::ForeachZoneRun { .. } => {
            if !state.zones_vol.dyn_cache.contains_key(&reg) {
                let empty = state.empty_geo.clone();
                let val = eval_dyn_mut(state, reg, EvalContext::empty(&empty));
                state.zones_vol.dyn_cache.insert(reg, val);
            }
        }
        _ => {
            for dep in zv.operand_regs() {
                crate::interpreter::prewarm_geo_deps(state, dep);
            }
        }
    }
}

fn dyn_to_field(v: &DynamicVal) -> FieldVal {
    match v {
        DynamicVal::Float(f) => FieldVal::Float(*f),
        DynamicVal::Int(i) | DynamicVal::Menu(i) => FieldVal::Int(*i),
        DynamicVal::Bool(b) => FieldVal::Bool(*b),
        DynamicVal::Vec3(vec) => FieldVal::Vec3(*vec),
        DynamicVal::Color(c) => FieldVal::Color(bevy_math::Vec4::from_array(*c)),
        DynamicVal::Rotation(q) => FieldVal::Quat(*q),
        DynamicVal::Matrix(m) => FieldVal::Mat4(*m),
        DynamicVal::List(_) | DynamicVal::FieldAttrRef { .. } => FieldVal::Float(v.as_f32()),
        _ => FieldVal::Float(0.0),
    }
}

pub(super) fn field_to_dyn(v: FieldVal) -> DynamicVal {
    match v {
        FieldVal::Float(f) => DynamicVal::Float(f),
        FieldVal::Int(i) => DynamicVal::Int(i),
        FieldVal::Bool(b) => DynamicVal::Bool(b),
        FieldVal::Vec3(v) => DynamicVal::Vec3(v),
        FieldVal::Color(c) => DynamicVal::Color(c.to_array()),
        FieldVal::Quat(q) => DynamicVal::Rotation(q),
        FieldVal::Mat4(m) => DynamicVal::Matrix(m),
    }
}

pub(super) fn coerce_field_to_dyn(v: FieldVal, ty: &DynType) -> DynamicVal {
    match ty {
        DynType::Int | DynType::Menu => DynamicVal::Int(v.as_i32()),
        DynType::Bool => DynamicVal::Bool(v.as_bool()),
        DynType::Vec3 => DynamicVal::Vec3(v.as_vec3()),
        DynType::Color => DynamicVal::Color(v.as_color().to_array()),
        DynType::Rotation => DynamicVal::Rotation(v.as_quat()),
        DynType::Matrix => DynamicVal::Matrix(v.as_mat4()),
        _ => field_to_dyn(v),
    }
}

/// Evaluates geometry-producing [`ZonesVolInstr`] variants for `interpreter.rs`.
pub(crate) fn eval_geo(state: &mut InterpState<'_>, instr: &ZonesVolInstr) -> Option<GeoData> {
    match instr {
        ZonesVolInstr::ZoneInputGeo { slot, item_idx } => Some(
            state
                .zones_vol
                .zone_items
                .get(slot)
                .and_then(|v| v.get(*item_idx))
                .map_or_else(GeoData::default, |d| (*d.as_geo()).clone()),
        ),
        ZonesVolInstr::ForeachInputElementGeo { slot } => Some(
            state
                .zones_vol
                .foreach_elem
                .get(slot)
                .map_or_else(GeoData::default, |g| (**g).clone()),
        ),
        ZonesVolInstr::ZoneExtractGeo { zone_run, item_idx } => {
            let empty = state.empty_geo.clone();
            let list = eval_dyn_mut(state, *zone_run, EvalContext::empty(&empty));
            Some((*list.list_item(*item_idx).as_geo()).clone())
        }
        ZonesVolInstr::StoreNamedAttributeDynName {
            geo,
            domain,
            selection,
            name,
            value,
            ty,
        } => Some(eval_store_named_attr_dyn(
            state, *geo, *domain, *selection, *name, *value, *ty,
        )),
        ZonesVolInstr::Cb(cb) => super::closures_bundles::eval_geo(state, cb),
        ZonesVolInstr::Str(s) => match s.as_ref() {
            string_ops::StrInstr::Text(t) if t.produces_geometry() => {
                Some(text_ops::eval_curves(state, t))
            }
            string_ops::StrInstr::ImportVdb { path } => {
                Some(string_ops::eval_import_vdb(state, path))
            }
            _ => None,
        },
        _ => None,
    }
}

fn eval_store_named_attr_dyn(
    state: &mut InterpState<'_>,
    geo: GeoReg,
    domain: AttrDomainIr,
    selection: Option<GeoReg>,
    name: GeoReg,
    value: GeoReg,
    ty: AttrStorageType,
) -> GeoData {
    crate::interpreter::prewarm_geo_deps(state, value);
    if let Some(s) = selection {
        crate::interpreter::prewarm_geo_deps(state, s);
    }
    let attr_name = {
        let empty = state.empty_geo.clone();
        eval_dyn_mut(state, name, EvalContext::empty(&empty)).as_string()
    };
    let base = (*crate::interpreter::eval_geo_reg(state, geo)).clone();
    base.map_components_on(domain, |base| {
        let col = dyn_name_column(state, &base, domain, selection, value, ty, &attr_name);
        base.store_attribute_on(domain, attr_name.clone(), col)
    })
}

/// Evaluates `value` for the selected elements, keeping the existing attribute elsewhere.
fn dyn_name_column(
    state: &InterpState<'_>,
    base: &GeoData,
    domain: AttrDomainIr,
    selection: Option<GeoReg>,
    value: GeoReg,
    ty: AttrStorageType,
    attr_name: &str,
) -> AttrColumn {
    let len = base.attribute_domain_len(domain);
    let sel = |i: usize| {
        selection.is_none_or(|sr| {
            crate::interpreter::eval_field(state, sr, EvalContext::on(base, domain, i)).as_bool()
        })
    };
    let field =
        |i: usize| crate::interpreter::eval_field(state, value, EvalContext::on(base, domain, i));
    match ty {
        AttrStorageType::Float => AttrColumn::Float(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_f32()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_f32()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Int => AttrColumn::Int(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_i32()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_i32()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Bool => AttrColumn::Bool(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_bool()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_bool()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Vec3 => AttrColumn::Vec3(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_vec3()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_vec3()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Color => AttrColumn::Color(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_color()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_color()
                    }
                    .to_array()
                })
                .collect(),
        ),
        AttrStorageType::Quat => AttrColumn::Quat(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_quat()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_quat()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Mat4 => AttrColumn::Mat4(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        field(i).as_mat4()
                    } else {
                        base.attr_on_domain(domain, attr_name, i).as_mat4()
                    }
                })
                .collect(),
        ),
    }
}

/// Evaluates field/scalar [`ZonesVolInstr`] variants for `interpreter.rs`.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    instr: &ZonesVolInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        ZonesVolInstr::ZoneInputItem {
            slot,
            item_idx,
            attr_name,
            dyn_type,
        } => {
            let val = state
                .zones_vol
                .zone_items
                .get(slot)
                .and_then(|v| v.get(*item_idx))
                .cloned()
                .unwrap_or(DynamicVal::Empty);
            let resolved = val.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, attr_name);
            Some(coerce_dyn_to_field(&resolved, dyn_type))
        }
        ZonesVolInstr::ZoneIteration { slot } | ZonesVolInstr::ForeachInputIndex { slot } => Some(
            FieldVal::Int(state.zones_vol.zone_iter.get(slot).copied().unwrap_or(0)),
        ),
        ZonesVolInstr::ForeachInputFieldItem {
            slot,
            item_idx,
            dyn_type,
        } => {
            let val = state
                .zones_vol
                .zone_items
                .get(slot)
                .and_then(|v| v.get(*item_idx))
                .cloned()
                .unwrap_or(DynamicVal::Empty);
            Some(coerce_dyn_to_field(&val, dyn_type))
        }
        ZonesVolInstr::SimDeltaTime { slot } => Some(FieldVal::Float(
            state.zones_vol.sim_dt.get(slot).copied().unwrap_or(0.0),
        )),
        ZonesVolInstr::SimSceneFrame {
            slot,
            is_seconds,
            fps,
        } => {
            let frame = state.zones_vol.sim_frame.get(slot).copied().unwrap_or(1.0);
            Some(FieldVal::Float(if *is_seconds {
                frame / (*fps).max(1.0e-4)
            } else {
                frame
            }))
        }
        ZonesVolInstr::ZoneExtractItem {
            zone_run,
            item_idx,
            attr_name,
            dyn_type,
        } => {
            let val = state
                .zones_vol
                .dyn_cache
                .get(zone_run)
                .map_or(DynamicVal::Empty, |l| l.list_item(*item_idx));
            let resolved = val.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, attr_name);
            Some(coerce_dyn_to_field(&resolved, dyn_type))
        }
        ZonesVolInstr::ConstString(_)
        | ZonesVolInstr::ValueToString { .. }
        | ZonesVolInstr::StringJoin { .. }
        | ZonesVolInstr::FormatString { .. } => {
            let s = eval_dyn_readonly(state, instr, ectx).as_string();
            Some(FieldVal::Bool(!s.is_empty()))
        }
        ZonesVolInstr::StringOp { op, text, arg } => {
            Some(string_ops::eval_field(state, *op, *text, *arg, ectx))
        }
        ZonesVolInstr::Str(s) => Some(string_ops::eval_str_field(state, s, ectx)),
        ZonesVolInstr::ImageTexture { sampler, vector } => {
            Some(image_ops::eval_field(state, sampler, *vector, ectx))
        }
        ZonesVolInstr::SwitchDyn {
            cond,
            if_false,
            if_true,
        } => {
            let b = crate::interpreter::eval_field(state, *cond, ectx).as_bool();
            let chosen = if b { *if_true } else { *if_false };
            Some(crate::interpreter::eval_field(state, chosen, ectx))
        }
        ZonesVolInstr::Cb(cb) => super::closures_bundles::eval_field_val(state, cb, ectx),
        ZonesVolInstr::IndexSwitchDyn { index, branches } => {
            if branches.is_empty() {
                return Some(FieldVal::Float(0.0));
            }
            let idx = (crate::interpreter::eval_field(state, *index, ectx)
                .as_i32()
                .max(0) as usize)
                .min(branches.len() - 1);
            Some(crate::interpreter::eval_field(state, branches[idx], ectx))
        }
        _ => eval_indexed_field_val(state, instr, ectx),
    }
}

/// Field variants that read other elements of the evaluation domain.
fn eval_indexed_field_val(
    state: &InterpState<'_>,
    instr: &ZonesVolInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        ZonesVolInstr::IndexOfNearestIndex { position, group_id } => {
            let len = ectx.geo.attribute_domain_len(ectx.domain);
            let (idx, _) = volume::nearest_other_index(
                len,
                ectx.idx,
                |j| {
                    crate::interpreter::eval_field(
                        state,
                        *position,
                        EvalContext::on(ectx.geo, ectx.domain, j),
                    )
                    .as_vec3()
                },
                |j| {
                    crate::interpreter::eval_field(
                        state,
                        *group_id,
                        EvalContext::on(ectx.geo, ectx.domain, j),
                    )
                    .as_i32()
                },
            );
            Some(FieldVal::Int(idx))
        }
        ZonesVolInstr::IndexOfNearestHasNeighbor { position, group_id } => {
            let len = ectx.geo.attribute_domain_len(ectx.domain);
            let (_, has) = volume::nearest_other_index(
                len,
                ectx.idx,
                |j| {
                    crate::interpreter::eval_field(
                        state,
                        *position,
                        EvalContext::on(ectx.geo, ectx.domain, j),
                    )
                    .as_vec3()
                },
                |j| {
                    crate::interpreter::eval_field(
                        state,
                        *group_id,
                        EvalContext::on(ectx.geo, ectx.domain, j),
                    )
                    .as_i32()
                },
            );
            Some(FieldVal::Bool(has))
        }
        _ => None,
    }
}

fn eval_dyn_readonly(
    state: &InterpState<'_>,
    instr: &ZonesVolInstr,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    match instr {
        ZonesVolInstr::ConstString(s) => DynamicVal::String(s.clone()),
        ZonesVolInstr::ValueToString {
            is_int,
            value,
            a,
            b,
        } => {
            let dv = eval_dyn_reg_readonly(state, *value, ectx);
            let av = crate::interpreter::eval_field(state, *a, ectx).as_i32();
            let bv = crate::interpreter::eval_field(state, *b, ectx).as_i32();
            DynamicVal::String(volume::eval_value_to_string(*is_int, &dv, av, bv))
        }
        ZonesVolInstr::StringJoin { delimiter, strings } => {
            let delim = eval_dyn_reg_readonly(state, *delimiter, ectx).as_string();
            let parts: Vec<String> = strings
                .iter()
                .map(|r| eval_dyn_reg_readonly(state, *r, ectx).as_string())
                .collect();
            DynamicVal::String(parts.join(&delim))
        }
        ZonesVolInstr::FormatString {
            format,
            item_names,
            item_regs,
        } => {
            let tpl = eval_dyn_reg_readonly(state, *format, ectx).as_string();
            let vals: Vec<DynamicVal> = item_regs
                .iter()
                .map(|r| eval_dyn_reg_readonly(state, *r, ectx))
                .collect();
            let pairs: Vec<(&str, &DynamicVal)> = item_names
                .iter()
                .zip(vals.iter())
                .map(|(n, v)| (n.as_str(), v))
                .collect();
            DynamicVal::String(volume::eval_format_string(&tpl, &pairs))
        }
        ZonesVolInstr::StringOp { op, text, arg } => {
            string_ops::eval_readonly(state, *op, *text, *arg, ectx)
        }
        ZonesVolInstr::Str(s) => string_ops::eval_str_readonly(state, s, ectx),
        _ => DynamicVal::Empty,
    }
}

pub(super) fn eval_dyn_reg_readonly(
    state: &InterpState<'_>,
    reg: GeoReg,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let Some(instr) = state.prog.instructions.get(reg.0 as usize) else {
        return DynamicVal::Empty;
    };
    if let GeoInstr::ZonesVol(zv) = instr {
        match zv.as_ref() {
            ZonesVolInstr::ConstString(s) => return DynamicVal::String(s.clone()),
            ZonesVolInstr::ValueToString { .. }
            | ZonesVolInstr::StringJoin { .. }
            | ZonesVolInstr::FormatString { .. }
            | ZonesVolInstr::StringOp { .. } => return eval_dyn_readonly(state, zv, ectx),
            ZonesVolInstr::Str(s) if !s.produces_geometry() => {
                return eval_dyn_readonly(state, zv, ectx);
            }
            // A switch passes a string (or list) through unchanged, so it must not become a field.
            ZonesVolInstr::SwitchDyn {
                cond,
                if_false,
                if_true,
            } => {
                let b = crate::interpreter::eval_field(state, *cond, ectx).as_bool();
                return eval_dyn_reg_readonly(state, if b { *if_true } else { *if_false }, ectx);
            }
            ZonesVolInstr::IndexSwitchDyn { index, branches } if !branches.is_empty() => {
                let idx = (crate::interpreter::eval_field(state, *index, ectx)
                    .as_i32()
                    .max(0) as usize)
                    .min(branches.len() - 1);
                return eval_dyn_reg_readonly(state, branches[idx], ectx);
            }
            ZonesVolInstr::Cb(cb) => {
                if let Some(v) = super::closures_bundles::eval_dyn_readonly(state, reg, cb, ectx) {
                    return v;
                }
            }
            ZonesVolInstr::RepeatZoneRun { .. } | ZonesVolInstr::SimulationZoneRun { .. } => {
                return state
                    .zones_vol
                    .dyn_cache
                    .get(&reg)
                    .cloned()
                    .unwrap_or(DynamicVal::Empty);
            }
            ZonesVolInstr::ZoneExtractItem {
                zone_run,
                item_idx,
                attr_name,
                ..
            } => {
                let item = state
                    .zones_vol
                    .dyn_cache
                    .get(zone_run)
                    .map_or(DynamicVal::Empty, |l| l.list_item(*item_idx));
                return item.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, attr_name);
            }
            ZonesVolInstr::ZoneInputItem {
                slot,
                item_idx,
                attr_name,
                ..
            } => {
                let item = state
                    .zones_vol
                    .zone_items
                    .get(slot)
                    .and_then(|v| v.get(*item_idx))
                    .cloned()
                    .unwrap_or(DynamicVal::Empty);
                return item.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, attr_name);
            }
            _ => {}
        }
    }
    field_to_dyn(crate::interpreter::eval_field(state, reg, ectx))
}

fn capture_zone_field_items(
    state: &mut InterpState<'_>,
    items: &[ZoneItemDesc],
    regs: &[GeoReg],
    vals: &mut [DynamicVal],
) {
    let primary_geo = vals.iter().find_map(|v| match v {
        DynamicVal::Geometry(g) => Some(Arc::clone(g)),
        _ => None,
    });

    // If any geometry is present, capture storable scalar/field items into per-zone anonymous attrs.
    if let Some(ref g0) = primary_geo {
        let mut captured_per_item: Vec<Option<AttrColumn>> = Vec::with_capacity(items.len());
        for (idx, item) in items.iter().enumerate() {
            if item.dyn_type == DynType::Geometry || !dyn_type_is_capturable(&item.dyn_type) {
                captured_per_item.push(None);
                continue;
            }
            let reg = regs[idx];
            crate::interpreter::prewarm_geo_deps(state, reg);
            let dom = item.domain;
            let n = g0.domain_len(dom);
            if n == 0 {
                captured_per_item.push(None);
                continue;
            }
            let mut elem_vals = Vec::with_capacity(n);
            for e in 0..n {
                let fv = crate::interpreter::eval_field(state, reg, EvalContext::on(g0, dom, e));
                elem_vals.push(coerce_field_to_dyn(fv, &item.dyn_type));
            }
            captured_per_item.push(Some(volume::attr_column_from_dyn(
                &item.dyn_type,
                &elem_vals,
            )));
        }
        for v in vals.iter_mut() {
            if let DynamicVal::Geometry(g_arc) = v {
                let mut g = (**g_arc).clone();
                for (idx, col_opt) in captured_per_item.iter().enumerate() {
                    if let Some(col) = col_opt {
                        g = g.store_attribute_on(
                            items[idx].domain,
                            items[idx].attr_name.clone(),
                            col.clone(),
                        );
                    }
                }
                *g_arc = Arc::new(g);
            }
        }
    } else {
        // Attribute-only zone output without zone geometry: preserve `FieldNamedAttribute` ref so
        // downstream geometries carrying the anonymous attribute still sample it.
        for (idx, item) in items.iter().enumerate() {
            if item.dyn_type == DynType::Geometry {
                continue;
            }
            let reg = regs[idx];
            if let Some(GeoInstr::FieldNamedAttribute { name, domain, .. }) =
                state.prog.instructions.get(reg.0 as usize)
            {
                let fallback = Box::new(vals[idx].clone());
                vals[idx] = DynamicVal::FieldAttrRef {
                    name: name.clone(),
                    domain: *domain,
                    fallback,
                };
            }
        }
    }
}

pub(super) fn clear_zone_caches(state: &mut InterpState<'_>, start: GeoReg, max: GeoReg) {
    if start.0 <= max.0 {
        for idx in start.0..=max.0 {
            let r = GeoReg(idx);
            state.geo_cache.remove(&r);
            state.zones_vol.dyn_cache.remove(&r);
        }
    }
}

pub(super) fn eval_dyn_mut(
    state: &mut InterpState<'_>,
    reg: GeoReg,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let Some(instr) = state.prog.instructions.get(reg.0 as usize).cloned() else {
        return DynamicVal::Empty;
    };
    if instr.produces_geometry() {
        return DynamicVal::Geometry(crate::interpreter::eval_geo_reg(state, reg));
    }
    if let GeoInstr::ZonesVol(zv) = &instr {
        match zv.as_ref() {
            ZonesVolInstr::ConstString(s) => return DynamicVal::String(s.clone()),
            ZonesVolInstr::ValueToString {
                is_int,
                value,
                a,
                b,
            } => {
                let dv = eval_dyn_mut(state, *value, ectx);
                let av = crate::interpreter::eval_field(state, *a, ectx).as_i32();
                let bv = crate::interpreter::eval_field(state, *b, ectx).as_i32();
                return DynamicVal::String(volume::eval_value_to_string(*is_int, &dv, av, bv));
            }
            ZonesVolInstr::StringJoin { delimiter, strings } => {
                let delim = eval_dyn_mut(state, *delimiter, ectx).as_string();
                let parts: Vec<String> = strings
                    .iter()
                    .map(|r| eval_dyn_mut(state, *r, ectx).as_string())
                    .collect();
                return DynamicVal::String(parts.join(&delim));
            }
            ZonesVolInstr::FormatString {
                format,
                item_names,
                item_regs,
            } => {
                let tpl = eval_dyn_mut(state, *format, ectx).as_string();
                let vals: Vec<DynamicVal> = item_regs
                    .iter()
                    .map(|r| eval_dyn_mut(state, *r, ectx))
                    .collect();
                let pairs: Vec<(&str, &DynamicVal)> = item_names
                    .iter()
                    .zip(vals.iter())
                    .map(|(n, v)| (n.as_str(), v))
                    .collect();
                return DynamicVal::String(volume::eval_format_string(&tpl, &pairs));
            }
            ZonesVolInstr::StringOp { op, text, arg } => {
                return string_ops::eval_mut(state, *op, *text, *arg, ectx);
            }
            ZonesVolInstr::Str(s) => return string_ops::eval_str_mut(state, s, ectx),
            ZonesVolInstr::SwitchDyn {
                cond,
                if_false,
                if_true,
            } => {
                let b = crate::interpreter::eval_field(state, *cond, ectx).as_bool();
                return eval_dyn_mut(state, if b { *if_true } else { *if_false }, ectx);
            }
            ZonesVolInstr::IndexSwitchDyn { index, branches } => {
                if branches.is_empty() {
                    return DynamicVal::Empty;
                }
                let idx = (crate::interpreter::eval_field(state, *index, ectx)
                    .as_i32()
                    .max(0) as usize)
                    .min(branches.len() - 1);
                return eval_dyn_mut(state, branches[idx], ectx);
            }
            ZonesVolInstr::ZoneExtractItem {
                zone_run,
                item_idx,
                attr_name,
                ..
            } => {
                let val = eval_dyn_mut(state, *zone_run, ectx).list_item(*item_idx);
                return val.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, attr_name);
            }
            ZonesVolInstr::Cb(cb) => {
                if let Some(v) = super::closures_bundles::eval_dyn_mut(state, reg, cb, ectx) {
                    return v;
                }
            }
            ZonesVolInstr::RepeatZoneRun { .. }
            | ZonesVolInstr::SimulationZoneRun { .. }
            | ZonesVolInstr::ForeachZoneRun { .. } => {
                return eval_zone_run_mut(state, reg, zv);
            }
            _ => {}
        }
    }
    field_to_dyn(crate::interpreter::eval_field(state, reg, ectx))
}

fn eval_zone_run_mut(state: &mut InterpState<'_>, reg: GeoReg, zv: &ZonesVolInstr) -> DynamicVal {
    if let Some(cached) = state.zones_vol.dyn_cache.get(&reg) {
        return cached.clone();
    }
    let out = match zv {
        ZonesVolInstr::RepeatZoneRun {
            slot,
            iterations,
            items,
            init_regs,
            body_start,
            body_out_regs,
            body_max_reg,
        } => run_repeat_zone_interp(
            state,
            *slot,
            *iterations,
            items,
            init_regs,
            *body_start,
            body_out_regs,
            *body_max_reg,
        ),
        ZonesVolInstr::SimulationZoneRun {
            slot,
            start_frame,
            end_frame_static,
            end_frame_reg,
            fps,
            items,
            init_regs,
            skip_reg,
            body_start,
            body_out_regs,
            body_max_reg,
        } => run_sim_zone_interp(
            state,
            *slot,
            *start_frame,
            *end_frame_static,
            *end_frame_reg,
            *fps,
            items,
            init_regs,
            *skip_reg,
            *body_start,
            body_out_regs,
            *body_max_reg,
        ),
        ZonesVolInstr::ForeachZoneRun {
            slot,
            domain,
            geo,
            selection,
            input_regs,
            main_items,
            main_out_regs,
            gen_groups,
            total_out_count,
            body_start,
            body_max_reg,
        } => run_foreach_zone_interp(
            state,
            *slot,
            *domain,
            *geo,
            *selection,
            input_regs,
            main_items,
            main_out_regs,
            gen_groups,
            *total_out_count,
            *body_start,
            *body_max_reg,
        ),
        _ => DynamicVal::Empty,
    };
    state.zones_vol.dyn_cache.insert(reg, out.clone());
    out
}

pub(super) fn coerce_dyn_to_field(resolved: &DynamicVal, dyn_type: &DynType) -> FieldVal {
    match dyn_type {
        DynType::Int => FieldVal::Int(resolved.as_i32()),
        DynType::Bool => FieldVal::Bool(resolved.as_bool()),
        DynType::Vec3 => FieldVal::Vec3(resolved.as_vec3()),
        DynType::Color => FieldVal::Color(bevy_math::Vec4::from_array(resolved.as_color())),
        DynType::Rotation => FieldVal::Quat(resolved.as_quat()),
        _ => dyn_to_field(resolved),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_foreach_zone_interp(
    state: &mut InterpState<'_>,
    slot: u32,
    domain: AttrDomainIr,
    geo: GeoReg,
    selection: Option<GeoReg>,
    input_regs: &[GeoReg],
    main_items: &[ZoneItemDesc],
    main_out_regs: &[GeoReg],
    gen_groups: &[ForeachGenGroup],
    total_out_count: usize,
    body_start: GeoReg,
    body_max_reg: GeoReg,
) -> DynamicVal {
    if let Some(s) = selection {
        crate::interpreter::prewarm_geo_deps(state, s);
    }
    for &ir in input_regs {
        crate::interpreter::prewarm_geo_deps(state, ir);
    }
    let src_geo = (*crate::interpreter::eval_geo_reg(state, geo)).clone();
    let elem_dom = if matches!(
        domain,
        AttrDomainIr::Edge | AttrDomainIr::Face | AttrDomainIr::Curve | AttrDomainIr::Instance
    ) {
        domain
    } else {
        AttrDomainIr::Point
    };
    let mut gen_accum: Vec<Vec<GeoData>> = vec![Vec::new(); gen_groups.len()];

    let out_main_geo = volume::foreach_map_components(src_geo, domain, |comp| {
        let len = comp.attribute_domain_len(domain);
        let mut main_cols = vec![vec![DynamicVal::Empty; len]; main_items.len()];
        // `e` indexes every main output column at once.
        #[allow(clippy::needless_range_loop)]
        for e in 0..len {
            let selected = selection.is_none_or(|sr| {
                crate::interpreter::eval_field(state, sr, EvalContext::on(&comp, domain, e))
                    .as_bool()
            });
            if !selected {
                continue;
            }
            let input_vals: Vec<DynamicVal> = input_regs
                .iter()
                .map(|&ir| eval_dyn_mut(state, ir, EvalContext::on(&comp, domain, e)))
                .collect();
            let elem = Arc::new(volume::extract_single_element(&comp, domain, e));
            state.zones_vol.zone_items.insert(slot, input_vals);
            state.zones_vol.zone_iter.insert(slot, e as i32);
            state.zones_vol.foreach_elem.insert(slot, Arc::clone(&elem));
            clear_zone_caches(state, body_start, body_max_reg);

            for (m, &mr) in main_out_regs.iter().enumerate() {
                crate::interpreter::prewarm_geo_deps(state, mr);
                main_cols[m][e] = eval_dyn_mut(state, mr, EvalContext::on(&elem, elem_dom, 0));
            }
            for (gi, grp) in gen_groups.iter().enumerate() {
                let g_piece = capture_generation_piece(state, grp);
                gen_accum[gi].push(g_piece);
            }
        }
        let mut updated = comp;
        for (m, item) in main_items.iter().enumerate() {
            updated = updated.store_attribute_on(
                domain,
                item.attr_name.clone(),
                volume::attr_column_from_dyn(&item.dyn_type, &main_cols[m]),
            );
        }
        updated
    });

    let mut out_items = vec![DynamicVal::Empty; total_out_count];
    out_items[0] = DynamicVal::Geometry(Arc::new(out_main_geo));
    for (m, item) in main_items.iter().enumerate() {
        out_items[1 + m] = DynamicVal::FieldAttrRef {
            name: item.attr_name.clone(),
            domain: Some(domain),
            fallback: Box::new(DynamicVal::Empty),
        };
    }
    for (gi, grp) in gen_groups.iter().enumerate() {
        out_items[grp.geo_out_idx] = DynamicVal::Geometry(Arc::new(GeoData::join(&gen_accum[gi])));
        for gf in &grp.fields {
            out_items[gf.out_idx] = DynamicVal::FieldAttrRef {
                name: gf.attr_name.clone(),
                domain: Some(gf.domain),
                fallback: Box::new(DynamicVal::Empty),
            };
        }
    }
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::Closure,
        items: out_items,
    }))
}

/// Evaluates one generation geometry for the current element and captures its fields onto it.
fn capture_generation_piece(state: &mut InterpState<'_>, grp: &ForeachGenGroup) -> GeoData {
    let mut g_piece = (*crate::interpreter::eval_geo_reg(state, grp.geo_reg)).clone();
    for gf in &grp.fields {
        crate::interpreter::prewarm_geo_deps(state, gf.field_reg);
        let fdom = gf.domain;
        let fr = gf.field_reg;
        let dty = &gf.dyn_type;
        g_piece = g_piece.map_components_on(fdom, |c| {
            let n = c.attribute_domain_len(fdom);
            if n == 0 {
                return c;
            }
            let vs: Vec<DynamicVal> = (0..n)
                .map(|k| {
                    coerce_field_to_dyn(
                        crate::interpreter::eval_field(state, fr, EvalContext::on(&c, fdom, k)),
                        dty,
                    )
                })
                .collect();
            c.store_attribute_on(
                fdom,
                gf.attr_name.clone(),
                volume::attr_column_from_dyn(dty, &vs),
            )
        });
    }
    g_piece
}

#[allow(clippy::too_many_arguments)]
fn run_repeat_zone_interp(
    state: &mut InterpState<'_>,
    slot: u32,
    iterations: GeoReg,
    items: &[ZoneItemDesc],
    init_regs: &[GeoReg],
    body_start: GeoReg,
    body_out_regs: &[GeoReg],
    body_max_reg: GeoReg,
) -> DynamicVal {
    let empty = state.empty_geo.clone();
    let iters = crate::interpreter::eval_scalar(state, iterations)
        .as_i32()
        .clamp(0, 1024);
    let mut cur_vals: Vec<DynamicVal> = items
        .iter()
        .zip(init_regs.iter())
        .map(|(it, &r)| {
            coerce_dyn_result(
                eval_dyn_mut(state, r, EvalContext::empty(&empty)),
                &it.dyn_type,
            )
        })
        .collect();
    capture_zone_field_items(state, items, init_regs, &mut cur_vals);
    for step in 0..iters {
        state.zones_vol.zone_items.insert(slot, cur_vals);
        state.zones_vol.zone_iter.insert(slot, step);
        clear_zone_caches(state, body_start, body_max_reg);
        let mut next_vals: Vec<DynamicVal> = items
            .iter()
            .zip(body_out_regs.iter())
            .map(|(it, &r)| {
                coerce_dyn_result(
                    eval_dyn_mut(state, r, EvalContext::empty(&empty)),
                    &it.dyn_type,
                )
            })
            .collect();
        capture_zone_field_items(state, items, body_out_regs, &mut next_vals);
        cur_vals = next_vals;
    }
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::Closure,
        items: cur_vals,
    }))
}

#[allow(clippy::too_many_arguments)]
fn run_sim_zone_interp(
    state: &mut InterpState<'_>,
    slot: u32,
    start_frame: i32,
    end_frame_static: i32,
    end_frame_reg: Option<GeoReg>,
    fps: f32,
    items: &[ZoneItemDesc],
    init_regs: &[GeoReg],
    skip_reg: Option<GeoReg>,
    body_start: GeoReg,
    body_out_regs: &[GeoReg],
    body_max_reg: GeoReg,
) -> DynamicVal {
    let empty = state.empty_geo.clone();
    let end_frame = end_frame_reg.map_or(end_frame_static, |r| {
        crate::interpreter::eval_scalar(state, r).as_f32().floor() as i32
    });
    let steps = (end_frame - start_frame + 1).clamp(0, 1024);
    let mut cur_vals: Vec<DynamicVal> = items
        .iter()
        .zip(init_regs.iter())
        .map(|(it, &r)| {
            coerce_dyn_result(
                eval_dyn_mut(state, r, EvalContext::empty(&empty)),
                &it.dyn_type,
            )
        })
        .collect();
    capture_zone_field_items(state, items, init_regs, &mut cur_vals);
    for step in 0..steps {
        let dt = if step == 0 { 0.0 } else { 1.0 / fps };
        let frame_f = (start_frame + step) as f32;
        state.zones_vol.zone_items.insert(slot, cur_vals.clone());
        state.zones_vol.zone_iter.insert(slot, step);
        state.zones_vol.sim_dt.insert(slot, dt);
        state.zones_vol.sim_frame.insert(slot, frame_f);
        clear_zone_caches(state, body_start, body_max_reg);
        let skip = skip_reg.is_some_and(|sr| crate::interpreter::eval_scalar(state, sr).as_bool());
        if skip {
            continue;
        }
        let mut next_vals: Vec<DynamicVal> = items
            .iter()
            .zip(body_out_regs.iter())
            .map(|(it, &r)| {
                coerce_dyn_result(
                    eval_dyn_mut(state, r, EvalContext::empty(&empty)),
                    &it.dyn_type,
                )
            })
            .collect();
        capture_zone_field_items(state, items, body_out_regs, &mut next_vals);
        cur_vals = next_vals;
    }
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::Closure,
        items: cur_vals,
    }))
}

pub(super) fn coerce_dyn_result(v: DynamicVal, ty: &DynType) -> DynamicVal {
    match ty {
        DynType::Geometry => DynamicVal::Geometry(v.as_geo()),
        DynType::Float => DynamicVal::Float(v.as_f32()),
        DynType::Int => DynamicVal::Int(v.as_i32()),
        DynType::Bool => DynamicVal::Bool(v.as_bool()),
        DynType::Vec3 => DynamicVal::Vec3(v.as_vec3()),
        DynType::Color => DynamicVal::Color(v.as_color()),
        DynType::Rotation => DynamicVal::Rotation(v.as_quat()),
        DynType::String => DynamicVal::String(v.as_string()),
        _ => v,
    }
}

// ============================================================================
// Rust SSA Codegen
// ============================================================================

/// Returns the inferred [`RustValKind`] for a [`ZonesVolInstr`].
#[must_use]
pub(crate) fn infer_rust_kind(zv: &ZonesVolInstr, kinds: &[RustValKind]) -> RustValKind {
    match zv {
        ZonesVolInstr::ZoneInputGeo { .. }
        | ZonesVolInstr::ZoneExtractGeo { .. }
        | ZonesVolInstr::StoreNamedAttributeDynName { .. } => RustValKind::Geo,
        ZonesVolInstr::Cb(cb) => super::closures_bundles::infer_kind(cb),
        ZonesVolInstr::ZoneIteration { .. }
        | ZonesVolInstr::ForeachInputIndex { .. }
        | ZonesVolInstr::IndexOfNearestIndex { .. } => RustValKind::Int,
        ZonesVolInstr::IndexOfNearestHasNeighbor { .. } => RustValKind::Bool,
        ZonesVolInstr::StringOp { op, .. } => op.rust_kind(),
        ZonesVolInstr::Str(s) => s.rust_kind(),
        ZonesVolInstr::ImageTexture { sampler, .. } => image_ops::rust_kind(sampler),
        ZonesVolInstr::SimDeltaTime { .. } | ZonesVolInstr::SimSceneFrame { .. } => {
            RustValKind::Float
        }
        ZonesVolInstr::ZoneInputItem { dyn_type, .. }
        | ZonesVolInstr::ForeachInputFieldItem { dyn_type, .. }
        | ZonesVolInstr::ZoneExtractItem { dyn_type, .. } => dyn_type_to_rust_kind(dyn_type),
        ZonesVolInstr::SwitchDyn {
            if_false, if_true, ..
        } => {
            if kinds.get(if_false.0 as usize) == Some(&RustValKind::Geo)
                && kinds.get(if_true.0 as usize) == Some(&RustValKind::Geo)
            {
                RustValKind::Geo
            } else {
                RustValKind::Dyn
            }
        }
        _ => RustValKind::Dyn,
    }
}

/// Emits a `GeoData`-returning [`ZonesVolInstr`] statement into `out`.
pub(crate) fn emit_rust_geo_instr(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    r: GeoReg,
    zv: &ZonesVolInstr,
    has_dynamic: bool,
) {
    let id = r.0;
    match zv {
        ZonesVolInstr::ZoneInputGeo { slot, item_idx } => {
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = Arc::clone(&zone_{slot}_in_{item_idx}_geo);"
            );
        }
        ZonesVolInstr::ZoneExtractGeo { zone_run, item_idx } => {
            let zr = zone_run.0;
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = reg_{zr}(&empty_geo, AttrDomainIr::Point, 0).list_item({item_idx}).as_geo();"
            );
        }
        ZonesVolInstr::StoreNamedAttributeDynName {
            geo,
            domain,
            selection,
            name,
            value,
            ty,
        } => {
            let store = DynNameStore {
                geo: *geo,
                domain: *domain,
                selection: *selection,
                name: *name,
                value: *value,
                ty: *ty,
            };
            emit_rust_dyn_name_store(out, kinds, id, &store);
        }
        ZonesVolInstr::ForeachInputElementGeo { slot } => {
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = Arc::clone(&zone_{slot}_elem);"
            );
        }
        ZonesVolInstr::Cb(cb) => super::closures_bundles::emit_rust_geo_instr(out, kinds, r, cb),
        ZonesVolInstr::Str(s) => string_ops::emit_rust_geo(out, kinds, id, s),
        _ => {
            let _ = has_dynamic;
            let _ = bundle;
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = Arc::new(GeoData::default());"
            );
        }
    }
}

/// Operands of [`ZonesVolInstr::StoreNamedAttributeDynName`].
struct DynNameStore {
    geo: GeoReg,
    domain: AttrDomainIr,
    selection: Option<GeoReg>,
    name: GeoReg,
    value: GeoReg,
    ty: AttrStorageType,
}

fn emit_rust_dyn_name_store(
    out: &mut String,
    kinds: &[RustValKind],
    id: u32,
    store: &DynNameStore,
) {
    let dom = rust_ssa::domain_tokens(store.domain);
    let g = store.geo.0;
    let attr_expr = rust_ssa::call_scalar_as(store.name, kinds, RustValKind::Dyn);
    let sel_check = store.selection.map_or_else(
        || "true".to_string(),
        |sr| rust_ssa::call_field_as(sr, kinds, RustValKind::Bool, "&base", dom, "k"),
    );
    let (col_ctor, val_call, fallback) = match store.ty {
        AttrStorageType::Float => (
            "AttrColumn::Float",
            rust_ssa::call_field_as(store.value, kinds, RustValKind::Float, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_f32()"),
        ),
        AttrStorageType::Int => (
            "AttrColumn::Int",
            rust_ssa::call_field_as(store.value, kinds, RustValKind::Int, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_i32()"),
        ),
        AttrStorageType::Bool => (
            "AttrColumn::Bool",
            rust_ssa::call_field_as(store.value, kinds, RustValKind::Bool, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_bool()"),
        ),
        AttrStorageType::Vec3 => (
            "AttrColumn::Vec3",
            rust_ssa::call_field_as(store.value, kinds, RustValKind::Vec3, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_vec3()"),
        ),
        AttrStorageType::Quat => (
            "AttrColumn::Quat",
            rust_ssa::call_field_as(store.value, kinds, RustValKind::Quat, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_quat()"),
        ),
        AttrStorageType::Mat4 => (
            "AttrColumn::Mat4",
            rust_ssa::call_field_as(store.value, kinds, RustValKind::Mat4, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_mat4()"),
        ),
        AttrStorageType::Color => (
            "AttrColumn::Color",
            format!(
                "({}).to_array()",
                rust_ssa::call_field_as(store.value, kinds, RustValKind::Color, "&base", dom, "k")
            ),
            format!("base.attr_on_domain({dom}, &dyn_attr_name, k).as_color().to_array()"),
        ),
    };
    let _ = writeln!(out, "        let reg_{id}: Arc<GeoData> = {{");
    let _ = writeln!(
        out,
        "            let dyn_attr_name = ({attr_expr}).as_string();"
    );
    let _ = writeln!(
        out,
        "            let out_geo = (*reg_{g}).clone().map_components_on({dom}, |base| {{"
    );
    let _ = writeln!(
        out,
        "                let len = base.attribute_domain_len({dom});"
    );
    let _ = writeln!(
        out,
        "                let vals = (0..len).map(|k| if {sel_check} {{ {val_call} }} else {{ {fallback} }}).collect();"
    );
    let _ = writeln!(
        out,
        "                base.store_attribute_on({dom}, dyn_attr_name.clone(), {col_ctor}(vals))"
    );
    let _ = writeln!(out, "            }});");
    let _ = writeln!(out, "            Arc::new(out_geo)");
    let _ = writeln!(out, "        }};");
}

/// Binds a zone run's eagerly computed value to its field register.
fn emit_zone_result_reg(out: &mut String, id: u32, ty: &str) {
    let _ = writeln!(
        out,
        "        let reg_{id} = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> {ty} {{ val_{id}.clone() }};"
    );
}

/// Emits multi-line eager [`ZonesVolInstr`] statements (`RepeatZoneRun`, `SimulationZoneRun`, etc.)
/// into `out`, returning `true` if handled completely.
pub(crate) fn emit_rust_field_instr(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    r: GeoReg,
    kind: RustValKind,
    zv: &ZonesVolInstr,
    has_dynamic: bool,
) -> bool {
    let id = r.0;
    let ty = kind.rust_type_str();
    if let Some(run) = foreach_emit::ForeachRun::from_instr(zv) {
        foreach_emit::emit(out, bundle, kinds, id, &run, has_dynamic);
        return true;
    }
    match zv {
        ZonesVolInstr::RepeatZoneRun {
            slot,
            iterations,
            items,
            init_regs,
            body_start,
            body_out_regs,
            body_max_reg,
        } => {
            let iters = rust_ssa::call_scalar_as(*iterations, kinds, RustValKind::Int);
            emit_rust_zone_loop(
                out,
                bundle,
                kinds,
                id,
                *slot,
                items,
                init_regs,
                *body_start,
                body_out_regs,
                *body_max_reg,
                has_dynamic,
                None,
                &format!("            let iters = ({iters}).clamp(0, 1024);"),
                "0.0_f32",
                "1.0_f32",
                None,
            );
            emit_zone_result_reg(out, id, ty);
            true
        }
        ZonesVolInstr::SimulationZoneRun {
            slot,
            start_frame,
            end_frame_static,
            end_frame_reg,
            fps,
            items,
            init_regs,
            skip_reg,
            body_start,
            body_out_regs,
            body_max_reg,
        } => {
            let end_expr = end_frame_reg.map_or_else(
                || format!("{end_frame_static}_i32"),
                |er| {
                    format!(
                        "({}.floor() as i32)",
                        rust_ssa::call_scalar_as(er, kinds, RustValKind::Float)
                    )
                },
            );
            let setup = format!(
                "            let sim_start = {start_frame}_i32;\n            let sim_end = {end_expr};\n            let iters = (sim_end - sim_start + 1).clamp(0, 1024);"
            );
            let dt_expr = format!("if step == 0 {{ 0.0_f32 }} else {{ 1.0_f32 / {fps:?}_f32 }}");
            let frame_expr = "(sim_start + step) as f32";
            emit_rust_zone_loop(
                out,
                bundle,
                kinds,
                id,
                *slot,
                items,
                init_regs,
                *body_start,
                body_out_regs,
                *body_max_reg,
                has_dynamic,
                *skip_reg,
                &setup,
                &dt_expr,
                frame_expr,
                Some(*fps),
            );
            emit_zone_result_reg(out, id, ty);
            true
        }
        ZonesVolInstr::Cb(cb) => super::closures_bundles::emit_rust_field_instr(
            out,
            bundle,
            kinds,
            r,
            kind,
            cb,
            has_dynamic,
        ),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_rust_zone_loop(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    id: u32,
    slot: u32,
    items: &[ZoneItemDesc],
    init_regs: &[GeoReg],
    body_start: GeoReg,
    body_out_regs: &[GeoReg],
    body_max_reg: GeoReg,
    has_dynamic: bool,
    skip_reg: Option<GeoReg>,
    steps_setup: &str,
    dt_expr: &str,
    frame_expr: &str,
    _fps: Option<f32>,
) {
    let _ = writeln!(out, "        let val_{id}: DynamicVal = {{");
    let _ = writeln!(out, "{steps_setup}");
    let has_geo = items.iter().any(|i| i.dyn_type == DynType::Geometry);
    let needs_mut = if has_geo {
        items
            .iter()
            .any(|it| it.dyn_type != DynType::Geometry && dyn_type_is_capturable(&it.dyn_type))
    } else {
        body_out_regs.iter().any(|r| {
            matches!(
                bundle.geo_ssa.instructions.get(r.0 as usize),
                Some(GeoInstr::FieldNamedAttribute { .. })
            )
        })
    };
    let mut_kw = if needs_mut { "mut " } else { "" };
    let _ = writeln!(out, "            let mut cur_vals: Vec<DynamicVal> = vec![");
    for (idx, item) in items.iter().enumerate() {
        let ir = init_regs[idx];
        let expr = if item.dyn_type == DynType::Geometry {
            format!("DynamicVal::Geometry(Arc::clone(&reg_{}))", ir.0)
        } else {
            rust_ssa::call_scalar_as(ir, kinds, RustValKind::Dyn)
        };
        let _ = writeln!(out, "                {expr},");
    }
    let _ = writeln!(out, "            ];");

    // Capture initial field items onto initial geometry items if present.
    emit_rust_capture_block(
        out,
        kinds,
        bundle,
        items,
        init_regs,
        "cur_vals",
        "            ",
    );

    let _ = writeln!(out, "            for step in 0..iters {{");
    let _ = writeln!(out, "                let zone_{slot}_iter: i32 = step;");
    let _ = writeln!(out, "                let zone_{slot}_dt: f32 = {dt_expr};");
    let _ = writeln!(
        out,
        "                let zone_{slot}_frame: f32 = {frame_expr};"
    );
    for (idx, item) in items.iter().enumerate() {
        if item.dyn_type == DynType::Geometry {
            let _ = writeln!(
                out,
                "                let zone_{slot}_in_{idx}_geo: Arc<GeoData> = cur_vals[{idx}].as_geo();"
            );
        } else {
            let _ = writeln!(
                out,
                "                let zone_{slot}_in_{idx}_item: DynamicVal = cur_vals[{idx}].clone();"
            );
        }
    }

    let body_regs =
        collect_zone_body_regs(bundle, body_start, body_out_regs, body_max_reg, skip_reg);

    rust_ssa::emit_ssa_region(
        out,
        bundle,
        kinds,
        &body_regs,
        &BTreeSet::new(),
        has_dynamic,
    );

    if let Some(sr) = skip_reg {
        let sc = rust_ssa::call_scalar_as(sr, kinds, RustValKind::Bool);
        let _ = writeln!(out, "                if {sc} {{ continue; }}");
    }

    let _ = writeln!(
        out,
        "                let {mut_kw}next_vals: Vec<DynamicVal> = vec!["
    );
    for (idx, item) in items.iter().enumerate() {
        let br = body_out_regs[idx];
        let expr = if item.dyn_type == DynType::Geometry {
            format!("DynamicVal::Geometry(Arc::clone(&reg_{}))", br.0)
        } else {
            rust_ssa::call_scalar_as(br, kinds, RustValKind::Dyn)
        };
        let _ = writeln!(out, "                    {expr},");
    }
    let _ = writeln!(out, "                ];");
    emit_rust_capture_block(
        out,
        kinds,
        bundle,
        items,
        body_out_regs,
        "next_vals",
        "                ",
    );
    let _ = writeln!(out, "                cur_vals = next_vals;");
    let _ = writeln!(out, "            }}");
    let _ = writeln!(
        out,
        "            DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::Closure, items: cur_vals }}))"
    );
    let _ = writeln!(out, "        }};");
}

/// Collect body registers reachable from `body_out_regs` + `skip_reg` within `[body_start..=body_max_reg]`.
fn collect_zone_body_regs(
    bundle: &CompiledAssetBundle,
    body_start: GeoReg,
    body_out_regs: &[GeoReg],
    body_max_reg: GeoReg,
    skip_reg: Option<GeoReg>,
) -> BTreeSet<GeoReg> {
    if body_start.0 <= body_max_reg.0 {
        let mut reachable = BTreeSet::new();
        for &br in body_out_regs {
            reachable.extend(bundle.geo_ssa.reachable_from(br));
        }
        if let Some(sr) = skip_reg {
            reachable.extend(bundle.geo_ssa.reachable_from(sr));
        }
        for idx in body_start.0..=body_max_reg.0 {
            reachable.insert(GeoReg(idx));
        }
        reachable
            .into_iter()
            .filter(|r| r.0 >= body_start.0 && r.0 <= body_max_reg.0)
            .collect()
    } else {
        BTreeSet::new()
    }
}

fn emit_rust_capture_block(
    out: &mut String,
    kinds: &[RustValKind],
    bundle: &CompiledAssetBundle,
    items: &[ZoneItemDesc],
    regs: &[GeoReg],
    vec_var: &str,
    indent: &str,
) {
    let has_geo = items.iter().any(|i| i.dyn_type == DynType::Geometry);
    if !has_geo {
        // Handle `FieldAttrRef` passthrough for attribute-only repeat zones (`anonymous_attribute_border_link_output`).
        for (idx, item) in items.iter().enumerate() {
            if item.dyn_type == DynType::Geometry {
                continue;
            }
            if let Some(GeoInstr::FieldNamedAttribute { name, domain, .. }) =
                bundle.geo_ssa.instructions.get(regs[idx].0 as usize)
            {
                let dom_expr = match domain {
                    Some(d) => format!("Some({})", rust_ssa::domain_tokens(*d)),
                    None => "None".to_string(),
                };
                let _ = writeln!(
                    out,
                    "{indent}{vec_var}[{idx}] = DynamicVal::FieldAttrRef {{ name: {name:?}.to_string(), domain: {dom_expr}, fallback: Box::new({vec_var}[{idx}].clone()) }};"
                );
            }
        }
        return;
    }

    let capturable: Vec<(usize, &ZoneItemDesc)> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| it.dyn_type != DynType::Geometry && dyn_type_is_capturable(&it.dyn_type))
        .collect();
    if capturable.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "{indent}if let Some(primary_g) = {vec_var}.iter().find_map(|v| if let DynamicVal::Geometry(g) = v {{ Some(Arc::clone(g)) }} else {{ None }}) {{"
    );
    let mut col_vars = Vec::new();
    for (idx, item) in &capturable {
        let dom = rust_ssa::domain_tokens(item.domain);
        let reg = regs[*idx];
        let val_call =
            rust_ssa::call_field_as(reg, kinds, RustValKind::Dyn, "&primary_g", dom, "k");
        let dyn_ty = dyn_type_tokens(&item.dyn_type);
        let col_var = format!("cap_col_{idx}");
        let _ = writeln!(
            out,
            "{indent}    let {col_var} = {{ let n = primary_g.domain_len({dom}); if n == 0 {{ None }} else {{ let vs: Vec<DynamicVal> = (0..n).map(|k| {val_call}).collect(); Some(volume::attr_column_from_dyn(&{dyn_ty}, &vs)) }} }};"
        );
        col_vars.push((*idx, item.domain, &item.attr_name, col_var));
    }
    let _ = writeln!(out, "{indent}    for v in &mut {vec_var} {{");
    let _ = writeln!(
        out,
        "{indent}        if let DynamicVal::Geometry(g_arc) = v {{"
    );
    let _ = writeln!(out, "{indent}            let mut g = (**g_arc).clone();");
    for (_, dom, attr_name, col_var) in col_vars {
        let dom_tok = rust_ssa::domain_tokens(dom);
        let _ = writeln!(
            out,
            "{indent}            if let Some(ref col) = {col_var} {{ g = g.store_attribute_on({dom_tok}, {attr_name:?}, col.clone()); }}"
        );
    }
    let _ = writeln!(out, "{indent}            *g_arc = Arc::new(g);");
    let _ = writeln!(out, "{indent}        }}");
    let _ = writeln!(out, "{indent}    }}");
    let _ = writeln!(out, "{indent}}}");
}

/// Source tokens naming `ty` in generated code.
pub(super) const fn dyn_type_tokens(ty: &DynType) -> &'static str {
    match ty {
        // Grid and list element types are not item types of zones or bundle filters.
        DynType::Float | DynType::Grid(_) | DynType::List(_) => "DynType::Float",
        DynType::Int => "DynType::Int",
        DynType::Bool => "DynType::Bool",
        DynType::Vec3 => "DynType::Vec3",
        DynType::Color => "DynType::Color",
        DynType::Rotation => "DynType::Rotation",
        DynType::Matrix => "DynType::Matrix",
        DynType::String => "DynType::String",
        DynType::Geometry => "DynType::Geometry",
        DynType::Object => "DynType::Object",
        DynType::Collection => "DynType::Collection",
        DynType::Material => "DynType::Material",
        DynType::Image => "DynType::Image",
        DynType::Closure => "DynType::Closure",
        DynType::Bundle => "DynType::Bundle",
        DynType::Menu => "DynType::Menu",
    }
}

/// Returns the single-expression Rust closure body for leaf/scalar [`ZonesVolInstr`] variants.
#[must_use]
pub(crate) fn rust_field_expr(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    zv: &ZonesVolInstr,
) -> String {
    match zv {
        ZonesVolInstr::ConstString(_)
        | ZonesVolInstr::ValueToString { .. }
        | ZonesVolInstr::StringJoin { .. }
        | ZonesVolInstr::FormatString { .. } => rust_string_expr(kinds, out_kind, zv),
        ZonesVolInstr::StringOp { op, text, arg } => {
            string_ops::rust_expr(kinds, out_kind, *op, *text, *arg)
        }
        ZonesVolInstr::Str(s) => string_ops::rust_str_expr(kinds, out_kind, s),
        ZonesVolInstr::ImageTexture { sampler, vector } => {
            image_ops::rust_expr(kinds, out_kind, sampler, *vector)
        }
        ZonesVolInstr::Cb(cb) => super::closures_bundles::rust_field_expr(kinds, out_kind, cb),
        ZonesVolInstr::ZoneIteration { slot } | ZonesVolInstr::ForeachInputIndex { slot } => {
            rust_ssa::coerce_expr(&format!("zone_{slot}_iter"), RustValKind::Int, out_kind)
        }
        ZonesVolInstr::ForeachInputFieldItem { slot, item_idx, .. } => rust_ssa::coerce_expr(
            &format!("zone_{slot}_in_{item_idx}_item.clone()"),
            RustValKind::Dyn,
            out_kind,
        ),
        ZonesVolInstr::IndexOfNearestIndex { position, group_id } => rust_ssa::coerce_expr(
            &format!("{}.0", nearest_expr(kinds, *position, *group_id)),
            RustValKind::Int,
            out_kind,
        ),
        ZonesVolInstr::IndexOfNearestHasNeighbor { position, group_id } => rust_ssa::coerce_expr(
            &format!("{}.1", nearest_expr(kinds, *position, *group_id)),
            RustValKind::Bool,
            out_kind,
        ),
        ZonesVolInstr::SimDeltaTime { slot } => {
            rust_ssa::coerce_expr(&format!("zone_{slot}_dt"), RustValKind::Float, out_kind)
        }
        ZonesVolInstr::SimSceneFrame {
            slot,
            is_seconds,
            fps,
        } => {
            let expr = if *is_seconds {
                format!("(zone_{slot}_frame / {fps:?}_f32)")
            } else {
                format!("zone_{slot}_frame")
            };
            rust_ssa::coerce_expr(&expr, RustValKind::Float, out_kind)
        }
        ZonesVolInstr::ZoneInputItem {
            slot,
            item_idx,
            attr_name,
            ..
        } => {
            let raw = format!(
                "zone_{slot}_in_{item_idx}_item.resolve_in_context(g, dom, i, {attr_name:?})"
            );
            rust_ssa::coerce_expr(&raw, RustValKind::Dyn, out_kind)
        }
        ZonesVolInstr::ZoneExtractItem {
            zone_run,
            item_idx,
            attr_name,
            ..
        } => {
            let zr = zone_run.0;
            let raw = format!(
                "reg_{zr}(g, dom, i).list_item({item_idx}).resolve_in_context(g, dom, i, {attr_name:?})"
            );
            rust_ssa::coerce_expr(&raw, RustValKind::Dyn, out_kind)
        }
        ZonesVolInstr::SwitchDyn {
            cond,
            if_false,
            if_true,
        } => {
            let c = rust_ssa::call_field_as(*cond, kinds, RustValKind::Bool, "g", "dom", "i");
            let f = rust_ssa::call_field_as(*if_false, kinds, out_kind, "g", "dom", "i");
            let t = rust_ssa::call_field_as(*if_true, kinds, out_kind, "g", "dom", "i");
            format!("(if {c} {{ {t} }} else {{ {f} }})")
        }
        ZonesVolInstr::IndexSwitchDyn { index, branches } => {
            if branches.is_empty() {
                out_kind.default_expr_str().to_string()
            } else {
                let idx = rust_ssa::call_field_as(*index, kinds, RustValKind::Int, "g", "dom", "i");
                let opts: Vec<String> = branches
                    .iter()
                    .map(|b| rust_ssa::call_field_as(*b, kinds, out_kind, "g", "dom", "i"))
                    .collect();
                format!(
                    "{{ let opts = [{}]; let k = ({idx}).max(0) as usize; opts.get(k).cloned().unwrap_or_else(|| opts[opts.len() - 1].clone()) }}",
                    opts.join(", ")
                )
            }
        }
        _ => out_kind.default_expr_str().to_string(),
    }
}

fn nearest_expr(kinds: &[RustValKind], position: GeoReg, group_id: GeoReg) -> String {
    let pos = rust_ssa::call_field_as(position, kinds, RustValKind::Vec3, "g", "dom", "j");
    let group = rust_ssa::call_field_as(group_id, kinds, RustValKind::Int, "g", "dom", "j");
    format!("volume::nearest_other_index(g.attribute_domain_len(dom), i, |j| {pos}, |j| {group})")
}

fn rust_string_expr(kinds: &[RustValKind], out_kind: RustValKind, zv: &ZonesVolInstr) -> String {
    match zv {
        ZonesVolInstr::ConstString(s) => rust_ssa::coerce_expr(
            &format!("DynamicVal::String({s:?}.to_string())"),
            RustValKind::Dyn,
            out_kind,
        ),
        ZonesVolInstr::ValueToString {
            is_int,
            value,
            a,
            b,
        } => {
            let v = rust_ssa::call_field_as(*value, kinds, RustValKind::Dyn, "g", "dom", "i");
            let ae = rust_ssa::call_field_as(*a, kinds, RustValKind::Int, "g", "dom", "i");
            let be = rust_ssa::call_field_as(*b, kinds, RustValKind::Int, "g", "dom", "i");
            let raw = format!(
                "DynamicVal::String(volume::eval_value_to_string({is_int}, &({v}), {ae}, {be}))"
            );
            rust_ssa::coerce_expr(&raw, RustValKind::Dyn, out_kind)
        }
        ZonesVolInstr::StringJoin { delimiter, strings } => {
            if strings.is_empty() {
                return rust_ssa::coerce_expr(
                    "DynamicVal::String(String::new())",
                    RustValKind::Dyn,
                    out_kind,
                );
            }
            let delim =
                rust_ssa::call_field_as(*delimiter, kinds, RustValKind::Dyn, "g", "dom", "i");
            let parts: Vec<String> = strings
                .iter()
                .map(|r| {
                    let s = rust_ssa::call_field_as(*r, kinds, RustValKind::Dyn, "g", "dom", "i");
                    format!("({s}).as_string()")
                })
                .collect();
            let raw = format!(
                "DynamicVal::String([{}].join(&({delim}).as_string()))",
                parts.join(", ")
            );
            rust_ssa::coerce_expr(&raw, RustValKind::Dyn, out_kind)
        }
        ZonesVolInstr::FormatString {
            format,
            item_names,
            item_regs,
        } => {
            let tpl = rust_ssa::call_field_as(*format, kinds, RustValKind::Dyn, "g", "dom", "i");
            let arg_vals: Vec<String> = item_regs
                .iter()
                .map(|r| rust_ssa::call_field_as(*r, kinds, RustValKind::Dyn, "g", "dom", "i"))
                .collect();
            let pairs: Vec<String> = item_names
                .iter()
                .enumerate()
                .map(|(idx, name)| format!("({name:?}, &vals[{idx}])"))
                .collect();
            let raw = format!(
                "{{ let vals: Vec<DynamicVal> = vec![{}]; DynamicVal::String(volume::eval_format_string(&({tpl}).as_string(), &[{}])) }}",
                arg_vals.join(", "),
                pairs.join(", ")
            );
            rust_ssa::coerce_expr(&raw, RustValKind::Dyn, out_kind)
        }
        _ => out_kind.default_expr_str().to_string(),
    }
}
