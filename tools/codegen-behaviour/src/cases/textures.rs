//! Procedural texture outputs.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![checker_color()]
}

/// The Checker `Color` output picks between its two color inputs.
fn checker_color() -> Case {
    case(
        "checker_color",
        two_quads(vec![]),
        vec![
            node(
                "Checker",
                "ShaderNodeTexChecker",
                &[],
                vec![
                    sock("Vector", "Vector"),
                    value("Color1", SocketValue::Vec3([1., 0., 0.])),
                    value("Color2", SocketValue::Vec3([0., 1., 0.])),
                    value("Scale", SocketValue::Float(1.0)),
                ],
                vec![sock("Color", "Color"), sock("Fac", "Float")],
            ),
            store("color", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("In.Geometry", "color.Geometry"),
            ("Checker.Color", "color.Value"),
            ("color.Geometry", "Out.Geometry"),
        ],
    )
}
