//! Rust code generation for the For Each Geometry Element zone, mirroring
//! `run_foreach_zone_interp`.

use super::{ForeachGenGroup, ZoneItemDesc, ZonesVolInstr, dyn_type_to_rust_kind, dyn_type_tokens};
use crate::analysis::CompiledAssetBundle;
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::geo_lower::GeoReg;
use bevy_blender_nodes_core::volume::DynType;
use bevy_blender_nodes_ir::AttrDomainIr;
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Borrowed operands of one `ForeachZoneRun` instruction.
pub(super) struct ForeachRun<'a> {
    pub slot: u32,
    pub domain: AttrDomainIr,
    pub geo: GeoReg,
    pub selection: Option<GeoReg>,
    pub input_regs: &'a [GeoReg],
    pub main_items: &'a [ZoneItemDesc],
    pub main_out_regs: &'a [GeoReg],
    pub gen_groups: &'a [ForeachGenGroup],
    pub total_out_count: usize,
    pub body_start: GeoReg,
    pub body_max_reg: GeoReg,
}

impl<'a> ForeachRun<'a> {
    pub(super) fn from_instr(instr: &'a ZonesVolInstr) -> Option<Self> {
        let ZonesVolInstr::ForeachZoneRun {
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
        } = instr
        else {
            return None;
        };
        Some(Self {
            slot: *slot,
            domain: *domain,
            geo: *geo,
            selection: *selection,
            input_regs,
            main_items,
            main_out_regs,
            gen_groups,
            total_out_count: *total_out_count,
            body_start: *body_start,
            body_max_reg: *body_max_reg,
        })
    }
}

/// `mut` for an emitted accumulator that has at least one slot to write.
const fn mut_keyword(slots: usize) -> &'static str {
    if slots == 0 { "" } else { "mut " }
}

/// Emits `val_{id}`, the list of zone outputs, and the `reg_{id}` closure returning it.
pub(super) fn emit(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    id: u32,
    run: &ForeachRun<'_>,
    has_dynamic: bool,
) {
    let dom = rust_ssa::domain_tokens(run.domain);
    let _ = writeln!(out, "        let val_{id}: DynamicVal = {{");
    let _ = writeln!(
        out,
        "            let {}gen_accum: Vec<Vec<GeoData>> = vec![Vec::new(); {}];",
        mut_keyword(run.gen_groups.len()),
        run.gen_groups.len()
    );
    let _ = writeln!(
        out,
        "            let out_main_geo = volume::foreach_map_components((*reg_{}).clone(), {dom}, |comp| {{",
        run.geo.0
    );
    let _ = writeln!(
        out,
        "                let len = comp.attribute_domain_len({dom});"
    );
    let _ = writeln!(
        out,
        "                let {}main_cols = vec![vec![DynamicVal::Empty; len]; {}];",
        mut_keyword(run.main_items.len()),
        run.main_items.len()
    );
    let _ = writeln!(out, "                for e in 0..len {{");
    emit_element_bindings(out, kinds, run);
    let body_regs: BTreeSet<GeoReg> = (run.body_start.0..=run.body_max_reg.0)
        .map(GeoReg)
        .collect();
    rust_ssa::emit_ssa_region(
        out,
        bundle,
        kinds,
        &body_regs,
        &BTreeSet::new(),
        has_dynamic,
    );
    emit_element_outputs(out, kinds, run);
    let _ = writeln!(out, "                }}");
    emit_main_columns(out, run);
    let _ = writeln!(out, "            }});");
    emit_zone_outputs(out, run);
    let _ = writeln!(out, "        }};");
    let _ = writeln!(
        out,
        "        let reg_{id} = |g: &GeoData, dom: AttrDomainIr, i: usize| -> DynamicVal {{ val_{id}.clone() }};"
    );
}

/// Skips unselected elements and binds the values the zone input node exposes.
fn emit_element_bindings(out: &mut String, kinds: &[RustValKind], run: &ForeachRun<'_>) {
    let dom = rust_ssa::domain_tokens(run.domain);
    let slot = run.slot;
    if let Some(selection) = run.selection {
        let selected =
            rust_ssa::call_field_as(selection, kinds, RustValKind::Bool, "&comp", dom, "e");
        let _ = writeln!(out, "                    if !({selected}) {{ continue; }}");
    }
    for (idx, &reg) in run.input_regs.iter().enumerate() {
        let value = rust_ssa::call_field_as(reg, kinds, RustValKind::Dyn, "&comp", dom, "e");
        let _ = writeln!(
            out,
            "                    let zone_{slot}_in_{idx}_item: DynamicVal = {value};"
        );
    }
    let _ = writeln!(
        out,
        "                    let zone_{slot}_iter: i32 = e as i32;"
    );
    let _ = writeln!(
        out,
        "                    let zone_{slot}_elem: Arc<GeoData> = Arc::new(volume::extract_single_element(&comp, {dom}, e));"
    );
    let _ = writeln!(
        out,
        "                    bevy_blender_nodes::core::domain::mesh_topology::bump_eval_epoch();"
    );
}

