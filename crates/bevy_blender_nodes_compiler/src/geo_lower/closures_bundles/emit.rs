//! Rust SSA code generation for [`CbInstr`].

use super::CbInstr;
use crate::analysis::CompiledAssetBundle;
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::geo_lower::zones_vol::{self, dyn_type_tokens};
use crate::geo_lower::{GeoInstr, GeoReg};
use bevy_blender_nodes_core::volume::DynType;
use std::collections::BTreeSet;
use std::fmt::Write as _;

const GEO_VAR: &str = "&ctx_geo";
const POINT: &str = "AttrDomainIr::Point";

/// Returns the inferred [`RustValKind`] for `cb`.
#[must_use]
pub(crate) fn infer_kind(cb: &CbInstr) -> RustValKind {
    match cb {
        CbInstr::ListGetGeo { .. }
        | CbInstr::BundleItemGeo { .. }
        | CbInstr::GeoStripBundle { .. }
        | CbInstr::GeoSetBundle { .. }
        | CbInstr::ImportGeo { .. } => RustValKind::Geo,
        CbInstr::BundleExists { .. } | CbInstr::TagFilter { .. } => RustValKind::Bool,
        CbInstr::ListLength { .. } => RustValKind::Int,
        CbInstr::ListGetItem { ty, .. } | CbInstr::BundleItem { ty, .. } => match ty {
            DynType::Float => RustValKind::Float,
            DynType::Int => RustValKind::Int,
            DynType::Bool => RustValKind::Bool,
            DynType::Vec3 => RustValKind::Vec3,
            DynType::Rotation => RustValKind::Quat,
            _ => RustValKind::Dyn,
        },
        _ => RustValKind::Dyn,
    }
}

/// Reads `reg` as a `DynamicVal` operand (geometry registers are values, not closures).
fn dyn_arg(reg: GeoReg, kinds: &[RustValKind]) -> String {
    if kinds[reg.0 as usize] == RustValKind::Geo {
        format!("DynamicVal::Geometry(Arc::clone(&reg_{}))", reg.0)
    } else {
        rust_ssa::call_field_as(reg, kinds, RustValKind::Dyn, "g", "dom", "i")
    }
}

fn dyn_call(reg: GeoReg, kinds: &[RustValKind], geo: &str, idx: &str) -> String {
    rust_ssa::call_field_as(reg, kinds, RustValKind::Dyn, geo, POINT, idx)
}

fn count_expr(count: GeoReg, kinds: &[RustValKind]) -> String {
    let c = rust_ssa::call_scalar_as(count, kinds, RustValKind::Int);
    format!("(({c}).clamp(0, 4_194_304) as usize)")
}

/// Per-index values of `reg` used as a list operand or a list-context field (`Vec<DynamicVal>`).
fn values_expr(reg: GeoReg, kinds: &[RustValKind]) -> String {
    let v = dyn_call(reg, kinds, GEO_VAR, "k");
    format!("(0..n).map(|k| volume::list_or_single_item(&({v}), k)).collect::<Vec<DynamicVal>>()")
}

fn selection_mask(sel: Option<GeoReg>, kinds: &[RustValKind]) -> String {
    sel.map_or_else(
        || "vec![true; n]".to_string(),
        |r| {
            format!(
                "{}.iter().map(DynamicVal::as_bool).collect::<Vec<bool>>()",
                values_expr(r, kinds)
            )
        },
    )
}

