//! Joined geometry holds each named attribute once. Expected values come from Blender 5.2.

use bevy_blender_nodes_core::{
    AttrColumn, AttrValue, EvaluatedCurve, EvaluatedSpline, GeoData, mesh_grid, mesh_line,
};
use bevy_blender_nodes_ir::AttrDomainIr::{self, Corner, Curve, Edge, Face, Instance, Point};
use bevy_math::{Mat4, Quat, Vec3};
use std::sync::Arc;

/// `index * 1.75 + start` on every element of `domain`.
fn ramp(geo: GeoData, domain: AttrDomainIr, start: f32) -> GeoData {
    let n = geo.attribute_domain_len(domain);
    let values = (0..n).map(|i| i as f32 * 1.75 + start).collect();
    geo.store_attribute_on(domain, "x", AttrColumn::Float(values))
}

/// `[true, true, false]` repeated over every element of `domain`.
fn flags(geo: GeoData, domain: AttrDomainIr) -> GeoData {
    let n = geo.attribute_domain_len(domain);
    let values = (0..n).map(|i| i % 3 < 2).collect();
    geo.store_attribute_on(domain, "x", AttrColumn::Bool(values))
}

/// Two quads side by side along X.
fn wide() -> GeoData {
    mesh_grid(2., 1., 3, 2)
}

/// Two quads side by side along Y.
fn tall() -> GeoData {
    mesh_grid(2., 1., 2, 3)
}

fn place(sites: u32, prototype: &GeoData) -> GeoData {
    mesh_line(sites, Vec3::ZERO, Vec3::X * 3.).instance_on_points(
        Some(prototype),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::ONE,
    )
}

/// The only column named `x`, wherever it is.
fn x(geo: &GeoData) -> (AttrDomainIr, AttrColumn) {
    let found: Vec<_> = geo
        .points
        .attributes
        .iter()
        .filter(|((_, name), _)| name == "x")
        .collect();
    let [((domain, _), column)] = found.as_slice() else {
        panic!("expected one column named x, got {found:?}")
    };
    (*domain, (*column).clone())
}

/// `x` of every spline, on the domain they share.
fn spline_x(geo: &GeoData) -> (AttrDomainIr, Vec<AttrColumn>) {
    let Some(curves) = &geo.curves else {
        panic!("no curves")
    };
    let mut domains = Vec::new();
    let mut columns = Vec::new();
    for spline in &curves.splines {
        for ((domain, name), column) in &spline.attributes {
            if name == "x" {
                domains.push(*domain);
                columns.push(column.clone());
            }
        }
    }
    assert_eq!(columns.len(), curves.splines.len(), "one x per spline");
    domains.dedup();
    assert_eq!(domains.len(), 1, "every spline stores x on the same domain");
    (domains[0], columns)
}

fn line(points: usize) -> GeoData {
    let positions: Vec<_> = (0..points).map(|i| Vec3::X * i as f32).collect();
    let spline =
        EvaluatedSpline::from_polyline(positions, vec![1.; points], vec![0.; points], false);
    GeoData::from_curves(Arc::new(EvaluatedCurve {
        splines: vec![spline],
    }))
}

fn floats<const N: usize>(values: [f32; N]) -> AttrColumn {
    AttrColumn::Float(values.to_vec())
}

#[test]
fn a_join_reads_every_input_on_the_domain_that_outranks_the_others() {
    let join = |a: AttrDomainIr, b: AttrDomainIr| {
        x(&GeoData::join(&[
            ramp(tall(), b, 10.5),
            ramp(wide(), a, 0.5),
        ]))
    };
    let (domain, AttrColumn::Float(values)) = join(Face, Edge) else {
        panic!("not a float")
    };
    assert_eq!(domain, Edge);
    // The edge between two faces reads their mean.
    let on_edges = |n: usize| (0..n).map(move |i| i as f32 * 1.75);
    assert_eq!(
        values[..7],
        on_edges(7).map(|v| v + 10.5).collect::<Vec<_>>()
    );
    let mut faces = values[7..].to_vec();
    faces.sort_by(f32::total_cmp);
    assert_eq!(faces, [0.5, 0.5, 0.5, 1.375, 2.25, 2.25, 2.25]);
    assert_eq!(
        join(Face, Point),
        (
            Point,
            floats([
                10.5, 12.25, 14., 15.75, 17.5, 19.25, 0.5, 0.5, 1.375, 1.375, 2.25, 2.25
            ])
        )
    );
    assert_eq!(
        join(Face, Corner),
        (
            Corner,
            floats([
                10.5, 12.25, 14., 15.75, 17.5, 19.25, 21., 22.75, 0.5, 0.5, 0.5, 0.5, 2.25, 2.25,
                2.25, 2.25
            ])
        )
    );
    // Neither the order of the inputs nor a third one without the attribute matters.
    let swapped = GeoData::join(&[wide(), ramp(wide(), Face, 0.5), ramp(tall(), Point, 10.5)]);
    assert_eq!(
        x(&swapped),
        (
            Point,
            floats([
                0., 0., 0., 0., 0., 0., 0.5, 0.5, 1.375, 1.375, 2.25, 2.25, 10.5, 12.25, 14.,
                15.75, 17.5, 19.25
            ])
        )
    );
}

