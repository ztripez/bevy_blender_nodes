//! Interpreter support for [`CbInstr`].

use super::CbInstr;
use crate::geo_lower::{GeoInstr, GeoReg, zones_vol};
use crate::interpreter::{EvalContext, FieldVal, InterpState};
use bevy_blender_nodes_core::domain::GeoData;
use bevy_blender_nodes_core::importers;
use bevy_blender_nodes_core::volume::{
    self, DynType, DynamicVal, GeoBundle, GeoBundleEntry, GeoList,
};
use bevy_blender_nodes_ir::AttrDomainIr;
use std::sync::Arc;

/// Upper bound on list lengths created by `Count` sockets (guards runaway allocations).
const MAX_LIST_LEN: i32 = 1 << 22;

impl CbInstr {
    /// Returns `true` when the instruction value is computed once and cached as a [`DynamicVal`].
    #[must_use]
    pub(crate) const fn is_cached_dyn(&self) -> bool {
        matches!(
            self,
            Self::ClosureValue { .. }
                | Self::ClosureListRun { .. }
                | Self::ListSlot { .. }
                | Self::FieldToList { .. }
                | Self::FilterList { .. }
                | Self::SortList { .. }
                | Self::CombineBundle { .. }
                | Self::JoinBundle { .. }
                | Self::StoreBundleItem { .. }
                | Self::BundleRemove { .. }
                | Self::NestedBundlePaths { .. }
                | Self::GeoGetBundle { .. }
                | Self::ImportText { .. }
        )
    }
}

fn eval_count(state: &mut InterpState<'_>, count: GeoReg) -> usize {
    let n = crate::interpreter::eval_scalar(state, count)
        .as_i32()
        .clamp(0, MAX_LIST_LEN);
    usize::try_from(n).unwrap_or(0)
}

fn read_dyn(state: &mut InterpState<'_>, reg: GeoReg) -> DynamicVal {
    let empty = state.empty_geo.clone();
    crate::interpreter::prewarm_geo_deps(state, reg);
    zones_vol::eval_dyn_mut(state, reg, EvalContext::empty(&empty))
}

fn read_list(state: &mut InterpState<'_>, reg: GeoReg) -> Arc<GeoList> {
    read_dyn(state, reg).as_list()
}

/// Evaluates `reg` as either a list operand or a field over `n` list indices.
fn values_over_list(state: &mut InterpState<'_>, reg: GeoReg, n: usize) -> Vec<DynamicVal> {
    crate::interpreter::prewarm_geo_deps(state, reg);
    if let DynamicVal::List(list) = read_dyn(state, reg) {
        return (0..n)
            .map(|i| list.get_item(i32::try_from(i).unwrap_or(i32::MAX)))
            .collect();
    }
    let geo = volume::index_context_geo(n);
    (0..n)
        .map(|i| {
            zones_vol::field_to_dyn(crate::interpreter::eval_field(
                state,
                reg,
                EvalContext::on(&geo, AttrDomainIr::Point, i),
            ))
        })
        .collect()
}

fn mask_over_list(state: &mut InterpState<'_>, reg: Option<GeoReg>, n: usize) -> Vec<bool> {
    match reg {
        None => vec![true; n],
        Some(r) => values_over_list(state, r, n)
            .iter()
            .map(DynamicVal::as_bool)
            .collect(),
    }
}

fn field_to_list(
    state: &mut InterpState<'_>,
    count: GeoReg,
    field: GeoReg,
    ty: &DynType,
) -> DynamicVal {
    let n = eval_count(state, count);
    crate::interpreter::prewarm_geo_deps(state, field);
    let geo = volume::index_context_geo(n);
    let items = (0..n)
        .map(|i| {
            zones_vol::coerce_field_to_dyn(
                crate::interpreter::eval_field(
                    state,
                    field,
                    EvalContext::on(&geo, AttrDomainIr::Point, i),
                ),
                ty,
            )
        })
        .collect();
    DynamicVal::List(Arc::new(GeoList {
        elem_type: ty.clone(),
        items,
    }))
}