/// Single-expression body for leaf [`CbInstr`] variants (`|g, dom, i| -> out_kind { .. }`).
#[must_use]
pub(crate) fn rust_field_expr(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    cb: &CbInstr,
) -> String {
    let dynv = |raw: &str| rust_ssa::coerce_expr(raw, RustValKind::Dyn, out_kind);
    match cb {
        CbInstr::ClosureValue { id } => dynv(&format!("DynamicVal::Closure(Some({id}))")),
        CbInstr::ListSlot { run, idx } => {
            let r = rust_ssa::call_field_as(*run, kinds, RustValKind::Dyn, "g", "dom", "i");
            dynv(&format!("({r}).list_item({idx})"))
        }
        CbInstr::FieldToList { count, field, ty } => {
            let n = count_expr(*count, kinds);
            let f = dyn_call(*field, kinds, GEO_VAR, "k");
            let ty = dyn_type_tokens(ty);
            dynv(&format!(
                "{{ let n = {n}; let ctx_geo = volume::index_context_geo(n); DynamicVal::List(Arc::new(GeoList {{ elem_type: {ty}, items: (0..n).map(|k| {f}).collect() }})) }}"
            ))
        }
        CbInstr::ListLength { list } => {
            let l = rust_ssa::call_field_as(*list, kinds, RustValKind::Dyn, "g", "dom", "i");
            rust_ssa::coerce_expr(
                &format!("({l}).as_list().len_i32()"),
                RustValKind::Int,
                out_kind,
            )
        }
        CbInstr::ListGetItem { list, index, .. } | CbInstr::ListGetDyn { list, index } => {
            let l = rust_ssa::call_field_as(*list, kinds, RustValKind::Dyn, "g", "dom", "i");
            let ix = rust_ssa::call_field_as(*index, kinds, RustValKind::Int, "g", "dom", "i");
            dynv(&format!(
                "({l}).as_list().get_item({ix}).resolve_in_context(g, dom, i, \"\")"
            ))
        }
        CbInstr::FilterList {
            list,
            selection,
            inverted,
        } => {
            let l = rust_ssa::call_field_as(*list, kinds, RustValKind::Dyn, "g", "dom", "i");
            let mask = selection_mask(*selection, kinds);
            let keep = !*inverted;
            dynv(&format!(
                "{{ let src = ({l}).as_list(); let n = src.items.len(); let ctx_geo = volume::index_context_geo(n); let mask: Vec<bool> = {mask}; DynamicVal::List(Arc::new(volume::filter_list_items(&src, &mask, {keep}))) }}"
            ))
        }
        CbInstr::SortList {
            list,
            selection,
            group_id,
            weight,
        } => {
            let l = rust_ssa::call_field_as(*list, kinds, RustValKind::Dyn, "g", "dom", "i");
            let sel = selection_mask(*selection, kinds);
            let groups = group_id.map_or_else(
                || "vec![0_i32; n]".to_string(),
                |r| {
                    format!(
                        "{}.iter().map(DynamicVal::as_i32).collect::<Vec<i32>>()",
                        values_expr(r, kinds)
                    )
                },
            );
            let weights = weight.map_or_else(
                || "vec![0.0_f32; n]".to_string(),
                |r| {
                    format!(
                        "{}.iter().map(DynamicVal::as_f32).collect::<Vec<f32>>()",
                        values_expr(r, kinds)
                    )
                },
            );
            dynv(&format!(
                "{{ let src = ({l}).as_list(); let n = src.items.len(); let ctx_geo = volume::index_context_geo(n); let sel: Vec<bool> = {sel}; let groups: Vec<i32> = {groups}; let weights: Vec<f32> = {weights}; let order = volume::sort_list_order(n, |j| sel[j].then(|| (groups[j], weights[j]))); DynamicVal::List(Arc::new(volume::gather_list(&src, &order))) }}"
            ))
        }
        _ => rust_bundle_expr(kinds, out_kind, cb),
    }
}

