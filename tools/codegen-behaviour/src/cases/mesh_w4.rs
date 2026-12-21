//! Codegen-behaviour fixtures for Wave 4 mesh operations:
//! `GeometryNodeScaleElements` (`EDGE`, `SINGLE_AXIS`, non-origin `Center`),
//! `GeometryNodeMeshBoolean` (`DIFFERENCE`/`EXACT` with `Intersecting Edges`), and
//! `GeometryNodeMeshBevel` (`EDGES`, `Segments=2`, selection attributes).

use super::{Case, case, node, sock, store, value};
use bevy_blender_nodes_ir::{MeshIr, SocketValue};

fn scale_elements_case() -> Case {
    let cube = node(
        "Cube",
        "GeometryNodeMeshCube",
        &[],
        vec![value("Size", SocketValue::Vec3([2.0, 2.0, 2.0]))],
        vec![sock("Mesh", "Geometry")],
    );
    let mut center_node = node(
        "Center",
        "FunctionNodeInputVector",
        &[],
        vec![],
        vec![sock("Vector", "Vector")],
    );
    center_node
        .properties
        .insert("vector".into(), SocketValue::Vec3([1.0, 0.0, 0.0]));
    let scale = node(
        "Scale",
        "GeometryNodeScaleElements",
        &[("domain", "EDGE")],
        vec![
            sock("Geometry", "Geometry"),
            value("Selection", SocketValue::Bool(true)),
            value("Scale", SocketValue::Float(0.5)),
            sock("Center", "Vector"),
            value("Scale Mode", SocketValue::Str("Single Axis".into())),
            value("Axis", SocketValue::Vec3([0.0, 1.0, 0.0])),
        ],
        vec![sock("Geometry", "Geometry")],
    );
    case(
        "mesh_w4_scale_elements",
        MeshIr::default(),
        vec![cube, center_node, scale],
        &[
            ("Cube.Mesh", "Scale.Geometry"),
            ("Center.Vector", "Scale.Center"),
            ("Scale.Geometry", "Out.Geometry"),
        ],
    )
}

fn mesh_boolean_case() -> Case {
    let a = node(
        "CubeA",
        "GeometryNodeMeshCube",
        &[],
        vec![value("Size", SocketValue::Vec3([2.0, 2.0, 2.0]))],
        vec![sock("Mesh", "Geometry")],
    );
    let b = node(
        "CubeB",
        "GeometryNodeMeshCube",
        &[],
        vec![value("Size", SocketValue::Vec3([1.0, 1.0, 1.0]))],
        vec![sock("Mesh", "Geometry")],
    );
    let xform = node(
        "Shift",
        "GeometryNodeTransform",
        &[],
        vec![
            sock("Geometry", "Geometry"),
            value("Translation", SocketValue::Vec3([0.75, 0.75, 0.75])),
            value("Rotation", SocketValue::Vec3([0.0, 0.0, 0.0])),
            value("Scale", SocketValue::Vec3([1.0, 1.0, 1.0])),
        ],
        vec![sock("Geometry", "Geometry")],
    );
    let bool_node = node(
        "Bool",
        "GeometryNodeMeshBoolean",
        &[("operation", "DIFFERENCE"), ("solver", "EXACT")],
        vec![
            sock("Mesh 1", "Geometry"),
            sock("Mesh 2", "Geometry"),
            value("Self Intersection", SocketValue::Bool(false)),
            value("Hole Tolerant", SocketValue::Bool(false)),
        ],
        vec![
            sock("Mesh", "Geometry"),
            sock("Intersecting Edges", "Bool"),
        ],
    );
    let store_ie = store("is_inter", "EDGE", "BOOLEAN", "Bool");
    case(
        "mesh_w4_boolean",
        MeshIr::default(),
        vec![a, b, xform, bool_node, store_ie],
        &[
            ("CubeA.Mesh", "Bool.Mesh 1"),
            ("CubeB.Mesh", "Shift.Geometry"),
            ("Shift.Geometry", "Bool.Mesh 2"),
            ("Bool.Mesh", "is_inter.Geometry"),
            ("Bool.Intersecting Edges", "is_inter.Value"),
            ("is_inter.Geometry", "Out.Geometry"),
        ],
    )
}

fn mesh_bevel_case() -> Case {
    let cube = node(
        "Cube",
        "GeometryNodeMeshCube",
        &[],
        vec![value("Size", SocketValue::Vec3([2.0, 2.0, 2.0]))],
        vec![sock("Mesh", "Geometry")],
    );
    let bevel = node(
        "Bevel",
        "GeometryNodeMeshBevel",
        &[],
        vec![
            sock("Mesh", "Geometry"),
            value("Selection", SocketValue::Bool(true)),
            value("Affect Kind", SocketValue::Str("Edges".into())),
            value("Start Left Offset", SocketValue::Float(0.2)),
            value("Start Right Offset", SocketValue::Float(0.2)),
            value("End Left Offset", SocketValue::Float(0.2)),
            value("End Right Offset", SocketValue::Float(0.2)),
            value("Offset", SocketValue::Float(0.2)),
            value("Miter", SocketValue::Bool(false)),
            value("Spread", SocketValue::Float(0.0)),
            value("Segments", SocketValue::Int(2)),
            value("Shape", SocketValue::Float(0.5)),
        ],
        vec![
            sock("Mesh", "Geometry"),
            sock("Vertex Face", "Bool"),
            sock("Edge Face", "Bool"),
            sock("Outer Edge", "Bool"),
            sock("Mid Edge", "Bool"),
        ],
    );
    let store_ef = store("is_edge_face", "FACE", "BOOLEAN", "Bool");
    let store_vf = store("is_vert_face", "FACE", "BOOLEAN", "Bool");
    case(
        "mesh_w4_bevel",
        MeshIr::default(),
        vec![cube, bevel, store_ef, store_vf],
        &[
            ("Cube.Mesh", "Bevel.Mesh"),
            ("Bevel.Mesh", "is_edge_face.Geometry"),
            ("Bevel.Edge Face", "is_edge_face.Value"),
            ("is_edge_face.Geometry", "is_vert_face.Geometry"),
            ("Bevel.Vertex Face", "is_vert_face.Value"),
            ("is_vert_face.Geometry", "Out.Geometry"),
        ],
    )
}

pub(super) fn all() -> Vec<Case> {
    vec![scale_elements_case(), mesh_boolean_case(), mesh_bevel_case()]
}