#[allow(clippy::too_many_arguments)]
fn run_closure_list(
    state: &mut InterpState<'_>,
    slot: u32,
    count: GeoReg,
    out_tys: &[DynType],
    body_start: GeoReg,
    body_max_reg: GeoReg,
    out_regs: &[GeoReg],
) -> DynamicVal {
    let n = eval_count(state, count);
    let empty = state.empty_geo.clone();
    let mut cols: Vec<Vec<DynamicVal>> = vec![Vec::with_capacity(n); out_regs.len()];
    for i in 0..n {
        state
            .zones_vol
            .zone_iter
            .insert(slot, i32::try_from(i).unwrap_or(i32::MAX));
        zones_vol::clear_zone_caches(state, body_start, body_max_reg);
        for (k, &reg) in out_regs.iter().enumerate() {
            if let Some(GeoInstr::FieldNamedAttribute { name, domain, .. }) =
                state.prog.instructions.get(reg.0 as usize)
            {
                cols[k].push(DynamicVal::FieldAttrRef {
                    name: name.clone(),
                    domain: *domain,
                    fallback: Box::new(DynamicVal::Empty),
                });
                continue;
            }
            crate::interpreter::prewarm_geo_deps(state, reg);
            let v = zones_vol::eval_dyn_mut(state, reg, EvalContext::empty(&empty));
            let ty = out_tys.get(k).cloned().unwrap_or(DynType::Float);
            cols[k].push(zones_vol::coerce_dyn_result(v, &ty));
        }
    }
    let lists = cols
        .into_iter()
        .enumerate()
        .map(|(k, items)| {
            DynamicVal::List(Arc::new(GeoList {
                elem_type: out_tys.get(k).cloned().unwrap_or(DynType::Float),
                items,
            }))
        })
        .collect();
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::Closure,
        items: lists,
    }))
}

fn compute_cached(state: &mut InterpState<'_>, cb: &CbInstr) -> DynamicVal {
    match cb {
        CbInstr::ClosureValue { id } => DynamicVal::Closure(Some(*id)),
        CbInstr::ClosureListRun {
            slot,
            count,
            out_tys,
            body_start,
            body_max_reg,
            out_regs,
        } => run_closure_list(
            state,
            *slot,
            *count,
            out_tys,
            *body_start,
            *body_max_reg,
            out_regs,
        ),
        CbInstr::ListSlot { run, idx } => {
            let list = read_list(state, *run);
            list.get_item(i32::try_from(*idx).unwrap_or(i32::MAX))
        }
        CbInstr::FieldToList { count, field, ty } => field_to_list(state, *count, *field, ty),
        CbInstr::FilterList {
            list,
            selection,
            inverted,
        } => {
            let src = read_list(state, *list);
            let mask = mask_over_list(state, *selection, src.items.len());
            DynamicVal::List(Arc::new(volume::filter_list_items(&src, &mask, !*inverted)))
        }
        CbInstr::SortList {
            list,
            selection,
            group_id,
            weight,
        } => {
            let src = read_list(state, *list);
            let n = src.items.len();
            if n <= 1 {
                return DynamicVal::List(src);
            }
            let sel = mask_over_list(state, *selection, n);
            let groups: Vec<i32> = group_id.map_or_else(
                || vec![0; n],
                |r| {
                    values_over_list(state, r, n)
                        .iter()
                        .map(DynamicVal::as_i32)
                        .collect()
                },
            );
            let weights: Vec<f32> = weight.map_or_else(
                || vec![0.0; n],
                |r| {
                    values_over_list(state, r, n)
                        .iter()
                        .map(DynamicVal::as_f32)
                        .collect()
                },
            );
            let order = volume::sort_list_order(n, |i| {
                sel.get(i)
                    .copied()
                    .unwrap_or(false)
                    .then(|| (groups[i], weights[i]))
            });
            DynamicVal::List(Arc::new(volume::gather_list(&src, &order)))
        }
        _ => compute_cached_bundle(state, cb),
    }
}

