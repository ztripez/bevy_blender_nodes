//! Mesh primitive nodes.

use super::{Case, case, node, sock, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![mesh_line_end_points()]
}

/// A Mesh Line in End Points mode reads its end from the `Offset` socket, which Blender only
/// relabels `End Location`.
fn mesh_line_end_points() -> Case {
    let line = node(
        "Line",
        "GeometryNodeMeshLine",
        &[("mode", "END_POINTS"), ("count_mode", "TOTAL")],
        vec![
            value("Count", SocketValue::Int(3)),
            value("Start Location", SocketValue::Vec3([0.0; 3])),
            value("Offset", SocketValue::Vec3([0.0, 0.0, 2.0])),
        ],
        vec![sock("Mesh", "Geometry")],
    );
    case(
        "mesh_line_end_points",
        two_quads(vec![]),
        vec![line],
        &[("Line.Mesh", "Out.Geometry")],
    )
}
