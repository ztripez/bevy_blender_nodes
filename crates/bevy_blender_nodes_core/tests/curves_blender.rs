//! Fillet Curve and Curve to Mesh, with every expected value recorded from Blender 5.2.

use bevy_blender_nodes_core::{
    AttrColumn, EvaluatedCurve, EvaluatedSpline, FieldCtx, FilletMode, GeoData,
    curves::ops as curve_ops, mesh_line,
};
use bevy_blender_nodes_ir::{AttrDomainIr, BezierPointIr, BezierSplineIr};
use bevy_math::Vec3;
use std::sync::Arc;

const STRAIGHT: [[f32; 3]; 5] = [
    [0., 0., 0.],
    [1., 0., 0.],
    [2., 0., 0.],
    [2., 1., 0.],
    [2., 2., 0.5],
];
const HAIRPIN: [[f32; 3]; 5] = [
    [0., 0., 0.],
    [2., 0., 0.],
    [0.5, 0., 0.],
    [0.5, 1.5, 0.],
    [0.5, 0.2, 0.],
];
const DOUBLED: [[f32; 3]; 5] = [
    [0., 0., 0.],
    [1., 0., 0.],
    [1., 0., 0.],
    [1., 1., 0.],
    [2., 1., 0.],
];
const SHARP: [[f32; 3]; 5] = [
    [0., 0., 0.],
    [1., 0., 0.],
    [1., 1., 0.],
    [0., 1., 0.6],
    [0., 2., 0.2],
];

fn poly(points: &[[f32; 3]], radii: Vec<f32>, cyclic: bool) -> GeoData {
    let points: Vec<Vec3> = points.iter().copied().map(Vec3::from_array).collect();
    let tilts = vec![0.0; points.len()];
    let spline = EvaluatedSpline::from_polyline(points, radii, tilts, cyclic);
    GeoData::from_curves(Arc::new(EvaluatedCurve::from(vec![spline])))
}

struct Fillet {
    mode: FilletMode,
    limit: bool,
    radius: fn(usize) -> f32,
    count: fn(usize) -> i32,
}

const POLY: Fillet = Fillet {
    mode: FilletMode::Poly,
    limit: true,
    radius: |_| 0.2,
    count: |_| 3,
};

fn fillet(points: &[[f32; 3]], cyclic: bool, options: &Fillet) -> Vec<Vec3> {
    let input = poly(points, vec![1.0; points.len()], cyclic);
    let radius = |_: &FieldCtx<'_>, i: usize| (options.radius)(i);
    let count = |_: &FieldCtx<'_>, i: usize| (options.count)(i);
    let count: Option<curve_ops::CurveIntField<'_>> =
        (options.mode == FilletMode::Poly).then_some(&count);
    curve_ops::fillet_curves_with_fields(input, options.mode, options.limit, &radius, count)
        .curves
        .map(|c| c.splines[0].control_positions.clone())
        .unwrap_or_default()
}

fn assert_near(actual: &[Vec3], blender: &[[f32; 3]]) {
    assert_eq!(actual.len(), blender.len(), "{actual:?}");
    for (i, (a, b)) in actual.iter().zip(blender).enumerate() {
        let b = Vec3::from_array(*b);
        let tolerance = 1.0e-6 * b.abs().max_element().max(1.0);
        assert!(a.distance(b) <= tolerance, "point {i}: {a} != Blender {b}");
    }
}

#[test]
fn a_straight_corner_becomes_coincident_points() {
    let options = Fillet {
        mode: FilletMode::Bezier,
        ..POLY
    };
    assert_near(
        &fillet(&STRAIGHT, false, &options),
        &[
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 0., 0.],
            [1.8, 0., 0.],
            [2., 0.2, 0.],
            [2., 0.952_786_45, 0.],
            [2., 1.042_229, 0.021_114_556],
            [2., 2., 0.5],
        ],
    );
}

#[test]
fn doubled_points_are_filleted_as_right_angles() {
    let options = Fillet {
        limit: false,
        ..POLY
    };
    assert_near(
        &fillet(&DOUBLED, false, &options),
        &[
            [0., 0., 0.],
            [0.653_589_85, 0., 0.],
            [0.641_052_2, 0., 0.],
            [0.609_305_74, 0., 0.],
            [1., 0., 0.],
            [1., 0., 0.],
            [1., 0.093_582_24, 0.],
            [1., 0.330_540_78, 0.],
            [1., 0.346_410_2, 0.],
            [1., 0.8, 0.],
            [1.026_794_9, 0.9, 0.],
            [1.1, 0.973_205_15, 0.],
            [1.2, 1., 0.],
            [2., 1., 0.],
        ],
    );
}

