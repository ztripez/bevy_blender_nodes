//! Radius and tilt of curves and point clouds as attributes, and built-in attributes that are
//! stored for some elements only. Expected values come from Blender 5.2.

#![allow(clippy::float_cmp)]

use bevy_blender_nodes_core::{
    AttrColumn, AttrValue, EvaluatedCurve, EvaluatedSpline, GeoData, curve_to_mesh,
    domain::mesh_ops::{MeshToCurveMode, mesh_to_curve},
    mesh_grid, mesh_line,
};
use bevy_blender_nodes_ir::{
    AttrDomainIr::{Curve, Edge, Face, Instance, Point},
    AttributeValuesIr, BezierPointIr, BezierSplineIr, CurveObjectIr, MeshIr, NamedAttributeIr,
};
use bevy_math::Vec3;
use std::sync::Arc;

fn curves(curve: EvaluatedCurve) -> GeoData {
    GeoData::from_curves(Arc::new(curve))
}

/// A Curve Line, which has no radius in Blender.
fn line() -> GeoData {
    curves(EvaluatedCurve::line(Vec3::ZERO, Vec3::Z))
}

fn with_radii(radii: &[f32]) -> GeoData {
    let points = (0..radii.len()).map(|i| Vec3::X * i as f32).collect();
    let tilts = vec![0.; radii.len()];
    let spline = EvaluatedSpline::from_polyline(points, radii.to_vec(), tilts, false);
    curves(EvaluatedCurve::from(vec![spline]))
}

/// A `CURVES` object without a radius, but with stale numbers in its place.
fn bare_object() -> GeoData {
    let point = |x: f32| BezierPointIr {
        co: [x, 0., 0.],
        radius: 1.,
        ..BezierPointIr::default()
    };
    curves(EvaluatedCurve::from_ir(&CurveObjectIr {
        splines: vec![BezierSplineIr {
            spline_type: Some("CATMULL_ROM".into()),
            resolution_u: 3,
            points: vec![point(0.), point(1.)],
            ..BezierSplineIr::default()
        }],
        without_radius: true,
        ..CurveObjectIr::default()
    }))
}

fn floats(geo: &GeoData, name: &str, count: usize) -> Vec<f32> {
    let read = |i| geo.attr_on_domain(Point, name, i).as_f32();
    (0..count).map(read).collect()
}

/// The named attribute and the Radius input agree, and the attribute exists or not.
#[track_caller]
fn check(geo: &GeoData, exists: bool, radii: &[f32]) {
    assert_eq!(geo.has_attribute(Point, "radius"), exists);
    assert_eq!(floats(geo, "radius", radii.len()), radii);
    let fields: Vec<f32> = (0..radii.len())
        .map(|i| geo.domain_radius(Point, i))
        .collect();
    assert_eq!(fields, radii);
}

#[test]
fn curves_without_a_radius_read_zero() {
    check(&line(), false, &[0., 0.]);
    check(&bare_object(), false, &[0., 0.]);
    assert_eq!(line().domain_radius(Curve, 0), 0.);
    let three = mesh_to_curve(
        mesh_line(3, Vec3::ZERO, Vec3::X),
        MeshToCurveMode::Edges,
        |_, _| true,
    );
    check(&three, false, &[0.; 3]);
    let copies = line().duplicate_elements(Point, None, |_, _| Some(2));
    check(&copies, false, &[0.; 4]);
}

#[test]
fn edits_keep_a_curve_without_a_radius() {
    let edited = |edit: fn(&EvaluatedSpline) -> EvaluatedSpline| {
        line().map_splines(|_, _, spline| Some(edit(spline)))
    };
    check(&edited(|s| s.resample_count(4)), false, &[0.; 4]);
    check(&edited(|s| s.trimmed(0.2, 0.7, false)), false, &[0.; 2]);
    check(&edited(EvaluatedSpline::reversed), false, &[0.; 2]);
    check(
        &line().transform_geometry(Vec3::X, Vec3::ZERO, Vec3::ONE),
        false,
        &[0.; 2],
    );
}

#[test]
fn set_curve_radius_creates_the_attribute() {
    let nothing = line().set_curve_values(false, |_, _| None);
    check(&nothing, true, &[0., 0.]);
    let first = line().set_curve_values(false, |_, i| (i == 0).then_some(0.3));
    check(&first, true, &[0.3, 0.]);
    let tilted = line().set_curve_values(true, |_, _| Some(0.3));
    check(&tilted, false, &[0., 0.]);
}

