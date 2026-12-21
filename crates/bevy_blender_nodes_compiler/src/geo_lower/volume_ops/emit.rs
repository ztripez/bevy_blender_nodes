//! Rust code generation, mirroring the interpreter through the same core functions.

use super::{VolumeMeshMode, VolumeOpInstr, fields};
use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as};
use bevy_blender_nodes_core::grid::GridValueType;

use crate::geo_lower::GeoReg;

/// Path of the core grid module in generated code.
pub(super) const GRID: &str = "bevy_blender_nodes::core::grid";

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

fn emit_convert(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    let float = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Float);
    match op {
        VolumeOpInstr::PointsToSdfGrid {
            points,
            radius,
            voxel_size,
        } => {
            let rad = call_field_as(
                *radius,
                kinds,
                RustValKind::Float,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            Some(format!(
                "Arc::new({GRID}::points_to_sdf_grid(&reg_{}, {}, |g, k| {rad}))",
                points.0,
                float(*voxel_size)
            ))
        }
        VolumeOpInstr::MeshToSdfGrid {
            mesh,
            voxel_size,
            band_width,
        } => Some(format!(
            "Arc::new({GRID}::mesh_to_sdf_grid(&reg_{}, {}, {}))",
            mesh.0,
            float(*voxel_size),
            call_scalar_as(*band_width, kinds, RustValKind::Int)
        )),
        VolumeOpInstr::MeshToDensityGrid {
            mesh,
            density,
            voxel_size,
            gradient_width,
        } => Some(format!(
            "Arc::new({GRID}::mesh_to_density_grid(&reg_{}, {}, {}, {}))",
            mesh.0,
            float(*density),
            float(*voxel_size),
            float(*gradient_width)
        )),
        VolumeOpInstr::PointsToVolume {
            points,
            density,
            mode,
            setting,
            radius,
        } => {
            let res = resolution_tokens(*mode, &float(*setting));
            let rad = call_field_as(
                *radius,
                kinds,
                RustValKind::Float,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            Some(format!(
                "Arc::new({GRID}::points_to_volume(&reg_{}, {res}, {}, |g, k| {rad}))",
                points.0,
                float(*density)
            ))
        }
        VolumeOpInstr::MeshToVolume {
            mesh,
            density,
            mode,
            setting,
            interior_band_width,
        } => {
            let res = resolution_tokens(*mode, &float(*setting));
            Some(format!(
                "Arc::new({GRID}::mesh_to_volume(&reg_{}, {}, {res}, {}))",
                mesh.0,
                float(*density),
                float(*interior_band_width)
            ))
        }
        _ => super::filters::emit_filter_op(kinds, op),
    }
}

fn emit_field_to_grid(
    kinds: &[RustValKind],
    topology: GeoReg,
    field: GeoReg,
    value_type: GridValueType,
) -> String {
    let (target, builder) = match value_type {
        GridValueType::Float => (RustValKind::Float, "field_to_grid_float"),
        GridValueType::Int => (RustValKind::Int, "field_to_grid_int"),
        GridValueType::Bool => (RustValKind::Bool, "field_to_grid_bool"),
        GridValueType::Vec3 => (RustValKind::Vec3, "field_to_grid_vec3"),
    };
    let expr = call_field_as(
        field,
        kinds,
        target,
        "&plan.context",
        "AttrDomainIr::Point",
        "k",
    );
    format!(
        "{{ let plan = {GRID}::field_to_grid_context(&reg_{}); if plan.is_null() {{ Arc::new(GeoData::default()) }} else {{ let vals: Vec<_> = (0..plan.sample_count()).map(|k| {expr}).collect(); Arc::new({GRID}::{builder}(&plan, &vals)) }} }}",
        topology.0
    )
}

fn emit_points_and_topo(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    let float = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Float);
    let int = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Int);
    let vec3 = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Vec3);
    match op {
        VolumeOpInstr::CubeGridTopology {
            bounds_min,
            bounds_max,
            resolution,
            min_coord,
        } => {
            let [rx, ry, rz] = resolution.map(int);
            let [mx, my, mz] = min_coord.map(int);
            Some(format!(
                "Arc::new({GRID}::cube_grid_topology({}, {}, [{rx}, {ry}, {rz}], [{mx}, {my}, {mz}]))",
                vec3(*bounds_min),
                vec3(*bounds_max)
            ))
        }
        VolumeOpInstr::FieldToGrid {
            topology,
            field,
            value_type,
        } => Some(emit_field_to_grid(kinds, *topology, *field, *value_type)),
        VolumeOpInstr::GridToPoints {
            grid,
            value_type,
            attr_value,
            attr_x,
            attr_y,
            attr_z,
            attr_is_tile,
            attr_extent,
        } => {
            let opt = |o: &Option<String>| {
                o.as_ref()
                    .map_or_else(|| "None".to_string(), |s| format!("Some({s:?})"))
            };
            Some(format!(
                "Arc::new({GRID}::grid_to_points(&reg_{}, {GRID}::GridValueType::{value_type:?}, &{GRID}::GridToPointsAttrs {{ value: {}, x: {}, y: {}, z: {}, is_tile: {}, extent: {} }}))",
                grid.0,
                opt(attr_value),
                opt(attr_x),
                opt(attr_y),
                opt(attr_z),
                opt(attr_is_tile),
                opt(attr_extent)
            ))
        }
        VolumeOpInstr::DistributePointsInVolume {
            volume,
            mode,
            density,
            seed,
            spacing,
            threshold,
        } => Some(format!(
            "Arc::new({GRID}::distribute_points_in_volume(&reg_{}, {GRID}::DistributeVolumeMode::{mode:?}, {}, {}, {}, {}))",
            volume.0,
            float(*density),
            int(*seed),
            vec3(*spacing),
            float(*threshold)
        )),
        VolumeOpInstr::DistributePointsInGrid {
            grid,
            mode,
            density,
            seed,
            spacing,
            threshold,
        } => Some(format!(
            "Arc::new({GRID}::distribute_points_in_grid(&reg_{}, {GRID}::DistributeVolumeMode::{mode:?}, {}, {}, {}, {}))",
            grid.0,
            float(*density),
            int(*seed),
            vec3(*spacing),
            float(*threshold)
        )),
        _ => super::filters::emit_filter_op(kinds, op),
    }
}