#[test]
fn a_folded_corner_collapses_only_with_a_limited_radius() {
    let limited = [
        [0., 0., 0.],
        [2., 0., 0.],
        [2., 0., 0.],
        [2., 0., 0.],
        [2., 0., 0.],
        [0.5, 0., 0.],
        [0.5, 0., 0.],
        [0.5, 0., 0.],
        [0.5, 0., 0.],
        [0.5, 1.5, 0.],
        [0.5, 1.5, 0.],
        [0.5, 1.5, 0.],
        [0.5, 1.5, 0.],
        [0.5, 0.2, 0.],
    ];
    assert_near(&fillet(&HAIRPIN, false, &POLY), &limited);
    // Without the limit Blender moves the arc far away: the tangent of half the angle, just
    // over a quarter turn in single precision, is a large negative number.
    let options = Fillet {
        mode: FilletMode::Bezier,
        limit: false,
        ..POLY
    };
    assert_near(
        &fillet(&HAIRPIN, false, &options),
        &[
            [0., 0., 0.],
            [4_575_468.5, 0., 0.],
            [4_575_468.5, 0., 0.],
            [0.7, 0., 0.],
            [0.5, 0.2, 0.],
            [0.5, 4_575_468., 0.],
            [0.5, 4_575_468., 0.],
            [0.5, 0.2, 0.],
        ],
    );
    // A closed curve of two points folds at both.
    let blender = [[0., 0., 0.]; 4]
        .into_iter()
        .chain([[2., 0., 0.]; 4])
        .collect::<Vec<_>>();
    assert_near(&fillet(&HAIRPIN[..2], true, &POLY), &blender);
}

#[test]
fn closed_corners_share_the_length_between_them() {
    let options = Fillet {
        mode: FilletMode::Bezier,
        radius: |_| 1.5,
        ..POLY
    };
    assert_near(
        &fillet(&SHARP, true, &options),
        &[
            [0., 0.393_328_43, 0.039_332_844],
            [0.395_290_2, 0., 0.],
            [0.5, 0., 0.],
            [1., 0.5, 0.],
            [1., 0.5, 0.],
            [0.571_253_54, 1., 0.257_247_9],
            [0.211_516_72, 1., 0.473_09],
            [0., 1.229_026_2, 0.508_389_53],
            [0., 1.229_026_1, 0.508_389_53],
            [0., 1.173_756_7, 0.117_375_67],
        ],
    );
}

#[test]
fn a_count_below_one_leaves_the_corner() {
    let options = Fillet {
        count: |i| i as i32 - 1,
        ..POLY
    };
    assert_near(
        &fillet(&SHARP, false, &options),
        &[
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 0.8, 0.],
            [0.828_501_4, 1., 0.102_899_16],
            [0.208_102_7, 1., 0.475_138_4],
            [0.063_602_135, 1.068_867_2, 0.534_291_86],
            [0., 1.225_329_5, 0.509_868_2],
            [0., 2., 0.2],
        ],
    );
}

#[test]
fn a_zero_radius_leaves_the_corner() {
    let options = Fillet {
        limit: false,
        radius: |i| 0.1 * i as f32 - 0.1,
        ..POLY
    };
    assert_near(
        &fillet(&SHARP, false, &options),
        &[
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 0.9, 0.],
            [0.988_511_8, 0.95, 0.006_892_938],
            [0.957_125_37, 0.986_602_5, 0.025_724_784],
            [0.914_250_73, 1., 0.051_449_58],
            [0.208_102_72, 1., 0.475_138_37],
            [0.107_416_51, 1.031_739_7, 0.522_854_2],
            [0.029_313_102, 1.116_308_5, 0.535_888_73],
            [0., 1.225_329_5, 0.509_868_2],
            [0., 2., 0.2],
        ],
    );
}

/// Distance between the first two corners of each swept quadrilateral: its scale times two.
fn ring_sizes(mesh: &GeoData) -> Vec<f32> {
    let rings = mesh.points.positions.chunks(4);
    rings.map(|ring| ring[0].distance(ring[1])).collect()
}

fn upright(radii: Vec<f32>) -> GeoData {
    let points: Vec<[f32; 3]> = (0..radii.len()).map(|i| [0., 0., i as f32]).collect();
    poly(&points, radii, false)
}

fn quad() -> EvaluatedCurve {
    let corners = [[1., 1., 0.], [-1., 1., 0.], [-1., -1., 0.], [1., -1., 0.]];
    let points = corners.map(Vec3::from_array).to_vec();
    let spline = EvaluatedSpline::from_polyline(points, vec![1.; 4], vec![0.; 4], true);
    EvaluatedCurve::from(vec![spline])
}