#[test]
fn a_stored_radius_is_the_radius_of_the_curve() {
    let radii = AttrColumn::Float(vec![0.5, 0.75]);
    check(
        &line().store_attribute_on(Point, "radius", radii.clone()),
        true,
        &[0.5, 0.75],
    );
    // Blender skips a built-in attribute on another domain or of another type.
    let on_curve = AttrColumn::Float(vec![4.]);
    check(
        &line().store_attribute_on(Curve, "radius", on_curve),
        false,
        &[0., 0.],
    );
    let whole = AttrColumn::Int(vec![4, 5]);
    check(
        &with_radii(&[2., 3.]).store_attribute_on(Point, "radius", whole),
        true,
        &[2., 3.],
    );
    let stored = line().store_attribute_on(Point, "radius", radii);
    check(&stored.remove_attribute("radius"), false, &[0., 0.]);
}

#[test]
fn a_stored_tilt_twists_the_sweep() {
    let quarter = std::f32::consts::FRAC_PI_2;
    let tilts = AttrColumn::Float(vec![0., quarter]);
    let twisted = line().store_attribute_on(Point, "tilt", tilts);
    assert_eq!(floats(&twisted, "tilt", 2), [0., quarter]);
    let profile = EvaluatedCurve::line(Vec3::ZERO, Vec3::X);
    let ends = |geo: &GeoData| {
        let Some(path) = geo.curves.as_deref() else {
            panic!("no curves");
        };
        let mesh = curve_to_mesh(path, Some(&profile), &[1., 1.], false);
        let across = |ring: usize| mesh.points.positions[2 * ring + 1].normalize_or_zero();
        let [first, last] = [across(0), across(1)].map(|v| (v * Vec3::new(1., 1., 0.)).normalize());
        first.dot(last)
    };
    assert!((ends(&line()) - 1.).abs() < 1e-5);
    assert!(ends(&twisted).abs() < 1e-5);
    assert!((ends(&twisted.remove_attribute("tilt")) - 1.).abs() < 1e-5);
}

#[test]
fn a_join_fills_a_missing_curve_radius_with_one() {
    let some = with_radii(&[0.3, 0.3]);
    let join = |a: &GeoData, b: &GeoData| GeoData::join(&[a.clone(), b.clone()]);
    check(&join(&line(), &some), true, &[1., 1., 0.3, 0.3]);
    check(&join(&some, &line()), true, &[0.3, 0.3, 1., 1.]);
    check(&join(&line(), &line()), false, &[0.; 4]);
}

#[test]
fn mesh_to_curve_takes_a_radius_from_floats_on_points() {
    let grid = |domain, column| {
        mesh_to_curve(
            mesh_grid(1., 1., 2, 2).store_attribute_on(domain, "radius", column),
            MeshToCurveMode::Faces,
            |_, _| true,
        )
    };
    let points = grid(Point, AttrColumn::Float(vec![1., 2., 3., 4.]));
    assert!(points.has_attribute(Point, "radius"));
    let mut read = floats(&points, "radius", 4);
    read.sort_by(f32::total_cmp);
    assert_eq!(read, [1., 2., 3., 4.]);
    let whole = grid(Point, AttrColumn::Int(vec![1, 2, 3, 4]));
    check(&whole, false, &[0.; 4]);
    let faces = grid(Face, AttrColumn::Float(vec![5.]));
    check(&faces, false, &[0.; 4]);
}

fn cloud(positions: &[Vec3], radii: &[f32]) -> GeoData {
    let mut cloud = GeoData::from_point_fields(positions.len() as i32, |_, i| (positions[i], 0.));
    cloud.points.radii = radii.to_vec();
    cloud
}

#[test]
fn point_clouds_can_be_without_a_radius() {
    let spots = [Vec3::ZERO, Vec3::Y, Vec3::Y * 2.];
    let (bare, disks) = (cloud(&spots, &[]), cloud(&spots, &[0.3; 3]));
    check(&bare, false, &[0.; 3]);
    let some = |geo: GeoData| geo.set_point_radius(|_, i| (i == 0).then_some(0.7));
    check(&some(bare.clone()), true, &[0.7, 0., 0.]);
    check(&some(disks.clone()), true, &[0.7, 0.3, 0.3]);
    let joined = GeoData::join(&[bare.clone(), disks]);
    check(&joined, true, &[0.01, 0.01, 0.01, 0.3, 0.3, 0.3]);
    let stored = bare.store_attribute_on(Point, "radius", AttrColumn::Float(vec![0.5, 0., 0.]));
    check(&stored, true, &[0.5, 0., 0.]);
    assert_eq!(stored.points.radii, [0.5, 0., 0.]);
}