fn rust_bundle_expr(kinds: &[RustValKind], out_kind: RustValKind, cb: &CbInstr) -> String {
    let dynv = |raw: &str| rust_ssa::coerce_expr(raw, RustValKind::Dyn, out_kind);
    let path_of = |r: GeoReg| format!("({}).as_string()", dyn_arg(r, kinds));
    let bundle_of = |r: GeoReg| format!("({}).as_bundle()", dyn_arg(r, kinds));
    match cb {
        CbInstr::CombineBundle { names, regs, .. } => {
            let mut inserts = String::new();
            for (n, &r) in names.iter().zip(regs) {
                let _ = write!(
                    inserts,
                    "b.entries.insert({n:?}.to_string(), volume::GeoBundleEntry {{ value: {} }});",
                    dyn_arg(r, kinds)
                );
            }
            dynv(&format!(
                "{{ let mut b = GeoBundle::default(); {inserts} DynamicVal::Bundle(Arc::new(b)) }}"
            ))
        }
        CbInstr::JoinBundle { bundles } => {
            let items: Vec<String> = bundles.iter().map(|&r| bundle_of(r)).collect();
            dynv(&format!(
                "{{ let all: Vec<Arc<GeoBundle>> = vec![{}]; let refs: Vec<&GeoBundle> = all.iter().map(|b| b.as_ref()).collect(); DynamicVal::Bundle(Arc::new(GeoBundle::join(&refs))) }}",
                items.join(", ")
            ))
        }
        CbInstr::StoreBundleItem {
            bundle,
            path,
            value,
            ..
        } => dynv(&format!(
            "{{ let mut b = (*{}).clone(); b.store_path(&{}, {}); DynamicVal::Bundle(Arc::new(b)) }}",
            bundle_of(*bundle),
            path_of(*path),
            dyn_arg(*value, kinds)
        )),
        CbInstr::BundleRemove {
            bundle,
            path,
            remove,
        } => {
            let rm = rust_ssa::call_field_as(*remove, kinds, RustValKind::Bool, "g", "dom", "i");
            dynv(&format!(
                "{{ let mut b = (*{}).clone(); if {rm} {{ let _ = b.remove_path(&{}); }} DynamicVal::Bundle(Arc::new(b)) }}",
                bundle_of(*bundle),
                path_of(*path)
            ))
        }
        CbInstr::BundleItem { bundle, path, .. } | CbInstr::BundleItemDyn { bundle, path } => {
            dynv(&format!(
                "{}.get_path(&{}).unwrap_or_default().resolve_in_context(g, dom, i, \"\")",
                bundle_of(*bundle),
                path_of(*path)
            ))
        }
        CbInstr::BundleExists { bundle, path } => rust_ssa::coerce_expr(
            &format!(
                "{}.get_path(&{}).is_some()",
                bundle_of(*bundle),
                path_of(*path)
            ),
            RustValKind::Bool,
            out_kind,
        ),
        CbInstr::NestedBundlePaths {
            bundle,
            mode,
            data_ty,
        } => {
            let all = format!("{}.nested_paths(false)", bundle_of(*bundle));
            let body = match (mode, data_ty) {
                (super::bundles::PathMode::All, _) => {
                    format!("let mut paths: Vec<String> = {all};")
                }
                (super::bundles::PathMode::DataType, Some(ty)) => format!(
                    "let bundle = {}; let mut paths: Vec<String> = bundle.nested_paths(false).into_iter().filter(|p| bundle.get_path(p).is_some_and(|v| volume::dyn_value_has_type(&v, &{}))).collect();",
                    bundle_of(*bundle),
                    dyn_type_tokens(ty)
                ),
                _ => "let mut paths: Vec<String> = Vec::new();".to_string(),
            };
            dynv(&format!(
                "{{ {body} paths.sort(); DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::String, items: paths.into_iter().map(DynamicVal::String).collect() }})) }}"
            ))
        }
        _ => rust_interop_expr(kinds, out_kind, cb),
    }
}

