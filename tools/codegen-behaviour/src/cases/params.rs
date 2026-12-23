//! Exposed modifier parameters of compound types.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{AssetInputIr, InputSourceIr, SocketValue, ValueType};

pub(super) fn all() -> Vec<Case> {
    vec![color_and_rotation_params()]
}

/// Modifier input `name` on socket `identifier` with its authored `default_value`.
fn input(
    name: &str,
    identifier: &str,
    value_type: ValueType,
    default_value: SocketValue,
) -> AssetInputIr {
    AssetInputIr {
        name: name.to_string(),
        rust_ident: name.to_lowercase(),
        panel: None,
        value_type,
        default_value,
        min_value: None,
        max_value: None,
        description: String::new(),
        hidden: false,
        source: InputSourceIr::ModifierSocket {
            identifier: identifier.to_string(),
        },
    }
}

/// A Color parameter stored with its alpha, and a Rotation parameter (XYZ Euler, a quarter
/// turn about Z) that turns the X axis.
fn color_and_rotation_params() -> Case {
    let mut base = case(
        "color_and_rotation_params",
        two_quads(vec![]),
        vec![
            store("tint", "POINT", "FLOAT_COLOR", "Color"),
            node(
                "Turn",
                "FunctionNodeRotateVector",
                &[],
                vec![
                    value("Vector", SocketValue::Vec3([1.0, 0.0, 0.0])),
                    sock("Rotation", "Rotation"),
                ],
                vec![sock("Vector", "Vector")],
            ),
            store("turned", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("In.Geometry", "tint.Geometry"),
            ("In.Socket_1", "tint.Value"),
            ("tint.Geometry", "turned.Geometry"),
            ("In.Socket_2", "Turn.Rotation"),
            ("Turn.Vector", "turned.Value"),
            ("turned.Geometry", "Out.Geometry"),
        ],
    );
    let tree = base.project.geo_trees.get_mut("Tree");
    if let Some(group_in) = tree.and_then(|t| t.nodes.iter_mut().find(|n| n.name == "In")) {
        group_in.outputs.push(sock("Socket_1", "Color"));
        group_in.outputs.push(sock("Socket_2", "Rotation"));
    }
    base.project.inputs = vec![
        input(
            "Tint",
            "Socket_1",
            ValueType::Color,
            SocketValue::Vec4([0.2, 0.4, 0.6, 0.25]),
        ),
        input(
            "Turn",
            "Socket_2",
            ValueType::Rotation,
            SocketValue::Vec3([0.0, 0.0, std::f32::consts::FRAC_PI_2]),
        ),
    ];
    base
}
