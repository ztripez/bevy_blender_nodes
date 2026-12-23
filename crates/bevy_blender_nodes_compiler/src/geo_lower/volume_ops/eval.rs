//! CPU interpreter evaluation.

use super::{GridDerivative, GridFilter, SdfFilter, VolumeMeshMode, VolumeOpInstr};
use crate::geo_lower::GeoReg;
use crate::interpreter::{
    EvalContext, InterpState, eval_field, eval_geo_reg, eval_scalar, prewarm_geo_deps,
};
use bevy_blender_nodes_core::{GeoData, grid};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{IVec3, Vec3};

fn float(state: &mut InterpState<'_>, reg: GeoReg) -> f32 {
    eval_scalar(state, reg).as_f32()
}

fn int(state: &mut InterpState<'_>, reg: GeoReg) -> i32 {
    eval_scalar(state, reg).as_i32()
}

fn vector(state: &mut InterpState<'_>, reg: GeoReg) -> Vec3 {
    eval_scalar(state, reg).as_vec3()
}

fn volume_cube(
    state: &mut InterpState<'_>,
    density: GeoReg,
    background: GeoReg,
    resolution: [GeoReg; 3],
    bounds: [GeoReg; 2],
) -> GeoData {
    let resolution = resolution.map(|r| int(state, r));
    let [min, max] = bounds.map(|r| vector(state, r));
    let background = float(state, background);
    let context = grid::volume_cube_context(resolution, min, max);
    prewarm_geo_deps(state, density);
    let densities: Vec<f32> = (0..context.points.positions.len())
        .map(|i| {
            let ectx = EvalContext::on(&context, AttrDomainIr::Point, i);
            eval_field(state, density, ectx).as_f32()
        })
        .collect();
    grid::volume_cube(&densities, resolution, min, max, background)
}

fn resolution(
    state: &mut InterpState<'_>,
    mode: VolumeMeshMode,
    setting: GeoReg,
) -> grid::VolumeResolution {
    let val = float(state, setting);
    match mode {
        VolumeMeshMode::Grid => grid::VolumeResolution::Grid,
        VolumeMeshMode::Amount => grid::VolumeResolution::Amount(val),
        VolumeMeshMode::Size => grid::VolumeResolution::Size(val),
    }
}

fn eval_convert(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    match op {
        VolumeOpInstr::PointsToSdfGrid {
            points,
            radius,
            voxel_size,
        } => {
            let pts = eval_geo_reg(state, *points);
            let vs = float(state, *voxel_size);
            prewarm_geo_deps(state, *radius);
            Some(grid::points_to_sdf_grid(&pts, vs, |comp, i| {
                eval_field(
                    state,
                    *radius,
                    EvalContext::on(comp, AttrDomainIr::Point, i),
                )
                .as_f32()
            }))
        }
        VolumeOpInstr::MeshToSdfGrid {
            mesh,
            voxel_size,
            band_width,
        } => {
            let mesh = eval_geo_reg(state, *mesh);
            Some(grid::mesh_to_sdf_grid(
                &mesh,
                float(state, *voxel_size),
                int(state, *band_width),
            ))
        }
        VolumeOpInstr::MeshToDensityGrid {
            mesh,
            density,
            voxel_size,
            gradient_width,
        } => {
            let mesh = eval_geo_reg(state, *mesh);
            Some(grid::mesh_to_density_grid(
                &mesh,
                float(state, *density),
                float(state, *voxel_size),
                float(state, *gradient_width),
            ))
        }
        VolumeOpInstr::PointsToVolume {
            points,
            density,
            mode,
            setting,
            radius,
        } => {
            let pts = eval_geo_reg(state, *points);
            let density = float(state, *density);
            let res = resolution(state, *mode, *setting);
            prewarm_geo_deps(state, *radius);
            Some(grid::points_to_volume(&pts, res, density, |comp, i| {
                eval_field(
                    state,
                    *radius,
                    EvalContext::on(comp, AttrDomainIr::Point, i),
                )
                .as_f32()
            }))
        }
        VolumeOpInstr::MeshToVolume {
            mesh,
            density,
            mode,
            setting,
            interior_band_width,
        } => {
            let mesh = eval_geo_reg(state, *mesh);
            let density = float(state, *density);
            let res = resolution(state, *mode, *setting);
            let grad = float(state, *interior_band_width);
            Some(grid::mesh_to_volume(&mesh, density, res, grad))
        }
        _ => None,
    }
}

