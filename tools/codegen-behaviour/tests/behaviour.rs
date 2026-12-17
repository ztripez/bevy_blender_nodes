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
