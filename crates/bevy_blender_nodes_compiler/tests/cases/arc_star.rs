//! Verify Arc and Star through lowering, staged evaluation and generated Rust.

use super::{eval_and_check_two_stage, link, node, single_node_project, sock};
use bevy_blender_nodes_compiler::{analyze_project, generate_bevy_plugin_crate};
use bevy_blender_nodes_core::{EvaluatedCurve, GeoData};
use bevy_blender_nodes_ir::{AttrDomainIr, NodeSocketIr, ProjectIr, SocketValue};
use bevy_math::Vec3;
use std::{f32::consts::FRAC_PI_2, path::Path};

fn float(name: &str, value: f32) -> NodeSocketIr {
    sock(name, "NodeSocketFloat", Some(SocketValue::Float(value)))
}

fn boolean(name: &str, value: bool) -> NodeSocketIr {
    sock(name, "NodeSocketBool", Some(SocketValue::Bool(value)))
}

fn capture(project: &mut ProjectIr, output: &str, ty: &str, socket: &str) {
    let tree = project
        .geo_trees
        .get_mut("ParityTree")
        .unwrap_or_else(|| panic!("fixture geometry tree missing"));
    tree.nodes[0].outputs.push(sock(output, socket, None));
    let geo = || sock("Geometry", "NodeSocketGeometry", None);
    tree.nodes.push(node(
        output,
        "GeometryNodeStoreNamedAttribute",
        &[
            ("data_type", SocketValue::Str(ty.into())),
            ("domain", SocketValue::Str("POINT".into())),
        ],
        vec![
            geo(),
            boolean("Selection", true),
            sock(
                "Name",
                "NodeSocketString",
                Some(SocketValue::Str(output.into())),
            ),
            sock("Value", socket, None),
        ],
        vec![geo()],
    ));
    let mut edge = tree.links.remove(0);
    edge.to_node = output.into();
    tree.links
        .insert(0, link(output, "Geometry", "Output", "Geometry", 0));
    tree.links.push(edge);
    tree.links.push(link("Op", output, output, "Value", 0));
}

fn check(project: &ProjectIr, method: &str) -> GeoData {
    let geo = eval_and_check_two_stage(project);
    let bundle = analyze_project(project);
    let files = generate_bevy_plugin_crate(&bundle, "arc_probe", Path::new("../.."))
        .unwrap_or_else(|e| panic!("code generation failed: {e}"));
    assert!(files.lib_rs.contains(method));
    geo
}

#[test]
fn star_twists_inner_points_and_captures_the_outer_selection() {
    let mut project = single_node_project(
        "Star",
        "GeometryNodeCurveStar",
        &[],
        vec![
            sock("Points", "NodeSocketInt", Some(SocketValue::Int(2))),
            float("Inner Radius", 1.0),
            float("Outer Radius", 2.0),
            float("Twist", -std::f32::consts::FRAC_PI_3),
        ],
        "Curve",
    );
    capture(&mut project, "Outer Points", "BOOLEAN", "NodeSocketBool");
    let geo = check(&project, "EvaluatedCurve::star");
    let s = &geo
        .curves
        .as_ref()
        .unwrap_or_else(|| panic!("expected a spline"))
        .splines[0];
    assert!(s.cyclic);
    assert_eq!(s.control_point_count, 6);
    assert_eq!(s.polyline[0], 2.0 * Vec3::X);
    assert!(s.polyline[1].abs_diff_eq(Vec3::X, 1e-6));
    assert!(
        s.attributes
            .keys()
            .all(|(_, name)| name == "Outer Points" || name.starts_with('\0')),
        "the star's own selection attribute must stay anonymous: {:?}",
        s.attributes.keys()
    );
    for i in 0..6 {
        assert_eq!(
            geo.attr_on_domain(AttrDomainIr::Point, "Outer Points", i)
                .as_bool(),
            i % 2 == 0
        );
    }
}

#[test]
fn radius_arc_inverts_the_sweep_and_closes_through_center() {
    let project = single_node_project(
        "Arc",
        "GeometryNodeCurveArc",
        &[],
        vec![
            sock("Resolution", "NodeSocketInt", Some(SocketValue::Int(4))),
            float("Radius", 2.0),
            float("Start Angle", FRAC_PI_2),
            float("Sweep Angle", FRAC_PI_2),
            boolean("Connect Center", true),
            boolean("Invert Arc", true),
        ],
        "Curve",
    );
    let geo = check(&project, "EvaluatedCurve::arc_radius");
    let s = &geo
        .curves
        .as_ref()
        .unwrap_or_else(|| panic!("expected a spline"))
        .splines[0];
    assert!(s.cyclic);
    assert_eq!(s.control_point_count, 5);
    for (i, p) in [Vec3::Y, Vec3::X, -Vec3::Y, -Vec3::X, Vec3::ZERO]
        .into_iter()
        .enumerate()
    {
        assert!(s.polyline[i].abs_diff_eq(2.0 * p, 1e-5));
    }
}

#[test]
fn three_point_arc_measures_its_plane_and_handles_degenerate_inputs() {
    let v = |name, p: Vec3| {
        sock(
            name,
            "NodeSocketVector",
            Some(SocketValue::Vec3(p.to_array())),
        )
    };
    let center = Vec3::new(1.0, 3.0, 2.0);
    let points = [center - Vec3::X, center + Vec3::Y, center + Vec3::X];
    let mut project = single_node_project(
        "Arc",
        "GeometryNodeCurveArc",
        &[("mode", SocketValue::Str("POINTS".into()))],
        vec![
            sock("Resolution", "NodeSocketInt", Some(SocketValue::Int(3))),
            v("Start", points[0]),
            v("Middle", points[1]),
            v("End", points[2]),
            float("Offset Angle", 0.0),
            boolean("Connect Center", false),
            boolean("Invert Arc", false),
        ],
        "Curve",
    );
    capture(&mut project, "Center", "FLOAT_VECTOR", "NodeSocketVector");
    capture(&mut project, "Normal", "FLOAT_VECTOR", "NodeSocketVector");
    capture(&mut project, "Radius", "FLOAT", "NodeSocketFloat");
    let geo = check(&project, "EvaluatedCurve::arc_properties");
    let s = &geo
        .curves
        .as_ref()
        .unwrap_or_else(|| panic!("expected a spline"))
        .splines[0];
    assert!(!s.cyclic);
    for (actual, expected) in s.polyline.iter().zip(points) {
        assert!(actual.abs_diff_eq(expected, 1e-5));
    }
    let attr = |name| geo.attr_on_domain(AttrDomainIr::Point, name, 0);
    assert_eq!(attr("Center").as_vec3(), center);
    assert_eq!(attr("Normal").as_vec3(), Vec3::Z);
    assert!((attr("Radius").as_f32() - 1.0).abs() < 1e-6);
    let line =
        EvaluatedCurve::arc_points(3, [Vec3::ZERO, Vec3::X * 2.0, Vec3::X], 1.0, false, true);
    assert_eq!(
        line.splines[0].polyline,
        [Vec3::ZERO, Vec3::X, 2.0 * Vec3::X]
    );
}
