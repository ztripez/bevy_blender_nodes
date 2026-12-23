//! Generated code and the interpreter must produce identical geometry.

use bevy_blender_nodes_compiler::{
    analyze_project, default_param_map, eval_creation_boundary, eval_dynamic_from_boundary,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::AttrDomainIr as Domain;
use bevy_math::{Vec3, Vec4};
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
fn set_position_moves_instance_origins() {
    let geo = both("set_instance_position");
    let none = std::collections::BTreeMap::new();
    let origins: Vec<Vec3> = (0..geo.instances.len())
        .map(|i| geo.instance_origin(i, &none))
        .collect();
    assert_eq!(origins.len(), 9);
    assert!(origins[0].abs_diff_eq(Vec3::new(5., 0., 0.), 1e-6));
    let grid = [-1., 0., 1.];
    for (i, origin) in origins.iter().enumerate().skip(1) {
        let expected = Vec3::new(grid[i / 3], grid[i % 3], 1.);
        assert!(origin.abs_diff_eq(expected, 1e-6), "{i}: {origin}");
    }
    // The cube inside each instance is left alone.
    let bounds = geo.instance_bounds(4, false, &none, &std::collections::BTreeMap::new());
    assert!(bounds.1.abs_diff_eq(Vec3::splat(0.25), 1e-6), "{bounds:?}");
}

#[test]
fn color_alpha_survives_store_and_read() {
    let geo = both("color_alpha");
    let Some(AttrColumn::Color(colors)) = geo.points.attributes.get(&(Domain::Point, "col".into()))
    else {
        panic!("`col` is not a color column")
    };
    assert_eq!(colors.len(), 6);
    assert!(
        colors
            .iter()
            .all(|c| Vec4::from_array(*c).abs_diff_eq(Vec4::new(0.1, 0.2, 0.3, 0.25), 1e-6)),
        "{colors:?}"
    );
    let alpha = geo.points.attributes.get(&(Domain::Point, "alpha".into()));
    assert!(
        matches!(alpha, Some(AttrColumn::Float(v)) if v.iter().all(|a| (a - 0.25).abs() < 1e-6)),
        "{alpha:?}"
    );
}

#[test]
fn color_mix_blends_alpha_like_blender() {
    let geo = both("color_mix_alpha");
    let first = |name| geo.attr_on_domain(Domain::Point, name, 0).as_f32();
    assert!((first("mixed") - 0.5).abs() < 1e-6, "{}", first("mixed"));
    assert!((first("added") - 0.25).abs() < 1e-6, "{}", first("added"));
    for name in ["ramp_alpha", "ramp_color_alpha", "gamma_alpha"] {
        assert!((first(name) - 0.25).abs() < 1e-6, "{name}: {}", first(name));
    }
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
    assert!(!geo.points.positions.is_empty());
}

/// Values read back from Blender 5.2 for the same graph and mesh.
#[test]
fn distribute_on_faces_matches_blender() {
    let geo = both("distribute_on_faces");
    assert_eq!(geo.points.positions.len(), 40);
    for (p, e) in geo.points.positions.iter().zip([
        Vec3::new(0.957_120_4, 0.454_811, 0.0),
        Vec3::new(0.403_261_6, 0.191_800_4, 0.0),
    ]) {
        assert!(p.distance(e) < 1e-5, "{p} vs {e}");
    }
    assert_eq!(
        ints(&geo, Domain::Point, "id")[..3],
        [1_700_034_170, -1_203_392_142, 1_352_022_432]
    );
    let names: Vec<&str> = geo
        .points
        .attributes
        .keys()
        .map(|(_, name)| name.as_str())
        .filter(|name| !name.starts_with('\0'))
        .collect();
    assert_eq!(names, ["id", "n"]);
    match geo.points.attributes.get(&(Domain::Point, "n".to_string())) {
        Some(AttrColumn::Vec3(n)) => assert!(n.iter().all(|v| *v == Vec3::Z)),
        other => panic!("n: {other:?}"),
    }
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
fn grid_edits_agree_and_keep_the_clipped_voxels() {
    let geo = both("grid_edits");
    assert_eq!(geo.points.positions.len(), 64);
    assert_eq!(ints(&geo, Domain::Point, "bg"), vec![2; 64]);
    match geo
        .points
        .attributes
        .get(&(Domain::Point, "valid".to_string()))
    {
        Some(bevy_blender_nodes_core::AttrColumn::Bool(values)) => {
            assert!(values.iter().all(|&v| v));
        }
        other => panic!("valid: expected a boolean column, got {other:?}"),
    }
}

#[test]
fn sample_grid_and_sample_grid_index_agree() {
    let geo = both("sample_grids");
    assert!(
        geo.points
            .attributes
            .contains_key(&(Domain::Point, "s".to_string()))
    );
    assert!(
        geo.points
            .attributes
            .contains_key(&(Domain::Point, "si".to_string()))
    );
}

#[test]
fn grid_dilate_erode_and_voxelize_agree() {
    let geo = both("grid_morphology");
    assert!(!geo.points.positions.is_empty());
}

#[test]
fn advect_sdf_agrees() {
    let geo = both("advect_sdf");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn sdf_booleans_agree() {
    let geo = both("sdf_booleans");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn sdf_filters_agree() {
    let geo = both("sdf_filters");
    assert!(geo.points.face_count() > 0);
}

#[test]
fn grid_derivatives_agree() {
    let geo = both("grid_derivatives");
    assert!(!geo.points.positions.is_empty());
}

#[test]
fn mesh_boolean_solvers_agree() {
    let geo = both("mesh_boolean_solvers");
    let count = |name: &str| match geo.points.attributes.get(&(Domain::Edge, name.to_string())) {
        Some(AttrColumn::Bool(v)) => v.iter().filter(|&&b| b).count(),
        other => panic!("missing {name}: {other:?}"),
    };
    // The notched cube survives the intersection with the original cube.
    assert_eq!(geo.points.face_count(), 9);
    assert_eq!(geo.points.positions.len(), 14);
    assert_eq!(count("cut"), 6);
    // Coincident faces keep the first operand's faces, so no edge separates two operands.
    assert_eq!(count("cut2"), 0);
    assert!(
        geo.points
            .attributes
            .contains_key(&(Domain::Corner, "uv".to_string()))
    );
}

#[test]
fn uv_unwrap_in_a_repeat_zone_sees_each_iterations_positions() {
    let looped = both("repeat_uv_unwrap");
    let unrolled = both("unrolled_uv_unwrap");
    assert_eq!(looped.points.positions, unrolled.points.positions);
    let uvs = |geo: &GeoData| match geo.points.attributes.get(&(Domain::Corner, "uv".into())) {
        Some(AttrColumn::Vec3(v)) => v.clone(),
        other => panic!("missing uv: {other:?}"),
    };
    let (a, b) = (uvs(&looped), uvs(&unrolled));
    assert_eq!(a.len(), 24);
    assert!(
        a.iter().zip(&b).all(|(a, b)| a.abs_diff_eq(*b, 1e-5)),
        "{a:?}\n{b:?}"
    );
}

fn floats(geo: &GeoData, domain: Domain, name: &str) -> Vec<f32> {
    match geo.points.attributes.get(&(domain, name.to_string())) {
        Some(AttrColumn::Float(values)) => values.clone(),
        other => panic!("{name}: expected a float column, got {other:?}"),
    }
}

#[test]
fn output_attribute_is_stored_on_its_domain() {
    let geo = both("output_attribute_corner");
    assert_eq!(
        floats(&geo, Domain::Corner, "corner_x"),
        [0., 1., 1., 0., 1., 3., 3., 1.]
    );
}

#[test]
fn output_attributes_are_evaluated_before_any_is_stored() {
    let geo = both("output_attributes_staged");
    assert_eq!(ints(&geo, Domain::Point, "a"), [0, 1, 2, 3, 4, 5]);
    assert_eq!(ints(&geo, Domain::Point, "b"), [10, 11, 12, 13, 14, 15]);
}

#[test]
fn captured_point_values_adapt_to_the_read_domain() {
    let geo = both("capture_read_on_other_domains");
    // Point x is [0, 1, 3, 0, 1, 3]; faces average their corners' points.
    assert_eq!(floats(&geo, Domain::Face, "face_x"), [0.5, 2.0]);
    assert_eq!(
        floats(&geo, Domain::Corner, "corner_x"),
        [0., 1., 1., 0., 1., 3., 3., 1.]
    );
}

#[test]
fn star_outer_points_selection_stays_anonymous() {
    let geo = both("star_outer_points");
    let curves = geo.curves.as_deref();
    let Some(spline) = curves.and_then(|c| c.splines.first()) else {
        panic!("expected a star spline")
    };
    let names: Vec<&str> = spline
        .attributes
        .keys()
        .map(|(_, name)| name.as_str())
        .filter(|name| !name.starts_with('\0'))
        .collect();
    assert_eq!(names, ["outer"]);
    let outer: Vec<bool> = (0..6)
        .map(|i| geo.attr_on_domain(Domain::Point, "outer", i).as_bool())
        .collect();
    assert_eq!(outer, [true, false, true, false, true, false]);
}

/// Blender 5.2: the body moves the points by the vector captured outside the closure (+1 in z),
/// and the positions it captures there are read after the closure, below the final +1.
#[test]
fn closure_bodies_share_anonymous_attributes() {
    let geo = both("closure_anonymous_attributes");
    let moved = match geo
        .points
        .attributes
        .get(&(Domain::Point, "moved".to_string()))
    {
        Some(AttrColumn::Vec3(v)) => v.clone(),
        other => panic!("moved: {other:?}"),
    };
    for (p, m) in geo.points.positions.iter().zip(&moved) {
        assert!((p.z - 2.0).abs() < 1e-6, "position {p}");
        assert_eq!(*m, Vec3::new(p.x, p.y, 1.0));
    }
}

/// Blender 5.2 evaluates the self-recursive closure 99 times (stack limit 100, the modifier
/// context included) before the innermost evaluation becomes pass-through: z rises by 1.98.
#[test]
fn closure_recursion_stops_at_blenders_stack_limit() {
    let geo = both("closure_recursion");
    for p in &geo.points.positions {
        assert!((p.z - 1.98).abs() < 1e-4, "position {p}");
    }
}

/// Blender 5.2 (level 2, Quality 1): the free corner of a 2 m quad sits at its first boundary
/// refinement, 0.25 in from each side, not at the level-2 limit.
#[test]
fn subdivision_corner_follows_quality() {
    let geo = both("subdivision_quality");
    let corner = geo.points.positions[0];
    assert!(
        corner.abs_diff_eq(Vec3::new(-0.75, -0.75, 0.0), 1e-6),
        "corner {corner}"
    );
}

/// Blender 5.2 Object Info reads the evaluated object: the modifier on `Source` lifts it by
/// the (0, 0, 2) its `Offset` input holds.
#[test]
fn object_info_runs_the_objects_modifier() {
    let geo = both("object_info_modifier");
    assert_eq!(geo.points.positions.len(), 6);
    for p in &geo.points.positions {
        assert!((p.z - 2.0).abs() < 1e-6, "position {p}");
    }
}

#[test]
fn pick_instance_defaults_to_the_point_index() {
    // Points 0, 2 and 4 take the cube (8 vertices), 1, 3 and 5 the quads (6 vertices).
    let geo = both("pick_instance_by_index");
    assert_eq!(geo.points.positions.len(), 3 * 8 + 3 * 6);
}

#[test]
fn instance_on_points_reaches_nested_instances() {
    // Each of the six nested cubes gets a cube on its eight corners; the quads add six more.
    let geo = both("instance_on_nested_points");
    assert_eq!(geo.points.positions.len(), 6 * 8 * 8 + 6 * 8);
    // The existing (nested) instances come first, as in Blender's `foreach_real_geometry`.
    let first = geo.points.positions[0];
    assert!((first.x + 0.25).abs() < 1e-6, "first position {first}");
}

#[test]
fn index_switch_past_its_items_gives_the_default() {
    let geo = both("index_switch_out_of_range");
    assert_eq!(ints(&geo, Domain::Point, "picked"), [7, 9, 0, 0, 0, 0]);
}

#[test]
fn mesh_line_end_points_reach_the_offset_socket() {
    let geo = both("mesh_line_end_points");
    let z: Vec<f32> = geo.points.positions.iter().map(|p| p.z).collect();
    assert_eq!(z, [0.0, 1.0, 2.0]);
}

#[test]
fn instance_on_points_reaches_curve_control_points() {
    // Six quad points, then the line's two control points at z = 5, eight vertices each.
    let geo = both("instance_on_curve_points");
    assert_eq!(geo.points.positions.len(), (6 + 2) * 8);
    let lifted = geo.points.positions.iter().filter(|p| p.z > 4.0).count();
    assert_eq!(lifted, 2 * 8);
    assert!(geo.points.positions[..6 * 8].iter().all(|p| p.z < 1.0));
}

#[test]
fn material_index_reaches_instanced_meshes() {
    // Six cubes, each with its own face indices 0..6 as material indices.
    let geo = both("material_index_on_instances");
    let expected: Vec<u16> = (0..6).flat_map(|_| 0..6).collect();
    assert_eq!(geo.points.face_materials, expected);
}

#[test]
fn vectors_become_the_mean_of_their_components_in_float_sockets() {
    let geo = both("vector_to_float");
    let mean = floats(&geo, Domain::Point, "mean");
    let expected = [0.0, 1.0 / 3.0, 1.0, 1.0 / 3.0, 2.0 / 3.0, 4.0 / 3.0];
    for (got, want) in mean.iter().zip(expected) {
        assert!((got - want).abs() < 1e-6, "{mean:?}");
    }
}
