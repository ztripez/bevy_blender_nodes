//! Filter, differential, advection and SDF grid nodes (`geo_lower::volume_ops::filters`).

use super::VolumeOpInstr;
use super::emit::{GRID, select_grid};
use super::eval::{float, grid_of, int};
use super::lower::Node;
use crate::codegen::rust_ssa::{RustValKind, call_scalar_as};
use crate::geo_lower::{GeoReg, node_prop_str};
use crate::interpreter::InterpState;
use bevy_blender_nodes_core::grid::{self, AdvectLimiter, AdvectScheme, SdfBooleanOp};
use bevy_blender_nodes_core::{GeoData, grid::VolumeGrid};
use std::sync::Arc;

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
        _ => return None,
    })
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
        _ => return emit_sdf_filter_op(kinds, op),
    })
}
