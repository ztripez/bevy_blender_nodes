//! Rust code generation, mirroring the interpreter through the same core functions.

use super::{GridFilter, SdfFilter, VolumeMeshMode, VolumeOpInstr};
use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as};
use bevy_blender_nodes_core::grid::GridValueType;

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
        _ => None,
    }
}

fn emit_field_to_grid(
    kinds: &[RustValKind],
    topology: GeoReg,
    field: GeoReg,
    value_type: GridValueType,
) -> String {
    let plan = format!("{GRID}::field_to_grid_context(&reg_{})", topology.0);
    fill_grid(kinds, &plan, field, value_type)
}

/// `VolumeOpInstr::GridFunction`, as `eval_grid_function` evaluates it.
fn emit_grid_function(
    kinds: &[RustValKind],
    inputs: &[GeoReg],
    field: GeoReg,
    value_type: GridValueType,
) -> String {
    let named: Vec<String> = inputs
        .iter()
        .map(|r| format!("({:?}, &*reg_{})", super::grid_function_column(*r), r.0))
        .collect();
    let plan = format!("{GRID}::grid_function_context(&[{}])", named.join(", "));
    fill_grid(kinds, &plan, field, value_type)
}

/// The grid of `field` evaluated at every sample of the plan `plan` builds.
fn fill_grid(
    kinds: &[RustValKind],
    plan: &str,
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
        "{{ let plan = {plan}; if plan.is_null() {{ Arc::new(GeoData::default()) }} else {{ let vals: Vec<_> = (0..plan.sample_count()).map(|k| {expr}).collect(); Arc::new({GRID}::{builder}(&plan, &vals)) }} }}"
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
        VolumeOpInstr::GridFunction {
            inputs,
            field,
            value_type,
        } => Some(emit_grid_function(kinds, inputs, *field, *value_type)),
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
        _ => None,
    }
}

/// A `GridValue` of `value_type` from a scalar register.
fn grid_value(kinds: &[RustValKind], reg: GeoReg, value_type: GridValueType) -> String {
    let kind = match value_type {
        GridValueType::Float => RustValKind::Float,
        GridValueType::Int => RustValKind::Int,
        GridValueType::Bool => RustValKind::Bool,
        GridValueType::Vec3 => RustValKind::Vec3,
    };
    format!(
        "{GRID}::GridValue::{value_type:?}({})",
        call_scalar_as(reg, kinds, kind)
    )
}

fn emit_grid_edit(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    let int = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Int);
    match op {
        VolumeOpInstr::ConvertGrid { grid, value_type } => Some(format!(
            "Arc::new({GRID}::convert_grid(&reg_{}, {GRID}::GridValueType::{value_type:?}))",
            grid.0
        )),
        VolumeOpInstr::SetGridBackground {
            grid,
            value_type,
            background,
            update_inactive,
        } => Some(format!(
            "Arc::new({GRID}::set_grid_background(&reg_{}, {}, {}))",
            grid.0,
            grid_value(kinds, *background, *value_type),
            call_scalar_as(*update_inactive, kinds, RustValKind::Bool)
        )),
        VolumeOpInstr::SetGridTransform { grid, transform } => Some(format!(
            "Arc::new({GRID}::set_grid_transform(&reg_{}, {}))",
            grid.0,
            call_scalar_as(*transform, kinds, RustValKind::Mat4)
        )),
        VolumeOpInstr::PruneGrid {
            grid,
            value_type,
            mode,
            threshold,
        } => Some(format!(
            "Arc::new({GRID}::prune_grid(&reg_{}, {GRID}::PruneMode::{mode:?}, {}))",
            grid.0,
            grid_value(kinds, *threshold, *value_type)
        )),
        VolumeOpInstr::ClipGrid { grid, min, max } => {
            let [a, b, c] = min.map(int);
            let [d, e, f] = max.map(int);
            Some(format!(
                "Arc::new({GRID}::clip_grid(&reg_{}, bevy_math::IVec3::new({a}, {b}, {c}), bevy_math::IVec3::new({d}, {e}, {f})))",
                grid.0
            ))
        }
        VolumeOpInstr::DilateErode {
            grid,
            connectivity,
            policy,
            steps,
        } => Some(format!(
            "Arc::new({GRID}::dilate_erode_grid(&reg_{}, {GRID}::Connectivity::{connectivity:?}, {GRID}::TilePolicy::{policy:?}, {}))",
            grid.0,
            int(*steps)
        )),
        VolumeOpInstr::Voxelize { grid } => {
            Some(format!("Arc::new({GRID}::voxelize_grid(&reg_{}))", grid.0))
        }
        VolumeOpInstr::Filter {
            grid,
            filter,
            width,
            iterations,
        } => Some(format!(
            "Arc::new({GRID}::{}(&reg_{}, {}, {}))",
            match filter {
                GridFilter::Mean => "grid_mean",
                GridFilter::Median => "grid_median",
            },
            grid.0,
            int(*width),
            int(*iterations)
        )),
        VolumeOpInstr::SdfFilter {
            grid,
            filter,
            amount,
            iterations,
        } => Some(emit_sdf_filter(kinds, *grid, *filter, *amount, *iterations)),
        VolumeOpInstr::Derivative { grid, op } => Some(format!(
            "Arc::new({GRID}::{}(&reg_{}))",
            op.function(),
            grid.0
        )),
        _ => None,
    }
}

