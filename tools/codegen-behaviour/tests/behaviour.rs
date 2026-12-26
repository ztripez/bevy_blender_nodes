//! Generated code and the interpreter must produce identical geometry.

use bevy::{MinimalPlugins, prelude::*};
use bevy_blender_nodes::{
    ComputedNodeOutput, ProceduralInputGeometry, RebuildMode, RebuildPending,
};
use bevy_blender_nodes_compiler::{
    CompiledAssetBundle, RegionCache, analyze_project, default_param_map, eval_regions,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::{
    AttrDomainIr as Domain, AttributeValuesIr, MeshIr, NamedAttributeIr, ProjectIr,
};
use bevy_math::{Mat4, Quat, Vec2, Vec3, Vec4};
use codegen_behaviour::{
    cases::{self, input_geometry::polygon},
    generated, generated_with_input, lot,
};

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
    let mut boundary = RegionCache::default();
    eval_regions(&bundle, &mut boundary, &params);
    let interpreted = eval_regions(&bundle, &mut boundary, &params);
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

/// Every column named `name`, with its domain.
fn columns<'a>(geo: &'a GeoData, name: &str) -> Vec<(Domain, &'a AttrColumn)> {
    let attributes = geo.points.attributes.iter();
    attributes
        .filter(|((_, key), _)| key == name)
        .map(|((domain, _), column)| (*domain, column))
        .collect()
}

#[test]
fn a_join_reads_an_attribute_of_two_domains_on_one() {
    let geo = both("join_attribute_on_two_domains");
    let mix = [0., 1., 2., 3., 4., 5., 6., 2., 4., 2., 4., 2., 3., 4.];
    assert_eq!(
        columns(&geo, "mix"),
        [(Domain::Edge, &AttrColumn::Float(mix.to_vec()))]
    );
    let [(Domain::Point, AttrColumn::Float(seen))] = columns(&geo, "seen")[..] else {
        panic!("seen is not a number on the points")
    };
    assert_eq!(seen[6..], [2., 3., 4., 2., 3., 4.]);
}

