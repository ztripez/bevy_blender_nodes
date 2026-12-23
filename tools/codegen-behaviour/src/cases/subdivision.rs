//! Subdivision Surface reading its limit-surface Quality.

use super::{Case, case, node, sock, value};
use bevy_blender_nodes_ir::{MeshIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![subdivision_quality()]
}

/// A 2 m quad, subdivided twice on the limit surface at Quality 1.
fn subdivision_quality() -> Case {
    let quad = MeshIr {
        positions: vec![[-1., -1., 0.], [1., -1., 0.], [-1., 1., 0.], [1., 1., 0.]],
        edges: vec![[2, 0], [0, 1], [1, 3], [3, 2]],
        face_offsets: vec![0, 4],
        face_corners: vec![0, 1, 3, 2],
        face_materials: vec![0],
        shade_smooth: vec![false],
        ..MeshIr::default()
    };
    case(
        "subdivision_quality",
        quad,
        vec![node(
            "Subdiv",
            "GeometryNodeSubdivisionSurface",
            &[],
            vec![
                sock("Mesh", "Geometry"),
                value("Level", SocketValue::Int(2)),
                value("Edge Crease", SocketValue::Float(0.0)),
                value("Vertex Crease", SocketValue::Float(0.0)),
                value("Limit Surface", SocketValue::Bool(true)),
                value("Quality", SocketValue::Int(1)),
            ],
            vec![sock("Mesh", "Geometry")],
        )],
        &[
            ("In.Geometry", "Subdiv.Mesh"),
            ("Subdiv.Mesh", "Out.Geometry"),
        ],
    )
}
