//! CPU interpreter evaluation.

use super::{VolumeMeshMode, VolumeOpInstr, fields};
use crate::geo_lower::GeoReg;
use crate::interpreter::{
    EvalContext, InterpState, eval_field, eval_geo_reg, eval_scalar, prewarm_geo_deps,
};
use bevy_blender_nodes_core::{GeoData, grid};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

pub(super) fn float(state: &mut InterpState<'_>, reg: GeoReg) -> f32 {
    eval_scalar(state, reg).as_f32()
}

pub(super) fn int(state: &mut InterpState<'_>, reg: GeoReg) -> i32 {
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
            grid::field_to_grid_float(&plan, &vals)
        }
        grid::GridValueType::Int => {
            let vals: Vec<i32> = (0..n).map(|i| eval_at(i).as_i32()).collect();
            grid::field_to_grid_int(&plan, &vals)
        }
        grid::GridValueType::Bool => {
            let vals: Vec<bool> = (0..n).map(|i| eval_at(i).as_bool()).collect();
            grid::field_to_grid_bool(&plan, &vals)
        }
        grid::GridValueType::Vec3 => {
            let vals: Vec<Vec3> = (0..n).map(|i| eval_at(i).as_vec3()).collect();
            grid::field_to_grid_vec3(&plan, &vals)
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

/// Evaluates a [`VolumeOpInstr`].
pub(crate) fn eval(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> GeoData {
    if let Some(out) = eval_convert(state, op)
        .or_else(|| eval_grid_op(state, op))
        .or_else(|| eval_points_and_topo(state, op))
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
        | VolumeOpInstr::GridToPoints { .. }
        | VolumeOpInstr::DistributePointsInVolume { .. }
        | VolumeOpInstr::DistributePointsInGrid { .. }
        | VolumeOpInstr::SetGridBackground { .. }
        | VolumeOpInstr::SetGridTransform { .. }
        | VolumeOpInstr::GridClip { .. }
        | VolumeOpInstr::GridVoxelize { .. }
        | VolumeOpInstr::GridPrune { .. }
        | VolumeOpInstr::GridDilateErode { .. }
        | VolumeOpInstr::GridMean { .. }
        | VolumeOpInstr::GridMedian { .. }
        | VolumeOpInstr::GridAdvect { .. }
        | VolumeOpInstr::GridCurl { .. }
        | VolumeOpInstr::GridDivergence { .. }
        | VolumeOpInstr::GridGradient { .. }
        | VolumeOpInstr::GridLaplacian { .. }
        | VolumeOpInstr::SdfGridBoolean { .. }
        | VolumeOpInstr::SdfGridFillet { .. }
        | VolumeOpInstr::SdfGridLaplacian { .. }
        | VolumeOpInstr::SdfGridMean { .. }
        | VolumeOpInstr::SdfGridMeanCurvature { .. }
        | VolumeOpInstr::SdfGridMedian { .. }
        | VolumeOpInstr::SdfGridOffset { .. }
        | VolumeOpInstr::GridExpr { .. } => unreachable!("handled in helper"),
    }
}

pub(super) fn grid_of(
    state: &mut InterpState<'_>,
    reg: GeoReg,
) -> Option<std::sync::Arc<grid::VolumeGrid>> {
    let _ = eval_geo_reg(state, reg);
    fields::grid_reg(state, reg)
}

fn scalar_from_field(
    value: crate::interpreter::FieldVal,
    ty: grid::GridValueType,
) -> grid::GridScalar {
    match ty {
        grid::GridValueType::Float => grid::GridScalar::Float(value.as_f32()),
        grid::GridValueType::Int => grid::GridScalar::Int(value.as_i32()),
        grid::GridValueType::Bool => grid::GridScalar::Bool(value.as_bool()),
        grid::GridValueType::Vec3 => grid::GridScalar::Vec3(value.as_vec3()),
    }
}

fn eval_grid_op(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> Option<GeoData> {
    match op {
        VolumeOpInstr::SetGridBackground {
            grid,
            background,
            update_inactive,
            value_type,
        } => {
            let grid_arc = grid_of(state, *grid);
            let update = eval_scalar(state, *update_inactive).as_bool();
            let bg = scalar_from_field(eval_scalar(state, *background), *value_type);
            Some(match grid_arc {
                Some(g) => grid::grid_value(std::sync::Arc::new(grid::set_grid_background(
                    &g, bg, update,
                ))),
                None => GeoData::default(),
            })
        }
        VolumeOpInstr::SetGridTransform { grid, transform } => {
            let grid_arc = grid_of(state, *grid);
            let transform = eval_scalar(state, *transform).as_mat4();
            Some(match grid_arc {
                Some(g) => {
                    let (_, updated) = grid::set_grid_transform(&g, transform);
                    grid::grid_value(std::sync::Arc::new(updated))
                }
                None => GeoData::default(),
            })
        }
        VolumeOpInstr::GridClip { grid, min, max } => {
            let grid_arc = grid_of(state, *grid);
            let min =
                bevy_math::IVec3::new(int(state, min[0]), int(state, min[1]), int(state, min[2]));
            let max =
                bevy_math::IVec3::new(int(state, max[0]), int(state, max[1]), int(state, max[2]));
            Some(match grid_arc {
                Some(g) => grid::grid_value(std::sync::Arc::new(grid::grid_clip(&g, min, max))),
                None => GeoData::default(),
            })
        }
        VolumeOpInstr::GridVoxelize { grid } => {
            let grid_arc = grid_of(state, *grid);
            Some(match grid_arc {
                Some(g) => grid::grid_value(std::sync::Arc::new(grid::grid_voxelize(&g))),
                None => GeoData::default(),
            })
        }
        VolumeOpInstr::GridPrune {
            grid,
            mode,
            threshold,
            value_type,
        } => {
            let grid_arc = grid_of(state, *grid);
            let threshold = scalar_from_field(eval_scalar(state, *threshold), *value_type);
            Some(match grid_arc {
                Some(g) => {
                    grid::grid_value(std::sync::Arc::new(grid::grid_prune(&g, *mode, threshold)))
                }
                None => GeoData::default(),
            })
        }
        VolumeOpInstr::GridDilateErode {
            grid,
            steps,
            connectivity,
            tiles,
        } => {
            let grid_arc = grid_of(state, *grid);
            let steps = int(state, *steps);
            Some(match grid_arc {
                Some(g) => grid::grid_value(std::sync::Arc::new(grid::grid_dilate_erode(
                    &g,
                    steps,
                    *connectivity,
                    *tiles,
                ))),
                None => GeoData::default(),
            })
        }
        _ => super::filters::eval_filter_op(state, op),
    }
}