fn emit_sdf_filter(
    kinds: &[RustValKind],
    grid: GeoReg,
    filter: SdfFilter,
    amount: GeoReg,
    iterations: GeoReg,
) -> String {
    let int = |r: GeoReg| call_scalar_as(r, kinds, RustValKind::Int);

    let g = grid.0;
    let i = int(iterations);
    match filter {
        SdfFilter::Offset => format!(
            "Arc::new({GRID}::sdf_grid_offset(&reg_{g}, {}))",
            call_scalar_as(amount, kinds, RustValKind::Float)
        ),
        SdfFilter::Mean => {
            format!(
                "Arc::new({GRID}::sdf_grid_mean(&reg_{g}, {}, {i}))",
                int(amount)
            )
        }
        SdfFilter::Median => format!(
            "Arc::new({GRID}::sdf_grid_median(&reg_{g}, {}, {i}))",
            int(amount)
        ),
        SdfFilter::Laplacian => {
            format!("Arc::new({GRID}::sdf_grid_laplacian(&reg_{g}, {i}))")
        }
        SdfFilter::MeanCurvature => {
            format!("Arc::new({GRID}::sdf_grid_mean_curvature(&reg_{g}, {i}))")
        }
        SdfFilter::Fillet => format!("Arc::new({GRID}::sdf_grid_fillet(&reg_{g}, {i}))"),
    }
}

fn emit_boolean_or_advect(kinds: &[RustValKind], op: &VolumeOpInstr) -> Option<String> {
    if let VolumeOpInstr::Advect {
        grid,
        velocity,
        time_step,
        scheme,
        limiter,
    } = op
    {
        return Some(format!(
            "Arc::new({GRID}::advect_grid(&reg_{}, &reg_{}, {}, {GRID}::AdvectScheme::{scheme:?}, \
             {GRID}::AdvectLimiter::{limiter:?}))",
            grid.0,
            velocity.0,
            call_scalar_as(*time_step, kinds, RustValKind::Float)
        ));
    }
    let VolumeOpInstr::SdfBoolean { grids, operation } = op else {
        return None;
    };
    let grids: Vec<String> = grids
        .iter()
        .map(|r| format!("(*reg_{}).clone()", r.0))
        .collect();
    Some(format!(
        "Arc::new({GRID}::sdf_grid_boolean(&[{}], {GRID}::CsgOperation::{operation:?}))",
        grids.join(", ")
    ))
}

/// Emits a Rust expression producing `Arc<GeoData>` for `op`.
pub(crate) fn emit(kinds: &[RustValKind], op: &VolumeOpInstr) -> String {
    if let Some(expr) = emit_convert(kinds, op)
        .or_else(|| emit_points_and_topo(kinds, op))
        .or_else(|| emit_grid_edit(kinds, op))
        .or_else(|| emit_boolean_or_advect(kinds, op))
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

fn resolution_tokens(mode: VolumeMeshMode, setting: &str) -> String {
    match mode {
        VolumeMeshMode::Grid => format!("{GRID}::VolumeResolution::Grid"),
        VolumeMeshMode::Amount => format!("{GRID}::VolumeResolution::Amount({setting})"),
        VolumeMeshMode::Size => format!("{GRID}::VolumeResolution::Size({setting})"),
    }
}
