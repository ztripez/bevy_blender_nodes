//! Selection, topology and Blender's duplicated Start/End identifiers in Trim Curve.

#![allow(clippy::float_cmp)]

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
    eval_regions,
};
use bevy_blender_nodes_core::{AttrColumn, EvaluatedCurve};
use bevy_blender_nodes_ir::{AttrDomainIr as Domain, GeoTreeIr, ProjectIr, SocketValue};
use bevy_math::Vec3;

#[test]
fn trim_wraps_and_interpolates_point_columns() {
    let mut curve = EvaluatedCurve::quadrilateral(2., 1.);
    let sp = &mut curve.splines[0];
    let key = (Domain::Point, "sample".into());
    sp.attributes
        .insert(key.clone(), AttrColumn::Float(vec![0., 2., 3., 5.]));
    let cut = sp.trimmed(5.5, 1., true);
    assert!(!cut.cyclic);
    assert_eq!(cut.control_point_count, 3);
    assert_eq!(cut.attributes[&key], AttrColumn::Float(vec![2.5, 0., 1.]));
    assert_eq!(cut.total_length, 1.5);
    assert_eq!(sp.trimmed(0., 1., false).control_point_count, 5);
    assert_eq!(sp.trimmed(1., 0., false).control_point_count, 1);
    let reversed = sp.reversed();
    assert_eq!(reversed.polyline[0], sp.polyline[3]);
    assert_eq!(
        reversed.attributes[&key],
        AttrColumn::Float(vec![5., 3., 2., 0.])
    );
    assert_eq!(reversed.reversed().polyline, sp.polyline);
    assert_eq!(cut.trimmed(0.9, 0.3, false).control_point_count, 1);
}

#[test]
fn trim_subdivides_cubic_handles_and_can_change_resolution() {
    let curve = EvaluatedCurve::bezier_segment(8, Vec3::ZERO, Vec3::Y, Vec3::X + Vec3::Y, Vec3::X);
    let sp = &curve.splines[0];
    let cut = sp.trimmed(0., 0.5, false);
    assert_eq!(cut.control_point_count, 2);
    assert_eq!(cut.polyline.len(), 9);
    for i in 0..=4 {
        assert!(cut.polyline[i * 2].abs_diff_eq(sp.polyline[i], 1e-6));
    }
    let refined = cut.with_spline_resolution(16);
    assert_eq!(refined.polyline.len(), 17);
    assert_eq!(refined.with_cyclic(true).polyline.len(), 33);
    assert_eq!(
        refined.with_cyclic(true).with_cyclic(false).polyline,
        refined.polyline
    );
}

fn curve_edit_source_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let geom = |name| sock(name, "NodeSocketGeometry", None);
    let int = |name, v| sock(name, "NodeSocketInt", Some(SocketValue::Int(v)));
    let boolean = |name| sock(name, "NodeSocketBool", Some(SocketValue::Bool(true)));
    let selection = || boolean("Selection");
    vec![
        node(
            "Line",
            "GeometryNodeCurvePrimitiveLine",
            &[],
            vec![
                sock(
                    "Start",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.; 3])),
                ),
                sock(
                    "End",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([6., 0., 0.])),
                ),
            ],
            vec![geom("Curve")],
        ),
        node(
            "Path",
            "GeometryNodeResampleCurve",
            &[],
            vec![geom("Curve"), int("Count", 4)],
            vec![geom("Curve")],
        ),
        node(
            "Copies",
            "GeometryNodeDuplicateElements",
            &[("domain", SocketValue::Str("SPLINE".into()))],
            vec![geom("Geometry"), int("Amount", 2)],
            vec![geom("Geometry")],
        ),
        node(
            "Index",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![int("Index", 0)],
        ),
        node(
            "Ends",
            "GeometryNodeCurveEndpointSelection",
            &[],
            vec![int("Start Size", 1), int("End Size", 1)],
            vec![selection()],
        ),
    ]
}