/// Text import, geometry-to-bundle and tag filtering expressions.
fn rust_interop_expr(kinds: &[RustValKind], out_kind: RustValKind, cb: &CbInstr) -> String {
    let dynv = |raw: &str| rust_ssa::coerce_expr(raw, RustValKind::Dyn, out_kind);
    let path_of = |r: GeoReg| format!("({}).as_string()", dyn_arg(r, kinds));
    match cb {
        CbInstr::ImportText { path, blend_dir } => dynv(&format!(
            "DynamicVal::String(bevy_blender_nodes::core::importers::import_text(&bevy_blender_nodes::core::importers::resolve_path(&{}, {blend_dir:?})))",
            path_of(*path)
        )),
        CbInstr::GeoGetBundle { geo } => dynv(&format!(
            "DynamicVal::Bundle(reg_{}.bundle.clone().unwrap_or_default())",
            geo.0
        )),
        CbInstr::TagFilter { filter, tags } => rust_ssa::coerce_expr(
            &format!(
                "volume::tag_filter_matches(&({}).as_string(), &({}).as_list().items.iter().map(DynamicVal::as_string).collect::<Vec<String>>())",
                dyn_arg(*filter, kinds),
                dyn_arg(*tags, kinds)
            ),
            RustValKind::Bool,
            out_kind,
        ),
        _ => out_kind.default_expr_str().to_string(),
    }
}

/// Emits `GeoData`-returning [`CbInstr`] statements.
pub(crate) fn emit_rust_geo_instr(
    out: &mut String,
    kinds: &[RustValKind],
    r: GeoReg,
    cb: &CbInstr,
) {
    let id = r.0;
    match cb {
        CbInstr::ListGetGeo { list, index } => {
            let l = rust_ssa::call_scalar_as(*list, kinds, RustValKind::Dyn);
            let ix = rust_ssa::call_scalar_as(*index, kinds, RustValKind::Int);
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = ({l}).as_list().get_item({ix}).as_geo();"
            );
        }
        CbInstr::ImportGeo {
            kind,
            path,
            delimiter,
            blend_dir,
        } => {
            let p = format!("({}).as_string()", dyn_arg_scalar(*path, kinds));
            let d = delimiter.map_or_else(
                || "None".to_string(),
                |r| format!("Some(({}).as_string().as_str())", dyn_arg_scalar(r, kinds)),
            );
            let fname = match kind {
                super::imports::ImportKind::Csv => "import_csv",
                super::imports::ImportKind::Obj => "import_obj",
                super::imports::ImportKind::Ply => "import_ply",
                super::imports::ImportKind::Stl => "import_stl",
            };
            let call = if *kind == super::imports::ImportKind::Csv {
                format!(
                    "bevy_blender_nodes::core::importers::import_csv(&bevy_blender_nodes::core::importers::resolve_path(&{p}, {blend_dir:?}), {d}.unwrap_or(\",\"))"
                )
            } else {
                format!(
                    "bevy_blender_nodes::core::importers::{fname}(&bevy_blender_nodes::core::importers::resolve_path(&{p}, {blend_dir:?}))"
                )
            };
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = Arc::new({call});"
            );
        }
        CbInstr::BundleItemGeo { bundle, path } => {
            let b = format!("({}).as_bundle()", dyn_arg_scalar(*bundle, kinds));
            let p = format!("({}).as_string()", dyn_arg_scalar(*path, kinds));
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = {b}.get_path(&{p}).unwrap_or_default().as_geo();"
            );
        }
        CbInstr::GeoStripBundle { geo, remove } => {
            let g = geo.0;
            let strip = remove.map_or_else(
                || "false".to_string(),
                |r| rust_ssa::call_scalar_as(r, kinds, RustValKind::Bool),
            );
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = {{ let mut g = (*reg_{g}).clone(); if {strip} {{ g.bundle = None; }} Arc::new(g) }};"
            );
        }
        CbInstr::GeoSetBundle { geo, bundle } => {
            let g = geo.0;
            let b = format!("({}).as_bundle()", dyn_arg_scalar(*bundle, kinds));
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = {{ let mut g = (*reg_{g}).clone(); g.bundle = Some({b}); Arc::new(g) }};"
            );
        }
        _ => {
            let _ = writeln!(
                out,
                "        let reg_{id}: Arc<GeoData> = Arc::new(GeoData::default());"
            );
        }
    }
}

