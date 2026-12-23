//! `GeometryNodeMeshBoolean` lowering, interpretation and code generation.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, eval_full_geometry, generate_bevy_plugin_crate,
};
use bevy_blender_nodes_core::AttrColumn;
use bevy_blender_nodes_ir::{
    AttrDomainIr, DiagnosticSeverity, GeoTreeIr, GraphNodeIr, NodeSocketIr, ProjectIr, SocketValue,
};
use std::{collections::BTreeMap, path::Path};

fn geo(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn v3(name: &str, v: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)))
}

fn flag(name: &str, v: bool) -> NodeSocketIr {
    sock(name, "NodeSocketBool", Some(SocketValue::Bool(v)))
}

fn cube(name: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeMeshCube",
        &[],
        vec![
            v3("Size", [2.0; 3]),
            sock("Vertices X", "NodeSocketInt", Some(SocketValue::Int(2))),
            sock("Vertices Y", "NodeSocketInt", Some(SocketValue::Int(2))),
            sock("Vertices Z", "NodeSocketInt", Some(SocketValue::Int(2))),
        ],
        vec![geo("Mesh")],
    )
}

fn boolean_project(operation: &str, solver: &str, hole_tolerant: bool) -> ProjectIr {
    let mut inputs = vec![geo("Mesh 1"), geo("Mesh 2")];
    if solver == "EXACT" {
        inputs.push(flag("Self Intersection", false));
        inputs.push(flag("Hole Tolerant", hole_tolerant));
    }
    let nodes = vec![
        cube("A"),
        cube("B"),
        node(
            "Move",
            "GeometryNodeTransform",
            &[],
            vec![
                geo("Geometry"),
                v3("Translation", [1.0; 3]),
                sock(
                    "Rotation",
                    "NodeSocketRotation",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
                v3("Scale", [1.0; 3]),
            ],
            vec![geo("Geometry")],
        ),
        node(
            "Bool",
            "GeometryNodeMeshBoolean",
            &[
                ("operation", SocketValue::Str(operation.into())),
                ("solver", SocketValue::Str(solver.into())),
            ],
            inputs,
            vec![
                geo("Mesh"),
                sock("Intersecting Edges", "NodeSocketBool", None),
            ],
        ),
        node(
            "Store",
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("EDGE".into())),
                ("data_type", SocketValue::Str("BOOLEAN".into())),
            ],
            vec![
                geo("Geometry"),
                flag("Selection", true),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str("cut".into())),
                ),
                flag("Value", false),
            ],
            vec![geo("Geometry")],
        ),
        node("Out", "NodeGroupOutput", &[], vec![geo("Geometry")], vec![]),
    ];
    let links = vec![
        link("A", "Mesh", "Bool", "Mesh 1", 0),
        link("B", "Mesh", "Move", "Geometry", 0),
        link("Move", "Geometry", "Bool", "Mesh 2", 0),
        link("Bool", "Mesh", "Store", "Geometry", 0),
        link("Bool", "Intersecting Edges", "Store", "Value", 0),
        link("Store", "Geometry", "Out", "Geometry", 0),
    ];
    let mut project = ProjectIr::new("MeshBooleanGraph", "Main");
    project.geo_trees.insert(
        "Main".into(),
        GeoTreeIr {
            name: "Main".into(),
            interface_inputs: vec![],
            nodes,
            links,
        },
    );
    project
}

fn cut_edges(attrs: &BTreeMap<(AttrDomainIr, String), AttrColumn>) -> usize {
    match attrs.get(&(AttrDomainIr::Edge, "cut".into())) {
        Some(AttrColumn::Bool(v)) => v.iter().filter(|&&b| b).count(),
        other => panic!("missing cut attribute: {other:?}"),
    }
}

#[test]
fn mesh_boolean_difference_interprets_and_generates() {
    for solver in ["EXACT", "MANIFOLD"] {
        let bundle = analyze_project(&boolean_project("DIFFERENCE", solver, false));
        assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
        let out = eval_full_geometry(&bundle, &BTreeMap::new());
        assert_eq!(out.points.face_count(), 9, "{solver}");
        assert_eq!(out.points.len(), 14, "{solver}");
        assert_eq!(cut_edges(&out.points.attributes), 6, "{solver}");
        let generated = match generate_bevy_plugin_crate(&bundle, "bool_graph", Path::new("../.."))
        {
            Ok(files) => files,
            Err(e) => panic!("codegen failed: {e}"),
        };
        assert!(generated.lib_rs.contains("mesh_boolean::mesh_boolean("));
    }
}

#[test]
fn mesh_boolean_float_has_no_intersecting_edges_and_union_ignores_mesh_1() {
    let bundle = analyze_project(&boolean_project("UNION", "FLOAT", false));
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    // Union only reads `Mesh 2`, so the result is the moved cube alone.
    assert_eq!(out.points.face_count(), 6);
    assert_eq!(cut_edges(&out.points.attributes), 0);
}

#[test]
fn mesh_boolean_hole_tolerant_warns() {
    let bundle = analyze_project(&boolean_project("INTERSECT", "EXACT", true));
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    assert!(
        bundle
            .report
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Warning
                && d.message.contains("Hole Tolerant"))
    );
}
