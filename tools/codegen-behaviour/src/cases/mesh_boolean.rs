//! Mesh Boolean on the Manifold and robust solvers.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![mesh_boolean_solvers()]
}

fn cube(name: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    node(
        name,
        "GeometryNodeMeshCube",
        &[],
        vec![value("Size", SocketValue::Vec3([2., 2., 2.]))],
        vec![sock("Mesh", "Geometry"), sock("UV Map", "Vector")],
    )
}

fn boolean(name: &str, operation: &str, solver: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    let mut inputs = vec![sock("Mesh 1", "Geometry"), sock("Mesh 2", "Geometry")];
    if solver == "EXACT" {
        inputs.push(value("Self Intersection", SocketValue::Bool(true)));
        inputs.push(value("Hole Tolerant", SocketValue::Bool(false)));
    }
    node(
        name,
        "GeometryNodeMeshBoolean",
        &[("operation", operation), ("solver", solver)],
        inputs,
        vec![sock("Mesh", "Geometry"), sock("Intersecting Edges", "Bool")],
    )
}

/// A cube minus a moved cube (Manifold), stored edges, then intersected with the cube (Exact).
fn mesh_boolean_solvers() -> Case {
    case(
        "mesh_boolean_solvers",
        two_quads(vec![]),
        vec![
            cube("A"),
            cube("B"),
            node(
                "Move",
                "GeometryNodeTransform",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    value("Translation", SocketValue::Vec3([1., 1., 1.])),
                    value("Scale", SocketValue::Vec3([1., 1., 1.])),
                ],
                vec![sock("Geometry", "Geometry")],
            ),
            boolean("Diff", "DIFFERENCE", "MANIFOLD"),
            store("cut", "EDGE", "BOOLEAN", "Bool"),
            store("uv", "CORNER", "FLOAT_VECTOR", "Vector"),
            boolean("Inter", "INTERSECT", "EXACT"),
            store("cut2", "EDGE", "BOOLEAN", "Bool"),
        ],
        &[
            ("A.Mesh", "uv.Geometry"),
            ("A.UV Map", "uv.Value"),
            ("uv.Geometry", "Diff.Mesh 1"),
            ("B.Mesh", "Move.Geometry"),
            ("Move.Geometry", "Diff.Mesh 2"),
            ("Diff.Mesh", "cut.Geometry"),
            ("Diff.Intersecting Edges", "cut.Value"),
            ("cut.Geometry", "Inter.Mesh 2"),
            ("A.Mesh", "Inter.Mesh 2"),
            ("Inter.Mesh", "cut2.Geometry"),
            ("Inter.Intersecting Edges", "cut2.Value"),
            ("cut2.Geometry", "Out.Geometry"),
        ],
    )
}
