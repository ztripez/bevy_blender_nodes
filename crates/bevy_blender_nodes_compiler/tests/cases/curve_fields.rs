//! Blender curve topology uses control indices even on tessellated Bézier splines.

#![allow(clippy::float_cmp)]

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, default_param_map, eval_creation_boundary,
    eval_dynamic_from_boundary, eval_full_geometry,
};
use bevy_blender_nodes_core::{EvaluatedCurve, GeoData};
use bevy_blender_nodes_ir::{
    AttrDomainIr as Domain, GeoTreeIr, NodeSocketIr, ProjectIr, SocketValue,
};
use bevy_math::Vec3;
use std::sync::Arc;

#[test]
fn topology_keeps_indices_and_validity_separate() {
    let mut curve = EvaluatedCurve::line(Vec3::ZERO, Vec3::X);
    curve
        .splines
        .extend(EvaluatedCurve::quadrilateral(2., 1.).splines);
    let geo = GeoData::from_curves(Arc::new(curve));
    assert_eq!(geo.curve_of_point(4), (1, 2));
    assert_eq!(geo.curve_of_point(-1), (0, 0));
    assert_eq!(geo.curve_of_point(6), (0, 0));
    assert_eq!(geo.offset_point_in_curve(1, 1), (2, false));
    assert_eq!(geo.offset_point_in_curve(0, -1), (0, false));
    assert_eq!(geo.offset_point_in_curve(2, -5), (5, true));
    assert_eq!(geo.offset_point_in_curve(5, 1), (2, true));
    assert_eq!(geo.offset_point_in_curve(8, 1), (2, false));
    assert_eq!(geo.spline_parameter(Domain::Point, 3), (2., 2. / 6., 1));
    assert_eq!(geo.spline_parameter(Domain::Curve, 1), (1., 1. / 7., 0));
    assert_eq!(
        (0..6)
            .map(|i| geo.curve_endpoint_selection(Domain::Point, i, |s| (s as i32, -1)))
            .collect::<Vec<_>>(),
        [false, false, true, false, false, false]
    );
}

#[test]
fn bezier_tilt_and_resolution_read_controls() {
    let mut curve = EvaluatedCurve::bezier_segment(5, Vec3::ZERO, Vec3::Y, Vec3::Z, Vec3::X);
    curve.splines[0].tilts = vec![1., 0., 0., 0., 0., 3.];
    let geo = GeoData::from_curves(Arc::new(curve));
    assert_eq!(geo.attr_on_domain(Domain::Point, "tilt", 1).as_f32(), 3.);
    assert_eq!(geo.attr_on_domain(Domain::Curve, "tilt", 0).as_f32(), 2.);
    assert_eq!(
        geo.attr_on_domain(Domain::Point, "resolution", 1).as_i32(),
        5
    );
    assert_eq!(
        geo.attr_on_domain(Domain::Curve, "resolution", 0).as_i32(),
        5
    );
}

fn tilted_quadrilateral_tree() -> GeoTreeIr {
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let float = |name, value| sock(name, "NodeSocketFloat", Some(SocketValue::Float(value)));
    GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Path",
                "GeometryNodeCurvePrimitiveQuadrilateral",
                &[],
                vec![float("Width", 2.), float("Height", 1.)],
                vec![geometry("Curve")],
            ),
            node(
                "Tilt",
                "GeometryNodeSetCurveTilt",
                &[],
                vec![geometry("Curve"), float("Tilt", 0.5)],
                vec![geometry("Curve")],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![link("Path", "Curve", "Tilt", "Curve", 0)],
    }
}

/// Store name, field node type, output socket, data type and field inputs.
type FieldRead = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Vec<NodeSocketIr>,
);

