//! Direct SSA interpreter for [`CompiledAssetBundle`], supporting both full single-pass
//! evaluation ([`eval_full_geometry`]) and two-stage boundary verification
//! ([`eval_creation_boundary`] + [`eval_dynamic_from_boundary`]).

use crate::{
    analysis::CompiledAssetBundle,
    geo_lower::{
        ArcDefinition, ArcMeasurement, AttrStorageType, CurveResampleMode, DomainSizeComponent,
        GeoInstr, GeoReg, GeoSsaProgram, HashDataType, MatrixSvdOut, RadialTilingOut,
        RandomDataType, SampleCurveOutput, SeparateTransformOut, SplineParamKind, StatisticKind,
        TransferPatternsSource,
    },
};
use bevy_blender_nodes_core::{
    AccumulateMode, AttrColumn, AttrValue, DistributeMode, DistributeOptions, EvaluatedCurve,
    FieldStatOp, FieldValueType, GeoData, PointTable, TransferDomainIds, TransferPatternMode,
    align_euler_to_vector, align_rotation_to_vector, axes_to_rotation,
    blackbody_temperature_to_rgb, combine_matrix, combine_transform, curve_to_mesh,
    curves::ops as curve_ops,
    distribute_points_on_faces, euler_xyz_to_quat, eval_blender_math, eval_blender_vec_math,
    eval_boolean_math, eval_compare_f32, eval_integer_math, flip_faces, hash_value_color,
    hash_value_float, hash_value_int, hash_value_mat4, hash_value_quat, hash_value_string,
    hash_value_vec3, invert_matrix, matrix_determinant, matrix_multiply, matrix_svd, mesh_circle,
    mesh_cone, mesh_cube, mesh_cylinder, mesh_grid, mesh_ico_sphere, mesh_line, mesh_uv_sphere,
    primitives::extrude_faces_with_offset,
    project_point, quat_to_euler_xyz, quaternion_to_rotation, radial_tiling, random_value_bool,
    random_value_float, random_value_int, random_value_vec3, rotate_euler, rotate_rotation,
    rotation_to_axis_angle, rotation_to_quaternion_elem,
    scale_elements::{ScaleElementsDomain, scale_elements},
    separate_matrix_element, separate_transform, set_material_index, set_shade_smooth,
    subdivide_mesh, transform_direction, transform_point, transpose_matrix, vector_rotate,
};
use bevy_blender_nodes_ir::{AttrDomainIr, ColorRampIr, ProjectIr};
use bevy_math::{Mat4, Quat, Vec3, Vec4};
use openpbr_core::textures::{TextureKernel, TextureOutput, TextureSocket};
use openpbr_core::{
    expr::{ColorRampStop, GradientKind, RampInterp},
    math::{eval_color_ramp, eval_float_curve, eval_map_range},
};
use std::{collections::BTreeMap, f32::consts::TAU, sync::Arc};

#[derive(Debug, Clone, Copy)]
pub(crate) enum FieldVal {
    Float(f32),
    Int(i32),
    Bool(bool),
    Vec3(Vec3),
    /// Linear RGBA. Other values convert to colors with alpha 1.
    Color(Vec4),
    Quat(Quat),
    Mat4(Mat4),
}

impl FieldVal {
    pub(crate) fn as_f32(self) -> f32 {
        match self {
            Self::Float(v) => v,
            Self::Int(i) => i as f32,
            Self::Bool(b) => {
                if b {
                    1.0
                } else {
                    0.0
                }
            }
            // Blender's implicit conversions: a vector's mean and a color's luminance.
            Self::Vec3(v) => AttrValue::Vec3(v).as_f32(),
            Self::Color(c) => AttrValue::Color(c.to_array()).as_f32(),
            Self::Quat(q) => q.x,
            Self::Mat4(m) => m.x_axis.x,
        }
    }

    pub(crate) fn as_i32(self) -> i32 {
        match self {
            Self::Float(v) => v as i32,
            Self::Int(i) => i,
            Self::Bool(b) => i32::from(b),
            Self::Vec3(v) => AttrValue::Vec3(v).as_i32(),
            Self::Color(c) => AttrValue::Color(c.to_array()).as_i32(),
            Self::Quat(q) => q.x as i32,
            Self::Mat4(m) => m.x_axis.x as i32,
        }
    }

    pub(crate) fn as_bool(self) -> bool {
        match self {
            Self::Float(v) => v > 0.0,
            Self::Int(i) => i != 0,
            Self::Bool(b) => b,
            Self::Vec3(v) => v.length_squared() > 0.0,
            Self::Color(c) => AttrValue::Color(c.to_array()).as_bool(),
            Self::Quat(_) | Self::Mat4(_) => true,
        }
    }

    pub(crate) fn as_vec3(self) -> Vec3 {
        match self {
            Self::Float(v) => Vec3::splat(v),
            Self::Int(i) => Vec3::splat(i as f32),
            Self::Bool(b) => Vec3::splat(if b { 1.0 } else { 0.0 }),
            Self::Vec3(v) => v,
            Self::Color(c) => c.truncate(),
            Self::Quat(q) => quat_to_euler_xyz(q),
            Self::Mat4(m) => m.w_axis.truncate(),
        }
    }

    /// RGBA color; values without alpha get alpha 1.
    pub(crate) fn as_color(self) -> Vec4 {
        match self {
            Self::Color(c) => c,
            other => other.as_vec3().extend(1.0),
        }
    }

    pub(crate) fn as_quat(self) -> Quat {
        match self {
            Self::Quat(q) => q,
            Self::Vec3(e) => euler_xyz_to_quat(e),
            Self::Color(c) => euler_xyz_to_quat(c.truncate()),
            Self::Mat4(m) => separate_transform(m).1,
            _ => Quat::IDENTITY,
        }
    }

    pub(crate) fn as_mat4(self) -> Mat4 {
        match self {
            Self::Mat4(m) => m,
            _ => Mat4::IDENTITY,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct EvalContext<'a> {
    pub(crate) geo: &'a GeoData,
    pub(crate) domain: AttrDomainIr,
    pub(crate) idx: usize,
}

impl<'a> EvalContext<'a> {
    pub(crate) const fn empty(empty_geo: &'a GeoData) -> Self {
        Self {
            geo: empty_geo,
            domain: AttrDomainIr::Point,
            idx: 0,
        }
    }

    pub(crate) const fn on(geo: &'a GeoData, domain: AttrDomainIr, idx: usize) -> Self {
        Self { geo, domain, idx }
    }
}

pub(crate) struct InterpState<'a> {
    pub(crate) project: &'a ProjectIr,
    pub(crate) prog: &'a GeoSsaProgram,
    params: &'a BTreeMap<String, f32>,
    vectors: BTreeMap<String, [f32; 3]>,
    colors: BTreeMap<String, [f32; 4]>,
    menus: BTreeMap<String, i32>,
    matrices: BTreeMap<String, [f32; 16]>,
    input_geo: GeoData,
    pub(crate) empty_geo: GeoData,
    curves: BTreeMap<String, Arc<EvaluatedCurve>>,
    pub(crate) geo_cache: BTreeMap<GeoReg, Arc<GeoData>>,
    repeat_geo: BTreeMap<u32, Arc<GeoData>>,
    repeat_iter: BTreeMap<u32, i32>,
    pub(crate) zones_vol: crate::geo_lower::zones_vol::InterpExt,
}

impl<'a> InterpState<'a> {
    fn new(
        project: &'a ProjectIr,
        prog: &'a GeoSsaProgram,
        params: &'a BTreeMap<String, f32>,
    ) -> Self {
        let input_geo = project
            .input_mesh
            .as_ref()
            .map_or_else(GeoData::default, GeoData::from_mesh_ir);
        let curves = project
            .referenced_curves
            .iter()
            .map(|(k, v)| (k.clone(), Arc::new(EvaluatedCurve::from_ir(v))))
            .collect();
        Self {
            project,
            prog,
            params,
            vectors: BTreeMap::new(),
            colors: BTreeMap::new(),
            menus: BTreeMap::new(),
            matrices: BTreeMap::new(),
            input_geo,
            empty_geo: GeoData::default(),
            curves,
            geo_cache: BTreeMap::new(),
            repeat_geo: BTreeMap::new(),
            repeat_iter: BTreeMap::new(),
            zones_vol: crate::geo_lower::zones_vol::InterpExt::default(),
        }
    }

    /// A parameter read by a driver, by default the value it was exported with.
    fn scalar_param(&self, name: &str) -> f32 {
        let exported = || self.project.inputs.iter().find(|i| i.name == name);
        self.params
            .get(name)
            .copied()
            .unwrap_or_else(|| exported().map_or(0., |input| input.default_value.as_f32()))
    }
}

/// Evaluates the `ExecStage::CpuCreation` boundary registers for `bundle` using `params`.
pub fn eval_creation_boundary(
    bundle: &CompiledAssetBundle,
    params: &BTreeMap<String, f32>,
) -> BTreeMap<GeoReg, Arc<GeoData>> {
    bevy_blender_nodes_core::domain::mesh_topology::bump_eval_epoch();
    let mut state = InterpState::new(&bundle.project, &bundle.geo_ssa, params);
    let mut out = BTreeMap::new();
    for &b_reg in &bundle.boundary_geo_regs {
        let g = eval_geo_reg(&mut state, b_reg);
        out.insert(b_reg, g);
    }
    out
}

/// Evaluates `bundle.cpu_final_output` starting from pre-computed `boundary` registers without
/// re-executing `ExecStage::CpuCreation`.
pub fn eval_dynamic_from_boundary(
    bundle: &CompiledAssetBundle,
    boundary: &BTreeMap<GeoReg, Arc<GeoData>>,
    params: &BTreeMap<String, f32>,
) -> GeoData {
    bevy_blender_nodes_core::domain::mesh_topology::bump_eval_epoch();
    let mut state = InterpState::new(&bundle.project, &bundle.geo_ssa, params);
    for (&k, v) in boundary {
        state.geo_cache.insert(k, Arc::clone(v));
    }
    (*eval_geo_reg(&mut state, bundle.cpu_final_output)).clone()
}

/// Evaluates the complete Geometry Nodes graph (`geo_ssa.final_output`, including any tail
/// `SetPosition`) directly on the CPU for parity testing.
pub fn eval_full_geometry(bundle: &CompiledAssetBundle, params: &BTreeMap<String, f32>) -> GeoData {
    bevy_blender_nodes_core::domain::mesh_topology::bump_eval_epoch();
    let mut state = InterpState::new(&bundle.project, &bundle.geo_ssa, params);
    (*eval_geo_reg(&mut state, bundle.geo_ssa.final_output)).clone()
}

/// Evaluates the original geometry graph with typed modifier values, including XYZ vectors.
pub fn eval_geometry_with_inputs(
    bundle: &CompiledAssetBundle,
    inputs: &BTreeMap<String, bevy_blender_nodes_ir::SocketValue>,
) -> GeoData {
    bevy_blender_nodes_core::domain::mesh_topology::bump_eval_epoch();
    let params = inputs
        .iter()
        .map(|(k, v)| (k.clone(), v.as_f32()))
        .collect();
    let mut state = InterpState::new(&bundle.project, &bundle.geo_ssa, &params);
    state.vectors = inputs
        .iter()
        .filter_map(|(k, v)| match v {
            bevy_blender_nodes_ir::SocketValue::Vec3(vector) => Some((k.clone(), *vector)),
            _ => None,
        })
        .collect();
    state.colors = inputs
        .iter()
        .filter_map(|(k, v)| match v {
            bevy_blender_nodes_ir::SocketValue::Vec4(rgba) => Some((k.clone(), *rgba)),
            _ => None,
        })
        .collect();
    state.menus = inputs
        .iter()
        .filter_map(|(k, v)| match v {
            // Menus are set by item name, or by a tag a generated plugin reports.
            bevy_blender_nodes_ir::SocketValue::Str(label) => {
                Some((k.clone(), bevy_blender_nodes_core::menu_tag(label)))
            }
            bevy_blender_nodes_ir::SocketValue::Int(tag) => Some((k.clone(), *tag)),
            _ => None,
        })
        .collect();
    state.matrices = inputs
        .iter()
        .filter_map(|(k, v)| match v {
            bevy_blender_nodes_ir::SocketValue::Mat4(m) => Some((k.clone(), *m)),
            _ => None,
        })
        .collect();
    (*eval_geo_reg(&mut state, bundle.geo_ssa.final_output)).clone()
}

pub(crate) fn eval_geo_reg(state: &mut InterpState<'_>, reg: GeoReg) -> Arc<GeoData> {
    if let Some(cached) = state.geo_cache.get(&reg) {
        return Arc::clone(cached);
    }
    let Some(instr) = state.prog.instructions.get(reg.0 as usize).cloned() else {
        return Arc::new(GeoData::default());
    };

    let out = if let Some(g) = eval_geo_io_or_control(state, &instr) {
        g
    } else if let Some(g) = eval_geo_attribute_or_edit(state, &instr) {
        g
    } else if let Some(g) = eval_geo_mesh_primitive_or_op(state, &instr) {
        g
    } else {
        eval_geo_curve_or_instance(state, &instr).unwrap_or_default()
    };

    // The next step may hold other geometry at the same addresses.
    bevy_blender_nodes_core::domain::mesh_topology::bump_geometry_step();
    let arc = Arc::new(out);
    state.geo_cache.insert(reg, Arc::clone(&arc));
    arc
}

pub(crate) fn eval_scalar(state: &mut InterpState<'_>, reg: GeoReg) -> FieldVal {
    prewarm_geo_deps(state, reg);
    let empty = state.empty_geo.clone();
    eval_field(state, reg, EvalContext::empty(&empty))
}

fn eval_geo_io_or_control(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::InputGeometry => Some(state.input_geo.clone()),
        GeoInstr::EditableGeometry { geo } => {
            let original = eval_geo_reg(state, *geo);
            Some(
                (*original).clone().editable_instances(
                    &state.project.collections,
                    &state.project.referenced_meshes,
                ),
            )
        }
        GeoInstr::ObjectInfoGeometry {
            object_name,
            relative_transform,
        } => {
            let geo = if let Some(c) = state.curves.get(object_name) {
                GeoData::from_curves(Arc::clone(c))
            } else if let Some(m) = state.project.referenced_meshes.get(object_name) {
                GeoData::from_mesh_ir(m)
            } else {
                GeoData::default()
            };
            Some(if let Some(transform) = relative_transform {
                geo.in_object_space(*transform)
            } else {
                geo
            })
        }
        GeoInstr::CollectionInfo {
            collection_name,
            separate_children,
        } => {
            let count = state
                .project
                .collections
                .get(collection_name)
                .map_or(0, |col| col.entries.len());
            Some(GeoData::from_collection(
                collection_name,
                count,
                *separate_children,
            ))
        }
        _ => eval_geo_switch_combine_or_loop(state, instr),
    }
}