fn eval_field_to_grid(
    state: &mut InterpState<'_>,
    topology: GeoReg,
    field: GeoReg,
    value_type: grid::GridValueType,
) -> GeoData {
    let topo = eval_geo_reg(state, topology);
    let plan = grid::field_to_grid_context(&topo);
    fill_grid(state, &plan, field, value_type)
}

/// A function node on grids: `field` evaluated on the union of the input grids' topologies.
fn eval_grid_function(
    state: &mut InterpState<'_>,
    inputs: &[GeoReg],
    field: GeoReg,
    value_type: grid::GridValueType,
) -> GeoData {
    let values: Vec<(String, std::sync::Arc<GeoData>)> = inputs
        .iter()
        .map(|&r| (super::grid_function_column(r), eval_geo_reg(state, r)))
        .collect();
    let named: Vec<(&str, &GeoData)> = values.iter().map(|(n, g)| (n.as_str(), &**g)).collect();
    let plan = grid::grid_function_context(&named);
    fill_grid(state, &plan, field, value_type)
}

/// The grid of `field` evaluated at every sample of `plan`.
fn fill_grid(
    state: &mut InterpState<'_>,
    plan: &grid::FieldGridPlan,
    field: GeoReg,
    value_type: grid::GridValueType,
) -> GeoData {
    if plan.is_null() {
        return GeoData::default();
    }
    prewarm_geo_deps(state, field);
    let n = plan.sample_count();
    let eval_at = |i| {
        eval_field(
            state,
            field,
            EvalContext::on(&plan.context, AttrDomainIr::Point, i),
        )
    };
    match value_type {
        grid::GridValueType::Float => {
            let vals: Vec<f32> = (0..n).map(|i| eval_at(i).as_f32()).collect();
            grid::field_to_grid_float(plan, &vals)
        }
        grid::GridValueType::Int => {
            let vals: Vec<i32> = (0..n).map(|i| eval_at(i).as_i32()).collect();
            grid::field_to_grid_int(plan, &vals)
        }
        grid::GridValueType::Bool => {
            let vals: Vec<bool> = (0..n).map(|i| eval_at(i).as_bool()).collect();
            grid::field_to_grid_bool(plan, &vals)
        }
        grid::GridValueType::Vec3 => {
            let vals: Vec<Vec3> = (0..n).map(|i| eval_at(i).as_vec3()).collect();
            grid::field_to_grid_vec3(plan, &vals)
        }
    }
}

fn eval_points_and_topo(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    match op {
        VolumeOpInstr::CubeGridTopology {
            bounds_min,
            bounds_max,
            resolution,
            min_coord,
        } => Some(grid::cube_grid_topology(
            vector(state, *bounds_min),
            vector(state, *bounds_max),
            resolution.map(|r| int(state, r)),
            min_coord.map(|r| int(state, r)),
        )),
        VolumeOpInstr::FieldToGrid {
            topology,
            field,
            value_type,
        } => Some(eval_field_to_grid(state, *topology, *field, *value_type)),
        VolumeOpInstr::GridFunction {
            inputs,
            field,
            value_type,
        } => Some(eval_grid_function(state, inputs, *field, *value_type)),
        VolumeOpInstr::GridToPoints {
            grid: g,
            value_type,
            attr_value,
            attr_x,
            attr_y,
            attr_z,
            attr_is_tile,
            attr_extent,
        } => {
            let grid_geo = eval_geo_reg(state, *g);
            let attrs = grid::GridToPointsAttrs {
                value: attr_value.as_deref(),
                x: attr_x.as_deref(),
                y: attr_y.as_deref(),
                z: attr_z.as_deref(),
                is_tile: attr_is_tile.as_deref(),
                extent: attr_extent.as_deref(),
            };
            Some(grid::grid_to_points(&grid_geo, *value_type, &attrs))
        }
        VolumeOpInstr::DistributePointsInVolume {
            volume,
            mode,
            density,
            seed,
            spacing,
            threshold,
        } => {
            let vol = eval_geo_reg(state, *volume);
            Some(grid::distribute_points_in_volume(
                &vol,
                *mode,
                float(state, *density),
                int(state, *seed),
                vector(state, *spacing),
                float(state, *threshold),
            ))
        }
        VolumeOpInstr::DistributePointsInGrid {
            grid: g,
            mode,
            density,
            seed,
            spacing,
            threshold,
        } => {
            let grid_geo = eval_geo_reg(state, *g);
            Some(grid::distribute_points_in_grid(
                &grid_geo,
                *mode,
                float(state, *density),
                int(state, *seed),
                vector(state, *spacing),
                float(state, *threshold),
            ))
        }
        _ => None,
    }
}