fn read_bundle(state: &mut InterpState<'_>, reg: GeoReg) -> Arc<GeoBundle> {
    read_dyn(state, reg).as_bundle()
}

fn read_path(state: &mut InterpState<'_>, reg: GeoReg) -> String {
    read_dyn(state, reg).as_string()
}

fn compute_cached_bundle(state: &mut InterpState<'_>, cb: &CbInstr) -> DynamicVal {
    match cb {
        CbInstr::CombineBundle { names, regs, tys } => {
            let mut bundle = GeoBundle::default();
            for ((name, &reg), ty) in names.iter().zip(regs).zip(tys) {
                let value = zones_vol::coerce_dyn_result(read_dyn(state, reg), ty);
                bundle
                    .entries
                    .insert(name.clone(), GeoBundleEntry { value });
            }
            DynamicVal::Bundle(Arc::new(bundle))
        }
        CbInstr::JoinBundle { bundles } => {
            let all: Vec<Arc<GeoBundle>> = bundles.iter().map(|&r| read_bundle(state, r)).collect();
            let refs: Vec<&GeoBundle> = all.iter().map(AsRef::as_ref).collect();
            DynamicVal::Bundle(Arc::new(GeoBundle::join(&refs)))
        }
        CbInstr::StoreBundleItem {
            bundle,
            path,
            value,
            ty,
        } => {
            let mut b = (*read_bundle(state, *bundle)).clone();
            let p = read_path(state, *path);
            let v = zones_vol::coerce_dyn_result(read_dyn(state, *value), ty);
            b.store_path(&p, v);
            DynamicVal::Bundle(Arc::new(b))
        }
        CbInstr::BundleRemove {
            bundle,
            path,
            remove,
        } => {
            let mut b = (*read_bundle(state, *bundle)).clone();
            let p = read_path(state, *path);
            if crate::interpreter::eval_scalar(state, *remove).as_bool() {
                let _ = b.remove_path(&p);
            }
            DynamicVal::Bundle(Arc::new(b))
        }
        CbInstr::NestedBundlePaths {
            bundle,
            mode,
            data_ty,
        } => {
            let b = read_bundle(state, *bundle);
            let mut paths: Vec<String> = match mode {
                super::bundles::PathMode::All => b.nested_paths(false),
                super::bundles::PathMode::BundleType => Vec::new(),
                super::bundles::PathMode::DataType => b
                    .nested_paths(false)
                    .into_iter()
                    .filter(|p| match (b.get_path(p), data_ty) {
                        (Some(v), Some(ty)) => volume::dyn_value_has_type(&v, ty),
                        _ => false,
                    })
                    .collect(),
            };
            paths.sort();
            DynamicVal::List(Arc::new(GeoList {
                elem_type: DynType::String,
                items: paths.into_iter().map(DynamicVal::String).collect(),
            }))
        }
        CbInstr::ImportText { path, blend_dir } => {
            let p = read_path(state, *path);
            let full = importers::resolve_path(&p, blend_dir);
            DynamicVal::String(importers::import_text(&full))
        }
        CbInstr::GeoGetBundle { geo } => {
            let g = crate::interpreter::eval_geo_reg(state, *geo);
            DynamicVal::Bundle(
                g.bundle
                    .clone()
                    .unwrap_or_else(|| Arc::new(GeoBundle::default())),
            )
        }
        _ => DynamicVal::Empty,
    }
}

fn bundle_item(
    state: &InterpState<'_>,
    bundle: GeoReg,
    path: GeoReg,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    let b = zones_vol::eval_dyn_reg_readonly(state, bundle, ectx).as_bundle();
    let p = zones_vol::eval_dyn_reg_readonly(state, path, ectx).as_string();
    b.get_path(&p)
}

