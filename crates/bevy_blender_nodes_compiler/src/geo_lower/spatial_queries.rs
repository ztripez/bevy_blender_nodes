//! Lowering, CPU interpretation, and Rust SSA codegen for spatial and surface-query
//! Geometry Nodes (`Proximity`, `Sample Nearest Surface`, `Raycast`, `Sample UV Surface`).

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue, TreeScope,
    eval_geo_socket_in, eval_geo_socket_optional, has_incoming_link, node_prop_str, sockets,
};
use crate::{
    codegen::rust_ssa::{RustValKind, call_field_as},
    interpreter::{EvalContext, FieldVal, InterpState, eval_field},
};
use bevy_blender_nodes_core::{BaryMix, GeoData, ProximityOutput, ProximityTarget, RaycastInterp};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Mat4, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Selected output socket of [`SpatialQueryInstr::Raycast`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaycastOutKind {
    /// `Is Hit` boolean output.
    IsHit,
    /// `Hit Position` vector output.
    HitPosition,
    /// `Hit Normal` vector output.
    HitNormal,
    /// `Hit Distance` scalar output.
    HitDistance,
    /// `Attribute` interpolated or nearest output.
    Attribute,
}

/// Spatial / surface-sampling field instructions lowered outside the monolithic [`GeoInstr`] enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpatialQueryInstr {
    /// `GeometryNodeProximity`.
    Proximity {
        /// Target geometry register (`Target`).
        target: GeoReg,
        /// Target element domain (`POINTS`, `EDGES`, `FACES`).
        target_element: ProximityTarget,
        /// Selected output socket (`Position`, `Distance`, `Is Valid`).
        output: ProximityOutput,
        /// Optional `Group ID` field evaluated on `target`.
        group_id: Option<GeoReg>,
        /// Optional query position field (`Source Position`; defaults to `Position`).
        sample_position: Option<GeoReg>,
        /// Optional query group ID field (`Sample Group ID`; defaults to `0`).
        sample_group_id: Option<GeoReg>,
        /// Cache key distinguishing target/group setups within an evaluation.
        cache_key: u64,
    },
    /// `GeometryNodeSampleNearestSurface`.
    SampleNearestSurface {
        /// Target mesh register (`Mesh`).
        mesh: GeoReg,
        /// Field evaluated on `mesh` (`Some` for `Value`, `None` for `Is Valid`).
        value: Option<GeoReg>,
        /// Storage / output type for `Value`.
        ty: AttrStorageType,
        /// Optional `Group ID` field evaluated on `mesh` faces.
        group_id: Option<GeoReg>,
        /// Optional query position field (`Sample Position`; defaults to `Position`).
        sample_position: Option<GeoReg>,
        /// Optional query group ID field (`Sample Group ID`; defaults to `0`).
        sample_group_id: Option<GeoReg>,
        /// Cache key distinguishing target/group setups within an evaluation.
        cache_key: u64,
    },
    /// `GeometryNodeRaycast`.
    Raycast {
        /// Target mesh register (`Target Geometry`).
        target: GeoReg,
        /// Field evaluated on `target` corners (`Some` when `output == Attribute`).
        attribute: Option<GeoReg>,
        /// Storage / output type for `Attribute`.
        ty: AttrStorageType,
        /// Attribute interpolation mode (`INTERPOLATED` vs `NEAREST`).
        interp: RaycastInterp,
        /// Optional ray origin field (`Source Position`; defaults to `Position`).
        source_position: Option<GeoReg>,
        /// Ray direction vector field.
        ray_direction: GeoReg,
        /// Ray length float field.
        ray_length: GeoReg,
        /// Selected output socket.
        output: RaycastOutKind,
        /// Cache key distinguishing target BVHs within an evaluation.
        cache_key: u64,
    },
    /// `GeometryNodeSampleUVSurface`.
    SampleUvSurface {
        /// Target mesh register (`Mesh`).
        mesh: GeoReg,
        /// Field evaluated on `mesh` corners (`Some` for `Value`, `None` for `Is Valid`).
        value: Option<GeoReg>,
        /// Storage / output type for `Value`.
        ty: AttrStorageType,
        /// UV map vector field evaluated on `mesh` corners (`Source UV Map`).
        source_uv: GeoReg,
        /// Query UV vector field (`Sample UV`).
        sample_uv: GeoReg,
        /// Cache key distinguishing UV samplers within an evaluation.
        cache_key: u64,
    },
}

