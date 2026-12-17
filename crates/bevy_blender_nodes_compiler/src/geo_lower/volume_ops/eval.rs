//! CPU interpreter evaluation.

use super::{VolumeMeshMode, VolumeOpInstr};
use crate::geo_lower::GeoReg;
use crate::interpreter::{
    EvalContext, InterpState, eval_field, eval_geo_reg, eval_scalar, prewarm_geo_deps,
};
use bevy_blender_nodes_core::{GeoData, grid};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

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

/// Evaluates a [`VolumeOpInstr`].
pub(crate) fn eval(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> GeoData {
    if let Some(out) = eval_convert(state, op) {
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
        | VolumeOpInstr::MeshToVolume { .. } => unreachable!("handled in eval_convert"),
    }
}