/// Records the main values and generated geometry of the current element.
fn emit_element_outputs(out: &mut String, kinds: &[RustValKind], run: &ForeachRun<'_>) {
    let slot = run.slot;
    let element_domain = match run.domain {
        AttrDomainIr::Edge
        | AttrDomainIr::Face
        | AttrDomainIr::Curve
        | AttrDomainIr::Instance
        | AttrDomainIr::Layer => run.domain,
        AttrDomainIr::Point | AttrDomainIr::Corner => AttrDomainIr::Point,
    };
    let element_domain = rust_ssa::domain_tokens(element_domain);
    for (m, &reg) in run.main_out_regs.iter().enumerate() {
        let value = rust_ssa::call_field_as(
            reg,
            kinds,
            RustValKind::Dyn,
            &format!("&zone_{slot}_elem"),
            element_domain,
            "0",
        );
        let _ = writeln!(out, "                    main_cols[{m}][e] = {value};");
    }
    for (gi, group) in run.gen_groups.iter().enumerate() {
        let dom = rust_ssa::domain_tokens(run.domain);
        emit_generation_piece(out, kinds, gi, group, dom);
    }
}

fn emit_generation_piece(
    out: &mut String,
    kinds: &[RustValKind],
    gi: usize,
    group: &ForeachGenGroup,
    dom: &str,
) {
    let _ = writeln!(out, "                    gen_accum[{gi}].push({{");
    let mutable = if group.fields.is_empty() { "" } else { "mut " };
    let _ = writeln!(
        out,
        "                        let {mutable}piece = volume::propagate_foreach_attributes(&comp, {dom}, e, (*reg_{}).clone());",
        group.geo_reg.0
    );
    for field in &group.fields {
        let dom = rust_ssa::domain_tokens(field.domain);
        let value = dyn_value(field.field_reg, kinds, &field.dyn_type, "&c", dom, "k");
        let ty = dyn_type_tokens(&field.dyn_type);
        let _ = writeln!(
            out,
            "                        piece = piece.map_components_on({dom}, |c| {{ let n = c.attribute_domain_len({dom}); if n == 0 {{ return c; }} let vs: Vec<DynamicVal> = (0..n).map(|k| {value}).collect(); c.store_attribute_on({dom}, {:?}, volume::attr_column_from_dyn(&{ty}, &vs)) }});",
            field.attr_name
        );
    }
    let _ = writeln!(out, "                        piece");
    let _ = writeln!(out, "                    }});");
}

/// Reads `reg` as a `DynamicVal` of the item's declared type.
fn dyn_value(
    reg: GeoReg,
    kinds: &[RustValKind],
    ty: &DynType,
    geo: &str,
    dom: &str,
    idx: &str,
) -> String {
    if *ty == DynType::Color {
        let rgb = rust_ssa::call_field_as(reg, kinds, RustValKind::Vec3, geo, dom, idx);
        return format!("{{ let c = {rgb}; DynamicVal::Color([c.x, c.y, c.z, 1.0]) }}");
    }
    let kind = dyn_type_to_rust_kind(ty);
    let value = rust_ssa::call_field_as(reg, kinds, kind, geo, dom, idx);
    rust_ssa::coerce_expr(&value, kind, RustValKind::Dyn)
}

fn emit_main_columns(out: &mut String, run: &ForeachRun<'_>) {
    let dom = rust_ssa::domain_tokens(run.domain);
    let mutable = if run.main_items.is_empty() {
        ""
    } else {
        "mut "
    };
    let _ = writeln!(out, "                let {mutable}updated = comp;");
    for (m, item) in run.main_items.iter().enumerate() {
        let ty = dyn_type_tokens(&item.dyn_type);
        let _ = writeln!(
            out,
            "                updated = updated.store_attribute_on({dom}, {:?}, volume::attr_column_from_dyn(&{ty}, &main_cols[{m}]));",
            item.attr_name
        );
    }
    let _ = writeln!(out, "                updated");
}

/// Assembles the zone outputs: main geometry, main field references and generations.
fn emit_zone_outputs(out: &mut String, run: &ForeachRun<'_>) {
    let dom = rust_ssa::domain_tokens(run.domain);
    let _ = writeln!(
        out,
        "            let mut out_items = vec![DynamicVal::Empty; {}];",
        run.total_out_count
    );
    let _ = writeln!(
        out,
        "            out_items[0] = DynamicVal::Geometry(Arc::new(out_main_geo));"
    );
    let attr_ref = |name: &str, domain: &str| {
        format!(
            "DynamicVal::FieldAttrRef {{ name: {name:?}.to_string(), domain: Some({domain}), fallback: Box::new(DynamicVal::Empty) }}"
        )
    };
    for (m, item) in run.main_items.iter().enumerate() {
        let _ = writeln!(
            out,
            "            out_items[{}] = {};",
            1 + m,
            attr_ref(&item.attr_name, dom)
        );
    }
    for (gi, group) in run.gen_groups.iter().enumerate() {
        let _ = writeln!(
            out,
            "            out_items[{}] = DynamicVal::Geometry(Arc::new(GeoData::join(&gen_accum[{gi}])));",
            group.geo_out_idx
        );
        for field in &group.fields {
            let _ = writeln!(
                out,
                "            out_items[{}] = {};",
                field.out_idx,
                attr_ref(&field.attr_name, rust_ssa::domain_tokens(field.domain))
            );
        }
    }
    let _ = writeln!(
        out,
        "            DynamicVal::List(Arc::new(GeoList {{ elem_type: DynType::Closure, items: out_items }}))"
    );
}