impl SpatialQueryInstr {
    /// Returns all direct SSA operand registers read by this instruction.
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs = Vec::new();
        match self {
            Self::Proximity {
                target,
                group_id,
                sample_position,
                sample_group_id,
                ..
            } => {
                regs.push(*target);
                regs.extend(group_id);
                regs.extend(sample_position);
                regs.extend(sample_group_id);
            }
            Self::SampleNearestSurface {
                mesh,
                value,
                group_id,
                sample_position,
                sample_group_id,
                ..
            } => {
                regs.push(*mesh);
                regs.extend(value);
                regs.extend(group_id);
                regs.extend(sample_position);
                regs.extend(sample_group_id);
            }
            Self::Raycast {
                target,
                attribute,
                source_position,
                ray_direction,
                ray_length,
                ..
            } => {
                regs.push(*target);
                regs.extend(attribute);
                regs.extend(source_position);
                regs.push(*ray_direction);
                regs.push(*ray_length);
            }
            Self::SampleUvSurface {
                mesh,
                value,
                source_uv,
                sample_uv,
                ..
            } => {
                regs.push(*mesh);
                regs.extend(value);
                regs.push(*source_uv);
                regs.push(*sample_uv);
            }
        }
        regs
    }

    pub(crate) fn val_kind(&self) -> RustValKind {
        match self {
            Self::Proximity { output, .. } => match output {
                ProximityOutput::Position => RustValKind::Vec3,
                ProximityOutput::Distance => RustValKind::Float,
                ProximityOutput::IsValid => RustValKind::Bool,
            },
            Self::SampleNearestSurface { value: None, .. }
            | Self::SampleUvSurface { value: None, .. } => RustValKind::Bool,
            Self::SampleNearestSurface {
                value: Some(_), ty, ..
            }
            | Self::SampleUvSurface {
                value: Some(_), ty, ..
            } => rust_kind_for_storage(*ty),
            Self::Raycast { output, ty, .. } => match output {
                RaycastOutKind::IsHit => RustValKind::Bool,
                RaycastOutKind::HitPosition | RaycastOutKind::HitNormal => RustValKind::Vec3,
                RaycastOutKind::HitDistance => RustValKind::Float,
                RaycastOutKind::Attribute => rust_kind_for_storage(*ty),
            },
        }
    }
}

const fn rust_kind_for_storage(ty: AttrStorageType) -> RustValKind {
    match ty {
        AttrStorageType::Float => RustValKind::Float,
        AttrStorageType::Int => RustValKind::Int,
        AttrStorageType::Bool => RustValKind::Bool,
        AttrStorageType::Vec3 => RustValKind::Vec3,
        AttrStorageType::Color => RustValKind::Color,
        AttrStorageType::Quat => RustValKind::Quat,
        AttrStorageType::Mat4 => RustValKind::Mat4,
    }
}

/// Attempts to lower a spatial-query node output into [`GeoInstr::SpatialQuery`].
pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeProximity" => Some(lower_proximity(node, out_name, scope, ctx, depth)),
        "GeometryNodeSampleNearestSurface" => Some(lower_sample_nearest_surface(
            node, out_name, scope, ctx, depth,
        )),
        "GeometryNodeRaycast" => Some(lower_raycast(node, out_name, scope, ctx, depth)),
        "GeometryNodeSampleUVSurface" => {
            Some(lower_sample_uv_surface(node, out_name, scope, ctx, depth))
        }
        _ => None,
    }
}

