//! Mesh edge/vertex domain probes measured against Blender 5.2.

use bevy_blender_nodes_core::{AttrColumn, AttrValue, GeoData, mesh_line, mesh_to_points};
use bevy_blender_nodes_ir::AttrDomainIr::{Edge, Point};
use bevy_math::Vec3;

fn fields() -> GeoData {
    let mut line = mesh_line(6, Vec3::ZERO, Vec3::X);
    line.points.edges.pop(); // Leave vertex 5 isolated.
    line.store_attribute("amount", AttrColumn::Int(vec![-1, 0, 1, 2, -3, 77]))
        .store_attribute(
            "selected",
            AttrColumn::Bool(vec![true, false, true, true, false, true]),
        )
        .store_attribute_on(Edge, "index", AttrColumn::Int(vec![-1, 0, 3, -4]))
        .store_attribute_on(
            Edge,
            "mask",
            AttrColumn::Bool(vec![true, false, false, true]),
        )
        .store_attribute_on(
            Edge,
            "large",
            AttrColumn::Int(vec![16_777_217, 16_777_217, -7, i32::MAX]),
        )
}

#[test]
fn edge_duplicate_index_is_read_on_both_vertices_of_each_copy() {
    let result =
        mesh_line(2, Vec3::ZERO, Vec3::X).duplicate_elements(Edge, Some("member"), |_, _| Some(2));
    assert_eq!(result.points.edges, [[0, 1], [2, 3]]);
    assert_eq!(
        [0, 1, 2, 3].map(|i| result.attr_on_domain(Point, "member", i).as_i32()),
        [0, 0, 1, 1]
    );
}

#[test]
fn point_amount_on_edges_rounds_halves_away_from_zero_and_requires_both_flags() {
    let line = fields();
    let edge = |name, i| line.attr_on_domain(Edge, name, i);
    assert_eq!(
        [0, 1, 2, 3].map(|i| edge("amount", i).as_i32()),
        [-1, 1, 2, -1]
    );
    assert_eq!(
        [0, 1, 2, 3].map(|i| edge("selected", i).as_bool()),
        [false, false, true, false]
    );
    let result = line.duplicate_elements(Edge, Some("member"), |g, i| {
        Some(g.attr_on_domain(Edge, "amount", i).as_i32())
    });
    assert_eq!(result.points.edges.len(), 3);
    assert_eq!(
        [0, 1, 2, 3, 4, 5].map(|i| result.points.attr_i32("member", i)),
        [0, 0, 0, 0, 1, 1]
    );
}

#[test]
fn incident_edge_fields_match_mesh_to_points_even_at_loose_vertices() {
    let line = fields();
    let points = mesh_to_points(&line, Point, 0.1);
    for g in [&line, &points] {
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| g.points.attr_i32("index", i)),
            [-1, -1, 2, -1, -4, 0]
        );
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| g.points.attr_bool("mask", i)),
            [true, true, false, true, true, false]
        );
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| g.points.attr_i32("large", i)),
            [
                16_777_217,
                16_777_217,
                8_388_605,
                1_073_741_820,
                i32::MAX,
                0
            ]
        );
    }
    let subset = line.mesh_to_points_with_fields(Point, |g, i| {
        g.points
            .attr_bool("mask", i)
            .then(|| (g.points.positions[i], 1.))
    });
    assert_eq!(
        [0, 1, 2, 3].map(|i| subset.points.attr_i32("index", i)),
        [-1, -1, -1, -4]
    );
}

#[test]
fn edge_endpoint_mix_uses_blender_single_precision() {
    let line = mesh_line(5, Vec3::ZERO, Vec3::X).store_attribute(
        "big",
        AttrColumn::Int(vec![16_777_217, 16_777_217, i32::MAX, i32::MAX, i32::MIN]),
    );
    assert_eq!(
        [0, 1, 2, 3].map(|i| line.attr_on_domain(Edge, "big", i).as_i32()),
        [16_777_216, 1_082_130_432, i32::MIN, 0]
    );
}

#[test]
fn adapting_vector_and_color_columns_keeps_xyz_and_alpha() {
    let line = mesh_line(3, Vec3::ZERO, Vec3::X)
        .store_attribute(
            "direction",
            AttrColumn::Vec3(vec![Vec3::X, Vec3::Y, Vec3::Z]),
        )
        .store_attribute_on(
            Edge,
            "shade",
            AttrColumn::Color(vec![[1., 0., 0., 0.25], [0., 0., 1., 0.5]]),
        );
    assert_eq!(
        line.attr_on_domain(Edge, "direction", 0),
        AttrValue::Vec3(Vec3::new(0.5, 0.5, 0.))
    );
    assert_eq!(
        line.points.attr("shade", 1),
        AttrValue::Color([0.5, 0., 0.5, 0.375])
    );
}