fn eval_geo_switch_combine_or_loop(
    state: &mut InterpState<'_>,
    instr: &GeoInstr,
) -> Option<GeoData> {
    match instr {
        GeoInstr::SwitchGeometry {
            cond,
            if_false,
            if_true,
        } => {
            let take_true = eval_scalar(state, *cond).as_bool();
            let branch = if take_true { *if_true } else { *if_false };
            Some((*eval_geo_reg(state, branch)).clone())
        }
        GeoInstr::IndexSwitchGeometry { index, branches } => {
            let idx = eval_scalar(state, *index).as_i32();
            if let Some(&b) = branches.get(idx as usize) {
                Some((*eval_geo_reg(state, b)).clone())
            } else {
                Some(GeoData::default())
            }
        }
        GeoInstr::GeometryToInstance { inputs } => Some(GeoData::geometry_to_instances(
            inputs.iter().map(|&r| eval_geo_reg(state, r)),
        )),
        GeoInstr::JoinGeometry { inputs } => {
            let parts: Vec<Arc<GeoData>> = inputs.iter().map(|&r| eval_geo_reg(state, r)).collect();
            Some(GeoData::join(&parts))
        }
        GeoInstr::BoundingBoxMesh { geo, use_radius } => {
            let g = eval_geo_reg(state, *geo);
            Some(
                g.bounding_box_with_radius(eval_scalar(state, *use_radius).as_bool())
                    .0,
            )
        }
        GeoInstr::RepeatLoopGeo { slot } => Some(
            state
                .repeat_geo
                .get(slot)
                .map_or_else(GeoData::default, |g| (**g).clone()),
        ),
        GeoInstr::RepeatZone {
            slot,
            iterations,
            init_geo,
            body_start,
            body_out_geo,
        } => {
            let iters = eval_scalar(state, *iterations).as_i32().clamp(0, 1024);
            let mut cur = eval_geo_reg(state, *init_geo);
            for step in 0..iters {
                bevy_blender_nodes_core::domain::mesh_topology::bump_eval_epoch();
                state.repeat_geo.insert(*slot, Arc::clone(&cur));
                state.repeat_iter.insert(*slot, step);
                for idx in body_start.0..=body_out_geo.0 {
                    state.geo_cache.remove(&GeoReg(idx));
                }
                cur = eval_geo_reg(state, *body_out_geo);
            }
            Some((*cur).clone())
        }
        GeoInstr::ZonesVol(zv) => crate::geo_lower::zones_vol::eval_geo(state, zv),
        _ => None,
    }
}

fn eval_geo_attribute_or_edit(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::StoreNamedAttribute {
            geo,
            domain,
            selection,
            name,
            value,
            ty,
        } => {
            prewarm_geo_deps(state, *value);
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.map_components_on(*domain, |base| {
                let col =
                    eval_attribute_column(state, &base, *domain, name, *selection, *value, *ty);
                base.store_attribute_on(*domain, name.clone(), col)
            }))
        }
        GeoInstr::RemoveNamedAttribute {
            geo,
            name,
            wildcard,
        } => {
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.remove_attribute_pattern(name, *wildcard))
        }
        GeoInstr::RenameAttribute {
            geo,
            mode,
            old_name,
            new_name,
            overwrite,
        } => {
            let ow = eval_scalar(state, *overwrite).as_bool();
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.rename_attribute(*mode, old_name, new_name, ow))
        }
        GeoInstr::TransferAttributes {
            target,
            source,
            mode,
            patterns,
            exclude_names,
            target_ids,
            source_ids,
        } => Some(eval_geo_transfer_attributes(
            state,
            *target,
            *source,
            *mode,
            patterns,
            *exclude_names,
            target_ids,
            source_ids,
        )),
        GeoInstr::SetId { geo, selection, id } => {
            for r in [*selection, *id].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.set_id(
                |g, dom, i| {
                    selection.is_none_or(|sr| {
                        eval_field(state, sr, EvalContext::on(g, dom, i)).as_bool()
                    })
                },
                |g, dom, i| {
                    id.map_or(i as i32, |ir| {
                        eval_field(state, ir, EvalContext::on(g, dom, i)).as_i32()
                    })
                },
            ))
        }
        GeoInstr::ReplaceMaterial {
            geo,
            old_index,
            new_index,
        } => {
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.replace_material(*old_index, *new_index))
        }
        _ => eval_geo_position_or_filter(state, instr),
    }
}

fn eval_attribute_column(
    state: &InterpState<'_>,
    base: &GeoData,
    domain: AttrDomainIr,
    name: &str,
    selection: Option<GeoReg>,
    value: GeoReg,
    ty: AttrStorageType,
) -> AttrColumn {
    let len = base.attribute_domain_len(domain);
    let sel = |i: usize| {
        selection.is_none_or(|sr| eval_field(state, sr, EvalContext::on(base, domain, i)).as_bool())
    };
    match ty {
        AttrStorageType::Float => AttrColumn::Float(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_f32()
                    } else {
                        base.attr_on_domain(domain, name, i).as_f32()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Int => AttrColumn::Int(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_i32()
                    } else {
                        base.attr_on_domain(domain, name, i).as_i32()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Bool => AttrColumn::Bool(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_bool()
                    } else {
                        base.attr_on_domain(domain, name, i).as_bool()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Vec3 => AttrColumn::Vec3(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_vec3()
                    } else {
                        base.attr_on_domain(domain, name, i).as_vec3()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Color => AttrColumn::Color(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_color()
                    } else {
                        base.attr_on_domain(domain, name, i).as_color()
                    }
                    .to_array()
                })
                .collect(),
        ),
        AttrStorageType::Quat => AttrColumn::Quat(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_quat()
                    } else {
                        base.attr_on_domain(domain, name, i).as_quat()
                    }
                })
                .collect(),
        ),
        AttrStorageType::Mat4 => AttrColumn::Mat4(
            (0..len)
                .map(|i| {
                    if sel(i) {
                        eval_field(state, value, EvalContext::on(base, domain, i)).as_mat4()
                    } else {
                        base.attr_on_domain(domain, name, i).as_mat4()
                    }
                })
                .collect(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_geo_transfer_attributes(
    state: &mut InterpState<'_>,
    target: GeoReg,
    source: GeoReg,
    mode: TransferPatternMode,
    patterns: &TransferPatternsSource,
    exclude_names: GeoReg,
    target_ids: &[Option<GeoReg>; 6],
    source_ids: &[Option<GeoReg>; 6],
) -> GeoData {
    let pats = match patterns {
        TransferPatternsSource::Static(p) => p.clone(),
        TransferPatternsSource::FromGeoNames { geo, filter } => {
            eval_geo_reg(state, *geo).attribute_names(filter)
        }
    };
    let excl = eval_scalar(state, exclude_names).as_bool();
    let tgt = (*eval_geo_reg(state, target)).clone();
    let src = eval_geo_reg(state, source);
    let domains = [
        AttrDomainIr::Point,
        AttrDomainIr::Edge,
        AttrDomainIr::Face,
        AttrDomainIr::Corner,
        AttrDomainIr::Curve,
        AttrDomainIr::Instance,
    ];
    let tgt_cols = eval_transfer_id_cols(state, &tgt, domains, target_ids);
    let src_cols = eval_transfer_id_cols(state, &src, domains, source_ids);
    let domain_ids: [TransferDomainIds<'_>; 6] = std::array::from_fn(|idx| TransferDomainIds {
        target_ids: tgt_cols[idx].as_deref(),
        source_ids: src_cols[idx].as_deref(),
    });
    tgt.transfer_attributes(&src, mode, &pats, excl, &domain_ids)
}

fn eval_transfer_id_cols(
    state: &mut InterpState<'_>,
    geo: &GeoData,
    domains: [AttrDomainIr; 6],
    regs: &[Option<GeoReg>; 6],
) -> [Option<Vec<i32>>; 6] {
    std::array::from_fn(|idx| {
        let reg = regs[idx]?;
        prewarm_geo_deps(state, reg);
        let dom = domains[idx];
        let len = geo.domain_len(dom);
        Some(
            (0..len)
                .map(|i| eval_field(state, reg, EvalContext::on(geo, dom, i)).as_i32())
                .collect(),
        )
    })
}

fn eval_geo_position_or_filter(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::SetPosition {
            geo,
            selection,
            position,
            offset,
        } => {
            for r in [*selection, *position, *offset].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let base = (*eval_geo_reg(state, *geo)).clone();
            let collections = &state.project.collections;
            let moved = base.set_position_with_fields(|g, i| {
                let context = EvalContext::on(g, AttrDomainIr::Point, i);
                let current = g.domain_position(AttrDomainIr::Point, i);
                if selection.is_some_and(|r| !eval_field(state, r, context).as_bool()) {
                    return current;
                }
                position.map_or(current, |r| eval_field(state, r, context).as_vec3())
                    + offset.map_or(Vec3::ZERO, |r| eval_field(state, r, context).as_vec3())
            });
            Some(moved.set_instance_positions(collections, |g, i| {
                let context = EvalContext::on(g, AttrDomainIr::Instance, i);
                if selection.is_some_and(|r| !eval_field(state, r, context).as_bool()) {
                    return None;
                }
                let current = g.instance_origin(i, collections);
                Some(
                    position.map_or(current, |r| eval_field(state, r, context).as_vec3())
                        + offset.map_or(Vec3::ZERO, |r| eval_field(state, r, context).as_vec3()),
                )
            }))
        }
        GeoInstr::TransformGeometry {
            geo,
            translation,
            rotation,
            scale,
        } => {
            let t = eval_scalar(state, *translation).as_vec3();
            let r = eval_scalar(state, *rotation).as_vec3();
            let s = eval_scalar(state, *scale).as_vec3();
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.transform_geometry(t, r, s))
        }
        GeoInstr::TransformGeometryMatrix { mesh, transform } => {
            let mat = eval_scalar(state, *transform).as_mat4();
            let base = (*eval_geo_reg(state, *mesh)).clone();
            Some(base.transform_geometry_mat4(mat))
        }
        _ => eval_element_op(state, instr),
    }
}

fn eval_element_op(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::SortElements {
            geo,
            domain,
            selection,
            group,
            weight,
        } => {
            for r in [*selection, Some(*group), Some(*weight)]
                .into_iter()
                .flatten()
            {
                prewarm_geo_deps(state, r);
            }
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.sort_elements(*domain, |g, k| {
                let context = EvalContext::on(g, *domain, k);
                selection
                    .is_none_or(|r| eval_field(state, r, context).as_bool())
                    .then(|| {
                        (
                            eval_field(state, *group, context).as_i32(),
                            eval_field(state, *weight, context).as_f32(),
                        )
                    })
            }))
        }
        GeoInstr::DuplicateElements {
            geo,
            domain,
            selection,
            amount,
            index_name,
        } => {
            for r in [*selection, Some(*amount)].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(
                base.duplicate_elements(*domain, index_name.as_deref(), |g, k| {
                    let context = EvalContext::on(g, *domain, k);
                    selection
                        .is_none_or(|r| eval_field(state, r, context).as_bool())
                        .then(|| eval_field(state, *amount, context).as_i32())
                }),
            )
        }
        GeoInstr::DeleteGeometry {
            geo,
            domain,
            mode,
            selection,
        } => {
            prewarm_geo_deps(state, *selection);
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.delete_geometry(*domain, *mode, |g, i| {
                eval_field(state, *selection, EvalContext::on(g, *domain, i)).as_bool()
            }))
        }
        GeoInstr::SeparateGeometry {
            geo,
            domain,
            selection,
            inverted,
        } => {
            prewarm_geo_deps(state, *selection);
            let base = eval_geo_reg(state, *geo);
            let (sel_g, inv_g) = base.separate_geometry(*domain, |g, i| {
                eval_field(state, *selection, EvalContext::on(g, *domain, i)).as_bool()
            });
            Some(if *inverted { inv_g } else { sel_g })
        }
        _ => None,
    }
}

fn eval_geo_mesh_primitive_or_op(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::MeshCube { size, vx, vy, vz } => {
            let sz = eval_scalar(state, *size).as_vec3();
            let x = eval_scalar(state, *vx).as_i32().max(2) as u32;
            let y = eval_scalar(state, *vy).as_i32().max(2) as u32;
            let z = eval_scalar(state, *vz).as_i32().max(2) as u32;
            Some(mesh_cube(sz, x, y, z))
        }
        GeoInstr::MeshGrid {
            size_x,
            size_y,
            vx,
            vy,
        } => {
            let sx = eval_scalar(state, *size_x).as_f32();
            let sy = eval_scalar(state, *size_y).as_f32();
            let x = eval_scalar(state, *vx).as_i32().max(1) as u32;
            let y = eval_scalar(state, *vy).as_i32().max(1) as u32;
            Some(mesh_grid(sx, sy, x, y))
        }
        GeoInstr::MeshCylinder {
            vertices,
            side_segments,
            radius,
            depth,
        } => {
            let v = eval_scalar(state, *vertices).as_i32().max(3) as u32;
            let s = eval_scalar(state, *side_segments).as_i32().max(1) as u32;
            let r = eval_scalar(state, *radius).as_f32();
            let d = eval_scalar(state, *depth).as_f32();
            Some(mesh_cylinder(v, s, r, d))
        }
        GeoInstr::MeshCone {
            vertices,
            side_segments,
            radius_top,
            radius_bottom,
            depth,
        } => {
            let v = eval_scalar(state, *vertices).as_i32().max(3) as u32;
            let s = eval_scalar(state, *side_segments).as_i32().max(1) as u32;
            let rt = eval_scalar(state, *radius_top).as_f32();
            let rb = eval_scalar(state, *radius_bottom).as_f32();
            let d = eval_scalar(state, *depth).as_f32();
            Some(mesh_cone(v, s, rt, rb, d))
        }
        GeoInstr::MeshUvSphere {
            segments,
            rings,
            radius,
        } => {
            let seg = eval_scalar(state, *segments).as_i32().max(3) as u32;
            let rng = eval_scalar(state, *rings).as_i32().max(2) as u32;
            let r = eval_scalar(state, *radius).as_f32();
            Some(mesh_uv_sphere(seg, rng, r))
        }
        GeoInstr::MeshIcoSphere {
            radius,
            subdivisions,
        } => {
            let r = eval_scalar(state, *radius).as_f32();
            let sub = eval_scalar(state, *subdivisions).as_i32().clamp(1, 5) as u32;
            Some(mesh_ico_sphere(r, sub))
        }
        GeoInstr::MeshCircle {
            vertices,
            radius,
            fill_type,
        } => {
            let v = eval_scalar(state, *vertices).as_i32().max(3) as u32;
            let r = eval_scalar(state, *radius).as_f32();
            Some(mesh_circle(v, r, *fill_type))
        }
        GeoInstr::MeshLine {
            count,
            start_location,
            offset,
            end_points,
        } => {
            let c = eval_scalar(state, *count).as_i32().max(1) as u32;
            let start = eval_scalar(state, *start_location).as_vec3();
            let off = eval_scalar(state, *offset).as_vec3();
            let step = if *end_points {
                if c > 1 {
                    (off - start) / ((c - 1) as f32)
                } else {
                    Vec3::ZERO
                }
            } else {
                off
            };
            Some(mesh_line(c, start, step))
        }
        _ => eval_geo_mesh_ops_only(state, instr),
    }
}

