//! Implicit conversions between linked sockets of different types.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![vector_to_float()]
}

/// A vector linked to a float socket becomes the mean of its components, as Blender's
/// `float3_to_float` does.
fn vector_to_float() -> Case {
    case(
        "vector_to_float",
        two_quads(vec![]),
        vec![
            node(
                "Position",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            node(
                "Add",
                "ShaderNodeMath",
                &[("operation", "ADD")],
                vec![
                    sock("Value", "Float"),
                    value("Value_001", SocketValue::Float(0.0)),
                ],
                vec![sock("Value", "Float")],
            ),
            store("mean", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("In.Geometry", "mean.Geometry"),
            ("Position.Position", "Add.Value"),
            ("Add.Value", "mean.Value"),
            ("mean.Geometry", "Out.Geometry"),
        ],
    )
}