/// A single value of `value_type` from a scalar register.
fn grid_value(
    state: &mut InterpState<'_>,
    reg: GeoReg,
    value_type: grid::GridValueType,
) -> grid::GridValue {
    let v = eval_scalar(state, reg);
    match value_type {
        grid::GridValueType::Float => grid::GridValue::Float(v.as_f32()),
        grid::GridValueType::Int => grid::GridValue::Int(v.as_i32()),
        grid::GridValueType::Bool => grid::GridValue::Bool(v.as_bool()),
        grid::GridValueType::Vec3 => grid::GridValue::Vec3(v.as_vec3()),
    }
}

fn eval_grid_edit(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    match op {
        VolumeOpInstr::ConvertGrid { grid, value_type } => {
            Some(grid::convert_grid(&eval_geo_reg(state, *grid), *value_type))
        }
        VolumeOpInstr::SetGridBackground {
            grid,
            value_type,
            background,
            update_inactive,
        } => {
            let g = eval_geo_reg(state, *grid);
            let background = grid_value(state, *background, *value_type);
            let update = eval_scalar(state, *update_inactive).as_bool();
            Some(grid::set_grid_background(&g, background, update))
        }
        VolumeOpInstr::SetGridTransform { grid, transform } => {
            let g = eval_geo_reg(state, *grid);
            let matrix = eval_scalar(state, *transform).as_mat4();
            Some(grid::set_grid_transform(&g, matrix))
        }
        VolumeOpInstr::PruneGrid {
            grid,
            value_type,
            mode,
            threshold,
        } => {
            let g = eval_geo_reg(state, *grid);
            let threshold = grid_value(state, *threshold, *value_type);
            Some(grid::prune_grid(&g, *mode, threshold))
        }
        VolumeOpInstr::ClipGrid { grid, min, max } => {
            let g = eval_geo_reg(state, *grid);
            let [min, max] = [min, max].map(|r| IVec3::from_array(r.map(|c| int(state, c))));
            Some(grid::clip_grid(&g, min, max))
        }
        VolumeOpInstr::DilateErode {
            grid,
            connectivity,
            policy,
            steps,
        } => {
            let g = eval_geo_reg(state, *grid);
            let steps = int(state, *steps);
            Some(grid::dilate_erode_grid(&g, *connectivity, *policy, steps))
        }
        VolumeOpInstr::Voxelize { grid } => Some(grid::voxelize_grid(&eval_geo_reg(state, *grid))),
        VolumeOpInstr::Filter {
            grid,
            filter,
            width,
            iterations,
        } => {
            let g = eval_geo_reg(state, *grid);
            let (w, i) = (int(state, *width), int(state, *iterations));
            Some(match filter {
                GridFilter::Mean => grid::grid_mean(&g, w, i),
                GridFilter::Median => grid::grid_median(&g, w, i),
            })
        }
        VolumeOpInstr::SdfFilter {
            grid,
            filter,
            amount,
            iterations,
        } => {
            let g = eval_geo_reg(state, *grid);
            let i = int(state, *iterations);
            Some(match filter {
                SdfFilter::Offset => grid::sdf_grid_offset(&g, float(state, *amount)),
                SdfFilter::Mean => grid::sdf_grid_mean(&g, int(state, *amount), i),
                SdfFilter::Median => grid::sdf_grid_median(&g, int(state, *amount), i),
                SdfFilter::Laplacian => grid::sdf_grid_laplacian(&g, i),
                SdfFilter::MeanCurvature => grid::sdf_grid_mean_curvature(&g, i),
                SdfFilter::Fillet => grid::sdf_grid_fillet(&g, i),
            })
        }
        VolumeOpInstr::Derivative { grid, op } => {
            let g = eval_geo_reg(state, *grid);
            Some(match op {
                GridDerivative::Gradient => grid::grid_gradient(&g),
                GridDerivative::Divergence => grid::grid_divergence(&g),
                GridDerivative::Curl => grid::grid_curl(&g),
                GridDerivative::Laplacian => grid::grid_laplacian(&g),
            })
        }
        _ => None,
    }
}