fn eval_extruded_faces(
    state: &mut InterpState<'_>,
    mesh: GeoReg,
    selection: Option<GeoReg>,
    offset: Option<GeoReg>,
    offset_scale: GeoReg,
) -> GeoData {
    for field in [selection, offset, Some(offset_scale)]
        .into_iter()
        .flatten()
    {
        prewarm_geo_deps(state, field);
    }
    let base = eval_geo_reg(state, mesh);
    let mut faces = Vec::with_capacity(base.points.face_count());
    for face in 0..base.points.face_count() {
        let ctx = EvalContext::on(&base, AttrDomainIr::Face, face);
        let selected = selection.is_none_or(|reg| eval_field(state, reg, ctx).as_bool());
        let direction = offset.map(|reg| eval_field(state, reg, ctx).as_vec3());
        let scale = eval_field(state, offset_scale, ctx).as_f32();
        faces.push((selected, direction, scale));
    }
    extrude_faces_with_offset(
        (*base).clone(),
        |face, _| faces[face].0,
        |face, normal| {
            let (_, direction, scale) = faces[face];
            direction.unwrap_or(normal) * scale
        },
    )
    .0
}

fn eval_geo_mesh_ops_only(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::ExtrudeMeshFaces {
            mesh,
            selection,
            offset,
            offset_scale,
        } => Some(eval_extruded_faces(
            state,
            *mesh,
            *selection,
            *offset,
            *offset_scale,
        )),
        GeoInstr::ScaleElements {
            mesh,
            edges,
            selection,
            scale,
            center,
            axis,
        } => Some(eval_scale_elements(
            state, *mesh, *edges, *selection, *scale, *center, *axis,
        )),
        GeoInstr::SubdivideMesh { mesh, level } => {
            let lvl = eval_scalar(state, *level).as_i32().clamp(0, 6) as u32;
            let base = (*eval_geo_reg(state, *mesh)).clone();
            Some(subdivide_mesh(base, lvl))
        }
        GeoInstr::TriangulateMesh {
            mesh,
            selection,
            method,
        } => {
            let base = (*eval_geo_reg(state, *mesh)).clone();
            let mask: Vec<_> = (0..base.points.face_count())
                .map(|f| {
                    selection.is_none_or(|r| {
                        eval_field(state, r, EvalContext::on(&base, AttrDomainIr::Face, f))
                            .as_bool()
                    })
                })
                .collect();
            Some(base.triangulate_quads(*method, |f| mask[f]))
        }
        GeoInstr::MeshOp(op) => Some(crate::geo_lower::mesh_ops::eval_mesh_op(state, op)),
        GeoInstr::VolumeOp(op) => Some(crate::geo_lower::volume_ops::eval(state, op)),
        _ => eval_geo_mesh_face_attr_ops(state, instr),
    }
}

fn eval_geo_mesh_face_attr_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::FlipFaces { mesh, selection } => {
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            let base = (*eval_geo_reg(state, *mesh)).clone();
            let fc = base.points.face_count();
            let mask: Vec<bool> = (0..fc)
                .map(|f| {
                    selection.is_none_or(|sr| {
                        eval_field(state, sr, EvalContext::on(&base, AttrDomainIr::Face, f))
                            .as_bool()
                    })
                })
                .collect();
            Some(flip_faces(base, |f| mask.get(f).copied().unwrap_or(false)))
        }
        GeoInstr::MergePoints {
            geo,
            selection,
            merge_id,
        } => {
            let Some(id_reg) = *merge_id else {
                return Some((*eval_geo_reg(state, *geo)).clone());
            };
            for r in [*selection, Some(id_reg)].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let base = (*eval_geo_reg(state, *geo)).clone();
            Some(base.merge_points(
                |g, i| {
                    selection.is_none_or(|sr| {
                        eval_field(state, sr, EvalContext::on(g, AttrDomainIr::Point, i)).as_bool()
                    })
                },
                |g, i| {
                    eval_field(state, id_reg, EvalContext::on(g, AttrDomainIr::Point, i)).as_i32()
                },
            ))
        }
        GeoInstr::MergeByDistance {
            mesh,
            selection,
            mode,
            distance,
        } => {
            for r in [*selection, Some(*distance)].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let dist = eval_scalar(state, *distance).as_f32();
            let base = (*eval_geo_reg(state, *mesh)).clone();
            Some(base.merge_by_distance_with_mode(*mode, dist, |g, i| {
                selection.is_none_or(|sr| {
                    eval_field(state, sr, EvalContext::on(g, AttrDomainIr::Point, i)).as_bool()
                })
            }))
        }
        _ => eval_geo_face_shading_ops(state, instr),
    }
}

fn eval_geo_face_shading_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::SetShadeSmooth {
            mesh,
            selection,
            shade_smooth,
        } => {
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            prewarm_geo_deps(state, *shade_smooth);
            let base = (*eval_geo_reg(state, *mesh)).clone();
            let fc = base.points.face_count();
            let mask: Vec<bool> = (0..fc)
                .map(|f| {
                    selection.is_none_or(|sr| {
                        eval_field(state, sr, EvalContext::on(&base, AttrDomainIr::Face, f))
                            .as_bool()
                    })
                })
                .collect();
            let sm: Vec<bool> = (0..fc)
                .map(|f| {
                    eval_field(
                        state,
                        *shade_smooth,
                        EvalContext::on(&base, AttrDomainIr::Face, f),
                    )
                    .as_bool()
                })
                .collect();
            Some(set_shade_smooth(
                base,
                |f| mask.get(f).copied().unwrap_or(false),
                |f| sm.get(f).copied().unwrap_or(false),
            ))
        }
        GeoInstr::SetMaterialIndex {
            mesh,
            selection,
            material_index,
        } => {
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            prewarm_geo_deps(state, *material_index);
            let base = (*eval_geo_reg(state, *mesh)).clone();
            // Blender's `foreach_real_geometry`: each mesh, nested instances included, takes the
            // material from fields evaluated on its own faces.
            Some(base.map_owned_real_geometry(|real| {
                let fc = real.points.face_count();
                let on = |f| EvalContext::on(&real, AttrDomainIr::Face, f);
                let mask: Vec<bool> = (0..fc)
                    .map(|f| selection.is_none_or(|sr| eval_field(state, sr, on(f)).as_bool()))
                    .collect();
                let mats: Vec<u16> = (0..fc)
                    .map(|f| eval_field(state, *material_index, on(f)).as_i32().max(0) as u16)
                    .collect();
                set_material_index(
                    real,
                    |f| mask.get(f).copied().unwrap_or(false),
                    |f| mats.get(f).copied().unwrap_or(0),
                )
            }))
        }
        _ => None,
    }
}

fn eval_geo_curve_or_instance(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    if let Some(g) = eval_geo_curve_ops(state, instr) {
        return Some(g);
    }
    match instr {
        GeoInstr::CurveNode(op) => crate::geo_lower::curve_nodes::eval_geo(state, op),
        GeoInstr::InstanceNode(op) => crate::geo_lower::instance_nodes::eval_geo(state, op),
        GeoInstr::SeparateComponents { geo, component } => {
            Some(eval_geo_reg(state, *geo).component(*component))
        }
        GeoInstr::PointsToVertices { points, selection } => {
            if let Some(r) = selection {
                prewarm_geo_deps(state, *r);
            }
            let base = eval_geo_reg(state, *points);
            Some(
                base.points_to_vertices_with_collections(&state.project.collections, |g, i| {
                    selection.is_none_or(|r| {
                        eval_field(state, r, EvalContext::on(g, AttrDomainIr::Point, i)).as_bool()
                    })
                }),
            )
        }
        GeoInstr::InstancesToPoints {
            instances,
            selection,
            position,
            radius,
        } => {
            for r in [*selection, *position, Some(*radius)].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let input = eval_geo_reg(state, *instances);
            Some(input.instances_to_points(|g, i| {
                let ctx = EvalContext::on(g, AttrDomainIr::Instance, i);
                if selection.is_some_and(|r| !eval_field(state, r, ctx).as_bool()) {
                    return None;
                }
                let pos = position.map_or_else(
                    || g.instances[i].origin_zup(&state.project.collections),
                    |r| eval_field(state, r, ctx).as_vec3(),
                );
                Some((pos, eval_field(state, *radius, ctx).as_f32()))
            }))
        }
        GeoInstr::SetPointRadius {
            points,
            selection,
            radius,
        } => {
            for r in [*selection, Some(*radius)].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let input = eval_geo_reg(state, *points);
            Some((*input).clone().set_point_radius(|g, i| {
                let ctx = EvalContext::on(g, AttrDomainIr::Point, i);
                selection
                    .is_none_or(|r| eval_field(state, r, ctx).as_bool())
                    .then(|| eval_field(state, *radius, ctx).as_f32())
            }))
        }
        _ => eval_geo_point_generation_ops(state, instr),
    }
}

fn eval_geo_point_generation_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::PointsPrimitive {
            count,
            position,
            radius,
        } => {
            let cnt = eval_scalar(state, *count).as_i32();
            prewarm_geo_deps(state, *position);
            prewarm_geo_deps(state, *radius);
            Some(GeoData::from_point_fields(cnt, |g, i| {
                let context = EvalContext::on(g, AttrDomainIr::Point, i);
                (
                    eval_field(state, *position, context).as_vec3(),
                    eval_field(state, *radius, context).as_f32(),
                )
            }))
        }
        GeoInstr::MeshToPoints {
            mesh,
            domain,
            selection,
            position,
            radius,
        } => {
            for r in [*selection, *position, Some(*radius)].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let base = eval_geo_reg(state, *mesh);
            Some(base.mesh_to_points_with_fields(*domain, |g, i| {
                let context = EvalContext::on(g, *domain, i);
                selection
                    .is_none_or(|r| eval_field(state, r, context).as_bool())
                    .then(|| {
                        (
                            position.map_or_else(
                                || g.points.domain_position(*domain, i),
                                |r| eval_field(state, r, context).as_vec3(),
                            ),
                            eval_field(state, *radius, context).as_f32(),
                        )
                    })
            }))
        }
        GeoInstr::DistributePointsOnFaces {
            mesh,
            selection,
            weight,
            density_max,
            distance_min,
            seed,
            poisson_disk,
            legacy_normal,
            normal_attr,
            rotation_attr,
        } => {
            for reg in selection.iter().chain([weight]) {
                prewarm_geo_deps(state, *reg);
            }
            let base = eval_geo_reg(state, *mesh);
            // Blender evaluates the selection and density on the face corners.
            let weights: Vec<f32> = (0..base.points.face_corners.len())
                .map(|c| {
                    let ectx = EvalContext::on(&base, AttrDomainIr::Corner, c);
                    if selection.is_none_or(|sr| eval_field(state, sr, ectx).as_bool()) {
                        eval_field(state, *weight, ectx).as_f32()
                    } else {
                        0.0
                    }
                })
                .collect();
            let mode = if *poisson_disk {
                DistributeMode::Poisson {
                    distance_min: eval_scalar(state, *distance_min).as_f32(),
                    density_max: eval_scalar(state, *density_max).as_f32(),
                }
            } else {
                DistributeMode::Random
            };
            Some(distribute_points_on_faces(
                &base,
                &weights,
                &DistributeOptions {
                    mode,
                    seed: eval_scalar(state, *seed).as_i32(),
                    legacy_normal: *legacy_normal,
                    normal_attr: Some(normal_attr),
                    rotation_attr: Some(rotation_attr),
                },
            ))
        }
        _ => eval_geo_instance_ops(state, instr),
    }
}

fn eval_geo_instance_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::InstanceOnPoints {
            points,
            instance,
            selection,
            pick_instance,
            instance_index,
            rotation,
            scale,
        } => {
            for r in [*selection, *instance_index, *rotation, *scale]
                .into_iter()
                .flatten()
            {
                prewarm_geo_deps(state, r);
            }
            let inst_geo = instance.map(|ir| eval_geo_reg(state, ir));
            let base = eval_geo_reg(state, *points);
            // Blender instances on the points of every nested instance as well.
            Some(base.map_real_geometry(|real| {
                real.map_point_and_curve_components_ref(|g| {
                    let field =
                        |r, i| eval_field(state, r, EvalContext::on(g, AttrDomainIr::Point, i));
                    g.instance_on_points(
                        inst_geo.as_deref(),
                        |_, i| selection.is_none_or(|r| field(r, i).as_bool()),
                        *pick_instance,
                        |_, i| instance_index.map_or(0, |r| field(r, i).as_i32()),
                        |_, i| rotation.map_or(Vec3::ZERO, |r| field(r, i).as_vec3()),
                        |_, i| scale.map_or(Vec3::ONE, |r| field(r, i).as_vec3()),
                    )
                })
            }))
        }
        _ => eval_geo_instance_transform_ops(state, instr),
    }
}

fn eval_geo_instance_transform_ops(
    state: &mut InterpState<'_>,
    instr: &GeoInstr,
) -> Option<GeoData> {
    match instr {
        GeoInstr::TranslateInstances {
            instances,
            selection,
            translation,
            local_space,
        } => {
            let (base, sel_v, tr_v) =
                instance_transform_fields(state, *instances, *selection, *translation);
            Some(base.translate_instances(|i| sel_v[i], |i| tr_v[i], *local_space))
        }
        GeoInstr::RotateInstances {
            instances,
            selection,
            rotation,
            pivot,
            local_space,
        } => {
            let (base, sel_v, rot_v) =
                instance_transform_fields(state, *instances, *selection, *rotation);
            let pivots = instance_origins(state, &base, *pivot);
            Some(base.rotate_instances_about(
                |i| sel_v[i],
                |i| rot_v[i],
                |i| pivots.get(i).copied().unwrap_or(Vec3::ZERO),
                *local_space,
            ))
        }
        GeoInstr::ScaleInstances {
            instances,
            selection,
            scale,
            center,
            local_space,
        } => {
            let (base, sel_v, sc_v) =
                instance_transform_fields(state, *instances, *selection, *scale);
            let centers = instance_origins(state, &base, *center);
            Some(base.scale_instances_about(
                |i| sel_v[i],
                |i| sc_v[i],
                |i| centers.get(i).copied().unwrap_or(Vec3::ZERO),
                *local_space,
            ))
        }
        GeoInstr::RealizeInstances {
            geo,
            selection,
            realize_all,
            depth,
        } => {
            for r in [*selection, *realize_all, *depth].into_iter().flatten() {
                prewarm_geo_deps(state, r);
            }
            let base = eval_geo_reg(state, *geo);
            Some((*base).clone().realize_instances(
                &state.project.collections,
                &state.project.referenced_meshes,
                |k| {
                    let context = EvalContext::on(&base, AttrDomainIr::Instance, k);
                    if selection.is_some_and(|s| !eval_field(state, s, context).as_bool()) {
                        Some(0)
                    } else if realize_all.is_some_and(|r| eval_field(state, r, context).as_bool()) {
                        None
                    } else {
                        depth.map(|d| eval_field(state, d, context).as_i32())
                    }
                },
            ))
        }
        _ => None,
    }
}

