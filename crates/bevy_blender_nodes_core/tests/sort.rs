//! Observed permutations from Blender's Sort Elements node.

use bevy_blender_nodes_core::{AttrColumn, EvaluatedCurve, GeoData, PointTable, mesh_line};
use bevy_blender_nodes_ir::AttrDomainIr::{Corner, Curve, Edge, Face, Instance, Point};
use bevy_math::Vec3;

#[test]
fn sort_visits_each_inline_prototype_once_and_preserves_its_instances() {
    use std::{cell::Cell, collections::BTreeMap};
    let sites = mesh_line(3, Vec3::ZERO, Vec3::Y);
    let prototype = mesh_line(2, Vec3::ZERO, Vec3::X);
    let instances = sites.instance_on_points(
        Some(&prototype),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::ONE,
    );
    let evaluations = Cell::new(0);
    let sorted = instances.sort_elements(Point, |_, i| {
        evaluations.set(evaluations.get() + 1);
        Some((0, -(i as f32)))
    });
    assert_eq!(evaluations.get(), 2);
    assert_eq!(sorted.instances.len(), 3);
    let output = sorted.realize_instances(&BTreeMap::new(), &BTreeMap::new(), |_| None);
    assert_eq!(output.points.edges.len(), 3);
    let (pairs, remainder) = output.points.positions.as_chunks::<2>();
    assert_eq!(pairs.len(), 3);
    assert_eq!(remainder.len(), 0);
    for (row, pair) in pairs.iter().enumerate() {
        let origin = Vec3::Y * row as f32;
        assert_eq!(*pair, [origin + Vec3::X, origin]);
    }
}

#[test]
fn sorting_one_component_preserves_the_others_and_carries_fields() {
    let sites =
        mesh_line(3, Vec3::ZERO, Vec3::X).store_attribute("order", AttrColumn::Int(vec![2, 0, 1]));
    let instances = sites.instance_on_points(
        Some(&mesh_line(1, Vec3::Y, Vec3::ZERO)),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::ONE,
    );
    let line =
        |length| GeoData::from_curves(EvaluatedCurve::line(Vec3::ZERO, Vec3::Y * length).into());
    let curves = GeoData::join(&[line(3.), line(2.), line(1.)]).store_attribute_on(
        Curve,
        "source",
        AttrColumn::Int(vec![10, 11, 12]),
    );
    let together = GeoData::join(&[curves, instances, sites]);
    let sorted = together
        .sort_elements(Instance, |g, i| {
            Some((g.attr_on_domain(Instance, "order", i).as_i32(), 0.))
        })
        .sort_elements(Curve, |g, i| Some((0, g.spline_at(Curve, i)?.total_length)));
    let read = |domain, name| {
        (0..sorted.domain_len(domain))
            .map(|i| sorted.attr_on_domain(domain, name, i).as_i32())
            .collect::<Vec<_>>()
    };
    assert_eq!(read(Curve, "source"), [12, 11, 10]);
    assert_eq!(read(Instance, "order"), [0, 1, 2]);
    assert_eq!(read(Point, "order"), [2, 0, 1]);
}

#[test]
fn point_groups_preserve_unselected_slots_ties_and_mesh_connectivity() {
    let pick = [
        true, false, true, true, false, true, true, true, true, false,
    ];
    let group = [2, 1, -1, 2, 2, -1, 1, 2, 1, -1];
    let weight = [4., 6., 2., 1., 4., 0., 2., 1., -1., 2.];
    let geometry = GeoData {
        points: PointTable {
            positions: (0..10)
                .map(|i| Vec3::new(i as f32, (i % 3) as f32, 0.))
                .collect(),
            edges: vec![[0, 1], [4, 5], [7, 9]],
            face_offsets: vec![0, 3, 6, 9],
            face_corners: vec![0, 1, 2, 4, 5, 6, 7, 8, 9],
            ..Default::default()
        },
        ..Default::default()
    }
    .store_attribute("source", AttrColumn::Int((0..10).collect()));
    let sorted = geometry.sort_elements(Point, |g, i| {
        assert_eq!(g.points.attr_i32("source", i), i as i32);
        pick[i].then_some((group[i], weight[i]))
    });
    let ids: Vec<_> = (0..10)
        .map(|i| sorted.points.attr_i32("source", i))
        .collect();
    assert_eq!(ids, [5, 1, 2, 8, 4, 6, 3, 7, 0, 9]);
    assert_eq!(sorted.points.face_corners, [8, 1, 2, 4, 0, 5, 7, 3, 9]);
    assert_eq!(sorted.points.edges, [[8, 1], [4, 0], [7, 9]]);
    assert_eq!(sorted.points.positions[0], Vec3::new(5., 2., 0.));
}

#[test]
fn face_sort_moves_every_corner_and_keeps_edge_attributes_independent() {
    let geometry = GeoData {
        points: PointTable {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::ONE],
            edges: vec![[1, 2], [0, 4], [2, 4]],
            face_offsets: vec![0, 3, 7],
            face_corners: vec![0, 1, 2, 1, 0, 3, 4],
            face_smooth: vec![true, false],
            face_materials: vec![17, 18],
            corner_uvs: (0..7).map(|i| [i as f32, 0.]).collect(),
            ..Default::default()
        },
        ..Default::default()
    }
    .store_attribute_on(Corner, "loop", AttrColumn::Int((10..17).collect()))
    .store_attribute_on(Face, "face", AttrColumn::Int(vec![3, 4]))
    .store_attribute_on(Edge, "edge", AttrColumn::Int(vec![0, 1, 2]));
    let sorted = geometry.sort_elements(Face, |_, i| Some((0, -(i as f32))));
    assert_eq!(sorted.points.face_offsets, [0, 4, 7]);
    assert_eq!(sorted.points.face_corners, [1, 0, 3, 4, 0, 1, 2]);
    assert_eq!(sorted.points.face_smooth, [false, true]);
    assert_eq!(sorted.points.face_materials, [18, 17]);
    assert_eq!(sorted.points.corner_uvs[0][0].to_bits(), 3f32.to_bits());
    let read = |g: &GeoData, domain, name| {
        (0..g.domain_len(domain))
            .map(|i| g.points.attr_on_domain(domain, name, i).as_i32())
            .collect::<Vec<_>>()
    };
    assert_eq!(read(&sorted, Corner, "loop"), [13, 14, 15, 16, 10, 11, 12]);
    assert_eq!(read(&sorted, Face, "face"), [4, 3]);
    assert_eq!(read(&sorted, Edge, "edge"), [0, 1, 2]);
    let edges = sorted.sort_elements(Edge, |g, i| Some((0, g.points.domain_position(Edge, i).x)));
    assert_eq!(read(&edges, Edge, "edge"), [0, 1, 2]);
    let edges = edges.sort_elements(Edge, |_, i| Some((-(i as i32), 0.)));
    assert_eq!(read(&edges, Edge, "edge"), [2, 1, 0]);
    assert_eq!(edges.points.edges, [[2, 4], [0, 4], [1, 2]]);
}
