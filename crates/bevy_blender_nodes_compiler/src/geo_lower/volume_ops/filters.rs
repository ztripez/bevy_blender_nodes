//! Filter, differential, advection and SDF grid nodes (`geo_lower::volume_ops::filters`).

use super::VolumeOpInstr;
use super::emit::{GRID, select_grid};
use super::eval::{float, grid_of, int};
use super::lower::Node;
use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as};
use crate::geo_lower::{
    AttrStorageType, BlenderMathOp, BlenderVecMathOp, GeoInstr, GeoLowerCtx, GeoReg, GeoSsaProgram,
    node_prop_str, zones_vol::ZonesVolInstr,
};
use crate::interpreter::{EvalContext, InterpState, eval_field, eval_geo_reg, prewarm_geo_deps};
use bevy_blender_nodes_core::grid::{
    self, AdvectLimiter, AdvectScheme, GridValueType, SdfBooleanOp,
};
use bevy_blender_nodes_core::volume::DynType;
use bevy_blender_nodes_core::{GeoData, grid::VolumeGrid};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use std::collections::BTreeSet;
use std::sync::Arc;

pub(in crate::geo_lower) fn is_grid_reg(
    prog: &GeoSsaProgram,
    grid_items: &BTreeSet<(u32, usize)>,
    reg: GeoReg,
) -> bool {
    let Some(instr) = prog.instructions.get(reg.0 as usize) else {
        return false;
    };
    match instr {
        GeoInstr::VolumeOp(op) => op.yields_grid(),
        GeoInstr::SwitchGeometry {
            if_false, if_true, ..
        } => is_grid_reg(prog, grid_items, *if_false) && is_grid_reg(prog, grid_items, *if_true),
        GeoInstr::IndexSwitchGeometry { branches, .. } => {
            !branches.is_empty() && branches.iter().all(|&b| is_grid_reg(prog, grid_items, b))
        }
        GeoInstr::ZonesVol(zv) => match zv.as_ref() {
            ZonesVolInstr::ZoneInputGeo { slot, item_idx } => {
                grid_items.contains(&(*slot, *item_idx))
            }
            ZonesVolInstr::ZoneExtractGeo { zone_run, item_idx } => matches!(
                prog.instructions.get(zone_run.0 as usize),
                Some(GeoInstr::ZonesVol(inner)) if matches!(
                    inner.as_ref(),
                    ZonesVolInstr::RepeatZoneRun { items, .. }
                        | ZonesVolInstr::SimulationZoneRun { items, .. }
                        if matches!(
                            items.get(*item_idx).map(|i| &i.dyn_type),
                            Some(DynType::Grid(_))
                        )
                )
            ),
            _ => false,
        },
        _ => false,
    }
}

fn replace_grid_reg(
    reg: GeoReg,
    ty: GridValueType,
    grids: &mut Vec<GeoReg>,
    attr_names: &mut Vec<String>,
    attr_types: &mut Vec<GridValueType>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    if !is_grid_reg(ctx.prog, &ctx.zones_vol.grid_items, reg) {
        return reg;
    }
    let idx = if let Some(pos) = grids
        .iter()
        .zip(attr_types.iter())
        .position(|(&g, &t)| g == reg && t == ty)
    {
        pos
    } else {
        let pos = grids.len();
        grids.push(reg);
        attr_names.push(format!("__grid_op_{pos}"));
        attr_types.push(ty);
        pos
    };
    let storage = match ty {
        GridValueType::Vec3 => AttrStorageType::Vec3,
        GridValueType::Int => AttrStorageType::Int,
        GridValueType::Bool => AttrStorageType::Bool,
        GridValueType::Float => AttrStorageType::Float,
    };
    ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name: attr_names[idx].clone(),
        domain: Some(AttrDomainIr::Point),
        ty: storage,
    })
}