fn instance_transform_fields(
    state: &mut InterpState<'_>,
    instances: GeoReg,
    selection: Option<GeoReg>,
    vector: GeoReg,
) -> (GeoData, Vec<bool>, Vec<Vec3>) {
    if let Some(sel) = selection {
        prewarm_geo_deps(state, sel);
    }
    prewarm_geo_deps(state, vector);
    let base = (*eval_geo_reg(state, instances)).clone();
    let (selected, values) = (0..base.instances.len())
        .map(|i| {
            let ctx = EvalContext::on(&base, AttrDomainIr::Instance, i);
            (
                selection.is_none_or(|sel| eval_field(state, sel, ctx).as_bool()),
                eval_field(state, vector, ctx).as_vec3(),
            )
        })
        .unzip();
    (base, selected, values)
}

fn eval_scale_elements(
    state: &mut InterpState<'_>,
    mesh: GeoReg,
    edges: bool,
    selection: Option<GeoReg>,
    scale: GeoReg,
    center: Option<GeoReg>,
    axis: Option<GeoReg>,
) -> GeoData {
    for reg in [Some(scale), selection, center, axis].into_iter().flatten() {
        prewarm_geo_deps(state, reg);
    }
    let base = (*eval_geo_reg(state, mesh)).clone();
    let (domain, dom, len) = if edges {
        (
            ScaleElementsDomain::Edge,
            AttrDomainIr::Edge,
            base.points.edges.len(),
        )
    } else {
        (
            ScaleElementsDomain::Face,
            AttrDomainIr::Face,
            base.points.face_count(),
        )
    };
    let eval = |reg: GeoReg, i| eval_field(state, reg, EvalContext::on(&base, dom, i));
    let mask: Vec<bool> = (0..len)
        .map(|i| selection.is_none_or(|r| eval(r, i).as_bool()))
        .collect();
    let scales: Vec<f32> = (0..len).map(|i| eval(scale, i).as_f32()).collect();
    let centers: Vec<Option<Vec3>> = (0..len)
        .map(|i| center.map(|r| eval(r, i).as_vec3()))
        .collect();
    let axes: Vec<Option<Vec3>> = (0..len)
        .map(|i| axis.map(|r| eval(r, i).as_vec3()))
        .collect();
    scale_elements(
        base.clone(),
        domain,
        |i| mask[i],
        |i| scales[i],
        |i| centers[i],
        |i| axes[i],
    )
}

/// Per-instance values of a pivot or center field; empty when it is the origin.
fn instance_origins(
    state: &mut InterpState<'_>,
    base: &GeoData,
    field: Option<GeoReg>,
) -> Vec<Vec3> {
    let Some(field) = field else {
        return Vec::new();
    };
    prewarm_geo_deps(state, field);
    (0..base.instances.len())
        .map(|i| {
            eval_field(
                state,
                field,
                EvalContext::on(base, AttrDomainIr::Instance, i),
            )
            .as_vec3()
        })
        .collect()
}

fn eval_geo_curve_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::CurveStar {
            points,
            inner,
            outer,
            twist,
            selection,
        } => {
            let star = EvaluatedCurve::star(
                eval_scalar(state, *points).as_i32(),
                eval_scalar(state, *inner).as_f32(),
                eval_scalar(state, *outer).as_f32(),
                eval_scalar(state, *twist).as_f32(),
                selection,
            );
            Some(GeoData::from_curves(Arc::new(star)))
        }
        GeoInstr::CurveArc {
            resolution,
            definition,
            connect,
            invert,
        } => {
            let resolution = eval_scalar(state, *resolution).as_i32();
            let connect = eval_scalar(state, *connect).as_bool();
            let invert = eval_scalar(state, *invert).as_bool();
            let curve = match *definition {
                ArcDefinition::Radius(radius, start, sweep) => EvaluatedCurve::arc_radius(
                    resolution,
                    eval_scalar(state, radius).as_f32(),
                    eval_scalar(state, start).as_f32(),
                    eval_scalar(state, sweep).as_f32(),
                    connect,
                    invert,
                ),
                ArcDefinition::Points(points, offset) => EvaluatedCurve::arc_points(
                    resolution,
                    points.map(|p| eval_scalar(state, p).as_vec3()),
                    eval_scalar(state, offset).as_f32(),
                    connect,
                    invert,
                ),
            };
            Some(GeoData::from_curves(Arc::new(curve)))
        }
        _ => eval_curve_primitive(state, instr),
    }
}

fn eval_curve_primitive(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::CurveLine { start, end } => {
            let a = eval_scalar(state, *start).as_vec3();
            let b = eval_scalar(state, *end).as_vec3();
            Some(GeoData::from_curves(Arc::new(EvaluatedCurve::line(a, b))))
        }
        GeoInstr::CurveLineDirection {
            start,
            direction,
            length,
        } => {
            let a = eval_scalar(state, *start).as_vec3();
            let dir = eval_scalar(state, *direction).as_vec3();
            let len = eval_scalar(state, *length).as_f32();
            Some(GeoData::from_curves(Arc::new(
                curve_ops::curve_line_direction(a, dir, len),
            )))
        }
        GeoInstr::CurveCircle { resolution, radius } => {
            let res = eval_scalar(state, *resolution).as_i32().max(3) as u32;
            let r = eval_scalar(state, *radius).as_f32();
            Some(GeoData::from_curves(Arc::new(EvaluatedCurve::circle(
                res, r,
            ))))
        }
        GeoInstr::CurveCirclePoints {
            resolution,
            p1,
            p2,
            p3,
        } => {
            let res = eval_scalar(state, *resolution).as_i32();
            let a = eval_scalar(state, *p1).as_vec3();
            let b = eval_scalar(state, *p2).as_vec3();
            let c = eval_scalar(state, *p3).as_vec3();
            let (_, curve) = curve_ops::circle_from_points(res, a, b, c);
            Some(GeoData::from_curves(Arc::new(curve)))
        }
        GeoInstr::CurveQuadrilateral { width, height } => {
            let w = eval_scalar(state, *width).as_f32();
            let h = eval_scalar(state, *height).as_f32();
            Some(GeoData::from_curves(Arc::new(
                EvaluatedCurve::quadrilateral(w, h),
            )))
        }
        GeoInstr::CurveQuadrilateralMode { mode, a, b, c, d } => {
            let va = eval_scalar(state, *a).as_vec3();
            let vb = eval_scalar(state, *b).as_vec3();
            let vc = eval_scalar(state, *c).as_vec3();
            let vd = eval_scalar(state, *d).as_vec3();
            Some(GeoData::from_curves(Arc::new(
                curve_ops::quadrilateral_mode(*mode, va, vb, vc, vd),
            )))
        }
        _ => eval_curve_spiral_or_bezier(state, instr),
    }
}

fn eval_curve_spiral_or_bezier(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::CurveSpiral {
            resolution,
            rotations,
            start_radius,
            end_radius,
            height,
            reverse,
        } => {
            let res = eval_scalar(state, *resolution).as_i32().max(3) as u32;
            let rot = eval_scalar(state, *rotations).as_f32();
            let r0 = eval_scalar(state, *start_radius).as_f32();
            let r1 = eval_scalar(state, *end_radius).as_f32();
            let h = eval_scalar(state, *height).as_f32();
            Some(GeoData::from_curves(Arc::new(EvaluatedCurve::spiral(
                res, rot, r0, r1, h, *reverse,
            ))))
        }
        GeoInstr::CurveQuadraticBezier {
            resolution,
            start,
            middle,
            end,
        } => {
            let res = eval_scalar(state, *resolution).as_i32().max(2) as u32;
            let p0 = eval_scalar(state, *start).as_vec3();
            let p1 = eval_scalar(state, *middle).as_vec3();
            let p2 = eval_scalar(state, *end).as_vec3();
            Some(GeoData::from_curves(Arc::new(
                EvaluatedCurve::quadratic_bezier(res, p0, p1, p2),
            )))
        }
        GeoInstr::CurveBezierSegment {
            resolution,
            start,
            start_handle,
            end_handle,
            end,
            offset_handles,
        } => {
            let res = eval_scalar(state, *resolution).as_i32().max(2) as u32;
            let p0 = eval_scalar(state, *start).as_vec3();
            let mut h0 = eval_scalar(state, *start_handle).as_vec3();
            let mut h1 = eval_scalar(state, *end_handle).as_vec3();
            let p1 = eval_scalar(state, *end).as_vec3();
            if *offset_handles {
                h0 += p0;
                h1 += p1;
            }
            Some(GeoData::from_curves(Arc::new(
                EvaluatedCurve::bezier_segment(res, p0, h0, h1, p1),
            )))
        }
        _ => eval_geo_curve_edit_ops(state, instr),
    }
}

fn eval_geo_curve_edit_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::ResampleCurve {
            curves,
            selection,
            keep_last_segment,
            mode,
            count,
            length,
        } => {
            for r in [*selection, Some(*count), Some(*length)]
                .into_iter()
                .flatten()
            {
                prewarm_geo_deps(state, r);
            }
            let base = (*eval_geo_reg(state, *curves)).clone();
            Some(base.map_splines(|g, k, sp| {
                let context = EvalContext::on(g, AttrDomainIr::Curve, k);
                selection
                    .is_none_or(|r| eval_field(state, r, context).as_bool())
                    .then(|| match mode {
                        CurveResampleMode::Count => sp.resample_count(
                            eval_field(state, *count, context).as_i32().max(1) as u32,
                        ),
                        CurveResampleMode::Length => sp.resample_length(
                            eval_field(state, *length, context).as_f32(),
                            *keep_last_segment,
                        ),
                        CurveResampleMode::Evaluated => sp.resample_evaluated(),
                    })
            }))
        }
        GeoInstr::TrimCurve {
            curves, selection, ..
        }
        | GeoInstr::ReverseCurve { curves, selection }
        | GeoInstr::SetSplineCyclic {
            curves, selection, ..
        }
        | GeoInstr::SetSplineResolution {
            curves, selection, ..
        } => {
            for dep in instr.operand_regs().into_iter().skip(1) {
                prewarm_geo_deps(state, dep);
            }
            let base = (*eval_geo_reg(state, *curves)).clone();
            Some(base.map_splines(|g, k, sp| {
                let field = |r| eval_field(state, r, EvalContext::on(g, AttrDomainIr::Curve, k));
                if selection.is_some_and(|r| !field(r).as_bool()) {
                    return None;
                }
                match instr {
                    GeoInstr::TrimCurve {
                        start,
                        end,
                        use_length,
                        ..
                    } => {
                        Some(sp.trimmed(field(*start).as_f32(), field(*end).as_f32(), *use_length))
                    }
                    GeoInstr::ReverseCurve { .. } => Some(sp.reversed()),
                    GeoInstr::SetSplineCyclic { cyclic, .. } => {
                        Some(sp.with_cyclic(field(*cyclic).as_bool()))
                    }
                    GeoInstr::SetSplineResolution { resolution, .. } => {
                        Some(sp.with_spline_resolution(field(*resolution).as_i32()))
                    }
                    _ => None,
                }
            }))
        }
        _ => eval_geo_curve_value_or_convert_ops(state, instr),
    }
}

fn eval_geo_curve_value_or_convert_ops(
    state: &mut InterpState<'_>,
    instr: &GeoInstr,
) -> Option<GeoData> {
    match instr {
        GeoInstr::SetCurveRadius {
            curves,
            selection,
            radius: value,
        }
        | GeoInstr::SetCurveTilt {
            curves,
            selection,
            tilt: value,
        } => {
            for dep in instr.operand_regs().into_iter().skip(1) {
                prewarm_geo_deps(state, dep);
            }
            let base = (*eval_geo_reg(state, *curves)).clone();
            let tilt = matches!(instr, GeoInstr::SetCurveTilt { .. });
            Some(base.set_curve_values(tilt, |g, k| {
                let context = EvalContext::on(g, AttrDomainIr::Point, k);
                selection
                    .is_none_or(|r| eval_field(state, r, context).as_bool())
                    .then(|| eval_field(state, *value, context).as_f32())
            }))
        }
        GeoInstr::CurveToMesh {
            curves,
            profile_curve,
            scale,
            fill_caps,
        } => {
            let sc = eval_scalar(state, *scale).as_f32();
            let prof_geo = profile_curve.map(|pr| eval_geo_reg(state, pr));
            let prof_c = prof_geo.as_ref().and_then(|g| g.curves.as_deref());
            let base = eval_geo_reg(state, *curves);
            let Some(c) = &base.curves else {
                return Some(GeoData::default());
            };
            Some(curve_to_mesh(c, prof_c, sc, *fill_caps))
        }
        GeoInstr::CurveToPoints {
            curves,
            mode,
            count,
            length,
        } => {
            match mode {
                CurveResampleMode::Count => prewarm_geo_deps(state, *count),
                CurveResampleMode::Length => prewarm_geo_deps(state, *length),
                CurveResampleMode::Evaluated => {}
            }
            let base = eval_geo_reg(state, *curves);
            let n = base.curves.as_ref().map_or(0, |c| c.splines.len());
            let pts = match mode {
                CurveResampleMode::Count => {
                    let counts: Vec<i32> = (0..n)
                        .map(|si| {
                            eval_field(
                                state,
                                *count,
                                EvalContext::on(&base, AttrDomainIr::Curve, si),
                            )
                            .as_i32()
                        })
                        .collect();
                    curve_ops::curve_to_points_with_fields(&base, Some(&|_, si| counts[si]), None)
                }
                CurveResampleMode::Length => {
                    let lengths: Vec<f32> = (0..n)
                        .map(|si| {
                            eval_field(
                                state,
                                *length,
                                EvalContext::on(&base, AttrDomainIr::Curve, si),
                            )
                            .as_f32()
                        })
                        .collect();
                    curve_ops::curve_to_points_with_fields(&base, None, Some(&|_, si| lengths[si]))
                }
                CurveResampleMode::Evaluated => {
                    curve_ops::curve_to_points_with_fields(&base, None, None)
                }
            };
            Some(pts)
        }
        _ => eval_curve_ops_tier1(state, instr),
    }
}

