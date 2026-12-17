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

/// Evaluates a [`VolumeOpInstr`].
pub(crate) fn eval(state: &mut InterpState<'_>, op: &VolumeOpInstr) -> GeoData {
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
            let setting = float(state, *setting);
            let resolution = match mode {
                VolumeMeshMode::Grid => grid::VolumeResolution::Grid,
                VolumeMeshMode::Amount => grid::VolumeResolution::Amount(setting),
                VolumeMeshMode::Size => grid::VolumeResolution::Size(setting),
            };
            let threshold = float(state, *threshold);
            let adaptivity = float(state, *adaptivity);
            grid::volume_to_mesh(&volume, resolution, threshold, adaptivity)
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
    }
}