#[test]
fn a_bounding_box_pads_elements_without_a_radius_by_a_hundredth() {
    let near = |geo: &GeoData, low: Vec3, high: Vec3| {
        let Some((lo, hi)) = geo.bounds(true) else {
            panic!("no bounds");
        };
        assert!(
            lo.abs_diff_eq(low, 1e-6) && hi.abs_diff_eq(high, 1e-6),
            "{lo} {hi}"
        );
    };
    let pad = Vec3::splat(0.01);
    near(&line(), -pad, Vec3::Z + pad);
    near(&bare_object(), -pad, Vec3::X + pad);
    near(&cloud(&[Vec3::ZERO, Vec3::Y], &[]), -pad, Vec3::Y + pad);
    near(&with_radii(&[0., 0.]), Vec3::ZERO, Vec3::X);
}

#[test]
fn built_in_attributes_are_read_for_the_elements_a_store_leaves_out() {
    let mut grid = mesh_grid(1., 1., 3, 2);
    grid.points.face_materials = vec![3, 2];
    grid.points.face_smooth = vec![true, false];
    let read = |name, i| grid.points.attr_on_domain(Face, name, i);
    assert_eq!(
        [read("material_index", 0), read("material_index", 1)],
        [3, 2].map(AttrValue::Int)
    );
    assert_eq!(
        [read("sharp_face", 0), read("sharp_face", 1)],
        [false, true].map(AttrValue::Bool)
    );
    assert_eq!(
        grid.points.attr_on_domain(Point, "position", 1),
        AttrValue::Vec3(grid.points.positions[1])
    );
    let sizes = cloud(&[Vec3::ZERO, Vec3::Y], &[0.4, 0.6]);
    assert_eq!(
        sizes.points.attr_on_domain(Point, "radius", 1),
        AttrValue::Float(0.6)
    );
    assert_eq!(
        grid.points.attr_on_domain(Edge, "nothing", 0),
        AttrValue::Float(0.)
    );
    assert!(!grid.has_attribute(Instance, "radius"));
}

#[test]
fn stored_sharp_faces_change_the_shading() {
    let mut grid = mesh_grid(1., 1., 3, 2);
    grid.points.face_smooth = vec![true, true];
    let sharp = AttrColumn::Bool(vec![true, false]);
    let stored = grid.clone().store_attribute_on(Face, "sharp_face", sharp);
    assert_eq!(stored.points.face_smooth, [false, true]);
    let on_points = AttrColumn::Bool(vec![true; 6]);
    let skipped = grid.store_attribute_on(Point, "sharp_face", on_points);
    assert_eq!(skipped.points.face_smooth, [true, true]);
    assert!(!skipped.has_attribute(Point, "sharp_face"));
}

/// Exports before schema 4 name the asset's materials on the faces and keep Blender's slot
/// numbers as an attribute.
#[test]
fn old_exports_get_the_slots_that_their_faces_use() {
    let read = |face_materials: Vec<u16>, numbers: Option<Vec<i32>>| {
        let attributes = numbers.map(|numbers| NamedAttributeIr {
            name: "material_index".into(),
            domain: Face,
            values: AttributeValuesIr::Int(numbers),
        });
        let geo = GeoData::from_mesh_ir(&MeshIr {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
            face_offsets: vec![0, 3, 6],
            face_corners: vec![0, 1, 2, 0, 2, 3],
            face_materials,
            attributes: attributes.into_iter().collect(),
            ..MeshIr::default()
        });
        (geo.points.material_slots, geo.points.face_materials)
    };
    assert_eq!(
        read(vec![2, 1], Some(vec![0, 2])),
        (vec![2, 0, 1], vec![0, 2])
    );
    // Without the numbers there is a slot for each material.
    assert_eq!(read(vec![2, 1], None), (vec![0, 1, 2], vec![2, 1]));
    assert_eq!(
        read(vec![2, 1], Some(vec![0, 0])),
        (vec![0, 1, 2], vec![2, 1])
    );
    assert_eq!(read(vec![0, 0], None), (vec![], vec![0, 0]));
}