pub(in crate::geo_lower) fn lower_grid_math(
    op: BlenderMathOp,
    [a, b, c]: [GeoReg; 3],
    clamp: bool,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let mut grids = Vec::new();
    let mut attr_names = Vec::new();
    let mut attr_types = Vec::new();
    let a2 = replace_grid_reg(
        a,
        GridValueType::Float,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let b2 = replace_grid_reg(
        b,
        GridValueType::Float,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let c2 = replace_grid_reg(
        c,
        GridValueType::Float,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let expr = ctx.prog.push(GeoInstr::Math {
        op,
        a: a2,
        b: b2,
        c: c2,
        clamp,
    });
    ctx.prog.push(GeoInstr::VolumeOp(VolumeOpInstr::GridExpr {
        topology: grids[0],
        grids,
        attr_names,
        attr_types,
        expr,
        value_type: GridValueType::Float,
    }))
}

pub(in crate::geo_lower) fn lower_grid_vec_math(
    op: BlenderVecMathOp,
    [a, b, c, scale]: [GeoReg; 4],
    is_value: bool,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let mut grids = Vec::new();
    let mut attr_names = Vec::new();
    let mut attr_types = Vec::new();
    let a2 = replace_grid_reg(
        a,
        GridValueType::Vec3,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let b2 = replace_grid_reg(
        b,
        GridValueType::Vec3,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let c2 = replace_grid_reg(
        c,
        GridValueType::Vec3,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let s2 = replace_grid_reg(
        scale,
        GridValueType::Float,
        &mut grids,
        &mut attr_names,
        &mut attr_types,
        ctx,
    );
    let expr = if is_value {
        ctx.prog.push(GeoInstr::VecMathValue {
            op,
            a: a2,
            b: b2,
            c: c2,
            scale: s2,
        })
    } else {
        ctx.prog.push(GeoInstr::VecMathVector {
            op,
            a: a2,
            b: b2,
            c: c2,
            scale: s2,
        })
    };
    let value_type = if is_value {
        GridValueType::Float
    } else {
        GridValueType::Vec3
    };
    ctx.prog.push(GeoInstr::VolumeOp(VolumeOpInstr::GridExpr {
        topology: grids[0],
        grids,
        attr_names,
        attr_types,
        expr,
        value_type,
    }))
}

fn advect_scheme(n: &mut Node<'_, '_, '_, '_, '_>) -> AdvectScheme {
    let raw = n
        .menu("Integration Scheme", "integration_scheme", "RK3")
        .unwrap_or_else(|| "RK3".to_string());
    match raw.to_ascii_uppercase().as_str() {
        "SEMI" | "SEMI_LAGRANGIAN" | "SEMI-LAGRANGIAN" => AdvectScheme::SemiLagrangian,
        "MID" | "MIDPOINT" => AdvectScheme::Midpoint,
        "RK4" | "RUNGE-KUTTA 4" => AdvectScheme::RungeKutta4,
        "MAC" | "MACCORMACK" => AdvectScheme::MacCormack,
        "BFECC" => AdvectScheme::Bfecc,
        _ => AdvectScheme::RungeKutta3,
    }
}

fn advect_limiter(n: &mut Node<'_, '_, '_, '_, '_>) -> AdvectLimiter {
    let raw = n
        .menu("Limiter", "limiter", "CLAMP")
        .unwrap_or_else(|| "CLAMP".to_string());
    match raw.to_ascii_uppercase().as_str() {
        "NONE" => AdvectLimiter::None,
        "REVERT" => AdvectLimiter::Revert,
        _ => AdvectLimiter::Clamp,
    }
}

fn sdf_boolean_op(n: &Node<'_, '_, '_, '_, '_>) -> SdfBooleanOp {
    match node_prop_str(n.source(), "operation", "DIFFERENCE")
        .to_ascii_uppercase()
        .as_str()
    {
        "INTERSECT" => SdfBooleanOp::Intersect,
        "UNION" => SdfBooleanOp::Union,
        _ => SdfBooleanOp::Difference,
    }
}

pub(super) fn lower(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let op = match n.source().bl_idname.as_str() {
        "GeometryNodeGridMean" => VolumeOpInstr::GridMean {
            grid: n.grid("Grid"),
            width: n.input("Width"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeGridMedian" => VolumeOpInstr::GridMedian {
            grid: n.grid("Grid"),
            width: n.input("Width"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeGridAdvect" => {
            let scheme = advect_scheme(n);
            let limiter = advect_limiter(n);
            VolumeOpInstr::GridAdvect {
                grid: n.grid("Grid"),
                velocity: n.grid("Velocity"),
                time_step: n.input("Time Step"),
                scheme,
                limiter,
            }
        }
        "GeometryNodeGridCurl" => VolumeOpInstr::GridCurl {
            grid: n.grid("Grid"),
        },
        "GeometryNodeGridDivergence" => VolumeOpInstr::GridDivergence {
            grid: n.grid("Grid"),
        },
        "GeometryNodeGridGradient" => VolumeOpInstr::GridGradient {
            grid: n.grid("Grid"),
        },
        "GeometryNodeGridLaplacian" => VolumeOpInstr::GridLaplacian {
            grid: n.grid("Grid"),
        },
        "GeometryNodeSDFGridBoolean" => {
            let op = sdf_boolean_op(n);
            let mut grids = Vec::new();
            if op == SdfBooleanOp::Difference && n.linked("Grid 1") {
                grids.push(n.grid("Grid 1"));
            }
            grids.extend(n.multi_grids("Grid 2"));
            VolumeOpInstr::SdfGridBoolean { op, grids }
        }
        "GeometryNodeSDFGridFillet" => VolumeOpInstr::SdfGridFillet {
            grid: n.grid("Grid"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeSDFGridLaplacian" => VolumeOpInstr::SdfGridLaplacian {
            grid: n.grid("Grid"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeSDFGridMean" => VolumeOpInstr::SdfGridMean {
            grid: n.grid("Grid"),
            width: n.input("Width"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeSDFGridMeanCurvature" => VolumeOpInstr::SdfGridMeanCurvature {
            grid: n.grid("Grid"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeSDFGridMedian" => VolumeOpInstr::SdfGridMedian {
            grid: n.grid("Grid"),
            width: n.input("Width"),
            iterations: n.input("Iterations"),
        },
        "GeometryNodeSDFGridOffset" => VolumeOpInstr::SdfGridOffset {
            grid: n.grid("Grid"),
            distance: n.input("Distance"),
        },
        _ => return None,
    };
    Some(n.push(op))
}

fn wrap(out: VolumeGrid) -> GeoData {
    grid::grid_value(Arc::new(out))
}

fn eval_sdf_filter_op(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    Some(match op {
        VolumeOpInstr::SdfGridBoolean { op, grids } => {
            let arcs: Vec<_> = grids.iter().filter_map(|&r| grid_of(state, r)).collect();
            let refs: Vec<&VolumeGrid> = arcs.iter().map(Arc::as_ref).collect();
            wrap(grid::sdf_grid_boolean(*op, &refs))
        }
        VolumeOpInstr::SdfGridFillet { grid, iterations } => {
            let g = grid_of(state, *grid);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| wrap(grid::sdf_grid_fillet(&g, it)))
        }
        VolumeOpInstr::SdfGridLaplacian { grid, iterations } => {
            let g = grid_of(state, *grid);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| wrap(grid::sdf_grid_laplacian(&g, it)))
        }
        VolumeOpInstr::SdfGridMean {
            grid,
            width,
            iterations,
        } => {
            let g = grid_of(state, *grid);
            let w = int(state, *width);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| wrap(grid::sdf_grid_mean(&g, w, it)))
        }
        VolumeOpInstr::SdfGridMeanCurvature { grid, iterations } => {
            let g = grid_of(state, *grid);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| {
                wrap(grid::sdf_grid_mean_curvature(&g, it))
            })
        }
        VolumeOpInstr::SdfGridMedian {
            grid,
            width,
            iterations,
        } => {
            let g = grid_of(state, *grid);
            let w = int(state, *width);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| wrap(grid::sdf_grid_median(&g, w, it)))
        }
        VolumeOpInstr::SdfGridOffset { grid, distance } => {
            let g = grid_of(state, *grid);
            let dist = float(state, *distance);
            g.map_or_else(GeoData::default, |g| wrap(grid::sdf_grid_offset(&g, dist)))
        }
        _ => return None,
    })
}

pub(super) fn eval_filter_op(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    Some(match op {
        VolumeOpInstr::GridMean {
            grid,
            width,
            iterations,
        } => {
            let g = grid_of(state, *grid);
            let w = int(state, *width);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| wrap(grid::grid_mean(&g, w, it)))
        }
        VolumeOpInstr::GridMedian {
            grid,
            width,
            iterations,
        } => {
            let g = grid_of(state, *grid);
            let w = int(state, *width);
            let it = int(state, *iterations);
            g.map_or_else(GeoData::default, |g| wrap(grid::grid_median(&g, w, it)))
        }
        VolumeOpInstr::GridAdvect {
            grid,
            velocity,
            time_step,
            scheme,
            limiter,
        } => {
            let g = grid_of(state, *grid);
            let vel = grid_of(state, *velocity);
            let dt = float(state, *time_step);
            match (g, vel) {
                (Some(g), Some(v)) => wrap(grid::grid_advect(&g, &v, dt, *scheme, *limiter)),
                (Some(g), None) => wrap((*g).clone()),
                _ => GeoData::default(),
            }
        }
        VolumeOpInstr::GridCurl { grid } => {
            grid_of(state, *grid).map_or_else(GeoData::default, |g| wrap(grid::grid_curl(&g)))
        }
        VolumeOpInstr::GridDivergence { grid } => {
            grid_of(state, *grid).map_or_else(GeoData::default, |g| wrap(grid::grid_divergence(&g)))
        }
        VolumeOpInstr::GridGradient { grid } => {
            grid_of(state, *grid).map_or_else(GeoData::default, |g| wrap(grid::grid_gradient(&g)))
        }
        VolumeOpInstr::GridLaplacian { grid } => {
            grid_of(state, *grid).map_or_else(GeoData::default, |g| wrap(grid::grid_laplacian(&g)))
        }
        VolumeOpInstr::GridExpr {
            topology,
            grids,
            attr_names,
            attr_types,
            expr,
            value_type,
        } => eval_grid_expr(
            state,
            *topology,
            grids,
            attr_names,
            attr_types,
            *expr,
            *value_type,
        ),
        _ => return eval_sdf_filter_op(state, op),
    })
}

fn eval_grid_expr(
    state: &mut InterpState<'_>,
    topology: GeoReg,
    grids: &[GeoReg],
    attr_names: &[String],
    attr_types: &[GridValueType],
    expr: GeoReg,
    value_type: GridValueType,
) -> GeoData {
    let topo_geo = eval_geo_reg(state, topology);
    let geos: Vec<_> = grids.iter().map(|&r| eval_geo_reg(state, r)).collect();
    let inputs: Vec<(&str, &GeoData, GridValueType)> = attr_names
        .iter()
        .zip(&geos)
        .zip(attr_types)
        .map(|((name, g), &ty)| (name.as_str(), g.as_ref(), ty))
        .collect();
    let plan = grid::grid_expr_context(&topo_geo, &inputs);
    if plan.is_null() {
        return GeoData::default();
    }
    prewarm_geo_deps(state, expr);
    let n = plan.sample_count();
    let eval_at = |i| {
        eval_field(
            state,
            expr,
            EvalContext::on(&plan.context, AttrDomainIr::Point, i),
        )
    };
    let out = match value_type {
        GridValueType::Float => {
            let vals: Vec<f32> = (0..n).map(|i| eval_at(i).as_f32()).collect();
            grid::field_to_grid_float(&plan, &vals)
        }
        GridValueType::Int => {
            let vals: Vec<i32> = (0..n).map(|i| eval_at(i).as_i32()).collect();
            grid::field_to_grid_int(&plan, &vals)
        }
        GridValueType::Bool => {
            let vals: Vec<bool> = (0..n).map(|i| eval_at(i).as_bool()).collect();
            grid::field_to_grid_bool(&plan, &vals)
        }
        GridValueType::Vec3 => {
            let vals: Vec<Vec3> = (0..n).map(|i| eval_at(i).as_vec3()).collect();
            grid::field_to_grid_vec3(&plan, &vals)
        }
    };
    grid::preserve_grid_class(&topo_geo, out)
}

pub(super) fn filter_operand_regs(op: &VolumeOpInstr) -> Option<Vec<GeoReg>> {
    Some(match op {
        VolumeOpInstr::GridMean {
            grid,
            width,
            iterations,
        }
        | VolumeOpInstr::GridMedian {
            grid,
            width,
            iterations,
        }
        | VolumeOpInstr::SdfGridMean {
            grid,
            width,
            iterations,
        }
        | VolumeOpInstr::SdfGridMedian {
            grid,
            width,
            iterations,
        } => vec![*grid, *width, *iterations],
        VolumeOpInstr::GridAdvect {
            grid,
            velocity,
            time_step,
            ..
        } => vec![*grid, *velocity, *time_step],
        VolumeOpInstr::GridCurl { grid }
        | VolumeOpInstr::GridDivergence { grid }
        | VolumeOpInstr::GridGradient { grid }
        | VolumeOpInstr::GridLaplacian { grid }
        | VolumeOpInstr::GridVoxelize { grid } => vec![*grid],
        VolumeOpInstr::SdfGridBoolean { grids, .. } => grids.clone(),
        VolumeOpInstr::SdfGridFillet { grid, iterations }
        | VolumeOpInstr::SdfGridLaplacian { grid, iterations }
        | VolumeOpInstr::SdfGridMeanCurvature { grid, iterations } => vec![*grid, *iterations],
        VolumeOpInstr::SdfGridOffset { grid, distance } => vec![*grid, *distance],
        VolumeOpInstr::SetGridBackground {
            grid,
            background,
            update_inactive,
            ..
        } => vec![*grid, *background, *update_inactive],
        VolumeOpInstr::SetGridTransform { grid, transform } => vec![*grid, *transform],
        VolumeOpInstr::GridClip {
            grid,
            min: [min_x, min_y, min_z],
            max: [max_x, max_y, max_z],
        } => vec![*grid, *min_x, *min_y, *min_z, *max_x, *max_y, *max_z],
        VolumeOpInstr::GridPrune {
            grid, threshold, ..
        } => vec![*grid, *threshold],
        VolumeOpInstr::GridDilateErode { grid, steps, .. } => vec![*grid, *steps],
        VolumeOpInstr::GridExpr { grids, expr, .. } => {
            let mut regs = grids.clone();
            regs.push(*expr);
            regs
        }
        _ => return None,
    })
}

fn emit_grid_expr(
    kinds: &[RustValKind],
    topology: GeoReg,
    grids: &[GeoReg],
    attr_names: &[String],
    attr_types: &[GridValueType],
    expr: GeoReg,
    value_type: GridValueType,
) -> String {
    let (target, builder) = match value_type {
        GridValueType::Float => (RustValKind::Float, "field_to_grid_float"),
        GridValueType::Int => (RustValKind::Int, "field_to_grid_int"),
        GridValueType::Bool => (RustValKind::Bool, "field_to_grid_bool"),
        GridValueType::Vec3 => (RustValKind::Vec3, "field_to_grid_vec3"),
    };
    let inputs: Vec<String> = attr_names
        .iter()
        .zip(grids)
        .zip(attr_types)
        .map(|((name, g), ty)| {
            let vt = match ty {
                GridValueType::Float => "Float",
                GridValueType::Int => "Int",
                GridValueType::Bool => "Bool",
                GridValueType::Vec3 => "Vec3",
            };
            format!("({name:?}, &*reg_{}, {GRID}::GridValueType::{vt})", g.0)
        })
        .collect();
    let call = call_field_as(
        expr,
        kinds,
        target,
        "&plan.context",
        "AttrDomainIr::Point",
        "k",
    );
    format!(
        "{{ let plan = {GRID}::grid_expr_context(&reg_{}, &[{}]); \
           if plan.is_null() {{ Arc::new(GeoData::default()) }} else {{ \
               let vals: Vec<_> = (0..plan.sample_count()).map(|k| {call}).collect(); \
               Arc::new({GRID}::preserve_grid_class(&reg_{}, {GRID}::{builder}(&plan, &vals))) \
           }} }}",
        topology.0,
        inputs.join(", "),
        topology.0,
    )
}

fn emit_sdf_filter_op(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    let i = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Int);
    let f = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Float);
    Some(match op {
        VolumeOpInstr::SdfGridBoolean { op: bool_op, grids } => {
            let elems: Vec<String> = grids.iter().map(|r| format!("&*reg_{}", r.0)).collect();
            format!(
                "Arc::new({GRID}::grid_value(Arc::new({{ \
                    let inputs: &[&GeoData] = &[{}]; \
                    let refs: Vec<&_> = inputs.iter().filter_map(|g| {GRID}::socket_grid(g).map(|a| &**a)).collect(); \
                    {GRID}::sdf_grid_boolean({GRID}::SdfBooleanOp::{bool_op:?}, &refs) \
                }})))",
                elems.join(", ")
            )
        }
        VolumeOpInstr::SdfGridFillet { grid, iterations } => select_grid(
            *grid,
            &format!("{GRID}::sdf_grid_fillet(&**g, {})", i(*iterations)),
        ),
        VolumeOpInstr::SdfGridLaplacian { grid, iterations } => select_grid(
            *grid,
            &format!("{GRID}::sdf_grid_laplacian(&**g, {})", i(*iterations)),
        ),
        VolumeOpInstr::SdfGridMean {
            grid,
            width,
            iterations,
        } => select_grid(
            *grid,
            &format!(
                "{GRID}::sdf_grid_mean(&**g, {}, {})",
                i(*width),
                i(*iterations)
            ),
        ),
        VolumeOpInstr::SdfGridMeanCurvature { grid, iterations } => select_grid(
            *grid,
            &format!("{GRID}::sdf_grid_mean_curvature(&**g, {})", i(*iterations)),
        ),
        VolumeOpInstr::SdfGridMedian {
            grid,
            width,
            iterations,
        } => select_grid(
            *grid,
            &format!(
                "{GRID}::sdf_grid_median(&**g, {}, {})",
                i(*width),
                i(*iterations)
            ),
        ),
        VolumeOpInstr::SdfGridOffset { grid, distance } => select_grid(
            *grid,
            &format!("{GRID}::sdf_grid_offset(&**g, {})", f(*distance)),
        ),
        _ => return None,
    })
}

pub(super) fn emit_filter_op(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    let i = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Int);
    let f = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Float);
    Some(match op {
        VolumeOpInstr::GridMean {
            grid,
            width,
            iterations,
        } => select_grid(
            *grid,
            &format!("{GRID}::grid_mean(&**g, {}, {})", i(*width), i(*iterations)),
        ),
        VolumeOpInstr::GridMedian {
            grid,
            width,
            iterations,
        } => select_grid(
            *grid,
            &format!(
                "{GRID}::grid_median(&**g, {}, {})",
                i(*width),
                i(*iterations)
            ),
        ),
        VolumeOpInstr::GridAdvect {
            grid,
            velocity,
            time_step,
            scheme,
            limiter,
        } => format!(
            "match ({GRID}::socket_grid(&reg_{}), {GRID}::socket_grid(&reg_{})) {{ \
                (Some(g), Some(v)) => Arc::new({GRID}::grid_value(Arc::new({GRID}::grid_advect(&**g, &**v, {}, {GRID}::AdvectScheme::{scheme:?}, {GRID}::AdvectLimiter::{limiter:?})))), \
                (Some(g), None) => Arc::new({GRID}::grid_value(Arc::clone(g))), \
                _ => Arc::new(GeoData::default()) \
            }}",
            grid.0,
            velocity.0,
            f(*time_step),
        ),
        VolumeOpInstr::GridCurl { grid } => select_grid(*grid, &format!("{GRID}::grid_curl(&**g)")),
        VolumeOpInstr::GridDivergence { grid } => {
            select_grid(*grid, &format!("{GRID}::grid_divergence(&**g)"))
        }
        VolumeOpInstr::GridGradient { grid } => {
            select_grid(*grid, &format!("{GRID}::grid_gradient(&**g)"))
        }
        VolumeOpInstr::GridLaplacian { grid } => {
            select_grid(*grid, &format!("{GRID}::grid_laplacian(&**g)"))
        }
        VolumeOpInstr::GridExpr {
            topology,
            grids,
            attr_names,
            attr_types,
            expr,
            value_type,
        } => emit_grid_expr(
            kinds,
            *topology,
            grids,
            attr_names,
            attr_types,
            *expr,
            *value_type,
        ),
        _ => return emit_sdf_filter_op(kinds, op),
    })
}