fn eval_curve_ops_tier1(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::SetSplineType {
            curves,
            selection,
            spline_type,
        } => {
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            let base = (*eval_geo_reg(state, *curves)).clone();
            let nc = base.curves.as_ref().map_or(0, |c| c.splines.len());
            let mask: Vec<bool> = match selection {
                Some(s) => (0..nc)
                    .map(|si| {
                        eval_field(state, *s, EvalContext::on(&base, AttrDomainIr::Curve, si))
                            .as_bool()
                    })
                    .collect(),
                None => vec![true; nc],
            };
            Some(curve_ops::set_spline_type_with_selection(
                base,
                *spline_type,
                &|_, si| mask[si],
            ))
        }
        GeoInstr::SubdivideCurve { curves, cuts } => {
            prewarm_geo_deps(state, *cuts);
            let base = (*eval_geo_reg(state, *curves)).clone();
            let np = base
                .curves
                .as_ref()
                .map_or(0, |c| c.splines.iter().map(|s| s.control_point_count).sum());
            let cuts_v: Vec<i32> = (0..np)
                .map(|pi| {
                    eval_field(
                        state,
                        *cuts,
                        EvalContext::on(&base, AttrDomainIr::Point, pi),
                    )
                    .as_i32()
                })
                .collect();
            Some(curve_ops::subdivide_curves_with_field(base, &|_, pi| {
                cuts_v[pi]
            }))
        }
        GeoInstr::FilletCurve {
            curves,
            mode,
            radius,
            limit_radius,
            count,
        } => {
            prewarm_geo_deps(state, *radius);
            prewarm_geo_deps(state, *count);
            let lim = eval_scalar(state, *limit_radius).as_bool();
            let base = (*eval_geo_reg(state, *curves)).clone();
            let np = base
                .curves
                .as_ref()
                .map_or(0, |c| c.splines.iter().map(|s| s.control_point_count).sum());
            let radii: Vec<f32> = (0..np)
                .map(|pi| {
                    eval_field(
                        state,
                        *radius,
                        EvalContext::on(&base, AttrDomainIr::Point, pi),
                    )
                    .as_f32()
                })
                .collect();
            let counts: Vec<i32> = (0..np)
                .map(|pi| {
                    eval_field(
                        state,
                        *count,
                        EvalContext::on(&base, AttrDomainIr::Point, pi),
                    )
                    .as_i32()
                })
                .collect();
            Some(curve_ops::fillet_curves_with_fields(
                base,
                *mode,
                lim,
                &|_, pi| radii[pi],
                Some(&|_, pi| counts[pi]),
            ))
        }
        _ => eval_curve_fill_or_build_ops(state, instr),
    }
}

fn eval_curve_fill_or_build_ops(state: &mut InterpState<'_>, instr: &GeoInstr) -> Option<GeoData> {
    match instr {
        GeoInstr::FillCurve {
            curves,
            group_id,
            mode,
            fill_rule,
        } => {
            prewarm_geo_deps(state, *group_id);
            let base = eval_geo_reg(state, *curves);
            let nc = base.curves.as_ref().map_or(0, |c| c.splines.len());
            let gids: Vec<i32> = (0..nc)
                .map(|si| {
                    eval_field(
                        state,
                        *group_id,
                        EvalContext::on(&base, AttrDomainIr::Curve, si),
                    )
                    .as_i32()
                })
                .collect();
            Some(curve_ops::fill_curves_with_fields(
                &base,
                *mode,
                *fill_rule,
                &|_, si| gids[si],
            ))
        }
        GeoInstr::PointsToCurves {
            points,
            group_id,
            weight,
        } => {
            prewarm_geo_deps(state, *group_id);
            prewarm_geo_deps(state, *weight);
            let base = eval_geo_reg(state, *points);
            let np = base.points.len();
            let gids: Vec<i32> = (0..np)
                .map(|pi| {
                    eval_field(
                        state,
                        *group_id,
                        EvalContext::on(&base, AttrDomainIr::Point, pi),
                    )
                    .as_i32()
                })
                .collect();
            let weights: Vec<f32> = (0..np)
                .map(|pi| {
                    eval_field(
                        state,
                        *weight,
                        EvalContext::on(&base, AttrDomainIr::Point, pi),
                    )
                    .as_f32()
                })
                .collect();
            Some(curve_ops::points_to_curves_with_fields(
                &base,
                &|_, pi| gids[pi],
                &|_, pi| weights[pi],
            ))
        }
        _ => None,
    }
}

pub(crate) fn prewarm_geo_deps(state: &mut InterpState<'_>, reg: GeoReg) {
    let Some(instr) = state.prog.instructions.get(reg.0 as usize).cloned() else {
        return;
    };
    if let GeoInstr::ZonesVol(zv) = &instr {
        crate::geo_lower::zones_vol::prewarm_dyn(state, reg, zv);
        return;
    }
    if instr.produces_geometry() {
        let _ = eval_geo_reg(state, reg);
        return;
    }
    for dep in instr.operand_regs() {
        prewarm_geo_deps(state, dep);
    }
}

pub(crate) fn eval_field(state: &InterpState<'_>, reg: GeoReg, ectx: EvalContext<'_>) -> FieldVal {
    let Some(instr) = state.prog.instructions.get(reg.0 as usize) else {
        return FieldVal::Float(0.0);
    };
    if let GeoInstr::ZonesVol(zv) = instr
        && let Some(v) = crate::geo_lower::zones_vol::eval_field_val(state, zv, ectx)
    {
        return v;
    }
    if let Some(v) = eval_field_leaf_or_query(state, instr, ectx) {
        return v;
    }
    if let Some(v) = eval_field_math_or_rotation(state, instr, ectx) {
        return v;
    }
    eval_field_texture_or_switch(state, instr, ectx)
}

/// Value of a modifier parameter instruction, falling back to its authored default.
fn eval_param(state: &InterpState<'_>, instr: &GeoInstr) -> Option<FieldVal> {
    match instr {
        GeoInstr::InputParam {
            name,
            default_value,
            is_int,
            is_bool,
            ..
        } => {
            let v = state.params.get(name).copied().unwrap_or(*default_value);
            Some(if *is_bool {
                FieldVal::Bool(v != 0.0)
            } else if *is_int {
                FieldVal::Int(v.round() as i32)
            } else {
                FieldVal::Float(v)
            })
        }
        GeoInstr::VectorParam {
            name,
            default_value,
            ..
        } => Some(FieldVal::Vec3(Vec3::from_array(
            *state.vectors.get(name).unwrap_or(default_value),
        ))),
        GeoInstr::ColorParam {
            name,
            default_value,
            ..
        } => Some(FieldVal::Color(Vec4::from_array(
            *state.colors.get(name).unwrap_or(default_value),
        ))),
        GeoInstr::MenuParam {
            name, default_tag, ..
        } => Some(FieldVal::Int(
            state.menus.get(name).copied().unwrap_or(*default_tag),
        )),
        GeoInstr::MatrixParam {
            name,
            default_value,
            ..
        } => Some(FieldVal::Mat4(Mat4::from_cols_array(
            state.matrices.get(name).unwrap_or(default_value),
        ))),
        _ => None,
    }
}

fn eval_field_leaf_or_query(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    if let Some(value) = eval_param(state, instr) {
        return Some(value);
    }
    match instr {
        GeoInstr::DrivenParam { variables, expr } => Some(FieldVal::Float(
            expr.eval_with(variables, &|name| state.scalar_param(name)),
        )),
        GeoInstr::ConstFloat(v) => Some(FieldVal::Float(*v)),
        GeoInstr::ConstInt(i) => Some(FieldVal::Int(*i)),
        GeoInstr::ConstBool(b) => Some(FieldVal::Bool(*b)),
        GeoInstr::ConstVec3(v) => Some(FieldVal::Vec3(Vec3::from_array(*v))),
        GeoInstr::ConstMat4(cols) => Some(FieldVal::Mat4(Mat4::from_cols_array(cols))),
        GeoInstr::RepeatLoopIteration { slot } => Some(FieldVal::Int(
            state.repeat_iter.get(slot).copied().unwrap_or(0),
        )),
        GeoInstr::InstanceRotation | GeoInstr::InstanceScale => {
            let frame = (ectx.domain == AttrDomainIr::Instance)
                .then(|| ectx.geo.instances.get(ectx.idx))
                .flatten()
                .map(|inst| inst.rotation_scale_zup(&state.project.collections));
            Some(if matches!(instr, GeoInstr::InstanceRotation) {
                FieldVal::Quat(frame.map_or(Quat::IDENTITY, |f| f.0))
            } else {
                FieldVal::Vec3(frame.map_or(Vec3::ZERO, |f| f.1))
            })
        }
        GeoInstr::FieldPosition => {
            let pos = if ectx.domain == AttrDomainIr::Instance {
                ectx.geo.instances.get(ectx.idx).map_or(Vec3::ZERO, |inst| {
                    inst.origin_zup(&state.project.collections)
                })
            } else {
                ectx.geo.domain_position(ectx.domain, ectx.idx)
            };
            Some(FieldVal::Vec3(pos))
        }
        GeoInstr::FieldNormal => Some(FieldVal::Vec3(
            ectx.geo.domain_normal(ectx.domain, ectx.idx),
        )),
        GeoInstr::FieldIndex => Some(FieldVal::Int(ectx.idx as i32)),
        GeoInstr::MeshInput {
            field,
            ty,
            threshold,
        } => {
            let av = field.read(&ectx.geo.points, ectx.domain, ectx.idx, |f| {
                threshold.map_or(0., |reg| {
                    eval_field(state, reg, EvalContext::on(ectx.geo, AttrDomainIr::Face, f))
                        .as_f32()
                })
            });
            Some(match ty {
                AttrStorageType::Float => FieldVal::Float(av.as_f32()),
                AttrStorageType::Int => FieldVal::Int(av.as_i32()),
                AttrStorageType::Bool => FieldVal::Bool(av.as_bool()),
                AttrStorageType::Vec3 => FieldVal::Vec3(av.as_vec3()),
                AttrStorageType::Color => FieldVal::Color(av.as_color()),
                AttrStorageType::Quat => FieldVal::Quat(av.as_quat()),
                AttrStorageType::Mat4 => FieldVal::Mat4(av.as_mat4()),
            })
        }
        GeoInstr::MeshTopo(op) => Some(crate::geo_lower::mesh_ops::eval_mesh_topo(state, op, ectx)),
        GeoInstr::SpatialQuery(op) => Some(crate::geo_lower::spatial_queries::eval_spatial_query(
            state, op, ectx,
        )),
        GeoInstr::GridQuery(op) => Some(crate::geo_lower::volume_ops::eval_query(state, op, ectx)),
        GeoInstr::CurveNode(op) => crate::geo_lower::curve_nodes::eval_field_val(state, op, ectx),
        GeoInstr::InstanceNode(op) => {
            crate::geo_lower::instance_nodes::eval_field_val(state, op, ectx)
        }
        GeoInstr::FieldId => Some(FieldVal::Int(ectx.geo.element_id(ectx.domain, ectx.idx))),
        GeoInstr::FieldRadius => Some(FieldVal::Float(
            ectx.geo.domain_radius(ectx.domain, ectx.idx),
        )),
        _ => eval_field_curve_queries(state, instr, ectx),
    }
}

fn eval_field_curve_queries(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::SplineLength => Some(FieldVal::Float(
            ectx.geo
                .spline_at(ectx.domain, ectx.idx)
                .map_or(0.0, |s| s.total_length),
        )),
        GeoInstr::SplinePointCount => Some(FieldVal::Int(
            ectx.geo
                .spline_at(ectx.domain, ectx.idx)
                .map_or(0, |s| s.control_point_count as i32),
        )),
        GeoInstr::CurveEndpointSelection { start, end } => Some(FieldVal::Bool(
            ectx.geo
                .curve_endpoint_selection(ectx.domain, ectx.idx, |curve| {
                    let context = EvalContext::on(ectx.geo, AttrDomainIr::Curve, curve);
                    (
                        eval_field(state, *start, context).as_i32(),
                        eval_field(state, *end, context).as_i32(),
                    )
                }),
        )),
        GeoInstr::CurveOfPoint { point, local } => {
            let index = eval_field(state, *point, ectx).as_i32();
            let (curve, control) = ectx.geo.curve_of_point(index);
            Some(FieldVal::Int(if *local { control } else { curve }))
        }
        GeoInstr::OffsetPointInCurve {
            point,
            offset,
            validity,
        } => {
            let index = eval_field(state, *point, ectx).as_i32();
            let delta = eval_field(state, *offset, ectx).as_i32();
            let (neighbor, valid) = ectx.geo.offset_point_in_curve(index, delta);
            Some(if *validity {
                FieldVal::Bool(valid)
            } else {
                FieldVal::Int(neighbor)
            })
        }
        GeoInstr::SplineParameter { kind } => {
            let (distance, factor, index) = ectx.geo.spline_parameter(ectx.domain, ectx.idx);
            Some(match kind {
                SplineParamKind::Factor => FieldVal::Float(factor),
                SplineParamKind::Length => FieldVal::Float(distance),
                SplineParamKind::Index => FieldVal::Int(index),
            })
        }
        _ => eval_field_attr_or_spatial_queries(state, instr, ectx),
    }
}

fn eval_field_attr_or_spatial_queries(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::FieldNamedAttribute { name, ty, .. } => {
            // As Blender's attribute field inputs, the read adapts the stored attribute to the
            // evaluation domain; the instruction's domain only records where it is stored.
            let av = ectx.geo.attr_on_domain_full(ectx.domain, name, ectx.idx);
            Some(match ty {
                AttrStorageType::Float => FieldVal::Float(av.as_f32()),
                AttrStorageType::Int => FieldVal::Int(av.as_i32()),
                AttrStorageType::Bool => FieldVal::Bool(av.as_bool()),
                AttrStorageType::Vec3 => FieldVal::Vec3(av.as_vec3()),
                AttrStorageType::Color => FieldVal::Color(av.as_color()),
                AttrStorageType::Quat => FieldVal::Quat(av.as_quat()),
                AttrStorageType::Mat4 => FieldVal::Mat4(av.as_mat4()),
            })
        }
        GeoInstr::FieldAttributeExists { name } => {
            Some(FieldVal::Bool(ectx.geo.has_attribute(ectx.domain, name)))
        }
        GeoInstr::BlurAttribute {
            value,
            iterations,
            weight,
            ty,
        } => {
            let iters = eval_field(state, *iterations, ectx).as_i32();
            Some(eval_blur_attribute(
                state, ectx, *value, *weight, iters, *ty,
            ))
        }
        GeoInstr::AccumulateField { .. }
        | GeoInstr::FieldAtIndex { .. }
        | GeoInstr::FieldOnDomain { .. }
        | GeoInstr::FieldStat { .. } => eval_field_stats_and_domain_ops(state, instr, ectx),
        _ => eval_field_spatial_queries(state, instr, ectx),
    }
}