fn assert_sizes(mesh: &GeoData, expected: &[f32]) {
    let sizes = ring_sizes(mesh);
    assert_eq!(sizes.len(), expected.len(), "{sizes:?}");
    for (a, b) in sizes.iter().zip(expected) {
        assert!((a - b).abs() < 1.0e-6, "{sizes:?} != {expected:?}");
    }
}

#[test]
fn a_sweep_takes_its_size_from_the_scale_and_not_from_the_radius() {
    let path = upright(vec![0.5, 0.75, 1.0]);
    let profile = quad();
    let sweep =
        |scale: fn(&FieldCtx<'_>, usize) -> f32| path.sweep_curves(Some(&profile), false, scale);
    assert_sizes(&sweep(|_, _| 1.0), &[2., 2., 2.]);
    assert_sizes(&sweep(|_, _| 0.5), &[1., 1., 1.]);
    assert_sizes(&sweep(|_, i| i as f32 + 0.5), &[1., 3., 5.]);
    // The radius connected to the scale.
    assert_sizes(
        &sweep(|g, i| g.domain_radius(AttrDomainIr::Point, i)),
        &[1., 1.5, 2.],
    );
}

#[test]
fn a_scale_field_counts_the_points_of_all_splines() {
    let mut path = upright(vec![1.0; 2]);
    let two = path.curves.iter().flat_map(|c| &c.splines);
    let two = two.chain(path.curves.iter().flat_map(|c| &c.splines));
    let splines: Vec<EvaluatedSpline> = two.cloned().collect();
    path.curves = Some(Arc::new(EvaluatedCurve::from(splines)));
    let mesh = path.sweep_curves(Some(&quad()), false, |_, i| i as f32 + 1.0);
    assert_sizes(&mesh, &[2., 4., 6., 8.]);
}

#[test]
fn a_mesh_without_curves_passes_through_a_sweep() {
    let line = mesh_line(3, Vec3::ZERO, Vec3::X);
    let result = line.sweep_curves(Some(&quad()), false, |_, _| 1.0);
    assert_eq!(result.points.positions, line.points.positions);
    // Beside a curve the swept mesh replaces it.
    let both = GeoData::join(&[line, upright(vec![1.0; 2])]);
    let result = both.sweep_curves(Some(&quad()), false, |_, _| 1.0);
    assert_sizes(&result, &[2., 2.]);
    assert!(result.curves.is_none());
}

/// A Bézier curve of six points with resolution 4. Vector handles at points 1 and 2 leave one
/// evaluated point between them; all other segments have four.
fn uneven_bezier() -> GeoData {
    let point = |i: usize| {
        let kind = if matches!(i, 1 | 2) { "VECTOR" } else { "AUTO" };
        let co = [i as f32, 0., 0.];
        BezierPointIr {
            co,
            handle_left: [i as f32 - 1.0 / 3.0, 0., 0.],
            handle_right: [i as f32 + 1.0 / 3.0, 0., 0.],
            handle_left_type: Some(kind.to_owned()),
            handle_right_type: Some(kind.to_owned()),
            radius: 1.0,
            tilt: 0.0,
        }
    };
    let spline = EvaluatedSpline::from_bezier_ir(&BezierSplineIr {
        spline_type: Some("BEZIER".to_owned()),
        resolution_u: 4,
        points: (0..6).map(point).collect(),
        ..BezierSplineIr::default()
    });
    GeoData::from_curves(Arc::new(EvaluatedCurve::from(vec![spline])))
}

#[test]
fn attributes_follow_segments_of_uneven_length() {
    let curve = uneven_bezier()
        .store_attribute("whole", AttrColumn::Int(vec![0, 7, 14, 21, 28, 35]))
        .store_attribute(
            "odd",
            AttrColumn::Bool(vec![false, true, false, true, false, true]),
        );
    let wire = curve.sweep_curves(None, false, |_, _| 1.0);
    let column = |name: &str| {
        let key = (AttrDomainIr::Point, name.to_owned());
        wire.points.attributes.get(&key)
    };
    let whole = vec![
        0, 2, 4, 5, 7, 14, 16, 18, 19, 21, 23, 25, 26, 28, 30, 32, 33, 35,
    ];
    assert_eq!(column("whole"), Some(&AttrColumn::Int(whole)));
    // Half way counts as true.
    let odd = [0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 1, 1].map(|b| b == 1);
    assert_eq!(column("odd"), Some(&AttrColumn::Bool(odd.to_vec())));
}