fn optional_socket_any(
    node: &GraphNodeIr,
    names: &[&str],
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    names
        .iter()
        .find_map(|name| eval_geo_socket_optional(node, name, scope, ctx, depth))
}

fn optional_non_zero_int(
    node: &GraphNodeIr,
    name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = sockets::input(node, name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        return Some(super::eval_geo_socket(node, sock, scope, ctx, depth));
    }
    let val = sock.default_value.as_ref().map_or(0, SocketValue::as_i32);
    (val != 0).then(|| ctx.prog.push(GeoInstr::ConstInt(val)))
}

fn node_cache_key(node: &GraphNodeIr, scope: &mut TreeScope<'_>, ctx: &GeoLowerCtx<'_>) -> u64 {
    if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        return u64::from(existing.0) + 1;
    }
    let key = (ctx.prog.instructions.len() as u64) + 1;
    scope
        .node_primary_geo
        .insert(node.name.clone(), GeoReg(key as u32));
    key
}

fn lower_proximity(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let target = eval_geo_socket_in(node, "Target", 0, scope, ctx, depth + 1);
    let target_element = match node_prop_str(node, "target_element", "FACES") {
        "POINTS" => ProximityTarget::Points,
        "EDGES" => ProximityTarget::Edges,
        _ => ProximityTarget::Faces,
    };
    let output = match out_name {
        "Distance" => ProximityOutput::Distance,
        "Is Valid" => ProximityOutput::IsValid,
        _ => ProximityOutput::Position,
    };
    let group_id = optional_non_zero_int(node, "Group ID", scope, ctx, depth + 1);
    let sample_position = optional_socket_any(
        node,
        &["Source Position", "Sample Position"],
        scope,
        ctx,
        depth + 1,
    );
    let sample_group_id = optional_non_zero_int(node, "Sample Group ID", scope, ctx, depth + 1);
    let cache_key = node_cache_key(node, scope, ctx);
    ctx.prog
        .push(GeoInstr::SpatialQuery(SpatialQueryInstr::Proximity {
            target,
            target_element,
            output,
            group_id,
            sample_position,
            sample_group_id,
            cache_key,
        }))
}

fn lower_sample_nearest_surface(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
    let ty = super::parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
    let value = (out_name != "Is Valid")
        .then(|| eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1));
    let group_id = optional_non_zero_int(node, "Group ID", scope, ctx, depth + 1);
    let sample_position = eval_geo_socket_optional(node, "Sample Position", scope, ctx, depth + 1);
    let sample_group_id = optional_non_zero_int(node, "Sample Group ID", scope, ctx, depth + 1);
    let cache_key = node_cache_key(node, scope, ctx);
    ctx.prog.push(GeoInstr::SpatialQuery(
        SpatialQueryInstr::SampleNearestSurface {
            mesh,
            value,
            ty,
            group_id,
            sample_position,
            sample_group_id,
            cache_key,
        },
    ))
}

fn lower_raycast(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let target = eval_geo_socket_in(node, "Target Geometry", 0, scope, ctx, depth + 1);
    let ty = super::parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
    let output = match out_name {
        "Is Hit" => RaycastOutKind::IsHit,
        "Hit Position" => RaycastOutKind::HitPosition,
        "Hit Normal" => RaycastOutKind::HitNormal,
        "Hit Distance" => RaycastOutKind::HitDistance,
        _ => RaycastOutKind::Attribute,
    };
    let attribute = (output == RaycastOutKind::Attribute)
        .then(|| eval_geo_socket_in(node, "Attribute", 1, scope, ctx, depth + 1));
    let interp_str = sockets::input(node, "Interpolation")
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .unwrap_or_else(|| node_prop_str(node, "mapping", "INTERPOLATED"));
    let interp = if interp_str.eq_ignore_ascii_case("NEAREST") {
        RaycastInterp::Nearest
    } else {
        RaycastInterp::Interpolated
    };
    let source_position = eval_geo_socket_optional(node, "Source Position", scope, ctx, depth + 1);
    let ray_direction = eval_geo_socket_in(node, "Ray Direction", 4, scope, ctx, depth + 1);
    let ray_length = eval_geo_socket_in(node, "Ray Length", 5, scope, ctx, depth + 1);
    let cache_key = node_cache_key(node, scope, ctx);
    ctx.prog
        .push(GeoInstr::SpatialQuery(SpatialQueryInstr::Raycast {
            target,
            attribute,
            ty,
            interp,
            source_position,
            ray_direction,
            ray_length,
            output,
            cache_key,
        }))
}