fn curve_edit_modifier_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let geom = |name| sock(name, "NodeSocketGeometry", None);
    let int = |name, v| sock(name, "NodeSocketInt", Some(SocketValue::Int(v)));
    let float = |name, v| sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let boolean = |name| sock(name, "NodeSocketBool", Some(SocketValue::Bool(true)));
    let selection = || boolean("Selection");
    let distance = |name: &str, v| {
        let mut s = sock(name, "NodeSocketFloatDistance", Some(SocketValue::Float(v)));
        s.identifier = format!("{name}_001");
        s
    };
    vec![
        node(
            "Trim",
            "GeometryNodeTrimCurve",
            &[("mode", SocketValue::Str("LENGTH".into()))],
            vec![
                geom("Curve"),
                selection(),
                float("Start", 0.),
                float("End", 1.),
                distance("Start", 1.),
                distance("End", 5.),
            ],
            vec![geom("Curve")],
        ),
        node(
            "Reverse",
            "GeometryNodeReverseCurve",
            &[],
            vec![geom("Curve"), selection()],
            vec![geom("Curve")],
        ),
        node(
            "Cyclic",
            "GeometryNodeSetSplineCyclic",
            &[],
            vec![geom("Geometry"), selection(), boolean("Cyclic")],
            vec![geom("Geometry")],
        ),
        node(
            "Res",
            "GeometryNodeSetSplineResolution",
            &[],
            vec![geom("Geometry"), selection(), int("Resolution", 8)],
            vec![geom("Geometry")],
        ),
        node(
            "Tilt",
            "GeometryNodeSetCurveTilt",
            &[],
            vec![geom("Curve"), selection(), float("Tilt", 0.)],
            vec![geom("Curve")],
        ),
        node(
            "Radii",
            "GeometryNodeSetCurveRadius",
            &[],
            vec![geom("Curve"), selection(), float("Radius", 0.)],
            vec![geom("Curve")],
        ),
        node(
            "Output",
            "NodeGroupOutput",
            &[],
            vec![geom("Geometry")],
            vec![],
        ),
    ]
}

fn curve_edit_tree() -> GeoTreeIr {
    let mut nodes = curve_edit_source_nodes();
    nodes.extend(curve_edit_modifier_nodes());
    let mut tree = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("Line", "Curve", "Path", "Curve", 0),
            link("Path", "Curve", "Copies", "Geometry", 0),
            link("Copies", "Geometry", "Trim", "Curve", 0),
            link("Trim", "Curve", "Reverse", "Curve", 0),
            link("Reverse", "Curve", "Cyclic", "Geometry", 0),
            link("Cyclic", "Geometry", "Res", "Geometry", 0),
            link("Res", "Geometry", "Tilt", "Curve", 0),
            link("Tilt", "Curve", "Radii", "Curve", 0),
            link("Radii", "Curve", "Output", "Geometry", 0),
            link("Index", "Index", "Tilt", "Tilt", 0),
            link("Index", "Index", "Radii", "Radius", 0),
        ],
    };
    for name in ["Trim", "Reverse", "Cyclic", "Res"] {
        tree.links
            .push(link("Index", "Index", name, "Selection", 0));
    }
    for name in ["Tilt", "Radii"] {
        tree.links
            .push(link("Ends", "Selection", name, "Selection", 0));
    }
    tree
}

#[test]
fn length_sockets_and_selections_distinguish_splines_from_points() -> Result<()> {
    let mut input = ProjectIr::new("Edits", "Root");
    let tree = curve_edit_tree();
    input.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&input);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&input);
    let mut cache = RegionCache::default();
    eval_regions(&bundle, &mut cache, &params);
    for geo in [
        eval_full_geometry(&bundle, &params),
        eval_regions(&bundle, &mut cache, &params),
    ] {
        let curve = geo
            .curves
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
        let a = &curve.splines[0];
        let b = &curve.splines[1];
        assert!(!a.cyclic && b.cyclic);
        assert_eq!(a.polyline, [0., 2., 4., 6.].map(|x| Vec3::X * x));
        assert_eq!(b.polyline, [5., 4., 2., 1., 5.].map(|x| Vec3::X * x));
        assert_eq!(b.tilts, [4., 0., 0., 7., 4.]);
        // The line has no radius, so Blender starts the points that are not selected at zero.
        assert_eq!(b.radii, [4., 0., 0., 7., 4.]);
        assert_eq!(
            geo.attr_on_domain(Domain::Curve, "resolution", 1).as_i32(),
            8
        );
    }
    let code = generate_plugin(&bundle, "test_curve_edits", None, None)?.lib_rs;
    for method in [
        "trimmed",
        "reversed",
        "with_spline_resolution",
        "with_cyclic",
        "set_curve_values",
    ] {
        assert!(code.contains(method));
    }
    Ok(())
}
