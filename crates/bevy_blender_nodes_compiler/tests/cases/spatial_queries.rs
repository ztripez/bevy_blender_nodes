//! Compiler, interpreter, and codegen tests for spatial and surface-query Geometry Nodes.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, eval_full_geometry, generate_bevy_plugin_crate,
};
use bevy_blender_nodes_core::AttrColumn;
use bevy_blender_nodes_ir::{
    AttrDomainIr, GeoTreeIr, MeshIr, NodeSocketIr, ProjectIr, SocketValue,
};
use bevy_math::Vec3;
use std::{collections::BTreeMap, path::Path};

fn geo_sock(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn int_sock(name: &str, v: i32) -> NodeSocketIr {
    sock(name, "NodeSocketInt", Some(SocketValue::Int(v)))
}

fn float_sock(name: &str, v: f32) -> NodeSocketIr {
    sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)))
}

fn bool_sock(name: &str, v: bool) -> NodeSocketIr {
    sock(name, "NodeSocketBool", Some(SocketValue::Bool(v)))
}

fn vec_sock(name: &str, v: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)))
}

fn str_sock(name: &str, v: &str) -> NodeSocketIr {
    sock(
        name,
        "NodeSocketString",
        Some(SocketValue::Str(v.to_string())),
    )
}

fn two_point_query_mesh() -> MeshIr {
    MeshIr {
        positions: vec![[0.5, 0.5, 2.0], [3.0, 0.0, 0.0]],
        edges: vec![[0, 1]],
        ..MeshIr::default()
    }
}

#[test]
fn proximity_points_edges_faces_and_groups() {
    let mut project = ProjectIr::new("ProximityTest", "Main");
    project.input_mesh = Some(two_point_query_mesh());
    let tree = GeoTreeIr {
        name: "Main".to_string(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![geo_sock("Geometry")],
            ),
            node(
                "TargetGrid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    float_sock("Size X", 2.0),
                    float_sock("Size Y", 2.0),
                    int_sock("Vertices X", 2),
                    int_sock("Vertices Y", 2),
                ],
                vec![geo_sock("Mesh")],
            ),
            node(
                "ProxFaces",
                "GeometryNodeProximity",
                &[("target_element", SocketValue::Str("FACES".into()))],
                vec![
                    geo_sock("Target"),
                    int_sock("Group ID", 0),
                    vec_sock("Source Position", [0.0; 3]),
                    int_sock("Sample Group ID", 0),
                ],
                vec![
                    vec_sock("Position", [0.0; 3]),
                    float_sock("Distance", 0.0),
                    bool_sock("Is Valid", false),
                ],
            ),
            node(
                "ProxPointsMissingGroup",
                "GeometryNodeProximity",
                &[("target_element", SocketValue::Str("POINTS".into()))],
                vec![
                    geo_sock("Target"),
                    int_sock("Group ID", 1),
                    vec_sock("Source Position", [0.0; 3]),
                    int_sock("Sample Group ID", 2),
                ],
                vec![
                    vec_sock("Position", [0.0; 3]),
                    float_sock("Distance", 0.0),
                    bool_sock("Is Valid", false),
                ],
            ),
            node(
                "StoreDist",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("FLOAT".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "prox_dist"),
                    float_sock("Value", 0.0),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "StorePos",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("FLOAT_VECTOR".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "prox_pos"),
                    vec_sock("Value", [0.0; 3]),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "StoreValid",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("BOOLEAN".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "prox_invalid"),
                    bool_sock("Value", false),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("TargetGrid", "Mesh", "ProxFaces", "Target", 0),
            link("TargetGrid", "Mesh", "ProxPointsMissingGroup", "Target", 0),
            link("In", "Geometry", "StoreDist", "Geometry", 0),
            link("ProxFaces", "Distance", "StoreDist", "Value", 0),
            link("StoreDist", "Geometry", "StorePos", "Geometry", 0),
            link("ProxFaces", "Position", "StorePos", "Value", 0),
            link("StorePos", "Geometry", "StoreValid", "Geometry", 0),
            link(
                "ProxPointsMissingGroup",
                "Is Valid",
                "StoreValid",
                "Value",
                0,
            ),
            link("StoreValid", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert("Main".to_string(), tree);

    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let generated = generate_bevy_plugin_crate(&bundle, "proximity_test", Path::new("../.."))
        .expect("codegen should succeed");
    assert!(generated.lib_rs.contains("proximity("));

    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    let Some(AttrColumn::Float(dists)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "prox_dist".to_string()))
    else {
        panic!("missing prox_dist");
    };
    assert!((dists[0] - 2.0).abs() < 1e-5, "dists={dists:?}");
    assert!((dists[1] - 2.0).abs() < 1e-5, "dists={dists:?}");

    let Some(AttrColumn::Vec3(pos)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "prox_pos".to_string()))
    else {
        panic!("missing prox_pos");
    };
    assert!(pos[0].abs_diff_eq(Vec3::new(0.5, 0.5, 0.0), 1e-5));
    assert!(pos[1].abs_diff_eq(Vec3::new(1.0, 0.0, 0.0), 1e-5));

    assert_eq!(
        out.points
            .attributes
            .get(&(AttrDomainIr::Point, "prox_invalid".to_string())),
        Some(&AttrColumn::Bool(vec![false, false]))
    );
}