fn eval_field_stats_and_domain_ops(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    let g = ectx.geo;
    let caller_dom = ectx.domain;
    match instr {
        GeoInstr::AccumulateField {
            value,
            group_id,
            domain,
            mode,
            ty,
        } => Some(eval_accumulate_field(
            state, ectx, *value, *group_id, *domain, *mode, *ty,
        )),
        GeoInstr::FieldAtIndex {
            value,
            index,
            domain,
            ty,
        } => {
            let raw_i = eval_field(state, *index, ectx).as_i32();
            Some(match g.field_at_index_target(*domain, raw_i) {
                Some(idx) => eval_field(state, *value, EvalContext::on(g, *domain, idx)),
                None => match ty {
                    AttrStorageType::Float => FieldVal::Float(0.0),
                    AttrStorageType::Int => FieldVal::Int(0),
                    AttrStorageType::Bool => FieldVal::Bool(false),
                    AttrStorageType::Vec3 => FieldVal::Vec3(Vec3::ZERO),
                    AttrStorageType::Color => FieldVal::Color(Vec4::ZERO),
                    AttrStorageType::Quat => FieldVal::Quat(Quat::IDENTITY),
                    AttrStorageType::Mat4 => FieldVal::Mat4(Mat4::IDENTITY),
                },
            })
        }
        GeoInstr::FieldOnDomain { value, domain, ty } => Some(match ty {
            FieldValueType::Int => {
                FieldVal::Int(g.field_on_domain_i32(*domain, caller_dom, ectx.idx, |k| {
                    eval_field(state, *value, EvalContext::on(g, *domain, k)).as_i32()
                }))
            }
            FieldValueType::Bool => {
                FieldVal::Bool(g.field_on_domain_bool(*domain, caller_dom, ectx.idx, |k| {
                    eval_field(state, *value, EvalContext::on(g, *domain, k)).as_bool()
                }))
            }
            FieldValueType::Vec3 => {
                FieldVal::Vec3(g.field_on_domain_vec3(*domain, caller_dom, ectx.idx, |k| {
                    eval_field(state, *value, EvalContext::on(g, *domain, k)).as_vec3()
                }))
            }
            FieldValueType::Color => {
                FieldVal::Color(g.field_on_domain_color(*domain, caller_dom, ectx.idx, |k| {
                    eval_field(state, *value, EvalContext::on(g, *domain, k)).as_color()
                }))
            }
            FieldValueType::Mat4 => {
                FieldVal::Mat4(g.field_on_domain_mat4(*domain, caller_dom, ectx.idx, |k| {
                    eval_field(state, *value, EvalContext::on(g, *domain, k)).as_mat4()
                }))
            }
            FieldValueType::Float => {
                FieldVal::Float(g.field_on_domain_f32(*domain, caller_dom, ectx.idx, |k| {
                    eval_field(state, *value, EvalContext::on(g, *domain, k)).as_f32()
                }))
            }
        }),
        GeoInstr::FieldStat {
            value,
            group_id,
            domain,
            op,
            ty,
        } => Some(eval_field_stat_op(
            state, ectx, *value, *group_id, *domain, *op, *ty,
        )),
        _ => None,
    }
}

fn eval_accumulate_field(
    state: &InterpState<'_>,
    ectx: EvalContext<'_>,
    value: GeoReg,
    group_id: GeoReg,
    domain: AttrDomainIr,
    mode: AccumulateMode,
    ty: FieldValueType,
) -> FieldVal {
    let g = ectx.geo;
    let caller_dom = ectx.domain;
    let grp = |k: usize| eval_field(state, group_id, EvalContext::on(g, domain, k)).as_i32();
    match ty {
        FieldValueType::Int => {
            FieldVal::Int(
                g.accumulate_field_i32(domain, caller_dom, ectx.idx, mode, grp, |k| {
                    eval_field(state, value, EvalContext::on(g, domain, k)).as_i32()
                }),
            )
        }
        FieldValueType::Vec3 | FieldValueType::Color => {
            FieldVal::Vec3(
                g.accumulate_field_vec3(domain, caller_dom, ectx.idx, mode, grp, |k| {
                    eval_field(state, value, EvalContext::on(g, domain, k)).as_vec3()
                }),
            )
        }
        FieldValueType::Mat4 => {
            FieldVal::Mat4(
                g.accumulate_field_mat4(domain, caller_dom, ectx.idx, mode, grp, |k| {
                    eval_field(state, value, EvalContext::on(g, domain, k)).as_mat4()
                }),
            )
        }
        _ => {
            FieldVal::Float(
                g.accumulate_field_f32(domain, caller_dom, ectx.idx, mode, grp, |k| {
                    eval_field(state, value, EvalContext::on(g, domain, k)).as_f32()
                }),
            )
        }
    }
}

fn eval_field_stat_op(
    state: &InterpState<'_>,
    ectx: EvalContext<'_>,
    value: GeoReg,
    group_id: GeoReg,
    domain: AttrDomainIr,
    op: FieldStatOp,
    ty: FieldValueType,
) -> FieldVal {
    let g = ectx.geo;
    let caller_dom = ectx.domain;
    let grp = |k: usize| eval_field(state, group_id, EvalContext::on(g, domain, k)).as_i32();
    match ty {
        FieldValueType::Int => {
            FieldVal::Int(
                g.field_stat_i32(domain, caller_dom, ectx.idx, op, grp, |k| {
                    eval_field(state, value, EvalContext::on(g, domain, k)).as_i32()
                }),
            )
        }
        FieldValueType::Vec3 | FieldValueType::Color => {
            FieldVal::Vec3(
                g.field_stat_vec3(domain, caller_dom, ectx.idx, op, grp, |k| {
                    eval_field(state, value, EvalContext::on(g, domain, k)).as_vec3()
                }),
            )
        }
        _ => FieldVal::Float(
            g.field_stat_f32(domain, caller_dom, ectx.idx, op, grp, |k| {
                eval_field(state, value, EvalContext::on(g, domain, k)).as_f32()
            }),
        ),
    }
}

fn eval_blur_attribute(
    state: &InterpState<'_>,
    ectx: EvalContext<'_>,
    value: GeoReg,
    weight: GeoReg,
    iters: i32,
    ty: AttrStorageType,
) -> FieldVal {
    let g = ectx.geo;
    let dom = ectx.domain;
    let wt = |k: usize| eval_field(state, weight, EvalContext::on(g, dom, k)).as_f32();
    match ty {
        AttrStorageType::Float => {
            FieldVal::Float(g.blur_attribute_f32(dom, ectx.idx, iters, wt, |k| {
                eval_field(state, value, EvalContext::on(g, dom, k)).as_f32()
            }))
        }
        AttrStorageType::Int => {
            FieldVal::Int(g.blur_attribute_i32(dom, ectx.idx, iters, wt, |k| {
                eval_field(state, value, EvalContext::on(g, dom, k)).as_i32()
            }))
        }
        AttrStorageType::Bool => {
            let blurred = g.blur_attribute_f32(dom, ectx.idx, iters, wt, |k| {
                if eval_field(state, value, EvalContext::on(g, dom, k)).as_bool() {
                    1.0
                } else {
                    0.0
                }
            });
            FieldVal::Bool(blurred >= 0.5)
        }
        AttrStorageType::Vec3 => {
            FieldVal::Vec3(g.blur_attribute_vec3(dom, ectx.idx, iters, wt, |k| {
                eval_field(state, value, EvalContext::on(g, dom, k)).as_vec3()
            }))
        }
        AttrStorageType::Color => {
            let at = |k: usize| eval_field(state, value, EvalContext::on(g, dom, k)).as_color();
            let rgb = g.blur_attribute_vec3(dom, ectx.idx, iters, wt, |k| at(k).truncate());
            let alpha = g.blur_attribute_f32(dom, ectx.idx, iters, wt, |k| at(k).w);
            FieldVal::Color(rgb.extend(alpha))
        }
        // Blender's Blur Attribute has no rotation or matrix data type.
        AttrStorageType::Quat | AttrStorageType::Mat4 => {
            eval_field(state, value, EvalContext::on(g, dom, ectx.idx))
        }
    }
}

fn eval_field_spatial_queries(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::ArcMeasure {
            resolution,
            points,
            output,
        } => {
            let (center, normal, radius) = EvaluatedCurve::arc_properties(
                eval_field(state, *resolution, ectx).as_i32(),
                points.map(|p| eval_field(state, p, ectx).as_vec3()),
            );
            Some(match output {
                ArcMeasurement::Center => FieldVal::Vec3(center),
                ArcMeasurement::Normal => FieldVal::Vec3(normal),
                ArcMeasurement::Radius => FieldVal::Float(radius),
            })
        }
        GeoInstr::CurveCircleCenter { p1, p2, p3 } => {
            let a = eval_field(state, *p1, ectx).as_vec3();
            let b = eval_field(state, *p2, ectx).as_vec3();
            let c = eval_field(state, *p3, ectx).as_vec3();
            let (center, _) = curve_ops::circle_from_points(3, a, b, c);
            Some(FieldVal::Vec3(center))
        }
        GeoInstr::SampleCurve {
            curves,
            param,
            use_length,
            use_all_curves,
            curve_index,
            output,
        } => {
            let default = || match output {
                SampleCurveOutput::Radius => FieldVal::Float(0.0),
                _ => FieldVal::Vec3(Vec3::ZERO),
            };
            let Some(curve_geo) = state.geo_cache.get(curves).cloned() else {
                return Some(default());
            };
            let Some(curve_obj) = &curve_geo.curves else {
                return Some(default());
            };
            let p = eval_field(state, *param, ectx).as_f32();
            let cidx = eval_field(state, *curve_index, ectx).as_i32();
            let sample =
                curve_ops::sample_curve_full(curve_obj, cidx, p, *use_length, *use_all_curves);
            Some(match output {
                SampleCurveOutput::Position => FieldVal::Vec3(sample.position),
                SampleCurveOutput::Tangent => FieldVal::Vec3(sample.tangent),
                SampleCurveOutput::Normal => FieldVal::Vec3(sample.normal),
                SampleCurveOutput::Radius => FieldVal::Float(sample.radius),
            })
        }
        _ => eval_field_curve_value_queries(state, instr, ectx),
    }
}

fn eval_field_curve_value_queries(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::CurveLength { curves } => {
            let len = state
                .geo_cache
                .get(curves)
                .and_then(|g| g.curves.as_ref())
                .map_or(0.0, |c| c.total_length());
            Some(FieldVal::Float(len))
        }
        GeoInstr::SampleCurveValue {
            curves,
            value_field,
            param,
            use_length,
            use_all_curves,
            curve_index,
            ty,
        } => {
            let default = || match ty {
                AttrStorageType::Float => FieldVal::Float(0.0),
                AttrStorageType::Int => FieldVal::Int(0),
                AttrStorageType::Bool => FieldVal::Bool(false),
                AttrStorageType::Vec3 => FieldVal::Vec3(Vec3::ZERO),
                AttrStorageType::Color => FieldVal::Color(Vec4::ZERO),
                AttrStorageType::Quat => FieldVal::Quat(Quat::IDENTITY),
                AttrStorageType::Mat4 => FieldVal::Mat4(Mat4::IDENTITY),
            };
            let Some(curve_geo) = state.geo_cache.get(curves).cloned() else {
                return Some(default());
            };
            let Some(curve_obj) = &curve_geo.curves else {
                return Some(default());
            };
            let p = eval_field(state, *param, ectx).as_f32();
            let cidx = eval_field(state, *curve_index, ectx).as_i32();
            let Some((si, ctrl_start, i0, i1, frac)) =
                curve_ops::sample_curve_location(curve_obj, cidx, p, *use_length, *use_all_curves)
            else {
                return Some(default());
            };
            let sp = &curve_obj.splines[si];
            let n = sp.control_point_count;
            Some(match ty {
                AttrStorageType::Float => {
                    let vals: Vec<f32> = (0..n)
                        .map(|j| {
                            eval_field(
                                state,
                                *value_field,
                                EvalContext::on(&curve_geo, AttrDomainIr::Point, ctrl_start + j),
                            )
                            .as_f32()
                        })
                        .collect();
                    FieldVal::Float(curve_ops::sample_curve_value_f32(sp, &vals, i0, i1, frac))
                }
                AttrStorageType::Int => {
                    let vals: Vec<i32> = (0..n)
                        .map(|j| {
                            eval_field(
                                state,
                                *value_field,
                                EvalContext::on(&curve_geo, AttrDomainIr::Point, ctrl_start + j),
                            )
                            .as_i32()
                        })
                        .collect();
                    FieldVal::Int(curve_ops::sample_curve_value_i32(sp, &vals, i0, i1, frac))
                }
                AttrStorageType::Bool => {
                    let vals: Vec<bool> = (0..n)
                        .map(|j| {
                            eval_field(
                                state,
                                *value_field,
                                EvalContext::on(&curve_geo, AttrDomainIr::Point, ctrl_start + j),
                            )
                            .as_bool()
                        })
                        .collect();
                    FieldVal::Bool(curve_ops::sample_curve_value_bool(sp, &vals, i0, i1, frac))
                }
                AttrStorageType::Vec3 => {
                    let vals: Vec<Vec3> = (0..n)
                        .map(|j| {
                            eval_field(
                                state,
                                *value_field,
                                EvalContext::on(&curve_geo, AttrDomainIr::Point, ctrl_start + j),
                            )
                            .as_vec3()
                        })
                        .collect();
                    FieldVal::Vec3(curve_ops::sample_curve_value_vec3(sp, &vals, i0, i1, frac))
                }
                // Rejected while lowering; colors are sampled as vectors.
                AttrStorageType::Color | AttrStorageType::Quat | AttrStorageType::Mat4 => default(),
            })
        }
        _ => eval_field_geo_sample_queries(state, instr, ectx),
    }
}

fn eval_field_geo_sample_queries(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::SampleIndex {
            target_geo,
            domain,
            value_field,
            index_field,
            clamp,
        } => {
            let Some(tgeo) = state.geo_cache.get(target_geo) else {
                return Some(FieldVal::Vec3(Vec3::ZERO));
            };
            let sample_i = eval_field(state, *index_field, ectx).as_i32();
            let Some(sample_i) = tgeo.sample_domain_index(*domain, sample_i, *clamp) else {
                return Some(FieldVal::Vec3(Vec3::ZERO));
            };
            Some(eval_field(
                state,
                *value_field,
                EvalContext::on(tgeo, *domain, sample_i),
            ))
        }
        GeoInstr::SampleNearest {
            target_geo,
            domain,
            sample_position,
        } => {
            let Some(tgeo) = state.geo_cache.get(target_geo) else {
                return Some(FieldVal::Int(0));
            };
            let qpos = sample_position.map_or_else(
                || ectx.geo.domain_position(ectx.domain, ectx.idx),
                |sp| eval_field(state, sp, ectx).as_vec3(),
            );
            Some(FieldVal::Int(tgeo.sample_nearest_on_domain(*domain, qpos)))
        }
        _ => eval_field_domain_stats_queries(state, instr),
    }
}

