//! Generated code and the interpreter must produce identical geometry.

use bevy_blender_nodes_compiler::{
    analyze_project, default_param_map, eval_creation_boundary, eval_dynamic_from_boundary,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::AttrDomainIr as Domain;
use bevy_math::Vec3;
use codegen_behaviour::{cases, generated};

/// Interpreted geometry of fixture `name`, after checking that the generated plugin agrees.
fn both(name: &str) -> GeoData {
    let case = cases::all()
        .into_iter()
        .find(|c| c.project.asset_name == name);
    let Some(case) = case else {
        panic!("unknown fixture {name}")
    };
    let project = case.project;
    let bundle = analyze_project(&project);
    let params = default_param_map(&project);
    let boundary = eval_creation_boundary(&bundle, &params);
    let interpreted = eval_dynamic_from_boundary(&bundle, &boundary, &params);
    let generated = generated(name).unwrap_or_default();
    assert_eq!(
        format!("{generated:#?}"),
        format!("{interpreted:#?}"),
        "generated code differs from the interpreter for {name}"
    );
    interpreted
}

fn ints(geo: &GeoData, domain: Domain, name: &str) -> Vec<i32> {
    match geo.points.attributes.get(&(domain, name.to_string())) {
        Some(AttrColumn::Int(values)) => values.clone(),
        other => panic!("{name}: expected an integer column, got {other:?}"),
    }
}

#[test]
fn split_edges_duplicates_the_vertices_of_selected_edges() {
    let geo = both("split_edges");
    assert_eq!(geo.points.positions.len(), 8);
    assert_eq!(geo.points.edges.len(), 8);
}

#[test]
fn field_at_index_reads_other_elements() {
    let geo = both("field_at_index");
    assert_eq!(ints(&geo, Domain::Point, "picked"), [15, 14, 13, 12, 0, 0]);
    let moved = geo
        .points
        .attributes
        .get(&(Domain::Point, "moved".to_string()));
    assert!(
        matches!(moved, Some(AttrColumn::Vec3(v)) if v.first() == Some(&Vec3::new(3., 1., 0.))),
        "point 0 reads the position of point 5: {moved:?}"
    );
}

#[test]
fn index_of_nearest_searches_within_the_group() {
    let geo = both("index_of_nearest");
    assert_eq!(ints(&geo, Domain::Point, "near"), [1, 0, 1, 4, 3, 0]);
}

#[test]
fn for_each_element_returns_main_and_generated_geometry() {
    let geo = both("for_each");
    assert_eq!(geo.points.face_offsets.len() - 1, 4);
    assert_eq!(ints(&geo, Domain::Face, "main")[..2], [7, 9]);
}

#[test]
fn string_join_follows_socket_order() {
    let geo = both("string_join");
    assert_eq!(ints(&geo, Domain::Point, "found"), [5; 6]);
}

#[test]
fn checker_outputs_its_colors() {
    let geo = both("checker_color");
    let color = geo
        .points
        .attributes
        .get(&(Domain::Point, "color".to_string()));
    assert!(
        matches!(color, Some(AttrColumn::Vec3(v)) if v[..2] == [Vec3::X, Vec3::Y]),
        "{color:?}"
    );
}

#[test]
fn attribute_statistic_reduces_each_component() {
    let geo = both("vector_statistic");
    let largest = geo
        .points
        .attributes
        .get(&(Domain::Point, "largest".to_string()));
    assert!(
        matches!(largest, Some(AttrColumn::Vec3(v)) if v.first() == Some(&Vec3::new(3., 1., 0.))),
        "{largest:?}"
    );
}

#[test]
fn curve_handle_edits_and_fields_agree() {
    let geo = both("curve_handles");
    let sorted = |i| geo.attr_on_domain(Domain::Point, "sorted", i).as_i32();
    // Curve 0 has a second point; curve 1 does not exist.
    assert_eq!([sorted(0), sorted(1)], [1, 0]);
}

#[test]
fn curve_nurbs_settings_agree() {
    let geo = both("curve_nurbs");
    let orders: Vec<_> = geo
        .curves
        .iter()
        .flat_map(|c| c.splines.iter().map(|s| s.nurbs_order))
        .collect();
    assert_eq!(orders, [3]);
}

#[test]
fn instance_transforms_bounds_and_references_agree() {
    let geo = both("instance_fields");
    assert_eq!(geo.instances.len(), 6);
    let read = |name| geo.attr_on_domain(Domain::Instance, name, 5);
    assert!(
        read("moved")
            .as_vec3()
            .abs_diff_eq(Vec3::new(1., 2., 3.), 1e-5)
    );
    assert!(read("top").as_vec3().abs_diff_eq(Vec3::splat(0.5), 1e-5));
    assert_eq!(read("reference").as_i32(), 0);
}

#[test]
fn split_to_instances_makes_one_instance_per_group() {
    let geo = both("split_instances");
    let group = |i| geo.attr_on_domain(Domain::Instance, "group", i).as_i32();
    assert_eq!(geo.instances.len(), 2);
    assert_eq!([group(0), group(1)], [0, 1]);
}

#[test]
fn geometry_components_and_pass_through_nodes_agree() {
    let geo = both("components");
    assert_eq!(geo.points.positions.len(), 6);
    let flag = |name| geo.attr_on_domain(Domain::Point, name, 0).as_bool();
    assert!(flag("exists"));
    assert!(!flag("viewport"));
}

#[test]
fn interpolated_curves_copy_a_single_guide_to_every_point() {
    let geo = both("interpolate_curves");
    let splines = geo.curves.iter().flat_map(|c| &c.splines);
    let roots: Vec<_> = splines
        .clone()
        .filter_map(|s| s.control_positions.first().copied())
        .collect();
    assert_eq!(roots, geo_roots());
    for spline in splines {
        let last = spline.control_positions.last().copied().unwrap_or_default();
        let first = spline
            .control_positions
            .first()
            .copied()
            .unwrap_or_default();
        assert!((last - first).abs_diff_eq(Vec3::new(3., 0., 0.), 1e-5));
    }
    let weight = geo.attr_on_domain(Domain::Curve, "weight", 5).as_f32();
    assert!((weight - 1.0).abs() < 1e-6);
}

/// Vertices of the two quads the fixtures run on.
fn geo_roots() -> Vec<Vec3> {
    [[0., 0.], [1., 0.], [3., 0.], [0., 1.], [1., 1.], [3., 1.]]
        .map(|[x, y]| Vec3::new(x, y, 0.))
        .to_vec()
}

#[test]
fn set_position_offsets_curves_without_a_position_input() {
    let geo = both("curve_offset");
    let start = geo.domain_position(Domain::Point, 0);
    assert!(start.abs_diff_eq(Vec3::Y, 1e-6), "{start}");
}

#[test]
fn splitting_curve_points_keeps_them_in_their_groups() {
    let geo = both("split_curve_points");
    assert_eq!(geo.instances.len(), 2);
}

#[test]
fn random_integers_and_vectors_match_blender() {
    use bevy_blender_nodes_core::blender_hash::{random_value_int, random_value_vec3};
    // A root position Blender stores in the `group_mismatch` fixture (seed 0).
    let point = random_value_vec3(Vec3::ZERO, Vec3::ONE, 0, 0);
    assert!(point.abs_diff_eq(Vec3::new(0.6111, 0.1858, 0.0413), 1e-4));
    assert_eq!(random_value_int(10, 10, 3, 0), 10);
}

#[test]
fn random_booleans_match_blender() {
    // Blender 5.2, probability 0.5, seed 0, IDs 0 to 9.
    let picked: Vec<_> = (0..10)
        .filter(|&id| bevy_blender_nodes_core::blender_hash::random_value_bool(0.5, id, 0))
        .collect();
    assert_eq!(picked, [1, 2, 8]);
}

#[test]
fn a_volume_cube_meshes_at_a_voxel_amount() {
    let geo = both("volume_sphere");
    assert!(geo.points.face_count() > 0);
    assert!(geo.named_grids.is_empty());
}

#[test]
fn a_named_grid_round_trips_to_a_mesh() {
    let geo = both("named_grid_sphere");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn proximity_and_sample_surface_agree() {
    let geo = both("proximity_and_sample_surface");
    let valid = geo
        .points
        .attributes
        .get(&(Domain::Point, "pvalid".to_string()));
    assert_eq!(
        valid,
        Some(&AttrColumn::Bool(vec![true; 6])),
        "proximity valid: {valid:?}"
    );
    let svalid = geo
        .points
        .attributes
        .get(&(Domain::Point, "svalid".to_string()));
    assert_eq!(
        svalid,
        Some(&AttrColumn::Bool(vec![true; 6])),
        "sample surface valid: {svalid:?}"
    );
}

#[test]
fn raycast_and_sample_uv_agree() {
    let geo = both("raycast_and_sample_uv");
    assert_eq!(
        geo.points
            .attributes
            .get(&(Domain::Point, "hit".to_string())),
        Some(&AttrColumn::Bool(vec![
            true, true, false, true, true, false
        ]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(Domain::Point, "uvok".to_string())),
        Some(&AttrColumn::Bool(vec![true; 6]))
    );
}

#[test]
fn convex_hull_and_normals_agree() {
    let geo = both("convex_hull_and_normals");
    assert_eq!(geo.points.face_count(), 1);
    assert_eq!(geo.points.positions.len(), 4);
    assert_eq!(
        geo.points
            .attributes
            .get(&(Domain::Point, "out_n".to_string())),
        Some(&AttrColumn::Vec3(vec![Vec3::Z; 4]))
    );
}

#[test]
fn edge_paths_and_curves_agree() {
    let geo = both("edge_paths_and_curves");
    let Some(curves) = geo.curves else {
        panic!("expected curve");
    };
    assert_eq!(curves.splines.len(), 1);
    assert_eq!(curves.splines[0].control_point_count, 4);
}

#[test]
fn cluster_nodes_agree() {
    let geo = both("cluster_nodes");
    assert_eq!(ints(&geo, Domain::Point, "dist_id"), [0, 0, 2, 0, 4, 2]);
}

#[test]
fn uv_nodes_agree() {
    let geo = both("uv_nodes");
    let Some(AttrColumn::Vec3(uvs)) = geo
        .points
        .attributes
        .get(&(Domain::Corner, "uv_out".to_string()))
    else {
        panic!("missing uv_out");
    };
    assert_eq!(uvs.len(), 8);
    assert!(uvs.iter().all(|v| {
        v.x >= 0.199 && v.x <= 0.801 && v.y >= 0.199 && v.y <= 0.801 && v.z.abs() < 1e-6
    }));
    let Some(AttrColumn::Vec3(tans)) = geo
        .points
        .attributes
        .get(&(Domain::Corner, "tan_out".to_string()))
    else {
        panic!("missing tan_out");
    };
    assert_eq!(tans.len(), 8);
    assert!(tans.iter().all(|v| v.length() > 0.9 && v.z.abs() < 1e-4));
}

#[test]
fn points_to_sdf_and_volume_mesh_cleanly() {
    let geo = both("points_to_sdf_and_volume");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn mesh_to_sdf_density_and_volume_mesh_cleanly() {
    let geo = both("mesh_to_sdf_density_and_volume");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn cube_topology_field_to_grid_and_grid_to_points_agree() {
    let geo = both("cube_field_grid_to_points");
    assert_eq!(geo.points.positions.len(), 216);
}

#[test]
fn distribute_points_in_volume_and_grid_agree() {
    let geo = both("distribute_in_volume_and_grid");
    assert_ne!(geo.points.positions, [] as [Vec3; 0]);
}

#[test]
fn mesh_w4_scale_boolean_and_bevel_agree() {
    let scaled = both("mesh_w4_scale_elements");
    assert_eq!(scaled.points.positions.len(), 8);
    let max_y = scaled
        .points
        .positions
        .iter()
        .map(|p| p.y.abs())
        .fold(0.0_f32, f32::max);
    assert!(
        (max_y - 0.5).abs() < 1e-4,
        "expected y scaled to ±0.5, got {max_y}"
    );

    let boolean = both("mesh_w4_boolean");
    assert_eq!(
        boolean.points.face_count(),
        9,
        "cube - corner cube = 9 faces"
    );
    assert_eq!(boolean.points.positions.len(), 14);
    assert_eq!(boolean.points.edges.len(), 21);

    let beveled = both("mesh_w4_bevel");
    assert!(beveled.points.face_count() > 6, "bevel must add faces");
    assert!(matches!(
        beveled.points.attributes.get(&(Domain::Face, "is_edge_face".into())),
        Some(AttrColumn::Bool(flags)) if flags.iter().any(|&b| b)
    ));
    assert!(matches!(
        beveled.points.attributes.get(&(Domain::Face, "is_vert_face".into())),
        Some(AttrColumn::Bool(flags)) if flags.iter().any(|&b| b)
    ));
}

#[test]
fn grid_dilate_and_erode_agree() {
    let geo = both("grid_dilate_erode");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn grid_mean_and_median_agree() {
    assert!(both("grid_mean").points.face_count() > 0);
    assert!(both("grid_median").points.face_count() > 0);
}

#[test]
fn grid_advect_agrees() {
    let geo = both("grid_advect");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn grid_differential_ops_agree() {
    assert_ne!(both("grid_gradient").points.positions, [] as [Vec3; 0]);
    assert_ne!(both("grid_laplacian").points.positions, [] as [Vec3; 0]);
    assert_ne!(both("grid_divergence").points.positions, [] as [Vec3; 0]);
    let curl = both("grid_curl");
    assert_ne!(curl.points.positions, [] as [Vec3; 0]);
}

#[test]
fn sdf_grid_boolean_agrees() {
    let geo = both("sdf_grid_boolean");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn sdf_grid_filters_agree() {
    for name in [
        "sdf_grid_fillet",
        "sdf_grid_laplacian",
        "sdf_grid_mean",
        "sdf_grid_mean_curvature",
        "sdf_grid_median",
        "sdf_grid_offset",
    ] {
        assert!(both(name).points.face_count() > 0, "{name}");
    }
}

#[test]
fn grease_pencil_ops_and_layers_agree() {
    let geo = both("grease_pencil_ops_and_layers");
    let Some(gp) = geo.grease_pencil.as_deref() else {
        panic!("expected Grease Pencil component");
    };
    assert_eq!(gp.layer_count(), 2);
    assert_eq!(
        gp.attributes.get("n_layers"),
        Some(&AttrColumn::Int(vec![2, 2]))
    );
}

#[test]
fn list_broadcast_ops_agree() {
    let geo = both("list_broadcast_ops");
    assert_eq!(
        geo.points
            .attributes
            .get(&(Domain::Point, "list_val".to_string())),
        Some(&AttrColumn::Float(vec![10., 11., 12., 10., 11., 12.]))
    );
}

#[test]
fn spatial_scene_strings_and_enable_agree() {
    let geo = both("spatial_scene_strings_and_enable");
    assert_eq!(ints(&geo, Domain::Point, "val_i")[0], 42);
}

#[test]
fn spatial_scene_color_and_instances_agree() {
    let geo = both("spatial_scene_color_and_instances");
    assert_eq!(geo.points.positions.len(), 1);
    assert!((geo.points.positions[0] - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-4);
}

#[test]
fn spatial_scene_image_bone_camera_text_agree() {
    let geo = both("spatial_scene_image_bone_camera_text");
    assert_eq!(geo.points.positions.len(), 8);
}