/// Computes (and caches) the cached-dynamic value of `reg`; `None` for per-element instructions.
pub(crate) fn eval_dyn_value(
    state: &mut InterpState<'_>,
    reg: GeoReg,
    cb: &CbInstr,
) -> Option<DynamicVal> {
    if !cb.is_cached_dyn() {
        return None;
    }
    if let Some(v) = state.zones_vol.dyn_cache.get(&reg) {
        return Some(v.clone());
    }
    let v = compute_cached(state, cb);
    state.zones_vol.dyn_cache.insert(reg, v.clone());
    Some(v)
}

/// Prewarms the dynamic caches needed by `cb` so immutable field evaluation can read them.
pub(crate) fn prewarm(state: &mut InterpState<'_>, reg: GeoReg, cb: &CbInstr) {
    if cb.is_cached_dyn() {
        let _ = eval_dyn_value(state, reg, cb);
    } else {
        for dep in cb.operand_regs() {
            crate::interpreter::prewarm_geo_deps(state, dep);
        }
    }
}

fn dyn_item_at(
    state: &InterpState<'_>,
    list: GeoReg,
    index: GeoReg,
    ectx: EvalContext<'_>,
) -> DynamicVal {
    let list = zones_vol::eval_dyn_reg_readonly(state, list, ectx).as_list();
    let idx = crate::interpreter::eval_field(state, index, ectx).as_i32();
    list.get_item(idx)
}

/// Evaluates a dyn-typed [`CbInstr`] in element context for the mutable (`eval_dyn_mut`) path.
pub(crate) fn eval_dyn_mut(
    state: &mut InterpState<'_>,
    reg: GeoReg,
    cb: &CbInstr,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    if let Some(v) = eval_dyn_value(state, reg, cb) {
        return Some(v);
    }
    match cb {
        CbInstr::ListGetDyn { list, index } => {
            crate::interpreter::prewarm_geo_deps(state, *list);
            crate::interpreter::prewarm_geo_deps(state, *index);
            Some(dyn_item_at(state, *list, *index, ectx))
        }
        CbInstr::BundleItemDyn { bundle, path } => {
            crate::interpreter::prewarm_geo_deps(state, *bundle);
            crate::interpreter::prewarm_geo_deps(state, *path);
            Some(bundle_item(state, *bundle, *path, ectx).unwrap_or_default())
        }
        _ => None,
    }
}

/// Evaluates a dyn-typed [`CbInstr`] through the immutable (`eval_dyn_reg_readonly`) path.
pub(crate) fn eval_dyn_readonly(
    state: &InterpState<'_>,
    reg: GeoReg,
    cb: &CbInstr,
    ectx: EvalContext<'_>,
) -> Option<DynamicVal> {
    if cb.is_cached_dyn() {
        return Some(
            state
                .zones_vol
                .dyn_cache
                .get(&reg)
                .cloned()
                .unwrap_or(DynamicVal::Empty),
        );
    }
    match cb {
        CbInstr::ListGetDyn { list, index } => Some(dyn_item_at(state, *list, *index, ectx)),
        CbInstr::BundleItemDyn { bundle, path } => {
            Some(bundle_item(state, *bundle, *path, ectx).unwrap_or_default())
        }
        _ => None,
    }
}

