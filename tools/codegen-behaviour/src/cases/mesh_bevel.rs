//! Mesh Bevel on vertices and edges.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        bevel_case("mesh_bevel_edges", "EDGES", 1),
        bevel_case("mesh_bevel_vertices", "VERTICES", 1),
        bevel_case("mesh_bevel_segments", "EDGES", 2),
    ]
}

fn cube() -> GraphNodeIr {
    node(
        "Cube",
        "GeometryNodeMeshCube",
        &[],
        vec![value("Size", SocketValue::Vec3([2., 2., 2.]))],
        vec![sock("Mesh", "Geometry")],
    )
}

fn bevel(affect: &str, segments: i32) -> GraphNodeIr {
    let offset = |name: &str| value(name, SocketValue::Float(0.25));
    node(
        "Bevel",
        "GeometryNodeMeshBevel",
        &[],
        vec![
            sock("Mesh", "Geometry"),
            value("Affect Kind", SocketValue::Str(affect.to_owned())),
            offset("Start Left Offset"),
            offset("Start Right Offset"),
            offset("End Left Offset"),
            offset("End Right Offset"),
            offset("Offset"),
            value("Segments", SocketValue::Int(segments)),
        ],
        vec![
            sock("Mesh", "Geometry"),
            sock("Vertex Face", "Bool"),
            sock("Edge Face", "Bool"),
            sock("Outer Edge", "Bool"),
            sock("Mid Edge", "Bool"),
        ],
    )
}

/// A 2 m cube with every vertex or edge beveled by 0.25, storing the anonymous selections.
fn bevel_case(name: &str, affect: &str, segments: i32) -> Case {
    case(
        name,
        two_quads(vec![]),
        vec![
            cube(),
            bevel(affect, segments),
            store("vf", "FACE", "BOOLEAN", "Bool"),
            store("ef", "FACE", "BOOLEAN", "Bool"),
            store("oe", "EDGE", "BOOLEAN", "Bool"),
        ],
        &[
            ("Cube.Mesh", "Bevel.Mesh"),
            ("Bevel.Mesh", "vf.Geometry"),
            ("Bevel.Vertex Face", "vf.Value"),
            ("vf.Geometry", "ef.Geometry"),
            ("Bevel.Edge Face", "ef.Value"),
            ("ef.Geometry", "oe.Geometry"),
            ("Bevel.Outer Edge", "oe.Value"),
            ("oe.Geometry", "Out.Geometry"),
        ],
    )
}