#[test]
fn realizing_settles_an_attribute_of_the_mesh_and_of_the_instance() {
    let geo = both("realize_attribute_of_mesh_and_instance");
    // The mesh has its own values. The instances still move them to points, as vectors.
    let one = [2., 3., 4., 2., 3., 4.].map(Vec3::splat);
    assert_eq!(
        columns(&geo, "mix"),
        [(Domain::Point, &AttrColumn::Vec3(one.repeat(6)))]
    );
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

/// Blender's matrix updates (`node_geo_rotate_instances.cc`, `node_geo_scale_instances.cc`).
fn blender_pivot_edits(position: Vec3) -> Mat4 {
    use std::f32::consts::FRAC_PI_2;
    let at = Mat4::from_translation;
    let euler = |e: Vec3| Quat::from_euler(bevy_math::EulerRot::ZYX, e.z, e.y, e.x);
    let mut m = Mat4::from_scale_rotation_translation(
        Vec3::new(1.0, 1.5, 0.5),
        euler(Vec3::new(0.3, 0.2, 0.1)),
        position,
    );
    // Local scale: M * T(c) * S(s) * T(-c).
    let c = Vec3::X;
    m = m * at(c) * Mat4::from_scale(Vec3::new(2.0, 1.0, 0.5)) * at(-c);
    // Local rotation about the instance's own axes and the transformed pivot.
    let e = Vec3::new(0.4, 0.0, FRAC_PI_2);
    let axis = |v: bevy_math::Vec4| v.truncate().normalize();
    let turn = Quat::from_axis_angle(axis(m.z_axis), e.z)
        * Quat::from_axis_angle(axis(m.y_axis), e.y)
        * Quat::from_axis_angle(axis(m.x_axis), e.x);
    let pivot = m.transform_point3(Vec3::Y);
    m = at(pivot) * Mat4::from_quat(turn) * at(-pivot) * m;
    // Global rotation and uniform scale about fixed points.
    let pivot = Vec3::X;
    m = at(pivot) * Mat4::from_quat(euler(Vec3::new(0.0, 0.0, FRAC_PI_2))) * at(-pivot) * m;
    let center = Vec3::Z;
    at(center) * Mat4::from_scale(Vec3::splat(2.0)) * at(-center) * m
}

#[test]
fn rotate_and_scale_instances_follow_pivots() {
    let geo = both("instance_pivots");
    let points = [
        [0., 0., 0.],
        [1., 0., 0.],
        [3., 0., 0.],
        [0., 1., 0.],
        [1., 1., 0.],
        [3., 1., 0.],
    ];
    assert_eq!(geo.instances.len(), points.len());
    for (inst, p) in geo.instances.iter().zip(points) {
        let r = inst.rotation_euler_zup;
        let got = Mat4::from_scale_rotation_translation(
            inst.scale_zup,
            Quat::from_euler(bevy_math::EulerRot::ZYX, r.z, r.y, r.x),
            inst.position_zup,
        );
        let want = blender_pivot_edits(Vec3::from_array(p));
        assert!(
            got.abs_diff_eq(want, 1e-4),
            "{p:?}: got {got:?}, want {want:?}"
        );
    }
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

/// Checks the side lengths of the square rings of a sweep.
#[track_caller]
fn assert_sides(geo: &GeoData, expected: &[f32]) {
    let rings = geo.points.positions.chunks(4);
    let sides: Vec<f32> = rings.map(|ring| ring[0].distance(ring[1])).collect();
    assert_eq!(sides.len(), expected.len());
    for (side, expected) in sides.iter().zip(expected) {
        assert!((side - expected).abs() < 1e-6, "{sides:?}");
    }
}

#[test]
fn a_sweep_is_sized_by_its_scale_field_and_not_by_the_radius() {
    assert_sides(&both("sweep_scale"), &[0.4, 1.0]);
}

#[test]
fn the_named_radius_exists_where_it_was_stored() {
    assert_sides(&both("sweep_named_radius"), &[2.0, 2.0, 0.4, 1.0]);
}

#[test]
fn a_stored_tilt_is_the_tilt_of_the_curve() {
    let geo = both("stored_tilt");
    let Some(curves) = &geo.curves else {
        panic!("no curves");
    };
    let spline = &curves.splines[0];
    assert_eq!(spline.control_tilts, [0.2, 0.5, 0.0, 0.0]);
    assert!(!spline.has_radius);
}

/// Recorded from Blender 5.2.
#[test]
fn fillet_reads_radius_and_count_at_every_corner() {
    let geo = both("fillet_fields");
    let blender = [
        [1.0, 1.0],
        [-1.0, 1.0],
        [-1.0, -0.7],
        [-0.7, -1.0],
        [0.6, -1.0],
        [0.882_842_7, -0.882_842_7],
        [1.0, -0.6],
    ];
    assert_eq!(geo.points.positions.len(), blender.len());
    for (point, [x, y]) in geo.points.positions.iter().zip(blender) {
        assert!(point.abs_diff_eq(Vec3::new(x, y, 0.), 1e-6), "{point}");
    }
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
fn import_vdb_points_match_blender() {
    // Blender 5.2 gives these points and values for the same file, in this order.
    let geo = both("import_vdb");
    assert_eq!(
        geo.points.positions,
        [
            Vec3::new(4.0, 4.0, 4.0),
            Vec3::new(-2.25, 0.0, 1.25),
            Vec3::new(0.25, 0.5, 0.75)
        ]
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(Domain::Point, "grid_val".to_string())),
        Some(&AttrColumn::Float(vec![3.0, -1.5, 2.0]))
    );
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

fn bools(geo: &GeoData, domain: Domain, name: &str) -> usize {
    match geo.points.attributes.get(&(domain, name.to_string())) {
        Some(AttrColumn::Bool(v)) => v.iter().filter(|&&b| b).count(),
        other => panic!("{name}: expected a boolean column, got {other:?}"),
    }
}

#[test]
fn mesh_bevel_edges_agree() {
    let geo = both("mesh_bevel_edges");
    // Every edge of the cube beveled once: 6 shrunk faces, 12 edge strips, 8 corner triangles.
    assert_eq!(geo.points.positions.len(), 24);
    assert_eq!(geo.points.face_count(), 26);
    assert_eq!(geo.points.edges.len(), 48);
    assert_eq!(bools(&geo, Domain::Face, "ef"), 12);
    assert_eq!(bools(&geo, Domain::Face, "vf"), 8);
    assert_eq!(bools(&geo, Domain::Edge, "oe"), 24);
    assert!(geo.points.positions.iter().all(|p| {
        let a = p.abs();
        let mut c = [a.x, a.y, a.z];
        c.sort_by(f32::total_cmp);
        (c[0] - 0.75).abs() < 1e-6 && (c[1] - 0.75).abs() < 1e-6 && (c[2] - 1.0).abs() < 1e-6
    }));
}

#[test]
fn mesh_bevel_vertices_agree() {
    let geo = both("mesh_bevel_vertices");
    // Every corner cut off: 6 octagons and 8 triangles.
    assert_eq!(geo.points.positions.len(), 24);
    assert_eq!(geo.points.face_count(), 14);
    assert_eq!(geo.points.edges.len(), 36);
    assert_eq!(bools(&geo, Domain::Face, "vf"), 8);
    assert_eq!(bools(&geo, Domain::Face, "ef"), 0);
}

#[test]
fn mesh_bevel_segments_agree() {
    let geo = both("mesh_bevel_segments");
    // Two segments: 7 grid vertices and 3 ring quads per corner, two strips per edge.
    assert_eq!(geo.points.positions.len(), 56);
    assert_eq!(geo.points.face_count(), 6 + 24 + 24);
    assert_eq!(geo.points.edges.len(), 108);
    assert_eq!(bools(&geo, Domain::Face, "ef"), 24);
    assert_eq!(bools(&geo, Domain::Face, "vf"), 24);
    // Every point lies on the beveled surface: inside the cube, outside the inset cube.
    assert!(geo.points.positions.iter().all(|p| {
        let a = p.abs();
        a.max_element() <= 1.0 + 1e-6 && a.min_element() >= 0.75 - 1e-6
    }));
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
fn a_chain_of_fields_sharing_operands_compiles_and_agrees() {
    // M0 = 2i and M1 = 3i, then each adds the two before it, so M29 = F(32) i.
    let geo = both("shared_operand_chain");
    let expected: Vec<f32> = (0..6u16).map(|i| 2_178_309.0 * f32::from(i)).collect();
    assert_eq!(floats(&geo, Domain::Point, "chain"), expected);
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

#[test]
fn color_and_rotation_parameters_reach_the_graph() {
    let geo = both("color_and_rotation_params");
    match geo.points.attributes.get(&(Domain::Point, "tint".into())) {
        Some(AttrColumn::Color(values)) => {
            assert!(
                values
                    .iter()
                    .all(|c| Vec4::from_array(*c).abs_diff_eq(Vec4::new(0.2, 0.4, 0.6, 0.25), 1e-7)),
                "{values:?}"
            );
        }
        other => panic!("tint: expected a color column, got {other:?}"),
    }
    match geo.points.attributes.get(&(Domain::Point, "turned".into())) {
        Some(AttrColumn::Vec3(values)) => assert!(
            values.iter().all(|v| v.abs_diff_eq(Vec3::Y, 1e-6)),
            "{values:?}"
        ),
        other => panic!("turned: expected a vector column, got {other:?}"),
    }
}

#[test]
fn menu_matrix_and_string_parameters_reach_the_graph() {
    let geo = both("menu_matrix_string_params");
    match geo.points.attributes.get(&(Domain::Point, "picked".into())) {
        Some(AttrColumn::Float(values)) => {
            assert!(values.iter().all(|v| (*v - 2.0).abs() < 1e-6), "{values:?}");
        }
        other => panic!("picked: expected a float column, got {other:?}"),
    }
    match geo.points.attributes.get(&(Domain::Point, "moved".into())) {
        Some(AttrColumn::Vec3(values)) => {
            for (moved, position) in values.iter().zip(&geo.points.positions) {
                assert!(
                    moved.abs_diff_eq(*position + Vec3::new(0.0, 0.0, 5.0), 1e-6),
                    "{moved:?} from {position:?}"
                );
            }
        }
        other => panic!("moved: expected a vector column, got {other:?}"),
    }
    match geo.points.attributes.get(&(Domain::Point, "named".into())) {
        Some(AttrColumn::Float(values)) => assert!(values.iter().all(|v| (*v - 7.0).abs() < 1e-6)),
        other => panic!("named: expected the String input to name the attribute, got {other:?}"),
    }
}

#[test]
fn a_driver_reads_the_saved_scene_frame() {
    let geo = both("driver_reads_frame");
    match geo.points.attributes.get(&(Domain::Point, "opened".into())) {
        Some(AttrColumn::Float(values)) => {
            assert!(values.iter().all(|v| (*v - 7.5).abs() < 1e-6), "{values:?}");
        }
        other => panic!("opened: expected a float column, got {other:?}"),
    }
}

#[test]
fn object_info_outputs_the_target_transform_and_an_empty_adds_no_geometry() {
    let geo = both("object_info_transform");
    assert_eq!(geo.points.positions.len(), 6);
    assert!(
        geo.points.positions[0].abs_diff_eq(Vec3::new(1., 2., 3.), 1e-6),
        "{:?}",
        geo.points.positions
    );
    match geo.points.attributes.get(&(Domain::Point, "scale".into())) {
        Some(AttrColumn::Vec3(values)) => assert!(
            values.iter().all(|v| v.abs_diff_eq(Vec3::splat(2.), 1e-6)),
            "{values:?}"
        ),
        other => panic!("scale: expected a vector column, got {other:?}"),
    }
}

fn assert_positions(geo: &GeoData, expected: &[Vec3]) {
    assert_eq!(geo.points.positions.len(), expected.len());
    for (got, want) in geo.points.positions.iter().zip(expected) {
        assert!(
            got.abs_diff_eq(*want, 1e-5),
            "{:?} != {expected:?}",
            geo.points.positions
        );
    }
}

#[test]
fn scale_elements_scales_each_face_island_about_its_center() {
    let geo = both("scale_face_islands");
    let quad = |center: Vec3, half: Vec2| {
        [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)]
            .map(|(x, y)| center + Vec3::new(x * half.x, y * half.y, 0.0))
    };
    let mut expected = quad(Vec3::new(0.5, 0.5, 0.0), Vec2::splat(0.25)).to_vec();
    expected.extend(quad(Vec3::new(4.0, 1.0, 1.0), Vec2::splat(0.5)));
    assert_positions(&geo, &expected);
}

#[test]
fn scale_elements_scales_edges_along_one_axis() {
    let geo = both("scale_edges_on_axis");
    // Blender's single-axis transform: scale 2 along the normalized axis about the center.
    let (center, axis) = (
        Vec3::new(1.0, 0.0, 0.5),
        Vec3::new(1.0, 1.0, 0.0).normalize(),
    );
    let expected: Vec<Vec3> = [
        [0., 0., 0.],
        [1., 0., 0.],
        [3., 0., 0.],
        [0., 1., 0.],
        [1., 1., 0.],
        [3., 1., 0.],
    ]
    .map(Vec3::from_array)
    .map(|p| p + (p - center).dot(axis) * axis)
    .to_vec();
    assert_positions(&geo, &expected);
}

#[test]
fn object_info_carries_the_attributes_of_a_curves_target() {
    let geo = both("object_info_curves");
    let Some(curves) = geo.curves else {
        panic!("expected curves");
    };
    let column = |i: usize, domain, name: &str| {
        curves.splines[i]
            .attributes
            .get(&(domain, name.to_string()))
            .cloned()
    };
    assert_eq!(curves.splines.len(), 2);
    assert!(curves.splines[1].cyclic);
    assert_eq!(
        column(0, Domain::Point, "weight"),
        Some(AttrColumn::Float(vec![0.1, 0.2, 0.3]))
    );
    assert_eq!(
        column(1, Domain::Point, "weight"),
        Some(AttrColumn::Float(vec![0.4, 0.5, 0.6]))
    );
    assert_eq!(
        column(1, Domain::Curve, "group"),
        Some(AttrColumn::Int(vec![9]))
    );
}

#[test]
fn mesh_line_end_points_reach_the_end_location() {
    let geo = both("mesh_line_end_points");
    let expected: Vec<Vec3> = (0..5u8)
        .map(|i| Vec3::new(1.0, 0.0, f32::from(i) * 0.5))
        .collect();
    assert_positions(&geo, &expected);
}

#[test]
fn math_switches_and_repeat_zones_run_on_grids() {
    let geo = both("grid_math_switch_repeat");
    // Voxel X indices 0 and 1, times 10, plus 1 in each of two iterations.
    match geo
        .points
        .attributes
        .get(&(Domain::Point, "grid_val".into()))
    {
        Some(AttrColumn::Float(values)) => assert_eq!(values, &[2.0, 12.0]),
        other => panic!("grid_val: expected a float column, got {other:?}"),
    }
}

#[test]
fn set_string_case_and_slice_string_run_on_runtime_strings() {
    let geo = both("runtime_string_case");
    for name in ["upper", "lower"] {
        let column = geo
            .points
            .attributes
            .get(&(Domain::Point, name.to_string()));
        assert_eq!(column, Some(&AttrColumn::Bool(vec![true; 6])), "{name}");
    }
}

#[test]
fn string_to_curves_places_glyph_instances() {
    let geo = both("string_to_curves");
    assert_eq!(geo.instances.len(), 6);
    let read = |name, i| geo.attr_on_domain(Domain::Instance, name, i);
    let lines: Vec<i32> = (0..6).map(|i| read("line", i).as_i32()).collect();
    assert_eq!(lines, [0, 0, 0, 0, 0, 1]);
    let pivots: Vec<Vec3> = (0..6).map(|i| read("pivot", i).as_vec3()).collect();
    assert_eq!(pivots[0], Vec3::new(1.0, 1.0, 0.0));
    assert_eq!(pivots[1], Vec3::new(0.5, 1.4, 0.0));
    assert_eq!(pivots[2], Vec3::ZERO);
    assert!(
        (0..6).all(|i| read("rest", i).as_bool()),
        "truncated remainder is `ab`"
    );
    // Both `a` glyphs share one reference.
    assert_eq!(
        format!("{:?}", geo.instances[0].source),
        format!("{:?}", geo.instances[3].source)
    );
}

#[test]
fn collection_children_lists_descendants_in_name_order() {
    let geo = both("collection_children");
    // `Bottom` and `Top`, and the objects `a`, `b` and `c` once each.
    assert_eq!(ints(&geo, Domain::Point, "kids"), [2; 6]);
    assert_eq!(ints(&geo, Domain::Point, "things"), [3; 6]);
    // Item 1 is `Top`, whose two children become instances.
    assert_eq!(geo.instances.len(), 2);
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
fn instance_on_points_reaches_curve_control_points() {
    // Six quad points, then the line's two control points at z = 5, eight vertices each.
    let geo = both("instance_on_curve_points");
    assert_eq!(geo.points.positions.len(), (6 + 2) * 8);
    let lifted = geo.points.positions.iter().filter(|p| p.z > 4.0).count();
    assert_eq!(lifted, 2 * 8);
    assert!(geo.points.positions[..6 * 8].iter().all(|p| p.z < 1.0));
}

#[test]
fn material_nodes_use_the_slots_of_the_mesh() {
    let geo = both("material_nodes");
    assert_eq!(geo.points.material_slots, [1, 1, 2]);
    assert_eq!(geo.points.face_materials, [2, 0]);
    assert_eq!(ints(&geo, Domain::Face, "slot"), [2, 0]);
    assert_eq!(
        columns(&geo, "shows_zinc"),
        [(Domain::Face, &AttrColumn::Bool(vec![false, true]))]
    );
}

#[test]
fn a_join_makes_one_slot_list_of_all_meshes() {
    let geo = both("material_join");
    assert_eq!(geo.points.material_slots, [0, 3, 1]);
    assert_eq!(geo.points.face_materials, [0, 0, 0, 0, 0, 0, 2, 1]);
    assert_eq!(ints(&geo, Domain::Face, "slot"), [0, 0, 0, 0, 0, 0, 2, 1]);
}

#[test]
fn a_stored_material_index_keeps_the_other_faces() {
    let geo = both("material_index_in_part");
    assert_eq!(geo.points.material_slots, [3, 1]);
    assert_eq!(geo.points.face_materials, [1, 4]);
}

#[test]
fn a_swept_mesh_has_the_material_of_its_curve() {
    let geo = both("material_of_a_curve");
    assert_eq!(geo.points.material_slots, [2]);
    assert_eq!(geo.points.face_materials, [0; 4]);
}

#[test]
fn material_index_reaches_instanced_meshes() {
    // Six cubes, each with its own face indices 0..6 as material indices.
    let geo = both("material_index_on_instances");
    assert_eq!(
        ints(&geo, Domain::Face, "slot"),
        [0, 1, 2, 3, 4, 5].repeat(6)
    );
    assert_eq!(geo.points.material_slots, [0]);
    assert_eq!(geo.points.face_materials, [0; 36]);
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

#[test]
fn math_over_lists_runs_per_item_in_both_backends() {
    let geo = both("list_math");
    let picked = floats(&geo, Domain::Point, "picked");
    // Items 0..5 repeat the three-item list; the sixth point reads past the list's end.
    assert_eq!(picked.len(), 6);
    assert_eq!(picked[3].to_bits(), picked[0].to_bits());
    assert_eq!(picked[4].to_bits(), picked[1].to_bits());
    assert!((picked[1] - picked[0] - 1.0).abs() > 1e-6, "{picked:?}");
    assert_eq!(picked[5].to_bits(), 0.0_f32.to_bits());
}

#[test]
fn get_item_with_a_list_index_gathers_in_both_backends() {
    let geo = both("list_gather");
    assert_eq!(ints(&geo, Domain::Point, "gathered"), [6, 4, 2, 0, 0, 0]);
}

#[test]
fn a_list_travels_through_a_repeat_zone_in_both_backends() {
    let geo = both("list_repeat");
    assert_eq!(
        floats(&geo, Domain::Point, "picked"),
        [2.0, 3.0, 4.0, 0.0, 0.0, 0.0]
    );
}

#[test]
fn value_to_string_formats_each_list_item_in_both_backends() {
    let geo = both("list_text");
    assert_eq!(ints(&geo, Domain::Point, "parsed"), [0, 3, 6, 0, 0, 0]);
}

/// Background rebuilds evaluate several assets at once, on threads that keep caches between them.
#[test]
fn evaluations_on_several_threads_do_not_disturb_each_other() {
    let names: Vec<String> = cases::all()
        .into_iter()
        .map(|case| case.project.asset_name)
        .collect();
    let evaluate = |name: &String| format!("{:?}", generated(name));
    let expected: Vec<String> = names.iter().map(evaluate).collect();
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let (names, expected) = (&names, &expected);
            scope.spawn(move || {
                for i in 0..names.len() {
                    let case = (i + thread * names.len() / 4) % names.len();
                    assert_eq!(evaluate(&names[case]), expected[case], "{}", names[case]);
                }
            });
        }
    });
}

/// `mesh` scaled, with one more face, a pentagon apart from the others. Attributes and face data
/// start over on the added elements.
fn larger(mesh: &MeshIr) -> MeshIr {
    fn repeat<T: Clone>(values: &mut Vec<T>, more: usize) {
        *values = values
            .iter()
            .cycle()
            .take(values.len() + more)
            .cloned()
            .collect();
    }
    let mut mesh = mesh.clone();
    let first = u32::try_from(mesh.positions.len()).unwrap_or(u32::MAX);
    for position in &mut mesh.positions {
        *position = [position[0] * 1.5, position[1] * 0.75, position[2] + 0.25];
    }
    let corners = [[9., 0.], [11., 0.], [12., 2.], [10., 3.], [8., 2.]];
    mesh.positions.extend(corners.map(|[x, y]| [x, y, 0.25]));
    mesh.edges
        .extend((0..5).map(|i| [first + i, first + (i + 1) % 5]));
    if mesh.face_offsets.is_empty() {
        mesh.face_offsets.push(0);
    }
    mesh.face_corners.extend(first..first + 5);
    mesh.face_offsets
        .push(u32::try_from(mesh.face_corners.len()).unwrap_or(u32::MAX));
    repeat(&mut mesh.corner_uvs, 5);
    repeat(&mut mesh.face_materials, 1);
    repeat(&mut mesh.shade_smooth, 1);
    for NamedAttributeIr { domain, values, .. } in &mut mesh.attributes {
        let more = if *domain == Domain::Face { 1 } else { 5 };
        match values {
            AttributeValuesIr::Float(v) => repeat(v, more),
            AttributeValuesIr::Int(v) => repeat(v, more),
            AttributeValuesIr::Bool(v) => repeat(v, more),
            AttributeValuesIr::Vec2(v) => repeat(v, more),
            AttributeValuesIr::Vec3(v) => repeat(v, more),
            AttributeValuesIr::Color(v) => repeat(v, more),
        }
    }
    mesh
}

/// The exported mesh must not shape the program: another mesh gives what a plugin exported with
/// that mesh would give, also when the first had no polygon with more than four corners.
#[test]
fn a_replaced_input_geometry_evaluates_like_an_exported_one() {
    let mut moved = 0;
    // The interpreter needs seconds for `shared_operand_chain` on a mesh of this size.
    let cases = cases::all()
        .into_iter()
        .filter(|c| c.project.asset_name != "shared_operand_chain");
    for case in cases {
        let name = case.project.asset_name.clone();
        let mesh = larger(&case.project.input_mesh.clone().unwrap_or_default());
        let input = ProceduralInputGeometry::from_mesh_ir(&mesh)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let generated = generated_with_input(&name, &input).unwrap_or_default();

        let interpret = |bundle: &CompiledAssetBundle| {
            let params = default_param_map(&bundle.project);
            let mut boundary = RegionCache::default();
            eval_regions(bundle, &mut boundary, &params);
            eval_regions(bundle, &mut boundary, &params)
        };
        let mut bundle = analyze_project(&case.project);
        let exported = format!("{:?}", interpret(&bundle));
        assert_eq!(bundle.set_input_mesh(mesh.clone()), Ok(()));
        let replaced = format!("{:?}", interpret(&bundle));
        let project = ProjectIr {
            input_mesh: Some(mesh),
            ..case.project
        };
        let expected = format!("{:?}", interpret(&analyze_project(&project)));
        assert!(replaced == expected, "the interpreter differs for {name}");
        assert!(
            format!("{generated:?}") == expected,
            "generated code differs for {name}"
        );
        moved += usize::from(expected != exported);
    }
    assert!(
        moved > 40,
        "only {moved} fixtures read their input geometry"
    );
}

const LOTS: [&[[f32; 3]]; 2] = [
    &[
        [0., 0., 0.],
        [6., 0., 0.],
        [7., 4., 0.],
        [3., 6., 1.],
        [-1., 4., 0.],
    ],
    &[[0., 0., 0.], [5., 0., 0.], [2., 4., 0.]],
];

fn on_lot(corners: &[[f32; 3]]) -> ProceduralInputGeometry {
    ProceduralInputGeometry::from_mesh_ir(&polygon(corners)).unwrap_or_default()
}

#[test]
fn regions_of_both_kinds_read_the_replaced_input_geometry() {
    let case = cases::all()
        .into_iter()
        .find(|c| c.project.asset_name == "lot");
    let bundle = case.map(|c| analyze_project(&c.project));
    assert!(
        bundle.is_some_and(|b| [0, 1].iter().all(|&params| b
            .report
            .regions
            .iter()
            .any(|r| r.reads_input_geometry && r.params.len() == params))),
        "the fixture no longer reads its input with and without a parameter"
    );
    for corners in LOTS {
        let geo = generated_with_input("lot", &on_lot(corners)).unwrap_or_default();
        assert_eq!(geo.points.face_count(), corners.len() - 2);
        let height = 0.5 * corners.len() as f32;
        assert!((geo.points.positions[0].z - height).abs() < 1e-6);
        let doors = geo.cloud_points().map(|p| p.positions.clone());
        let middle = Vec3::from_array(corners[1]) / 2.;
        assert_eq!(doors, Some(vec![middle]), "one frontage edge");
    }
}

/// Entities of one generated plugin, each on a lot of its own, in an app.
#[test]
fn a_generated_plugin_fits_each_entity_to_its_own_lot() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, lot::LotPlugin::default()));
    let spawn = |app: &mut App, mode| {
        app.world_mut()
            .spawn((lot::LotCreationParams::default(), mode))
            .id()
    };
    let entities = [
        RebuildMode::Immediate,
        RebuildMode::Background,
        RebuildMode::Immediate,
    ]
    .map(|mode| spawn(&mut app, mode));
    let settle = |app: &mut App| -> [usize; 3] {
        for _ in 0..1000 {
            app.update();
            let mut pending = app.world_mut().query::<&RebuildPending>();
            if pending.iter(app.world()).next().is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        entities.map(|e| {
            let output = app.world().get::<ComputedNodeOutput>(e);
            output.map_or(0, |o| o.active_triangles)
        })
    };
    assert_eq!(settle(&mut app), [2, 2, 2], "the exported lot");
    for (entity, corners) in entities.into_iter().zip(LOTS) {
        app.world_mut().entity_mut(entity).insert(on_lot(corners));
    }
    assert_eq!(settle(&mut app), [3, 1, 2]);
    app.world_mut()
        .entity_mut(entities[1])
        .insert(on_lot(LOTS[0]));
    app.world_mut()
        .entity_mut(entities[0])
        .remove::<ProceduralInputGeometry>();
    assert_eq!(settle(&mut app), [2, 3, 2]);
}