fn eval_field_domain_stats_queries(state: &InterpState<'_>, instr: &GeoInstr) -> Option<FieldVal> {
    match instr {
        GeoInstr::DomainSize { geo, component } => {
            let Some(tgeo) = state.geo_cache.get(geo) else {
                return Some(FieldVal::Int(0));
            };
            let cnt = match component {
                DomainSizeComponent::PointCount => tgeo.mesh_points().map_or(0, PointTable::len),
                DomainSizeComponent::CloudPointCount => {
                    tgeo.cloud_points().map_or(0, PointTable::len)
                }
                DomainSizeComponent::CurvePointCount => {
                    tgeo.curves.as_ref().map_or(0, |c| c.control_point_count())
                }
                DomainSizeComponent::EdgeCount => tgeo.points.edges.len(),
                DomainSizeComponent::FaceCount => tgeo.points.face_count(),
                DomainSizeComponent::CornerCount => tgeo.points.face_corners.len(),
                DomainSizeComponent::SplineCount => {
                    tgeo.curves.as_ref().map_or(0, |c| c.splines.len())
                }
                DomainSizeComponent::InstanceCount => tgeo.instances.len(),
            };
            Some(FieldVal::Int(cnt as i32))
        }
        GeoInstr::AttributeStatistic {
            geo,
            domain,
            selection,
            attribute,
            stat,
        } => {
            let Some(tgeo) = state.geo_cache.get(geo) else {
                return Some(FieldVal::Float(0.0));
            };
            let n = tgeo.domain_len(*domain);
            let mut vals = Vec::with_capacity(n);
            for i in 0..n {
                let c = EvalContext::on(tgeo, *domain, i);
                if selection.is_none_or(|sr| eval_field(state, sr, c).as_bool()) {
                    vals.push(eval_field(state, *attribute, c).as_f32());
                }
            }
            let st = GeoData::compute_statistics(&vals);
            let v = match stat {
                StatisticKind::Mean => st.mean,
                StatisticKind::Median => st.median,
                StatisticKind::Sum => st.sum,
                StatisticKind::Min => st.min,
                StatisticKind::Max => st.max,
                StatisticKind::Range => st.range,
                StatisticKind::StdDev => st.standard_deviation,
                StatisticKind::Variance => st.variance,
            };
            Some(FieldVal::Float(v))
        }
        GeoInstr::BoundingBoxBound {
            geo,
            is_max,
            use_radius,
        } => {
            let Some(tgeo) = state.geo_cache.get(geo) else {
                return Some(FieldVal::Vec3(Vec3::ZERO));
            };
            let radius =
                eval_field(state, *use_radius, EvalContext::empty(&state.empty_geo)).as_bool();
            let (lo, hi) = tgeo.bounds(radius).unwrap_or_default();
            Some(FieldVal::Vec3(if *is_max { hi } else { lo }))
        }
        _ => None,
    }
}

fn eval_field_math_or_rotation(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::Math { op, a, b, c, clamp } => {
            let va = eval_field(state, *a, ectx).as_f32();
            let vb = eval_field(state, *b, ectx).as_f32();
            let vc = eval_field(state, *c, ectx).as_f32();
            Some(FieldVal::Float(eval_blender_math(*op, va, vb, vc, *clamp)))
        }
        GeoInstr::BooleanMath { op, a, b } => {
            let va = eval_field(state, *a, ectx).as_bool();
            let vb = eval_field(state, *b, ectx).as_bool();
            Some(FieldVal::Bool(eval_boolean_math(*op, va, vb)))
        }
        GeoInstr::FloatToInt(input, rule) => {
            use crate::geo_lower::IntegerRounding;
            let value = eval_field(state, *input, ectx).as_f32();
            Some(FieldVal::Int(match rule {
                IntegerRounding::Round => value.round(),
                IntegerRounding::Floor => value.floor(),
                IntegerRounding::Ceil => value.ceil(),
                IntegerRounding::Truncate => value.trunc(),
            } as i32))
        }
        GeoInstr::IntegerMath { op, a, b, .. } => {
            let va = eval_field(state, *a, ectx).as_i32();
            let vb = eval_field(state, *b, ectx).as_i32();
            Some(FieldVal::Int(eval_integer_math(*op, va, vb)))
        }
        GeoInstr::CompareInt { op, a, b } => {
            let a = eval_field(state, *a, ectx).as_i32();
            let b = eval_field(state, *b, ectx).as_i32();
            Some(FieldVal::Bool(
                bevy_blender_nodes_core::math_ops::eval_compare_i32(*op, a, b),
            ))
        }
        GeoInstr::CompareVector {
            op,
            mode,
            a,
            b,
            threshold,
            epsilon,
        } => {
            let a = eval_field(state, *a, ectx).as_vec3();
            let b = eval_field(state, *b, ectx).as_vec3();
            let threshold = eval_field(state, *threshold, ectx).as_f32();
            let epsilon = eval_field(state, *epsilon, ectx).as_f32();
            Some(FieldVal::Bool(
                bevy_blender_nodes_core::math_ops::eval_compare_vector(
                    *mode, *op, a, b, threshold, epsilon,
                ),
            ))
        }
        GeoInstr::CompareScalar { op, a, b, epsilon } => {
            let va = eval_field(state, *a, ectx).as_f32();
            let vb = eval_field(state, *b, ectx).as_f32();
            let eps = eval_field(state, *epsilon, ectx).as_f32();
            Some(FieldVal::Bool(eval_compare_f32(*op, va, vb, eps)))
        }
        GeoInstr::MapRangeScalar {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            interpolation,
            clamp,
        } => Some(FieldVal::Float(eval_map_range(
            eval_field(state, *value, ectx).as_f32(),
            eval_field(state, *from_min, ectx).as_f32(),
            eval_field(state, *from_max, ectx).as_f32(),
            eval_field(state, *to_min, ectx).as_f32(),
            eval_field(state, *to_max, ectx).as_f32(),
            eval_field(state, *steps, ectx).as_f32(),
            *interpolation,
            *clamp,
        ))),
        GeoInstr::ClampScalar {
            value,
            min,
            max,
            range_mode,
        } => {
            let v = eval_field(state, *value, ectx).as_f32();
            let lo = eval_field(state, *min, ectx).as_f32();
            let hi = eval_field(state, *max, ectx).as_f32();
            let out = if *range_mode || lo <= hi {
                v.clamp(lo.min(hi), lo.max(hi))
            } else {
                v.clamp(hi, lo)
            };
            Some(FieldVal::Float(out))
        }
        _ => eval_field_mix_or_curve(state, instr, ectx)
            .or_else(|| eval_field_vec_and_rot(state, instr, ectx)),
    }
}

/// Color Mix and Gamma. Both keep alpha as Blender does when an input carries it.
fn eval_color_mix_or_gamma(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::MixVec3 {
            factor,
            a,
            b,
            clamp_factor,
            mode,
            clamp_result,
            color,
        } => {
            let mut t = eval_field(state, *factor, ectx).as_f32();
            if *clamp_factor {
                t = t.clamp(0.0, 1.0);
            }
            let (fa, fb) = (eval_field(state, *a, ectx), eval_field(state, *b, ectx));
            let rgb =
                openpbr_core::math::blend_rgb(t, fa.as_vec3(), fb.as_vec3(), *mode, *clamp_result);
            let rgba = |v: FieldVal| matches!(v, FieldVal::Color(_));
            Some(if *color && (rgba(fa) || rgba(fb)) {
                let (alpha_a, alpha_b) = (fa.as_color().w, fb.as_color().w);
                FieldVal::Color(rgb.extend(bevy_blender_nodes_core::blend_alpha(
                    t,
                    alpha_a,
                    alpha_b,
                    *mode == openpbr_core::expr::ColorBlendMode::Mix,
                    *clamp_result,
                )))
            } else {
                FieldVal::Vec3(rgb)
            })
        }
        GeoInstr::Gamma { color, gamma } => {
            let input = eval_field(state, *color, ectx);
            let power = eval_field(state, *gamma, ectx).as_f32();
            let rgb = openpbr_core::math::gamma_rgb(input.as_vec3(), power);
            // Blender keeps the input alpha.
            Some(match input {
                FieldVal::Color(c) => FieldVal::Color(rgb.extend(c.w)),
                _ => FieldVal::Vec3(rgb),
            })
        }
        _ => None,
    }
}

fn eval_field_mix_or_curve(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::MixFloat {
            factor,
            a,
            b,
            clamp_factor,
        } => {
            let mut t = eval_field(state, *factor, ectx).as_f32();
            if *clamp_factor {
                t = t.clamp(0.0, 1.0);
            }
            let va = eval_field(state, *a, ectx).as_f32();
            let vb = eval_field(state, *b, ectx).as_f32();
            Some(FieldVal::Float(va + (vb - va) * t))
        }
        GeoInstr::MixVector {
            factor,
            a,
            b,
            clamp_factor,
        } => {
            let vec = |r| eval_field(state, r, ectx).as_vec3();
            let op = openpbr_core::expr::VecTernaryOp::Mix {
                clamp_factor: *clamp_factor,
            };
            Some(FieldVal::Vec3(openpbr_core::math::eval_vector_ternary(
                op,
                vec(*a),
                vec(*b),
                vec(*factor),
            )))
        }
        GeoInstr::MixRotation {
            factor,
            a,
            b,
            clamp_factor,
        } => {
            let f = eval_field(state, *factor, ectx).as_f32();
            let t = if *clamp_factor { f.clamp(0.0, 1.0) } else { f };
            let qa = eval_field(state, *a, ectx).as_quat();
            let qb = eval_field(state, *b, ectx).as_quat();
            Some(FieldVal::Quat(qa.slerp(qb, t)))
        }
        GeoInstr::MixVec3 { .. } | GeoInstr::Gamma { .. } => {
            eval_color_mix_or_gamma(state, instr, ectx)
        }
        GeoInstr::ColorRamp { factor, ramp } => {
            let fac = eval_field(state, *factor, ectx).as_f32();
            let (stops, interp) = ramp_ir_to_openpbr(ramp);
            Some(FieldVal::Vec3(eval_color_ramp(fac, &stops, interp)))
        }
        GeoInstr::FloatCurve {
            factor,
            value,
            curve,
        } => {
            let fac = eval_field(state, *factor, ectx).as_f32();
            let val = eval_field(state, *value, ectx).as_f32();
            let result = if let Some(table) = curve.tables.first() {
                table.evaluate(fac, val)
            } else {
                let pts = curve.curves.first().map_or(&[][..], Vec::as_slice);
                eval_float_curve(fac, val, pts)
            };
            Some(FieldVal::Float(result))
        }
        _ => None,
    }
}

fn eval_field_vec_and_rot(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::VecMathVector { op, a, b, c, scale }
        | GeoInstr::VecMathValue { op, a, b, c, scale } => {
            let (vector, scalar) = eval_blender_vec_math(
                *op,
                eval_field(state, *a, ectx).as_vec3(),
                eval_field(state, *b, ectx).as_vec3(),
                eval_field(state, *c, ectx).as_vec3(),
                eval_field(state, *scale, ectx).as_f32(),
            );
            Some(if matches!(instr, GeoInstr::VecMathVector { .. }) {
                FieldVal::Vec3(vector)
            } else {
                FieldVal::Float(scalar)
            })
        }
        GeoInstr::CombineXyz { x, y, z, alpha } => {
            let rgb = Vec3::new(
                eval_field(state, *x, ectx).as_f32(),
                eval_field(state, *y, ectx).as_f32(),
                eval_field(state, *z, ectx).as_f32(),
            );
            Some(alpha.map_or(FieldVal::Vec3(rgb), |a| {
                FieldVal::Color(rgb.extend(eval_field(state, a, ectx).as_f32()))
            }))
        }
        GeoInstr::SeparateXyz { vec, component } => {
            let v = eval_field(state, *vec, ectx).as_color();
            let s = match component {
                0 => v.x,
                1 => v.y,
                2 => v.z,
                _ => v.w,
            };
            Some(FieldVal::Float(s))
        }
        GeoInstr::VectorRotate {
            mode,
            invert,
            vector,
            center,
            axis,
            angle,
            rotation,
        } => {
            let v = eval_field(state, *vector, ectx).as_vec3();
            let c = eval_field(state, *center, ectx).as_vec3();
            let ax = eval_field(state, *axis, ectx).as_vec3();
            let ang = eval_field(state, *angle, ectx).as_f32();
            let rot = eval_field(state, *rotation, ectx).as_vec3();
            Some(FieldVal::Vec3(vector_rotate(
                *mode, v, c, ax, ang, rot, *invert,
            )))
        }
        _ => eval_field_rotation_ops(state, instr, ectx),
    }
}

fn eval_field_rotation_ops(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    match instr {
        GeoInstr::AxesToRotation {
            primary_axis,
            secondary_axis,
            primary,
            secondary,
        } => Some(FieldVal::Quat(axes_to_rotation(
            *primary_axis,
            *secondary_axis,
            eval_field(state, *primary, ectx).as_vec3(),
            eval_field(state, *secondary, ectx).as_vec3(),
        ))),
        GeoInstr::AlignRotationToVector {
            axis,
            pivot,
            rotation,
            factor,
            vector,
        } => {
            let base = rotation.map_or(Quat::IDENTITY, |r| eval_field(state, r, ectx).as_quat());
            let fac = eval_field(state, *factor, ectx).as_f32();
            let vec = eval_field(state, *vector, ectx).as_vec3();
            Some(FieldVal::Quat(align_rotation_to_vector(
                *axis, *pivot, base, fac, vec,
            )))
        }
        GeoInstr::RotateVector { vector, rotation } => {
            let v = eval_field(state, *vector, ectx).as_vec3();
            let q = eval_field(state, *rotation, ectx).as_quat();
            Some(FieldVal::Vec3(q * v))
        }
        GeoInstr::RotateRotation {
            rotation_a,
            rotation_b,
            local_space,
        } => {
            let qa = eval_field(state, *rotation_a, ectx).as_quat();
            let qb = eval_field(state, *rotation_b, ectx).as_quat();
            Some(FieldVal::Quat(rotate_rotation(qa, qb, *local_space)))
        }
        GeoInstr::RotationToEuler { rotation } => {
            let q = eval_field(state, *rotation, ectx).as_quat();
            Some(FieldVal::Vec3(quat_to_euler_xyz(q)))
        }
        GeoInstr::EulerToRotation { euler } => {
            let e = eval_field(state, *euler, ectx).as_vec3();
            Some(FieldVal::Quat(euler_xyz_to_quat(e)))
        }
        GeoInstr::AxisAngleToRotation { axis, angle } => {
            let ax = eval_field(state, *axis, ectx).as_vec3().normalize_or_zero();
            let ang = eval_field(state, *angle, ectx).as_f32();
            let q = if ax.length_squared() > 0.0 {
                Quat::from_axis_angle(ax, ang)
            } else {
                Quat::IDENTITY
            };
            Some(FieldVal::Quat(q))
        }
        GeoInstr::InvertRotation { rotation } => {
            let q = eval_field(state, *rotation, ectx).as_quat();
            Some(FieldVal::Quat(q.conjugate()))
        }
        _ => None,
    }
}

