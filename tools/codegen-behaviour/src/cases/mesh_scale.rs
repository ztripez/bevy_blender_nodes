//! Scale Elements on faces and edges, uniform and along one axis, and Mesh Line end points.

use super::{Case, case, node, sock, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, MeshIr, NodeSocketIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        scale_face_islands(),
        scale_edges_on_axis(),
        mesh_line_end_points(),
    ]
}

/// Scale Elements on `domain`; `extra` adds the Center, Axis and Scale Mode inputs.
fn scale(domain: &str, factor: f32, extra: Vec<NodeSocketIr>) -> GraphNodeIr {
    let mut inputs = vec![
        sock("Geometry", "Geometry"),
        value("Scale", SocketValue::Float(factor)),
    ];
    inputs.extend(extra);
    node(
        "Scale",
        "GeometryNodeScaleElements",
        &[("domain", domain)],
        inputs,
        vec![sock("Geometry", "Geometry")],
    )
}

/// Two quads that share no vertex, so each is its own island.
fn apart_quads() -> MeshIr {
    MeshIr {
        positions: vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [3., 0., 1.],
            [5., 0., 1.],
            [5., 2., 1.],
            [3., 2., 1.],
        ],
        edges: vec![
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 0],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 4],
        ],
        face_offsets: vec![0, 4, 8],
        face_corners: vec![0, 1, 2, 3, 4, 5, 6, 7],
        face_materials: vec![0, 0],
        shade_smooth: vec![false, false],
        ..MeshIr::default()
    }
}

/// Vector input node `Pivot` holding `v`.
fn pivot(v: [f32; 3]) -> GraphNodeIr {
    let mut n = node(
        "Pivot",
        "FunctionNodeInputVector",
        &[],
        vec![],
        vec![sock("Vector", "Vector")],
    );
    n.properties.insert("vector".into(), SocketValue::Vec3(v));
    n
}

/// Faces scaled uniformly, each island about its own center.
fn scale_face_islands() -> Case {
    case(
        "scale_face_islands",
        apart_quads(),
        vec![scale("FACE", 0.5, vec![])],
        &[
            ("In.Geometry", "Scale.Geometry"),
            ("Scale.Geometry", "Out.Geometry"),
        ],
    )
}

/// All edges of two joined quads, doubled along a diagonal about a linked center.
fn scale_edges_on_axis() -> Case {
    case(
        "scale_edges_on_axis",
        two_quads(vec![]),
        vec![
            pivot([1.0, 0.0, 0.5]),
            scale(
                "EDGE",
                2.0,
                vec![
                    sock("Center", "Vector"),
                    value("Axis", SocketValue::Vec3([1.0, 1.0, 0.0])),
                    value("Scale Mode", SocketValue::Str("Single Axis".into())),
                ],
            ),
        ],
        &[
            ("In.Geometry", "Scale.Geometry"),
            ("Pivot.Vector", "Scale.Center"),
            ("Scale.Geometry", "Out.Geometry"),
        ],
    )
}

/// A Mesh Line in End Points mode, which reads its end from the socket named `Offset`.
fn mesh_line_end_points() -> Case {
    case(
        "mesh_line_end_points",
        two_quads(vec![]),
        vec![node(
            "Line",
            "GeometryNodeMeshLine",
            &[("mode", "END_POINTS"), ("count_mode", "TOTAL")],
            vec![
                value("Count", SocketValue::Int(5)),
                value("Start Location", SocketValue::Vec3([1.0, 0.0, 0.0])),
                value("Offset", SocketValue::Vec3([1.0, 0.0, 2.0])),
            ],
            vec![sock("Mesh", "Geometry")],
        )],
        &[("Line.Mesh", "Out.Geometry")],
    )
}