/// Emits a Rust expression producing `Arc<GeoData>` for `op`.
fn type_tokens(ty: GridValueType) -> &'static str {
    fields::value_type_tokens(ty)
}

pub(super) fn select_grid(grid: GeoReg, apply: &str) -> String {
    format!(
        "match {GRID}::socket_grid(&reg_{}) {{ Some(g) => Arc::new({GRID}::grid_value(Arc::new({apply}))), None => Arc::new(GeoData::default()) }}",
        grid.0
    )
}

fn emit_grid_op(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    match op {
        VolumeOpInstr::SetGridBackground {
            grid,
            background,
            update_inactive,
            value_type,
        } => {
            let ty = type_tokens(*value_type);
            let bg = call_field_as(
                *background,
                kinds,
                fields::rust_kind(*value_type),
                "&empty_geo",
                "AttrDomainIr::Point",
                "0",
            );
            let bg_scalar = format!("match ({bg}) {{ v => {GRID}::GridScalar::{ty}(v) }}");
            let update = call_scalar_as(*update_inactive, kinds, RustValKind::Bool);
            Some(select_grid(
                *grid,
                &format!("{GRID}::set_grid_background(&**g, {bg_scalar}, {update})"),
            ))
        }
        VolumeOpInstr::SetGridTransform { grid, transform } => {
            let t = call_scalar_as(*transform, kinds, RustValKind::Mat4);
            Some(select_grid(
                *grid,
                &format!("{GRID}::set_grid_transform(&**g, {t}).1"),
            ))
        }
        VolumeOpInstr::GridClip { grid, min, max } => {
            let i = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Int);
            let min3 = format!(
                "bevy_math::IVec3::new({}, {}, {})",
                i(min[0]),
                i(min[1]),
                i(min[2])
            );
            let max3 = format!(
                "bevy_math::IVec3::new({}, {}, {})",
                i(max[0]),
                i(max[1]),
                i(max[2])
            );
            Some(select_grid(
                *grid,
                &format!("{GRID}::grid_clip(&**g, {min3}, {max3})"),
            ))
        }
        VolumeOpInstr::GridVoxelize { grid } => {
            Some(select_grid(*grid, &format!("{GRID}::grid_voxelize(&**g)")))
        }
        VolumeOpInstr::GridPrune {
            grid,
            mode,
            threshold,
            value_type,
        } => {
            let mode_tok = match mode {
                bevy_blender_nodes_core::grid::GridPruneMode::Inactive => "Inactive",
                bevy_blender_nodes_core::grid::GridPruneMode::Threshold => "Threshold",
                bevy_blender_nodes_core::grid::GridPruneMode::Sdf => "Sdf",
            };
            let ty = type_tokens(*value_type);
            let th = call_field_as(
                *threshold,
                kinds,
                fields::rust_kind(*value_type),
                "&empty_geo",
                "AttrDomainIr::Point",
                "0",
            );
            let th_scalar = format!("{GRID}::GridScalar::{ty}({th})");
            Some(select_grid(
                *grid,
                &format!(
                    "{GRID}::grid_prune(&**g, {GRID}::GridPruneMode::{mode_tok}, {th_scalar})"
                ),
            ))
        }
        VolumeOpInstr::GridDilateErode {
            grid,
            steps,
            connectivity,
            tiles,
        } => {
            let steps_tok = call_scalar_as(*steps, kinds, RustValKind::Int);
            Some(select_grid(
                *grid,
                &format!(
                    "{GRID}::grid_dilate_erode(&**g, {steps_tok}, {GRID}::Connectivity::{connectivity:?}, {GRID}::TilePolicy::{tiles:?})"
                ),
            ))
        }
        _ => super::filters::emit_filter_op(kinds, op),
    }
}

pub(crate) fn emit(kinds: &[RustValKind], op: &VolumeOpInstr) -> String {
    if let Some(expr) = emit_convert(kinds, op)
        .or_else(|| emit_grid_op(kinds, op))
        .or_else(|| emit_points_and_topo(kinds, op))
    {
        return expr;
    }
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
            let resolution = resolution_tokens(*mode, &float(*setting));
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

fn resolution_tokens(mode: VolumeMeshMode, setting: &str) -> String {
    match mode {
        VolumeMeshMode::Grid => format!("{GRID}::VolumeResolution::Grid"),
        VolumeMeshMode::Amount => format!("{GRID}::VolumeResolution::Amount({setting})"),
        VolumeMeshMode::Size => format!("{GRID}::VolumeResolution::Size({setting})"),
    }
}