#[test]
fn flags_adapt_to_a_joined_domain_as_blender_combines_booleans() {
    let (domain, column) = x(&GeoData::join(&[
        flags(tall(), Corner),
        flags(wide(), Point),
    ]));
    let AttrColumn::Bool(values) = column else {
        panic!("not a flag")
    };
    assert_eq!(domain, Corner);
    let mesh = wide();
    let expected: Vec<_> = mesh.points.face_corners.iter().map(|v| v % 3 < 2).collect();
    assert_eq!(values[8..], expected);
    // A corner is set when both of its edges are, a point when any of its edges is.
    let (_, corners) = x(&GeoData::join(&[
        flags(tall(), Corner),
        flags(wide(), Edge),
    ]));
    let (_, points) = x(&GeoData::join(&[flags(tall(), Point), flags(wide(), Edge)]));
    let (AttrColumn::Bool(corners), AttrColumn::Bool(points)) = (corners, points) else {
        panic!("not flags")
    };
    let set = |a: u32, b: u32| {
        let edge = mesh
            .points
            .edges
            .iter()
            .position(|e| *e == [a, b] || *e == [b, a]);
        edge.is_some_and(|e| e % 3 < 2)
    };
    for (face, range) in mesh.points.face_offsets.windows(2).enumerate() {
        let ring = &mesh.points.face_corners[range[0] as usize..range[1] as usize];
        for (i, &v) in ring.iter().enumerate() {
            let both = set(v, ring[(i + 1) % 4]) && set(ring[(i + 3) % 4], v);
            assert_eq!(corners[8 + face * 4 + i], both, "corner {i} of face {face}");
        }
    }
    for v in 0..6 {
        let any = (0..6).any(|other| set(v, other));
        assert_eq!(points[6 + v as usize], any, "point {v}");
    }
}

#[test]
fn a_join_uses_the_most_complex_type_in_any_input_order() {
    let one = |column: AttrColumn| mesh_line(1, Vec3::ZERO, Vec3::X).store_attribute("x", column);
    let turn = Quat::from_rotation_z(0.5);
    let types = [
        AttrColumn::Bool(vec![true]),
        AttrColumn::Int(vec![3]),
        AttrColumn::Float(vec![0.25]),
        AttrColumn::Vec3(vec![Vec3::new(0., 0., 0.5)]),
        AttrColumn::Quat(vec![turn]),
        AttrColumn::Color(vec![[0.1, 0.2, 0.3, 0.4]]),
        AttrColumn::Mat4(vec![Mat4::from_scale(Vec3::splat(2.))]),
    ];
    let same_type =
        |a: &AttrColumn, b: &AttrColumn| std::mem::discriminant(a) == std::mem::discriminant(b);
    for (i, simple) in types.iter().enumerate() {
        for complex in &types[i + 1..] {
            let first = GeoData::join(&[one(simple.clone()), one(complex.clone())]);
            let last = GeoData::join(&[one(complex.clone()), one(simple.clone())]);
            let ((_, first), (_, last)) = (x(&first), x(&last));
            assert!(
                same_type(&first, complex),
                "{simple:?} then {complex:?}: {first:?}"
            );
            assert!(
                same_type(&last, complex),
                "{complex:?} then {simple:?}: {last:?}"
            );
            assert_eq!(first.get(1), complex.get(0));
            assert_eq!(last.get(0), complex.get(0));
            assert_eq!(first.get(0), last.get(1), "the same conversion either way");
        }
    }
    let joined = |a: usize, b: usize| {
        x(&GeoData::join(&[
            one(types[a].clone()),
            one(types[b].clone()),
        ]))
        .1
        .get(0)
    };
    assert_eq!(joined(0, 2), AttrValue::Float(1.));
    assert_eq!(joined(1, 3), AttrValue::Vec3(Vec3::splat(3.)));
    assert_eq!(joined(2, 5), AttrValue::Color([0.25, 0.25, 0.25, 1.]));
    assert_eq!(joined(4, 6), AttrValue::Mat4(Mat4::from_quat(turn)));
    let AttrValue::Quat(q) = joined(3, 4) else {
        panic!("not a rotation")
    };
    assert!(
        q.abs_diff_eq(turn, 1e-6),
        "a vector is an Euler rotation: {q:?}"
    );
    let AttrValue::Quat(q) = joined(2, 4) else {
        panic!("not a rotation")
    };
    assert!(
        q.x > 0.05 && q.z > 0.05,
        "a number turns around every axis: {q:?}"
    );
    // Blender has no conversion between these, so the attribute gets its default.
    assert_eq!(joined(0, 4), AttrValue::Quat(Quat::IDENTITY));
    assert_eq!(joined(4, 5), AttrValue::Color([0.; 4]));
    assert_eq!(joined(3, 6), AttrValue::Mat4(Mat4::ZERO));
}