fn eval_boolean_or_advect(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    if let VolumeOpInstr::Advect {
        grid,
        velocity,
        time_step,
        scheme,
        limiter,
    } = op
    {
        let (g, v) = (eval_geo_reg(state, *grid), eval_geo_reg(state, *velocity));
        let dt = float(state, *time_step);
        return Some(grid::advect_grid(&g, &v, dt, *scheme, *limiter));
    }
    let VolumeOpInstr::SdfBoolean { grids, operation } = op else {
        return None;
    };
    let grids: Vec<GeoData> = grids
        .iter()
        .map(|r| GeoData::clone(&eval_geo_reg(state, *r)))
        .collect();
    Some(grid::sdf_grid_boolean(&grids, *operation))
}

/// Evaluates a [`VolumeOpInstr`].
pub(crate) fn eval(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> GeoData {
    if let Some(out) = eval_convert(state, op)
        .or_else(|| eval_points_and_topo(state, op))
        .or_else(|| eval_grid_edit(state, op))
        .or_else(|| eval_boolean_or_advect(state, op))
    {
        return out;
    }
    match op {
        VolumeOpInstr::EmptyVolume | VolumeOpInstr::EmptyGrid => GeoData::default(),
        VolumeOpInstr::VolumeCube {
            density,
            background,
            resolution,
            min,
            max,
        } => volume_cube(state, *density, *background, *resolution, [*min, *max]),
        VolumeOpInstr::VolumeToMesh {
            volume,
            mode,
            setting,
            threshold,
            adaptivity,
        } => {
            let volume = eval_geo_reg(state, *volume);
            let res = resolution(state, *mode, *setting);
            let threshold = float(state, *threshold);
            let adaptivity = float(state, *adaptivity);
            grid::volume_to_mesh(&volume, res, threshold, adaptivity)
        }
        VolumeOpInstr::GridToMesh {
            grid,
            threshold,
            adaptivity,
        } => {
            let grid = eval_geo_reg(state, *grid);
            let threshold = float(state, *threshold);
            let adaptivity = float(state, *adaptivity);
            grid::socket_grid_to_mesh(&grid, threshold, adaptivity)
        }
        VolumeOpInstr::StoreNamedGrid { volume, name, grid } => {
            let volume = eval_geo_reg(state, *volume);
            let grid = eval_geo_reg(state, *grid);
            grid::store_named_grid((*volume).clone(), name, &grid)
        }
        VolumeOpInstr::RemoveNamedGrid {
            volume,
            name,
            remove,
        } => {
            let volume = eval_geo_reg(state, *volume);
            let remove = eval_scalar(state, *remove).as_bool();
            grid::remove_named_grid((*volume).clone(), name, remove)
        }
        VolumeOpInstr::NamedGrid {
            volume,
            name,
            value_type,
        } => grid::named_grid(&eval_geo_reg(state, *volume), name, *value_type),
        VolumeOpInstr::PointsToSdfGrid { .. }
        | VolumeOpInstr::MeshToSdfGrid { .. }
        | VolumeOpInstr::MeshToDensityGrid { .. }
        | VolumeOpInstr::PointsToVolume { .. }
        | VolumeOpInstr::MeshToVolume { .. }
        | VolumeOpInstr::CubeGridTopology { .. }
        | VolumeOpInstr::FieldToGrid { .. }
        | VolumeOpInstr::GridFunction { .. }
        | VolumeOpInstr::GridToPoints { .. }
        | VolumeOpInstr::DistributePointsInVolume { .. }
        | VolumeOpInstr::DistributePointsInGrid { .. }
        | VolumeOpInstr::ConvertGrid { .. }
        | VolumeOpInstr::SetGridBackground { .. }
        | VolumeOpInstr::SetGridTransform { .. }
        | VolumeOpInstr::PruneGrid { .. }
        | VolumeOpInstr::ClipGrid { .. }
        | VolumeOpInstr::DilateErode { .. }
        | VolumeOpInstr::Voxelize { .. }
        | VolumeOpInstr::Derivative { .. }
        | VolumeOpInstr::Filter { .. }
        | VolumeOpInstr::SdfFilter { .. }
        | VolumeOpInstr::SdfBoolean { .. }
        | VolumeOpInstr::Advect { .. } => unreachable!("handled in helper"),
    }
}