fn curve_field_reads() -> [FieldRead; 9] {
    let int = |name, value| sock(name, "NodeSocketInt", Some(SocketValue::Int(value)));
    [
        (
            "angles",
            "GeometryNodeInputCurveTilt",
            "Tilt",
            "FLOAT",
            vec![],
        ),
        (
            "closed",
            "GeometryNodeInputSplineCyclic",
            "Cyclic",
            "BOOLEAN",
            vec![],
        ),
        (
            "res",
            "GeometryNodeInputSplineResolution",
            "Resolution",
            "INT",
            vec![],
        ),
        (
            "ends",
            "GeometryNodeCurveEndpointSelection",
            "Selection",
            "BOOLEAN",
            vec![int("Start Size", 1), int("End Size", 1)],
        ),
        (
            "local",
            "GeometryNodeCurveOfPoint",
            "Index in Curve",
            "INT",
            vec![int("Point Index", 0)],
        ),
        (
            "parent",
            "GeometryNodeCurveOfPoint",
            "Curve Index",
            "INT",
            vec![int("Point Index", 0)],
        ),
        (
            "next",
            "GeometryNodeOffsetPointInCurve",
            "Point Index",
            "INT",
            vec![int("Point Index", 0), int("Offset", 1)],
        ),
        (
            "valid",
            "GeometryNodeOffsetPointInCurve",
            "Is Valid Offset",
            "BOOLEAN",
            vec![int("Point Index", 0), int("Offset", 1)],
        ),
        (
            "distance",
            "GeometryNodeSplineParameter",
            "Length",
            "FLOAT",
            vec![],
        ),
    ]
}

/// Chain one field read and named-attribute store per entry onto the tree.
fn append_curve_field_stores(tree: &mut GeoTreeIr) {
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let mut source = ("Tilt", "Curve");
    for (name, kind, output, ty, inputs) in curve_field_reads() {
        let field = format!("read_{name}");
        let socket = match ty {
            "INT" => "NodeSocketInt",
            "BOOLEAN" => "NodeSocketBool",
            _ => "NodeSocketFloat",
        };
        tree.nodes.push(node(
            &field,
            kind,
            &[],
            inputs,
            vec![sock(output, socket, None)],
        ));
        tree.nodes.push(node(
            name,
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("POINT".into())),
                ("data_type", SocketValue::Str(ty.into())),
            ],
            vec![
                geometry("Geometry"),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str(name.into())),
                ),
                sock("Value", socket, None),
            ],
            vec![geometry("Geometry")],
        ));
        tree.links.extend([
            link(source.0, source.1, name, "Geometry", 0),
            link(&field, output, name, "Value", 0),
        ]);
        source = (name, "Geometry");
    }
    tree.links
        .push(link(source.0, source.1, "Output", "Geometry", 0));
}

#[test]
fn curve_fields_lower_to_both_stages_and_rust() -> Result<()> {
    let mut input = ProjectIr::new("Fields", "Root");
    let mut tree = tilted_quadrilateral_tree();
    append_curve_field_stores(&mut tree);
    input.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&input);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&input);
    let cache = eval_creation_boundary(&bundle, &params);
    for geo in [
        eval_full_geometry(&bundle, &params),
        eval_dynamic_from_boundary(&bundle, &cache, &params),
    ] {
        for i in 0..4 {
            let get = |name| geo.attr_on_domain(Domain::Point, name, i);
            assert_eq!(get("angles").as_f32(), 0.5);
            assert!(get("closed").as_bool());
            assert_eq!(get("res").as_i32(), 0);
            assert_eq!(get("ends").as_bool(), i == 0 || i == 3);
            assert_eq!(get("local").as_i32(), i as i32);
            assert_eq!(get("parent").as_i32(), 0);
            assert_eq!(get("next").as_i32(), ((i + 1) % 4) as i32);
            assert!(get("valid").as_bool());
            assert_eq!(get("distance").as_f32(), [0., 2., 3., 5.][i]);
        }
    }
    let code = generate_plugin(&bundle, "test_curve_fields", None, None)?.lib_rs;
    for method in [
        "curve_of_point",
        "offset_point_in_curve",
        "curve_endpoint_selection",
        "spline_parameter",
    ] {
        assert!(code.contains(method));
    }
    Ok(())
}
