//! Compiler, interpreter, two-stage evaluation, and codegen tests for Track 2 mesh primitives,
//! mesh topology queries, and mesh operations.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, default_param_map, eval_creation_boundary, eval_dynamic_from_boundary,
    eval_full_geometry, generate_bevy_plugin_crate,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, NodeSocketIr, ProjectIr, SocketValue};
use bevy_math::Vec3;
use std::path::Path;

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
    sock(name, "NodeSocketString", Some(SocketValue::Str(v.to_string())))
}

#[allow(clippy::too_many_arguments)]
fn eval_store_prim_attr(
    name: &str,
    prim_bl_idname: &str,
    props: &[(&str, SocketValue)],
    inputs: Vec<NodeSocketIr>,
    outputs: Vec<NodeSocketIr>,
    prim_out_sock: &str,
    store_domain: &str,
    store_data_type: &str,
) -> GeoData {
    let mut project = ProjectIr::new(name, "PrimTree");
    let store_val = match store_data_type {
        "BOOLEAN" => bool_sock("Value", false),
        _ => vec_sock("Value", [0.0; 3]),
    };
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node("Prim", prim_bl_idname, props, inputs, outputs),
            node(
                "Store",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str(store_domain.to_string())),
                    ("data_type", SocketValue::Str(store_data_type.to_string())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "test_attr"),
                    store_val,
                ],
                vec![geo_sock("Geometry")],
            ),
            node("Out", "NodeGroupOutput", &[], vec![geo_sock("Geometry")], vec![]),
        ],
        links: vec![
            link("Prim", "Mesh", "Store", "Geometry", 0),
            link("Prim", prim_out_sock, "Store", "Value", 0),
            link("Store", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(project.root_geo_tree.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "unexpected diagnostics on `{name}`: {:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&project);
    let full = eval_full_geometry(&bundle, &params);
    let boundary = eval_creation_boundary(&bundle, &params);
    let staged = eval_dynamic_from_boundary(&bundle, &boundary, &params);
    assert_eq!(full.points.positions, staged.points.positions);
    assert_eq!(full.points.face_offsets, staged.points.face_offsets);
    assert_eq!(full.points.face_corners, staged.points.face_corners);

    let generated = generate_bevy_plugin_crate(
        &bundle,
        "prim_probe",
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    );
    assert!(
        generated.is_ok(),
        "codegen failed for `{name}`: {:?}",
        generated.err()
    );
    full
}

#[test]
fn mesh_primitives_export_blender52_uv_maps() {
    let cube = eval_store_prim_attr(
        "CubeUV",
        "GeometryNodeMeshCube",
        &[],
        vec![
            vec_sock("Size", [1.0, 1.0, 1.0]),
            int_sock("Vertices X", 2),
            int_sock("Vertices Y", 2),
            int_sock("Vertices Z", 2),
        ],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(cube.points.positions.len(), 8);
    assert_eq!(cube.points.face_count(), 6);
    assert_eq!(cube.points.face_corners.len(), 24);
    assert!(matches!(
        cube.points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 24 && v.iter().any(|c| c.x > 0.5 && c.y > 0.25)
    ));

    let grid = eval_store_prim_attr(
        "GridUV",
        "GeometryNodeMeshGrid",
        &[],
        vec![
            float_sock("Size X", 2.0),
            float_sock("Size Y", 3.0),
            int_sock("Vertices X", 3),
            int_sock("Vertices Y", 2),
        ],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(grid.points.positions.len(), 6);
    assert_eq!(grid.points.face_count(), 2);
    assert!(matches!(
        grid.points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 8 && (v[0] - Vec3::ZERO).length() < 1e-6
    ));

    let uv_sphere = eval_store_prim_attr(
        "UVSphereUV",
        "GeometryNodeMeshUVSphere",
        &[],
        vec![
            int_sock("Segments", 5),
            int_sock("Rings", 4),
            float_sock("Radius", 1.0),
        ],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(uv_sphere.points.positions.len(), 17);
    assert_eq!(uv_sphere.points.face_count(), 20);
    assert!(matches!(
        uv_sphere
            .points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 70
    ));

    let ico = eval_store_prim_attr(
        "IcoUV",
        "GeometryNodeMeshIcoSphere",
        &[],
        vec![float_sock("Radius", 1.0), int_sock("Subdivisions", 2)],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(ico.points.positions.len(), 42);
    assert_eq!(ico.points.face_count(), 80);
    assert!(matches!(
        ico.points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 240
    ));
}

#[test]
fn mesh_cone_and_cylinder_selections_and_fill_modes() {
    let cone = eval_store_prim_attr(
        "ConeTop",
        "GeometryNodeMeshCone",
        &[("fill_type", SocketValue::Str("TRIANGLE_FAN".to_string()))],
        vec![
            int_sock("Vertices", 6),
            int_sock("Side Segments", 2),
            int_sock("Fill Segments", 2),
            float_sock("Radius Top", 0.5),
            float_sock("Radius Bottom", 1.0),
            float_sock("Depth", 2.0),
        ],
        vec![
            geo_sock("Mesh"),
            bool_sock("Top", false),
            bool_sock("Bottom", false),
            bool_sock("Side", false),
            vec_sock("UV Map", [0.0; 3]),
        ],
        "Top",
        "FACE",
        "BOOLEAN",
    );
    assert!(matches!(
        cone.points
            .attributes
            .get(&(AttrDomainIr::Face, "test_attr".to_string())),
        Some(AttrColumn::Bool(flags)) if flags.iter().filter(|&&b| b).count() == 12
    ));

    let cyl = eval_store_prim_attr(
        "CylSide",
        "GeometryNodeMeshCylinder",
        &[("fill_type", SocketValue::Str("NONE".to_string()))],
        vec![
            int_sock("Vertices", 8),
            int_sock("Side Segments", 2),
            float_sock("Radius", 1.0),
            float_sock("Depth", 2.0),
        ],
        vec![
            geo_sock("Mesh"),
            bool_sock("Top", false),
            bool_sock("Side", false),
            bool_sock("Bottom", false),
            vec_sock("UV Map", [0.0; 3]),
        ],
        "Side",
        "FACE",
        "BOOLEAN",
    );
    assert_eq!(cyl.points.face_count(), 16);
    assert!(matches!(
        cyl.points
            .attributes
            .get(&(AttrDomainIr::Face, "test_attr".to_string())),
        Some(AttrColumn::Bool(flags)) if flags.len() == 16 && flags.iter().all(|&b| b)
    ));
}

#[test]
fn mesh_circle_triangle_fan_matches_blender_indices() {
    let mut project = ProjectIr::new("CircleFan", "CircleTree");
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Circle",
                "GeometryNodeMeshCircle",
                &[("fill_type", SocketValue::Str("TRIANGLE_FAN".to_string()))],
                vec![int_sock("Vertices", 4), float_sock("Radius", 1.0)],
                vec![geo_sock("Mesh")],
            ),
            node("Out", "NodeGroupOutput", &[], vec![geo_sock("Mesh")], vec![]),
        ],
        links: vec![link("Circle", "Mesh", "Out", "Mesh", 0)],
    };
    project.geo_trees.insert(project.root_geo_tree.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors());
    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    assert_eq!(geo.points.positions.len(), 5);
    assert_eq!(geo.points.edges.len(), 8);
    assert_eq!(&geo.points.edges[4..], &[[4, 0], [4, 1], [4, 2], [4, 3]]);
    assert_eq!(&geo.points.face_corners[0..3], &[0, 1, 4]);
}
