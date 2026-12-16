//! Route a Domain Size output into geometry so a wrong socket changes the result.
use super::{link, node, sock};
use bevy_blender_nodes_compiler::{analyze_project, eval_full_geometry};
use bevy_blender_nodes_ir::{GeoTreeIr, ProjectIr, SocketValue};
use std::collections::BTreeMap;

fn measured_line(kind: &str, component: &str, output: &str) -> ProjectIr {
    let mut project = ProjectIr::new("MeasuredLine", "Layout");
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let integer = |name, n| sock(name, "NodeSocketInt", Some(SocketValue::Int(n)));
    let length = |name| sock(name, "NodeSocketFloat", Some(SocketValue::Float(1.)));
    let mut port = integer(output, 0);
    if kind == "GeometryNodeAttributeDomainSize" {
        port.name = "Translated label".into();
    }
    let circle = |name, resolution| {
        node(
            name,
            "GeometryNodeCurvePrimitiveCircle",
            &[],
            vec![integer("Resolution", resolution), length("Radius")],
            vec![geometry("Curve")],
        )
    };
    // Measure both components of the same stream. A duplicate closing
    // sample would add an extra point to each of the two splines.
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Grid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    length("Size X"),
                    length("Size Y"),
                    integer("Vertices X", 3),
                    integer("Vertices Y", 2),
                ],
                vec![geometry("Mesh")],
            ),
            circle("Ring", 7),
            circle("Triangle", 3),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![geometry("Geometry")],
                vec![geometry("Geometry")],
            ),
            node(
                "Size",
                kind,
                &[("component", SocketValue::Str(component.into()))],
                vec![geometry("Geometry")],
                vec![port],
            ),
            node(
                "Line",
                "GeometryNodeMeshLine",
                &[],
                vec![
                    integer("Count", 11),
                    sock(
                        "Start Location",
                        "NodeSocketVector",
                        Some(SocketValue::Vec3([0.; 3])),
                    ),
                    sock(
                        "Offset",
                        "NodeSocketVector",
                        Some(SocketValue::Vec3([1., 0., 0.])),
                    ),
                ],
                vec![geometry("Mesh")],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Grid", "Mesh", "Join", "Geometry", 0),
            link("Ring", "Curve", "Join", "Geometry", 1),
            link("Triangle", "Curve", "Join", "Geometry", 2),
            link("Join", "Geometry", "Size", "Geometry", 0),
            link("Size", output, "Line", "Count", 0),
            link("Line", "Mesh", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn blender_and_legacy_domain_size_preserve_distinct_counts() {
    for kind in ["GeometryNodeAttributeDomainSize", "GeometryNodeDomainSize"] {
        for (component, port, expected) in [
            ("MESH", "Point Count", 6),
            ("MESH", "Edge Count", 7),
            ("MESH", "Face Count", 2),
            ("MESH", "Face Corner Count", 8),
            ("CURVE", "Point Count", 10),
            ("CURVE", "Spline Count", 2),
        ] {
            let bundle = analyze_project(&measured_line(kind, component, port));
            assert!(
                !bundle.report.has_errors(),
                "{:?}",
                bundle.report.diagnostics
            );
            let line = eval_full_geometry(&bundle, &BTreeMap::new());
            assert_eq!(line.points.len(), expected, "{kind} {component} {port}");
        }
    }
}

#[test]
fn unknown_counts_do_not_fall_back_to_vertex_count() {
    let bundle = analyze_project(&measured_line(
        "GeometryNodeAttributeDomainSize",
        "GREASEPENCIL",
        "Layer Count",
    ));
    assert!(bundle.report.has_errors());
    assert_eq!(bundle.report.diagnostics.len(), 1);
    assert!(
        bundle
            .report
            .diagnostics
            .iter()
            .any(|d| d.node == "Size" && d.message.contains("Layer Count"))
    );
}