/// Evaluates field-valued [`CbInstr`] variants.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    cb: &CbInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match cb {
        CbInstr::ListLength { list } => {
            let l = zones_vol::eval_dyn_reg_readonly(state, *list, ectx).as_list();
            Some(FieldVal::Int(l.len_i32()))
        }
        CbInstr::ListGetItem { list, index, ty } => {
            let item = dyn_item_at(state, *list, *index, ectx);
            let resolved = item.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, "");
            Some(zones_vol::coerce_dyn_to_field(&resolved, ty))
        }
        CbInstr::ListGetDyn { list, index } => {
            let item = dyn_item_at(state, *list, *index, ectx);
            Some(FieldVal::Bool(!item.as_string().is_empty()))
        }
        CbInstr::BundleItem { bundle, path, ty } => {
            let v = bundle_item(state, *bundle, *path, ectx).unwrap_or_default();
            let resolved = v.resolve_in_context(ectx.geo, ectx.domain, ectx.idx, "");
            Some(zones_vol::coerce_dyn_to_field(&resolved, ty))
        }
        CbInstr::BundleExists { bundle, path } => Some(FieldVal::Bool(
            bundle_item(state, *bundle, *path, ectx).is_some(),
        )),
        CbInstr::BundleItemDyn { .. } => Some(FieldVal::Float(0.0)),
        CbInstr::TagFilter { filter, tags } => {
            let f = zones_vol::eval_dyn_reg_readonly(state, *filter, ectx).as_string();
            let t = zones_vol::eval_dyn_reg_readonly(state, *tags, ectx).as_list();
            let set: Vec<String> = t.items.iter().map(DynamicVal::as_string).collect();
            Some(FieldVal::Bool(volume::tag_filter_matches(&f, &set)))
        }
        _ if cb.is_cached_dyn() => Some(FieldVal::Float(0.0)),
        _ => None,
    }
}

/// Evaluates geometry-valued [`CbInstr`] variants.
pub(crate) fn eval_geo(state: &mut InterpState<'_>, cb: &CbInstr) -> Option<GeoData> {
    match cb {
        CbInstr::ListGetGeo { list, index } => {
            let items = read_list(state, *list);
            let idx = crate::interpreter::eval_scalar(state, *index).as_i32();
            Some((*items.get_item(idx).as_geo()).clone())
        }
        CbInstr::BundleItemGeo { bundle, path } => {
            let b = read_bundle(state, *bundle);
            let p = read_path(state, *path);
            Some((*b.get_path(&p).unwrap_or_default().as_geo()).clone())
        }
        CbInstr::ImportGeo {
            kind,
            path,
            delimiter,
            blend_dir,
        } => {
            let p = read_path(state, *path);
            let delim = delimiter.map(|d| read_path(state, d));
            Some(run_import(*kind, &p, delim.as_deref(), blend_dir))
        }
        CbInstr::GeoStripBundle { geo, remove } => {
            let mut g = (*crate::interpreter::eval_geo_reg(state, *geo)).clone();
            let strip = remove.is_some_and(|r| crate::interpreter::eval_scalar(state, r).as_bool());
            if strip {
                g.bundle = None;
            }
            Some(g)
        }
        CbInstr::GeoSetBundle { geo, bundle } => {
            let mut g = (*crate::interpreter::eval_geo_reg(state, *geo)).clone();
            g.bundle = Some(read_bundle(state, *bundle));
            Some(g)
        }
        _ => None,
    }
}

/// Returns whether `reg` is an instruction whose value is a list.
#[allow(dead_code)]
pub(crate) fn is_list_reg(state: &InterpState<'_>, reg: GeoReg) -> bool {
    matches!(
        state.prog.instructions.get(reg.0 as usize),
        Some(GeoInstr::ZonesVol(zv)) if matches!(
            zv.as_ref(),
            zones_vol::ZonesVolInstr::Cb(cb) if matches!(
                cb.as_ref(),
                CbInstr::FieldToList { .. }
                    | CbInstr::ListSlot { .. }
                    | CbInstr::FilterList { .. }
                    | CbInstr::SortList { .. }
            )
        )
    )
}

/// Reads an import file of `kind` (shared by the interpreter and generated code).
#[must_use]
pub(crate) fn run_import(
    kind: super::imports::ImportKind,
    path: &str,
    delimiter: Option<&str>,
    blend_dir: &str,
) -> GeoData {
    use super::imports::ImportKind;
    let full = importers::resolve_path(path, blend_dir);
    match kind {
        ImportKind::Csv => importers::import_csv(&full, delimiter.unwrap_or(",")),
        ImportKind::Obj => importers::import_obj(&full),
        ImportKind::Ply => importers::import_ply(&full),
        ImportKind::Stl => importers::import_stl(&full),
    }
}
