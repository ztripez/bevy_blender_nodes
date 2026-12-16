//! Mixed mesh and point-cloud fields with independent indices and translated output names.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{analyze_project, eval_full_geometry};
use bevy_blender_nodes_ir::{GeoTreeIr, GraphNodeIr, NodeSocketIr, ProjectIr, SocketValue};
use bevy_math::Vec3;
use std::collections::BTreeMap;

fn geo(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn integer(name: &str, n: i32) -> NodeSocketIr {
    sock(name, "NodeSocketInt", Some(SocketValue::Int(n)))
}

fn vector(name: &str, v: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)))
}

fn selection() -> NodeSocketIr {
    sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true)))
}

fn line(name: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeMeshLine",
        &[],
        vec![
            integer("Count", 3),
            vector("Start Location", [0.; 3]),
            vector("Offset", [0., 0., 1.]),
        ],
        vec![geo("Mesh")],
    )
}

fn mixed_sources() -> Vec<GraphNodeIr> {
    let radius = || sock("Radius", "NodeSocketFloat", Some(SocketValue::Float(0.25)));
    vec![
        line("Line"),
        node(
            "Index",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![integer("Index", 0)],
        ),
        node(
            "Cloud",
            "GeometryNodePoints",
            &[],
            vec![
                integer("Count", 2),
                vector("Position", [4., 0., 0.]),
                radius(),
            ],
            vec![geo("Geometry")],
        ),
        node(
            "Copy",
            "GeometryNodeMeshToPoints",
            &[],
            vec![
                geo("Mesh"),
                selection(),
                vector("Position", [0.; 3]),
                radius(),
            ],
            vec![geo("Points")],
        ),
        node(
            "Mix",
            "GeometryNodeJoinGeometry",
            &[],
            vec![geo("Geometry")],
            vec![geo("Geometry")],
        ),
        node(
            "Tag",
            "GeometryNodeStoreNamedAttribute",
            &[("data_type", SocketValue::Str("INT".into()))],
            vec![
                geo("Geometry"),
                selection(),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str("site".into())),
                ),
                integer("Value", 0),
            ],
            vec![geo("Geometry")],
        ),
    ]
}

fn mixed_graph(port: &str, component: Option<&str>) -> ProjectIr {
    let mut project = ProjectIr::new("Mixed", "Layout");
    let mut translated = geo(port);
    translated.name = "Translated socket label".into();
    let mut nodes = mixed_sources();
    nodes.extend([
        node(
            "Split",
            "GeometryNodeSeparateComponents",
            &[],
            vec![geo("Geometry")],
            vec![translated],
        ),
        node(
            "Convert",
            "GeometryNodePointsToVertices",
            &[],
            vec![geo("Points"), selection()],
            vec![geo("Mesh")],
        ),
        node(
            "Output",
            "NodeGroupOutput",
            &[],
            vec![geo("Geometry")],
            vec![],
        ),
    ]);
    let mut tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("Line", "Mesh", "Copy", "Mesh", 0),
            link("Index", "Index", "Copy", "Selection", 0),
            link("Cloud", "Geometry", "Mix", "Geometry", 2),
            link("Line", "Mesh", "Mix", "Geometry", 1),
            link("Copy", "Points", "Mix", "Geometry", 0),
            link("Mix", "Geometry", "Tag", "Geometry", 0),
            link("Index", "Index", "Tag", "Value", 0),
            link("Tag", "Geometry", "Split", "Geometry", 0),
        ],
    };
    if let Some(component) = component {
        tree.nodes.extend([
            line("Measure"),
            node(
                "Count",
                "GeometryNodeAttributeDomainSize",
                &[("component", SocketValue::Str(component.into()))],
                vec![geo("Geometry")],
                vec![integer("Point Count", 0)],
            ),
        ]);
        tree.links.extend([
            link("Tag", "Geometry", "Count", "Geometry", 0),
            link("Count", "Point Count", "Measure", "Count", 0),
            link("Measure", "Mesh", "Output", "Geometry", 0),
        ]);
    } else if port == "Point Cloud" {
        tree.links.extend([
            link("Split", port, "Convert", "Points", 0),
            link("Index", "Index", "Convert", "Selection", 0),
            link("Convert", "Mesh", "Output", "Geometry", 0),
        ]);
    } else {
        tree.links
            .push(link("Split", port, "Output", "Geometry", 0));
    }
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn separate_and_convert_keep_component_local_selection_and_order() {
    for (port, component, count) in [
        ("Mesh", None, 3),
        ("Point Cloud", None, 3),
        ("Mesh", Some("MESH"), 3),
        ("Mesh", Some("POINTCLOUD"), 4),
    ] {
        let bundle = analyze_project(&mixed_graph(port, component));
        assert!(
            !bundle.report.has_errors(),
            "{:?}",
            bundle.report.diagnostics
        );
        let geo = eval_full_geometry(&bundle, &BTreeMap::new());
        assert_eq!(geo.points.len(), count, "{port} {component:?}");
        assert!(geo.cloud_points().is_none());
        if component.is_none() {
            if port == "Point Cloud" {
                assert_eq!(
                    geo.points.positions,
                    [2. * Vec3::Z, 4. * Vec3::X, 4. * Vec3::X]
                );
                assert_eq!(geo.points.edges.len(), 0);
                assert_eq!([0, 1, 2].map(|i| geo.points.attr_i32("site", i)), [1, 2, 3]);
            } else {
                assert_eq!(geo.points.edges, [[0, 1], [1, 2]]);
                assert_eq!([0, 1, 2].map(|i| geo.points.attr_i32("site", i)), [0, 1, 2]);
            }
        }
    }
}

#[test]
fn unsupported_components_are_not_silently_emitted_as_mesh() {
    for port in ["Volume", "Grease Pencil"] {
        let bundle = analyze_project(&mixed_graph(port, None));
        assert!(
            bundle
                .report
                .diagnostics
                .iter()
                .any(|d| d.node == "Split" && d.message.contains(port))
        );
    }
}