#[test]
fn one_input_keeps_its_attributes_as_they_are() {
    let alone = GeoData::join(&[flags(wide(), Face), GeoData::default()]);
    assert_eq!(x(&alone), (Face, AttrColumn::Bool(vec![true, true])));
}

#[test]
fn storing_on_another_domain_replaces_the_attribute() {
    let stored = ramp(flags(wide(), Point), Edge, 0.5);
    assert_eq!(x(&stored).0, Edge);
    // A join can then read the attribute from one place.
    let joined = GeoData::join(&[stored, ramp(tall(), Face, 20.5)]);
    let (domain, column) = x(&joined);
    assert_eq!((domain, column.get(0)), (Edge, AttrValue::Float(0.5)));
}

#[test]
fn realized_instances_end_on_one_domain_and_type() {
    let instances = |sites, prototype: &GeoData| ramp(place(sites, prototype), Instance, 50.5);
    // The attribute of the mesh wins, in the type and on the domain of both.
    let own = instances(2, &flags(wide(), Face)).realize_inline_instances();
    assert_eq!(x(&own), (Point, floats([1.; 12])));
    // Blender only copies a mesh that is alone in the result.
    let alone = instances(1, &flags(wide(), Face)).realize_inline_instances();
    assert_eq!(x(&alone), (Face, AttrColumn::Bool(vec![true, true])));
    // Values of the instances go where the real geometry has the attribute.
    let quad = mesh_grid(1., 1., 2, 2);
    let beside = GeoData::join(&[ramp(wide(), Corner, 0.5), instances(2, &quad)]);
    assert_eq!(
        x(&beside.realize_inline_instances()),
        (
            Corner,
            floats([
                0.5, 2.25, 4., 5.75, 7.5, 9.25, 11., 12.75, 50.5, 50.5, 50.5, 50.5, 52.25, 52.25,
                52.25, 52.25
            ])
        )
    );
}

#[test]
fn every_level_of_nested_instances_counts_towards_the_domain_and_type() {
    let inner = place(2, &flags(wide(), Face)).store_attribute_on(
        Instance,
        "x",
        AttrColumn::Int(vec![7, 8]),
    );
    let outer = place(2, &inner).store_attribute_on(
        Instance,
        "x",
        AttrColumn::Vec3(vec![Vec3::splat(50.); 2]),
    );
    assert_eq!(
        x(&outer.realize_inline_instances()),
        (Point, AttrColumn::Vec3(vec![Vec3::ONE; 24]))
    );
    // Flags of faces are read on the points once, not on the edges in between.
    let mixed = GeoData::join(&[flags(wide(), Face), flags(tall(), Edge)]);
    let real = GeoData::join(&[ramp(wide(), Point, 0.5), place(2, &mixed)]);
    let (domain, AttrColumn::Float(values)) = x(&real.realize_inline_instances()) else {
        panic!("not a float")
    };
    assert_eq!((domain, values.len()), (Point, 30));
    assert_eq!(values[..6], [0.5, 2.25, 4., 5.75, 7.5, 9.25]);
}

#[test]
fn joined_curves_store_an_attribute_on_one_domain_in_one_type() {
    let joined = GeoData::join(&[line(2), ramp(line(4), Point, 10.5), flags(line(3), Curve)]);
    assert_eq!(
        spline_x(&joined),
        (
            Point,
            vec![
                floats([0.; 2]),
                floats([10.5, 12.25, 14., 15.75]),
                floats([1.; 3])
            ]
        )
    );
}

#[test]
fn realized_curves_take_the_attributes_of_their_instances() {
    let stored = |sites, prototype: &GeoData| ramp(place(sites, prototype), Instance, 50.5);
    assert_eq!(
        spline_x(&stored(2, &line(3)).realize_inline_instances()),
        (Curve, vec![floats([50.5]), floats([52.25])])
    );
    // The curves of an instance come before the ones beside it.
    let real = GeoData::join(&[ramp(line(4), Point, 0.5), stored(2, &line(3))]);
    assert_eq!(
        spline_x(&real.realize_inline_instances()),
        (
            Point,
            vec![
                floats([50.5; 3]),
                floats([52.25; 3]),
                floats([0.5, 2.25, 4., 5.75])
            ]
        )
    );
}