fn dyn_arg_scalar(reg: GeoReg, kinds: &[RustValKind]) -> String {
    if kinds[reg.0 as usize] == RustValKind::Geo {
        format!("DynamicVal::Geometry(Arc::clone(&reg_{}))", reg.0)
    } else {
        rust_ssa::call_scalar_as(reg, kinds, RustValKind::Dyn)
    }
}

/// Emits multi-line eager statements; returns `true` when `cb` was handled completely.
pub(crate) fn emit_rust_field_instr(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    r: GeoReg,
    kind: RustValKind,
    cb: &CbInstr,
    has_dynamic: bool,
) -> bool {
    if matches!(
        cb,
        CbInstr::FieldToList { .. } | CbInstr::FilterList { .. } | CbInstr::SortList { .. }
    ) {
        // A list does not depend on the element that reads it: build it once, as the
        // interpreter caches it, instead of once per read.
        let id = r.0;
        let ty = kind.rust_type_str();
        let body = rust_field_expr(kinds, kind, cb);
        let _ = writeln!(
            out,
            "        let val_{id}: {ty} = {{ let g = &empty_geo; let dom = AttrDomainIr::Point; let i = 0_usize; let _ = (g, dom, i); {body} }};"
        );
        let _ = writeln!(
            out,
            "        let reg_{id} = |_g: &FieldCtx<'_>, _dom: AttrDomainIr, _i: usize| -> {ty} {{ val_{id}.clone() }};"
        );
        return true;
    }
    let CbInstr::ClosureListRun {
        slot,
        count,
        body_start,
        body_max_reg,
        out_regs,
        ..
    } = cb
    else {
        return false;
    };
    let id = r.0;
    let ty = kind.rust_type_str();
    let n = count_expr(*count, kinds);
    let _ = writeln!(out, "        let val_{id}: DynamicVal = {{");
    let _ = writeln!(out, "            let n = {n};");
    let _ = writeln!(
        out,
        "            let mut cols: Vec<Vec<DynamicVal>> = vec![Vec::with_capacity(n); {}];",
        out_regs.len()
    );
    let _ = writeln!(out, "            for step in 0..n {{");
    let _ = writeln!(
        out,
        "                let zone_{slot}_iter: i32 = step as i32;"
    );
    let body_regs: BTreeSet<GeoReg> = if body_start.0 <= body_max_reg.0 {
        let mut reachable = BTreeSet::new();
        for &br in out_regs {
            reachable.extend(bundle.geo_ssa.reachable_from(br));
        }
        for idx in body_start.0..=body_max_reg.0 {
            reachable.insert(GeoReg(idx));
        }
        reachable
            .into_iter()
            .filter(|x| x.0 >= body_start.0 && x.0 <= body_max_reg.0)
            .collect()
    } else {
        BTreeSet::new()
    };
    rust_ssa::emit_ssa_region(
        out,
        bundle,
        kinds,
        &body_regs,
        &BTreeSet::new(),
        has_dynamic,
    );
    for (k, &reg) in out_regs.iter().enumerate() {
        let expr = if kinds[reg.0 as usize] == RustValKind::Geo {
            format!("DynamicVal::Geometry(Arc::clone(&reg_{}))", reg.0)
        } else {
            rust_ssa::call_scalar_as(reg, kinds, RustValKind::Dyn)
        };
        let _ = writeln!(out, "                cols[{k}].push({expr});");
    }
    let _ = writeln!(out, "            }}");
    let _ = writeln!(
        out,
        "            DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::Closure, items: cols.into_iter().map(|items| DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::Float, items }}))).collect() }}))"
    );
    let _ = writeln!(out, "        }};");
    let _ = writeln!(
        out,
        "        let reg_{id} = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> {ty} {{ val_{id}.clone() }};"
    );
    true
}

/// Marker so the zone module can recognize closure-owned instructions in generic code paths.
#[allow(dead_code)]
pub(crate) fn is_cb_instr(instr: &GeoInstr) -> bool {
    matches!(
        instr,
        GeoInstr::ZonesVol(zv) if matches!(zv.as_ref(), zones_vol::ZonesVolInstr::Cb(_))
    )
}
