//! Rust code generation, mirroring the interpreter through the same core functions.

use super::{VolumeMeshMode, VolumeOpInstr};
use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as};
use crate::geo_lower::GeoReg;

/// Path of the core grid module in generated code.
const GRID: &str = "bevy_blender_nodes::core::grid";

fn volume_cube(
    kinds: &[RustValKind],
    density: GeoReg,
    background: GeoReg,
    resolution: [GeoReg; 3],
    bounds: [GeoReg; 2],
) -> String {
    let [x, y, z] = resolution.map(|r| call_scalar_as(r, kinds, RustValKind::Int));
    let [min, max] = bounds.map(|r| call_scalar_as(r, kinds, RustValKind::Vec3));
    let background = call_scalar_as(background, kinds, RustValKind::Float);
    let density = call_field_as(
        density,
        kinds,
        RustValKind::Float,
        "&context",
        "AttrDomainIr::Point",
        "k",
    );
    format!(
        "{{ let (res, lo, hi) = ([{x}, {y}, {z}], {min}, {max}); let context = {GRID}::volume_cube_context(res, lo, hi); let densities: Vec<f32> = (0..context.points.positions.len()).map(|k| {density}).collect(); Arc::new({GRID}::volume_cube(&densities, res, lo, hi, {background})) }}"
    )
}

/// Emits a Rust expression producing `Arc<GeoData>` for `op`.
pub(crate) fn emit(kinds: &[RustValKind], op: &VolumeOpInstr) -> String {
    let float = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Float);
    match op {
        VolumeOpInstr::EmptyVolume | VolumeOpInstr::EmptyGrid => {
            "Arc::new(GeoData::default())".to_string()
        }
        VolumeOpInstr::VolumeCube {
            density,
            background,
            resolution,
            min,
            max,
        } => volume_cube(kinds, *density, *background, *resolution, [*min, *max]),
        VolumeOpInstr::VolumeToMesh {
            volume,
            mode,
            setting,
            threshold,
            adaptivity,
        } => {
            let resolution = match mode {
                VolumeMeshMode::Grid => format!("{GRID}::VolumeResolution::Grid"),
                VolumeMeshMode::Amount => {
                    format!("{GRID}::VolumeResolution::Amount({})", float(*setting))
                }
                VolumeMeshMode::Size => {
                    format!("{GRID}::VolumeResolution::Size({})", float(*setting))
                }
            };
            format!(
                "Arc::new({GRID}::volume_to_mesh(&reg_{}, {resolution}, {}, {}))",
                volume.0,
                float(*threshold),
                float(*adaptivity)
            )
        }
        VolumeOpInstr::GridToMesh {
            grid,
            threshold,
            adaptivity,
        } => format!(
            "Arc::new({GRID}::socket_grid_to_mesh(&reg_{}, {}, {}))",
            grid.0,
            float(*threshold),
            float(*adaptivity)
        ),
        VolumeOpInstr::StoreNamedGrid { volume, name, grid } => format!(
            "Arc::new({GRID}::store_named_grid((*reg_{}).clone(), {name:?}, &reg_{}))",
            volume.0, grid.0
        ),
        VolumeOpInstr::RemoveNamedGrid {
            volume,
            name,
            remove,
        } => format!(
            "Arc::new({GRID}::remove_named_grid((*reg_{}).clone(), {name:?}, {}))",
            volume.0,
            call_scalar_as(*remove, kinds, RustValKind::Bool)
        ),
        VolumeOpInstr::NamedGrid {
            volume,
            name,
            value_type,
        } => format!(
            "Arc::new({GRID}::named_grid(&reg_{}, {name:?}, {GRID}::GridValueType::{value_type:?}))",
            volume.0
        ),
    }
}