#[test]
fn sample_nearest_surface_interpolates_and_checks_groups() {
    let mut project = ProjectIr::new("SampleNearestSurfaceTest", "Main");
    project.input_mesh = Some(two_point_query_mesh());
    let tree = GeoTreeIr {
        name: "Main".to_string(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![geo_sock("Geometry")],
            ),
            node(
                "TargetGrid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    float_sock("Size X", 2.0),
                    float_sock("Size Y", 2.0),
                    int_sock("Vertices X", 2),
                    int_sock("Vertices Y", 2),
                ],
                vec![geo_sock("Mesh")],
            ),
            node(
                "Pos",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![vec_sock("Position", [0.0; 3])],
            ),
            node(
                "Sep",
                "ShaderNodeSeparateXYZ",
                &[],
                vec![vec_sock("Vector", [0.0; 3])],
                vec![
                    float_sock("X", 0.0),
                    float_sock("Y", 0.0),
                    float_sock("Z", 0.0),
                ],
            ),
            node(
                "Sample",
                "GeometryNodeSampleNearestSurface",
                &[("data_type", SocketValue::Str("FLOAT".into()))],
                vec![
                    geo_sock("Mesh"),
                    float_sock("Value", 0.0),
                    int_sock("Group ID", 0),
                    vec_sock("Sample Position", [0.0; 3]),
                    int_sock("Sample Group ID", 0),
                ],
                vec![float_sock("Value", 0.0), bool_sock("Is Valid", false)],
            ),
            node(
                "StoreVal",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("FLOAT".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "sampled_x"),
                    float_sock("Value", 0.0),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "StoreOk",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("BOOLEAN".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "sampled_ok"),
                    bool_sock("Value", false),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Pos", "Position", "Sep", "Vector", 0),
            link("TargetGrid", "Mesh", "Sample", "Mesh", 0),
            link("Sep", "X", "Sample", "Value", 0),
            link("In", "Geometry", "StoreVal", "Geometry", 0),
            link("Sample", "Value", "StoreVal", "Value", 0),
            link("StoreVal", "Geometry", "StoreOk", "Geometry", 0),
            link("Sample", "Is Valid", "StoreOk", "Value", 0),
            link("StoreOk", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert("Main".to_string(), tree);

    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let generated = generate_bevy_plugin_crate(&bundle, "sample_surface_test", Path::new("../.."))
        .expect("codegen should succeed");
    assert!(generated.lib_rs.contains("sample_nearest_surface"));

    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    let Some(AttrColumn::Float(vals)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "sampled_x".to_string()))
    else {
        panic!("missing sampled_x");
    };
    assert!((vals[0] - 0.5).abs() < 1e-5, "vals={vals:?}");
    assert!((vals[1] - 1.0).abs() < 1e-5, "vals={vals:?}");
    assert_eq!(
        out.points
            .attributes
            .get(&(AttrDomainIr::Point, "sampled_ok".to_string())),
        Some(&AttrColumn::Bool(vec![true, true]))
    );
}