fn lower_sample_uv_surface(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
    let ty = super::parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
    let value = (out_name != "Is Valid")
        .then(|| eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1));
    let source_uv = eval_geo_socket_in(node, "Source UV Map", 2, scope, ctx, depth + 1);
    let sample_uv = eval_geo_socket_in(node, "Sample UV", 3, scope, ctx, depth + 1);
    let cache_key = node_cache_key(node, scope, ctx);
    ctx.prog
        .push(GeoInstr::SpatialQuery(SpatialQueryInstr::SampleUvSurface {
            mesh,
            value,
            ty,
            source_uv,
            sample_uv,
            cache_key,
        }))
}

/// Evaluates a [`SpatialQueryInstr`] inside the CPU interpreter.
pub(crate) fn eval_spatial_query(
    state: &InterpState<'_>,
    op: &SpatialQueryInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    match op {
        SpatialQueryInstr::Proximity {
            target,
            target_element,
            output,
            group_id,
            sample_position,
            sample_group_id,
            cache_key,
        } => eval_proximity(
            state,
            *target,
            *target_element,
            *output,
            *group_id,
            *sample_position,
            *sample_group_id,
            *cache_key,
            ectx,
        ),
        SpatialQueryInstr::SampleNearestSurface {
            mesh,
            value,
            ty,
            group_id,
            sample_position,
            sample_group_id,
            cache_key,
        } => eval_sample_nearest_surface(
            state,
            *mesh,
            *value,
            *ty,
            *group_id,
            *sample_position,
            *sample_group_id,
            *cache_key,
            ectx,
        ),
        SpatialQueryInstr::Raycast {
            target,
            attribute,
            ty,
            interp,
            source_position,
            ray_direction,
            ray_length,
            output,
            cache_key,
        } => eval_raycast(
            state,
            *target,
            *attribute,
            *ty,
            *interp,
            *source_position,
            *ray_direction,
            *ray_length,
            *output,
            *cache_key,
            ectx,
        ),
        SpatialQueryInstr::SampleUvSurface { .. } => eval_sample_uv_surface(state, op, ectx),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_proximity(
    state: &InterpState<'_>,
    target: GeoReg,
    target_element: ProximityTarget,
    output: ProximityOutput,
    group_id: Option<GeoReg>,
    sample_position: Option<GeoReg>,
    sample_group_id: Option<GeoReg>,
    cache_key: u64,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let Some(tgeo) = state.geo_cache.get(&target) else {
        return match output {
            ProximityOutput::Position => FieldVal::Vec3(Vec3::ZERO),
            ProximityOutput::Distance => FieldVal::Float(0.0),
            ProximityOutput::IsValid => FieldVal::Bool(false),
        };
    };
    let qpos = sample_position.map_or_else(
        || ectx.geo.domain_position(ectx.domain, ectx.idx),
        |sp| eval_field(state, sp, ectx).as_vec3(),
    );
    let sgrp = sample_group_id.map_or(0, |sg| eval_field(state, sg, ectx).as_i32());
    let res = tgeo.proximity(
        target_element,
        cache_key,
        qpos,
        sgrp,
        group_id.is_some(),
        |g, dom, k| {
            group_id.map_or(0, |gid| {
                eval_field(state, gid, EvalContext::on(g, dom, k)).as_i32()
            })
        },
    );
    match output {
        ProximityOutput::Position => FieldVal::Vec3(res.position),
        ProximityOutput::Distance => FieldVal::Float(res.distance),
        ProximityOutput::IsValid => FieldVal::Bool(res.is_valid),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_sample_nearest_surface(
    state: &InterpState<'_>,
    mesh: GeoReg,
    value: Option<GeoReg>,
    ty: AttrStorageType,
    group_id: Option<GeoReg>,
    sample_position: Option<GeoReg>,
    sample_group_id: Option<GeoReg>,
    cache_key: u64,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let Some(tgeo) = state.geo_cache.get(&mesh) else {
        return default_field_val(value.map(|_| ty));
    };
    let qpos = sample_position.map_or_else(
        || ectx.geo.domain_position(ectx.domain, ectx.idx),
        |sp| eval_field(state, sp, ectx).as_vec3(),
    );
    let sgrp = sample_group_id.map_or(0, |sg| eval_field(state, sg, ectx).as_i32());
    let Some(([c0, c1, c2], bary)) =
        tgeo.sample_nearest_surface_tri(cache_key, qpos, sgrp, group_id.is_some(), |g, dom, k| {
            group_id.map_or(0, |gid| {
                eval_field(state, gid, EvalContext::on(g, dom, k)).as_i32()
            })
        })
    else {
        return default_field_val(value.map(|_| ty));
    };
    let Some(val_reg) = value else {
        return FieldVal::Bool(true);
    };
    eval_bary_sampled_field(state, tgeo, val_reg, ty, [c0, c1, c2], bary)
}

#[allow(clippy::too_many_arguments)]
fn eval_raycast(
    state: &InterpState<'_>,
    target: GeoReg,
    attribute: Option<GeoReg>,
    ty: AttrStorageType,
    interp: RaycastInterp,
    source_position: Option<GeoReg>,
    ray_direction: GeoReg,
    ray_length: GeoReg,
    output: RaycastOutKind,
    cache_key: u64,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let Some(tgeo) = state.geo_cache.get(&target) else {
        return raycast_default(output, ty);
    };
    let origin = source_position.map_or_else(
        || ectx.geo.domain_position(ectx.domain, ectx.idx),
        |sp| eval_field(state, sp, ectx).as_vec3(),
    );
    let dir = eval_field(state, ray_direction, ectx).as_vec3();
    let len = eval_field(state, ray_length, ectx).as_f32();
    let hit = tgeo.raycast_surface(cache_key, origin, dir, len);
    match output {
        RaycastOutKind::IsHit => FieldVal::Bool(hit.is_hit),
        RaycastOutKind::HitPosition => FieldVal::Vec3(hit.position),
        RaycastOutKind::HitNormal => FieldVal::Vec3(hit.normal),
        RaycastOutKind::HitDistance => FieldVal::Float(hit.distance),
        RaycastOutKind::Attribute => {
            if !hit.is_hit {
                return default_field_val(Some(ty));
            }
            let Some(attr_reg) = attribute else {
                return default_field_val(Some(ty));
            };
            match interp {
                RaycastInterp::Interpolated => {
                    eval_bary_sampled_field(state, tgeo, attr_reg, ty, hit.tri_corners, hit.bary)
                }
                RaycastInterp::Nearest => {
                    let v = eval_field(
                        state,
                        attr_reg,
                        EvalContext::on(tgeo, AttrDomainIr::Corner, hit.nearest_corner),
                    );
                    coerce_field_val(v, ty)
                }
            }
        }
    }
}

fn eval_sample_uv_surface(
    state: &InterpState<'_>,
    op: &SpatialQueryInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let SpatialQueryInstr::SampleUvSurface {
        mesh,
        value,
        ty,
        source_uv,
        sample_uv,
        cache_key,
    } = *op
    else {
        return FieldVal::Float(0.0);
    };
    let Some(tgeo) = state.geo_cache.get(&mesh) else {
        return default_field_val(value.map(|_| ty));
    };
    let suv3 = eval_field(state, sample_uv, ectx).as_vec3();
    let suv = Vec2::new(suv3.x, suv3.y);
    let Some(([c0, c1, c2], bary)) = tgeo.sample_uv_surface_tri(cache_key, suv, |c| {
        let uv3 = eval_field(
            state,
            source_uv,
            EvalContext::on(tgeo, AttrDomainIr::Corner, c),
        )
        .as_vec3();
        Vec2::new(uv3.x, uv3.y)
    }) else {
        return default_field_val(value.map(|_| ty));
    };
    let Some(val_reg) = value else {
        return FieldVal::Bool(true);
    };
    eval_bary_sampled_field(state, tgeo, val_reg, ty, [c0, c1, c2], bary)
}

fn raycast_default(output: RaycastOutKind, ty: AttrStorageType) -> FieldVal {
    match output {
        RaycastOutKind::IsHit => FieldVal::Bool(false),
        RaycastOutKind::HitPosition | RaycastOutKind::HitNormal => FieldVal::Vec3(Vec3::ZERO),
        RaycastOutKind::HitDistance => FieldVal::Float(0.0),
        RaycastOutKind::Attribute => default_field_val(Some(ty)),
    }
}

fn coerce_field_val(v: FieldVal, ty: AttrStorageType) -> FieldVal {
    match ty {
        AttrStorageType::Float => FieldVal::Float(v.as_f32()),
        AttrStorageType::Int => FieldVal::Int(v.as_i32()),
        AttrStorageType::Bool => FieldVal::Bool(v.as_bool()),
        AttrStorageType::Vec3 => FieldVal::Vec3(v.as_vec3()),
        AttrStorageType::Color => FieldVal::Color(v.as_color()),
        AttrStorageType::Quat => FieldVal::Quat(v.as_quat()),
        AttrStorageType::Mat4 => FieldVal::Mat4(v.as_mat4()),
    }
}

pub(crate) fn default_field_val(ty: Option<AttrStorageType>) -> FieldVal {
    match ty {
        None | Some(AttrStorageType::Bool) => FieldVal::Bool(false),
        Some(AttrStorageType::Float) => FieldVal::Float(0.0),
        Some(AttrStorageType::Int) => FieldVal::Int(0),
        Some(AttrStorageType::Vec3) => FieldVal::Vec3(Vec3::ZERO),
        Some(AttrStorageType::Color) => FieldVal::Color(bevy_math::Vec4::ZERO),
        Some(AttrStorageType::Quat) => FieldVal::Quat(Quat::IDENTITY),
        Some(AttrStorageType::Mat4) => FieldVal::Mat4(Mat4::IDENTITY),
    }
}

pub(crate) fn eval_bary_sampled_field(
    state: &InterpState<'_>,
    tgeo: &GeoData,
    val_reg: GeoReg,
    ty: AttrStorageType,
    [c0, c1, c2]: [usize; 3],
    bary: Vec3,
) -> FieldVal {
    let sample = |c| {
        eval_field(
            state,
            val_reg,
            EvalContext::on(tgeo, AttrDomainIr::Corner, c),
        )
    };
    let (v0, v1, v2) = (sample(c0), sample(c1), sample(c2));
    match ty {
        AttrStorageType::Float => {
            FieldVal::Float(f32::mix3(bary, v0.as_f32(), v1.as_f32(), v2.as_f32()))
        }
        AttrStorageType::Int => {
            FieldVal::Int(i32::mix3(bary, v0.as_i32(), v1.as_i32(), v2.as_i32()))
        }
        AttrStorageType::Bool => {
            FieldVal::Bool(bool::mix3(bary, v0.as_bool(), v1.as_bool(), v2.as_bool()))
        }
        AttrStorageType::Vec3 => {
            FieldVal::Vec3(Vec3::mix3(bary, v0.as_vec3(), v1.as_vec3(), v2.as_vec3()))
        }
        AttrStorageType::Color => FieldVal::Color(bevy_math::Vec4::mix3(
            bary,
            v0.as_color(),
            v1.as_color(),
            v2.as_color(),
        )),
        AttrStorageType::Quat => {
            FieldVal::Quat(Quat::mix3(bary, v0.as_quat(), v1.as_quat(), v2.as_quat()))
        }
        AttrStorageType::Mat4 => {
            FieldVal::Mat4(Mat4::mix3(bary, v0.as_mat4(), v1.as_mat4(), v2.as_mat4()))
        }
    }
}

/// Emits a pure-Rust field expression for [`SpatialQueryInstr`].
pub(crate) fn emit_spatial_query_body(kinds: &[RustValKind], op: &SpatialQueryInstr) -> String {
    match op {
        SpatialQueryInstr::Proximity {
            target,
            target_element,
            output,
            group_id,
            sample_position,
            sample_group_id,
            cache_key,
        } => {
            let q = sample_position.map_or_else(
                || "g.domain_position(dom, i)".to_string(),
                |sp| call_field_as(sp, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            let sgrp = sample_group_id.map_or_else(
                || "0_i32".to_string(),
                |sg| call_field_as(sg, kinds, RustValKind::Int, "g", "dom", "i"),
            );
            let (has_gid, gid_fn) = emit_group_id_closure(*group_id, kinds);
            let field = match output {
                ProximityOutput::Position => "position",
                ProximityOutput::Distance => "distance",
                ProximityOutput::IsValid => "is_valid",
            };
            format!(
                "reg_{}.proximity(ProximityTarget::{target_element:?}, {cache_key}_u64, {q}, {sgrp}, {has_gid}, {gid_fn}).{field}",
                target.0
            )
        }
        SpatialQueryInstr::SampleNearestSurface {
            mesh,
            value,
            ty,
            group_id,
            sample_position,
            sample_group_id,
            cache_key,
        } => {
            let q = sample_position.map_or_else(
                || "g.domain_position(dom, i)".to_string(),
                |sp| call_field_as(sp, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            let sgrp = sample_group_id.map_or_else(
                || "0_i32".to_string(),
                |sg| call_field_as(sg, kinds, RustValKind::Int, "g", "dom", "i"),
            );
            let (has_gid, gid_fn) = emit_group_id_closure(*group_id, kinds);
            let Some(val_reg) = value else {
                return format!(
                    "reg_{}.sample_nearest_surface_valid({cache_key}_u64, {q}, {sgrp}, {has_gid}, {gid_fn})",
                    mesh.0
                );
            };
            let target_k = rust_kind_for_storage(*ty);
            let val_ty = target_k.rust_type_str();
            let val_body = call_field_as(
                *val_reg,
                kinds,
                target_k,
                &format!("&reg_{}", mesh.0),
                "AttrDomainIr::Corner",
                "_c",
            );
            format!(
                "reg_{}.sample_nearest_surface::<{val_ty}>({cache_key}_u64, {q}, {sgrp}, {has_gid}, {gid_fn}, |_c: usize| {val_body})",
                mesh.0
            )
        }
        SpatialQueryInstr::Raycast { .. } => emit_raycast_body(kinds, op),
        SpatialQueryInstr::SampleUvSurface { .. } => emit_sample_uv_body(kinds, op),
    }
}

fn emit_group_id_closure(
    group_id: Option<GeoReg>,
    kinds: &[RustValKind],
) -> (&'static str, String) {
    group_id.map_or_else(
        || {
            (
                "false",
                "|_g: &FieldCtx<'_>, _d: AttrDomainIr, _k: usize| 0_i32".to_string(),
            )
        },
        |gid| {
            let body = call_field_as(gid, kinds, RustValKind::Int, "_g", "_d", "_k");
            (
                "true",
                format!("|_g: &FieldCtx<'_>, _d: AttrDomainIr, _k: usize| {body}"),
            )
        },
    )
}

fn emit_raycast_body(kinds: &[RustValKind], op: &SpatialQueryInstr) -> String {
    let SpatialQueryInstr::Raycast {
        target,
        attribute,
        ty,
        interp,
        source_position,
        ray_direction,
        ray_length,
        output,
        cache_key,
    } = op
    else {
        return String::new();
    };
    let orig = source_position.map_or_else(
        || "g.domain_position(dom, i)".to_string(),
        |sp| call_field_as(sp, kinds, RustValKind::Vec3, "g", "dom", "i"),
    );
    let dir = call_field_as(*ray_direction, kinds, RustValKind::Vec3, "g", "dom", "i");
    let len = call_field_as(*ray_length, kinds, RustValKind::Float, "g", "dom", "i");
    if *output == RaycastOutKind::Attribute {
        let target_k = rust_kind_for_storage(*ty);
        let val_ty = target_k.rust_type_str();
        let Some(attr_reg) = attribute else {
            return target_k.default_expr_str().to_string();
        };
        let val_body = call_field_as(
            *attr_reg,
            kinds,
            target_k,
            &format!("&reg_{}", target.0),
            "AttrDomainIr::Corner",
            "_c",
        );
        return format!(
            "reg_{}.raycast_attribute::<{val_ty}>({cache_key}_u64, {orig}, {dir}, {len}, RaycastInterp::{interp:?}, |_c: usize| {val_body})",
            target.0
        );
    }
    let field = match output {
        RaycastOutKind::HitPosition => "position",
        RaycastOutKind::HitNormal => "normal",
        RaycastOutKind::HitDistance => "distance",
        RaycastOutKind::IsHit | RaycastOutKind::Attribute => "is_hit",
    };
    format!(
        "reg_{}.raycast_surface({cache_key}_u64, {orig}, {dir}, {len}).{field}",
        target.0
    )
}

fn emit_sample_uv_body(kinds: &[RustValKind], op: &SpatialQueryInstr) -> String {
    let SpatialQueryInstr::SampleUvSurface {
        mesh,
        value,
        ty,
        source_uv,
        sample_uv,
        cache_key,
    } = op
    else {
        return String::new();
    };
    let suv_expr = call_field_as(*sample_uv, kinds, RustValKind::Vec3, "g", "dom", "i");
    let src_uv_expr = call_field_as(
        *source_uv,
        kinds,
        RustValKind::Vec3,
        &format!("&reg_{}", mesh.0),
        "AttrDomainIr::Corner",
        "_c",
    );
    let q_uv = format!("{{ let _u = {suv_expr}; Vec2::new(_u.x, _u.y) }}");
    let uv_fn = format!("|_c: usize| {{ let _u = {src_uv_expr}; Vec2::new(_u.x, _u.y) }}");
    let Some(val_reg) = value else {
        return format!(
            "reg_{}.sample_uv_surface_valid({cache_key}_u64, {q_uv}, {uv_fn})",
            mesh.0
        );
    };
    let target_k = rust_kind_for_storage(*ty);
    let val_ty = target_k.rust_type_str();
    let val_body = call_field_as(
        *val_reg,
        kinds,
        target_k,
        &format!("&reg_{}", mesh.0),
        "AttrDomainIr::Corner",
        "_c",
    );
    format!(
        "reg_{}.sample_uv_surface::<{val_ty}>({cache_key}_u64, {q_uv}, {uv_fn}, |_c: usize| {val_body})",
        mesh.0
    )
}
