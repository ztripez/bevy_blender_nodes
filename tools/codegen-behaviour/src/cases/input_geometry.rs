//! Graphs that depend on the mesh the modifier sits on.

use super::params::input;
use super::{Case, attribute, case, node, read, sock, value};
use bevy_blender_nodes_ir::{AttrDomainIr, AttributeValuesIr, MeshIr, SocketValue, ValueType};

pub(super) fn all() -> Vec<Case> {
    vec![lot()]
}

/// A lot whose edge attribute `frontage` marks its first side. Gives a point for each frontage
/// edge, and the lot in triangles, moved by `Shift` times its number of edges. `Shift` is dynamic,
/// so the edges are counted in the dynamic stage.
fn lot() -> Case {
    let mut base = case(
        "lot",
        polygon(&[[0., 0., 0.], [4., 0., 0.], [4., 3., 0.], [0., 3., 0.]]),
        vec![
            read("frontage", "BOOLEAN", "Bool"),
            node(
                "Doors",
                "GeometryNodeMeshToPoints",
                &[("mode", "EDGES")],
                vec![
                    sock("Mesh", "Geometry"),
                    sock("Selection", "Bool"),
                    value("Radius", SocketValue::Float(0.1)),
                ],
                vec![sock("Points", "Geometry")],
            ),
            node(
                "Triangulate",
                "GeometryNodeTriangulate",
                &[],
                vec![sock("Mesh", "Geometry")],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "Count",
                "GeometryNodeAttributeDomainSize",
                &[("component", "MESH")],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Edge Count", "Int")],
            ),
            node(
                "Scale",
                "ShaderNodeVectorMath",
                &[("operation", "SCALE")],
                vec![sock("Vector", "Vector"), sock("Scale", "Float")],
                vec![sock("Vector", "Vector")],
            ),
            node(
                "Move",
                "GeometryNodeTransform",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    sock("Translation", "Vector"),
                    value("Rotation", SocketValue::Vec3([0.; 3])),
                    value("Scale", SocketValue::Vec3([1.; 3])),
                ],
                vec![sock("Geometry", "Geometry")],
            ),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
        ],
        &[
            ("In.Geometry", "Doors.Mesh"),
            ("frontage.Attribute", "Doors.Selection"),
            ("In.Geometry", "Triangulate.Mesh"),
            ("In.Geometry", "Count.Geometry"),
            ("In.Socket_1", "Scale.Vector"),
            ("Count.Edge Count", "Scale.Scale"),
            ("Triangulate.Mesh", "Move.Geometry"),
            ("Scale.Vector", "Move.Translation"),
            ("Move.Geometry", "Join.Geometry"),
            ("Doors.Points", "Join.Geometry"),
            ("Join.Geometry", "Out.Geometry"),
        ],
    );
    let tree = base.project.geo_trees.get_mut("Tree");
    if let Some(group_in) = tree.and_then(|t| t.nodes.iter_mut().find(|n| n.name == "In")) {
        group_in.outputs.push(sock("Socket_1", "Vector"));
    }
    base.project.inputs = vec![input(
        "Shift",
        "Socket_1",
        ValueType::Vec3,
        SocketValue::Vec3([0., 0., 0.5]),
    )];
    base
}

/// One face through `corners`, with the edge attribute `frontage` set on its first side.
pub fn polygon(corners: &[[f32; 3]]) -> MeshIr {
    let count = u32::try_from(corners.len()).unwrap_or(u32::MAX);
    MeshIr {
        positions: corners.to_vec(),
        edges: (0..count).map(|i| [i, (i + 1) % count]).collect(),
        face_offsets: vec![0, count],
        face_corners: (0..count).collect(),
        attributes: vec![attribute(
            "frontage",
            AttrDomainIr::Edge,
            AttributeValuesIr::Bool((0..count).map(|i| i == 0).collect()),
        )],
        ..MeshIr::default()
    }
}