fn eval_field_texture_or_switch(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match instr {
        GeoInstr::RandomValue {
            data_type,
            min,
            max,
            probability,
            id,
            seed,
        } => {
            let id_val = id.map_or_else(
                || ectx.geo.element_id(ectx.domain, ectx.idx),
                |ir| eval_field(state, ir, ectx).as_i32(),
            );
            let seed_val = eval_field(state, *seed, ectx).as_i32();
            match data_type {
                RandomDataType::Float => FieldVal::Float(random_value_float(
                    eval_field(state, *min, ectx).as_f32(),
                    eval_field(state, *max, ectx).as_f32(),
                    id_val,
                    seed_val,
                )),
                RandomDataType::Int => FieldVal::Int(random_value_int(
                    eval_field(state, *min, ectx).as_i32(),
                    eval_field(state, *max, ectx).as_i32(),
                    id_val,
                    seed_val,
                )),
                RandomDataType::Bool => FieldVal::Bool(random_value_bool(
                    eval_field(state, *probability, ectx).as_f32(),
                    id_val,
                    seed_val,
                )),
                RandomDataType::Vec3 => FieldVal::Vec3(random_value_vec3(
                    eval_field(state, *min, ectx).as_vec3(),
                    eval_field(state, *max, ectx).as_vec3(),
                    id_val,
                    seed_val,
                )),
            }
        }
        other => eval_field_wave_or_switch(state, other, ectx),
    }
}

fn eval_field_texture(
    state: &InterpState<'_>,
    kernel: TextureKernel,
    output: TextureOutput,
    vector: Option<GeoReg>,
    inputs: &[GeoReg],
    ectx: EvalContext<'_>,
) -> FieldVal {
    let pos = vector.map_or_else(
        || ectx.geo.points.domain_position(ectx.domain, ectx.idx),
        |vr| eval_field(state, vr, ectx).as_vec3(),
    );
    let values: Vec<Vec3> = kernel
        .sockets()
        .iter()
        .zip(inputs)
        .map(|(&(_, socket), &reg)| match socket {
            TextureSocket::Float(_) => Vec3::splat(eval_field(state, reg, ectx).as_f32()),
            TextureSocket::Vector(_) => eval_field(state, reg, ectx).as_vec3(),
        })
        .collect();
    let value = kernel.evaluate(pos, &values, output);
    if output.is_vector() {
        FieldVal::Vec3(value)
    } else {
        FieldVal::Float(value.x)
    }
}

/// A vector switch converts a color branch to a vector, which drops its alpha.
/// Blender's default value for an Index Switch of type `ty` (`CPPType::default_value`): zero,
/// false, black with zero alpha, or the identity rotation and matrix. A color stays RGB, like the
/// generated code, unless a branch carries alpha.
fn index_switch_default(
    state: &InterpState<'_>,
    branches: &[GeoReg],
    ty: crate::geo_lower::SwitchValueType,
    ectx: EvalContext<'_>,
) -> FieldVal {
    use crate::geo_lower::SwitchValueType as T;
    match ty {
        T::Int => FieldVal::Int(0),
        T::Bool => FieldVal::Bool(false),
        T::Color
            if branches
                .iter()
                .any(|&b| matches!(eval_field(state, b, ectx), FieldVal::Color(_))) =>
        {
            FieldVal::Color(Vec4::ZERO)
        }
        T::Vec3 | T::Color => FieldVal::Vec3(Vec3::ZERO),
        T::Quat => FieldVal::Quat(Quat::IDENTITY),
        T::Mat4 => FieldVal::Mat4(Mat4::IDENTITY),
        T::Float | T::Collection | T::Object => FieldVal::Float(0.0),
    }
}

fn without_vector_alpha(value: FieldVal, ty: crate::geo_lower::SwitchValueType) -> FieldVal {
    match value {
        FieldVal::Color(c) if ty == crate::geo_lower::SwitchValueType::Vec3 => {
            FieldVal::Vec3(c.truncate())
        }
        other => other,
    }
}

fn eval_field_wave_or_switch(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match instr {
        GeoInstr::ProceduralTexture {
            kernel,
            output,
            vector,
            inputs,
        } => eval_field_texture(state, *kernel, *output, *vector, inputs, ectx),
        GeoInstr::CheckerTexture3d { vector, scale } => {
            let pos = vector.map_or_else(
                || ectx.geo.points.domain_position(ectx.domain, ectx.idx),
                |vr| eval_field(state, vr, ectx).as_vec3(),
            );
            let sc = eval_field(state, *scale, ectx).as_f32();
            let c = (pos * sc).floor();
            let parity = ((c.x as i32) + (c.y as i32) + (c.z as i32)).rem_euclid(2);
            FieldVal::Float(if parity == 0 { 1.0 } else { 0.0 })
        }
        GeoInstr::GradientTexture3d { vector, kind } => {
            let p = vector.map_or_else(
                || ectx.geo.points.domain_position(ectx.domain, ectx.idx),
                |vr| eval_field(state, vr, ectx).as_vec3(),
            );
            let v = match kind {
                GradientKind::Linear => p.x.clamp(0.0, 1.0),
                GradientKind::Quadratic => p.x.clamp(0.0, 1.0).powi(2),
                GradientKind::Easing => {
                    let t = p.x.clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                }
                GradientKind::Diagonal => f32::midpoint(p.x, p.y).clamp(0.0, 1.0),
                GradientKind::Spherical => (1.0 - p.length()).max(0.0),
                GradientKind::QuadraticSphere => (1.0 - p.length()).max(0.0).powi(2),
                GradientKind::Radial => p.y.atan2(p.x) / TAU + 0.5,
            };
            FieldVal::Float(v)
        }
        GeoInstr::SwitchValue {
            cond,
            if_false,
            if_true,
            ty,
        } => {
            let picked = if eval_field(state, *cond, ectx).as_bool() {
                eval_field(state, *if_true, ectx)
            } else {
                eval_field(state, *if_false, ectx)
            };
            without_vector_alpha(picked, *ty)
        }
        GeoInstr::IndexSwitchValue {
            index,
            branches,
            ty,
        } => {
            let idx = eval_field(state, *index, ectx).as_i32();
            match usize::try_from(idx).ok().and_then(|i| branches.get(i)) {
                Some(&b) => without_vector_alpha(eval_field(state, b, ectx), *ty),
                // Blender fills an out-of-range index with the type's default value.
                None => index_switch_default(state, branches, *ty, ectx),
            }
        }
        _ => eval_field_matrices_and_utils(state, instr, ectx),
    }
}

fn eval_field_matrices_and_utils(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match instr {
        GeoInstr::CombineMatrix(elems) => {
            let mut vals = [0.0_f32; 16];
            for (dst, &reg) in vals.iter_mut().zip(elems) {
                *dst = eval_field(state, reg, ectx).as_f32();
            }
            FieldVal::Mat4(combine_matrix(vals))
        }
        GeoInstr::SeparateMatrix { matrix, col, row } => FieldVal::Float(separate_matrix_element(
            eval_field(state, *matrix, ectx).as_mat4(),
            usize::from(*col),
            usize::from(*row),
        )),
        GeoInstr::CombineTransform {
            translation,
            rotation,
            scale,
        } => FieldVal::Mat4(combine_transform(
            eval_field(state, *translation, ectx).as_vec3(),
            eval_field(state, *rotation, ectx).as_quat(),
            eval_field(state, *scale, ectx).as_vec3(),
        )),
        GeoInstr::SeparateTransform { transform, output } => {
            let (t, r, s) = separate_transform(eval_field(state, *transform, ectx).as_mat4());
            match output {
                SeparateTransformOut::Translation => FieldVal::Vec3(t),
                SeparateTransformOut::Rotation => FieldVal::Quat(r),
                SeparateTransformOut::Scale => FieldVal::Vec3(s),
            }
        }
        GeoInstr::MatrixMultiply { a, b } => FieldVal::Mat4(matrix_multiply(
            eval_field(state, *a, ectx).as_mat4(),
            eval_field(state, *b, ectx).as_mat4(),
        )),
        GeoInstr::InvertMatrix {
            matrix,
            want_invertible,
        } => {
            let (inv, ok) = invert_matrix(eval_field(state, *matrix, ectx).as_mat4());
            if *want_invertible {
                FieldVal::Bool(ok)
            } else {
                FieldVal::Mat4(inv)
            }
        }
        GeoInstr::TransposeMatrix(matrix) => {
            FieldVal::Mat4(transpose_matrix(eval_field(state, *matrix, ectx).as_mat4()))
        }
        GeoInstr::MatrixDeterminant(matrix) => FieldVal::Float(matrix_determinant(
            eval_field(state, *matrix, ectx).as_mat4(),
        )),
        GeoInstr::MatrixSvd { matrix, output } => {
            let (u, s, v) = matrix_svd(eval_field(state, *matrix, ectx).as_mat4());
            match output {
                MatrixSvdOut::U => FieldVal::Mat4(u),
                MatrixSvdOut::S => FieldVal::Vec3(s),
                MatrixSvdOut::V => FieldVal::Mat4(v),
            }
        }
        GeoInstr::TransformPoint { vector, transform } => FieldVal::Vec3(transform_point(
            eval_field(state, *vector, ectx).as_vec3(),
            eval_field(state, *transform, ectx).as_mat4(),
        )),
        GeoInstr::TransformDirection {
            direction,
            transform,
        } => FieldVal::Vec3(transform_direction(
            eval_field(state, *direction, ectx).as_vec3(),
            eval_field(state, *transform, ectx).as_mat4(),
        )),
        GeoInstr::ProjectPoint { vector, transform } => FieldVal::Vec3(project_point(
            eval_field(state, *vector, ectx).as_vec3(),
            eval_field(state, *transform, ectx).as_mat4(),
        )),
        _ => eval_field_rotation_conversions(state, instr, ectx),
    }
}

fn eval_field_rotation_conversions(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match instr {
        GeoInstr::AlignEulerToVector {
            rotation,
            factor,
            vector,
            axis,
            pivot,
        } => FieldVal::Vec3(align_euler_to_vector(
            eval_field(state, *rotation, ectx).as_vec3(),
            eval_field(state, *factor, ectx).as_f32(),
            eval_field(state, *vector, ectx).as_vec3(),
            *axis,
            *pivot,
        )),
        GeoInstr::RotateEuler {
            rotation,
            rotate_by,
            axis,
            angle,
            is_axis_angle,
            is_local,
        } => FieldVal::Vec3(rotate_euler(
            eval_field(state, *rotation, ectx).as_vec3(),
            eval_field(state, *rotate_by, ectx).as_vec3(),
            eval_field(state, *axis, ectx).as_vec3(),
            eval_field(state, *angle, ectx).as_f32(),
            *is_axis_angle,
            *is_local,
        )),
        GeoInstr::QuaternionToRotation { w, x, y, z } => FieldVal::Quat(quaternion_to_rotation(
            eval_field(state, *w, ectx).as_f32(),
            eval_field(state, *x, ectx).as_f32(),
            eval_field(state, *y, ectx).as_f32(),
            eval_field(state, *z, ectx).as_f32(),
        )),
        GeoInstr::RotationToQuaternion { rotation, comp } => FieldVal::Float(
            rotation_to_quaternion_elem(eval_field(state, *rotation, ectx).as_quat(), *comp),
        ),
        GeoInstr::RotationToAxisAngle {
            rotation,
            want_angle,
        } => {
            let (axis, angle) =
                rotation_to_axis_angle(eval_field(state, *rotation, ectx).as_quat());
            if *want_angle {
                FieldVal::Float(angle)
            } else {
                FieldVal::Vec3(axis)
            }
        }
        _ => eval_field_hash_and_color_utils(state, instr, ectx),
    }
}

fn eval_field_hash_and_color_utils(
    state: &InterpState<'_>,
    instr: &GeoInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match instr {
        GeoInstr::HashValue {
            data_type,
            value,
            alpha,
            string_val,
            seed,
        } => {
            let s = eval_field(state, *seed, ectx).as_i32();
            let h = match data_type {
                HashDataType::Int => hash_value_int(eval_field(state, *value, ectx).as_i32(), s),
                HashDataType::Float => {
                    hash_value_float(eval_field(state, *value, ectx).as_f32(), s)
                }
                HashDataType::Vector => {
                    hash_value_vec3(eval_field(state, *value, ectx).as_vec3(), s)
                }
                HashDataType::Color => {
                    let c = eval_field(state, *value, ectx).as_vec3();
                    let a = alpha.map_or(1.0, |r| eval_field(state, r, ectx).as_f32());
                    hash_value_color([c.x, c.y, c.z, a], s)
                }
                HashDataType::Rotation => {
                    hash_value_quat(eval_field(state, *value, ectx).as_quat(), s)
                }
                HashDataType::Matrix => {
                    hash_value_mat4(eval_field(state, *value, ectx).as_mat4(), s)
                }
                HashDataType::String => hash_value_string(string_val.as_deref().unwrap_or(""), s),
            };
            FieldVal::Int(h)
        }
        GeoInstr::Blackbody { temperature } => {
            let rgba = blackbody_temperature_to_rgb(eval_field(state, *temperature, ectx).as_f32());
            FieldVal::Vec3(Vec3::new(rgba[0], rgba[1], rgba[2]))
        }
        GeoInstr::RadialTiling {
            vector,
            sides,
            roundness,
            normalize,
            output,
        } => {
            let (sc, id, w, rot) = radial_tiling(
                eval_field(state, *vector, ectx).as_vec3(),
                eval_field(state, *sides, ectx).as_f32(),
                eval_field(state, *roundness, ectx).as_f32(),
                *normalize,
            );
            match output {
                RadialTilingOut::SegmentCoordinates => FieldVal::Vec3(sc),
                RadialTilingOut::SegmentId => FieldVal::Float(id),
                RadialTilingOut::SegmentWidth => FieldVal::Float(w),
                RadialTilingOut::SegmentRotation => FieldVal::Float(rot),
            }
        }
        _ => FieldVal::Float(0.0),
    }
}

fn ramp_ir_to_openpbr(ramp: &ColorRampIr) -> (Vec<ColorRampStop>, RampInterp) {
    let interp = match ramp.interpolation.as_str() {
        "CONSTANT" => RampInterp::Constant,
        "EASE" | "B_SPLINE" | "CARDINAL" => RampInterp::Ease,
        _ => RampInterp::Linear,
    };
    let stops = ramp
        .stops
        .iter()
        .map(|s| ColorRampStop {
            position: s.position,
            color: [s.color[0], s.color[1], s.color[2]],
            alpha: s.color[3],
        })
        .collect();
    (stops, interp)
}
