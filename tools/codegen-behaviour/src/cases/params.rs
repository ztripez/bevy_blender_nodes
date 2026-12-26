//! Exposed modifier parameters of compound types.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{
    AssetInputIr, DriverBinOp, DriverExprIr, DynamicItemIr, InputSourceIr, ModifierInputDriverIr,
    SocketValue, ValueType,
};
use std::collections::BTreeMap;

pub(super) fn all() -> Vec<Case> {
    vec![
        color_and_rotation_params(),
        menu_matrix_string_params(),
        driver_reads_frame(),
    ]
}

/// Modifier input `name` on socket `identifier` with its authored `default_value`.
pub(super) fn input(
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

/// A Menu parameter selecting the `Up` item of a Menu Switch, a Matrix parameter translating
/// each point by +5 Z, and a String parameter naming a stored attribute.
fn menu_matrix_string_params() -> Case {
    let mut switch = node(
        "Pick",
        "GeometryNodeMenuSwitch",
        &[("data_type", "FLOAT")],
        vec![
            sock("Menu", "Menu"),
            value("Item_0", SocketValue::Float(1.0)),
            value("Item_1", SocketValue::Float(2.0)),
        ],
        vec![sock("Output", "Float")],
    );
    switch.dynamic_items = ["Down", "Up"]
        .iter()
        .enumerate()
        .map(|(i, name)| DynamicItemIr {
            identifier: format!("Item_{i}"),
            name: (*name).to_string(),
            data_type: "FLOAT".to_string(),
        })
        .collect();
    let mut base = case(
        "menu_matrix_string_params",
        two_quads(vec![]),
        vec![
            switch,
            store("picked", "POINT", "FLOAT", "Float"),
            node(
                "Pos",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            node(
                "Move",
                "FunctionNodeTransformPoint",
                &[],
                vec![sock("Vector", "Vector"), sock("Transform", "Matrix")],
                vec![sock("Vector", "Vector")],
            ),
            store("moved", "POINT", "FLOAT_VECTOR", "Vector"),
            store("label", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("In.Geometry", "picked.Geometry"),
            ("In.Socket_1", "Pick.Menu"),
            ("Pick.Output", "picked.Value"),
            ("picked.Geometry", "moved.Geometry"),
            ("Pos.Position", "Move.Vector"),
            ("In.Socket_2", "Move.Transform"),
            ("Move.Vector", "moved.Value"),
            ("moved.Geometry", "label.Geometry"),
            ("In.Socket_3", "label.Name"),
            ("label.Geometry", "Out.Geometry"),
        ],
    );
    let tree = base.project.geo_trees.get_mut("Tree");
    if let Some(tree) = tree {
        if let Some(group_in) = tree.nodes.iter_mut().find(|n| n.name == "In") {
            group_in.outputs.push(sock("Socket_1", "Menu"));
            group_in.outputs.push(sock("Socket_2", "Matrix"));
            group_in.outputs.push(sock("Socket_3", "String"));
        }
        if let Some(label) = tree.nodes.iter_mut().find(|n| n.name == "label")
            && let Some(value) = label.inputs.iter_mut().find(|s| s.identifier == "Value")
        {
            value.default_value = Some(SocketValue::Float(7.0));
        }
    }
    // Column-major: the fourth column holds the translation.
    let translate = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 5.0, 1.0,
    ];
    base.project.inputs = vec![
        input(
            "Mode",
            "Socket_1",
            ValueType::Menu,
            SocketValue::Str("Up".into()),
        ),
        input(
            "Xf",
            "Socket_2",
            ValueType::Matrix,
            SocketValue::Mat4(translate),
        ),
        input(
            "Label",
            "Socket_3",
            ValueType::String,
            SocketValue::Str("named".into()),
        ),
    ];
    base
}

/// A Float parameter driven by `frame / 4`, stored on each point. The asset was saved at frame 30
/// and has no Scene Time node.
fn driver_reads_frame() -> Case {
    let mut base = case(
        "driver_reads_frame",
        two_quads(vec![]),
        vec![store("opened", "POINT", "FLOAT", "Float")],
        &[
            ("In.Geometry", "opened.Geometry"),
            ("In.Socket_1", "opened.Value"),
            ("opened.Geometry", "Out.Geometry"),
        ],
    );
    let tree = base.project.geo_trees.get_mut("Tree");
    if let Some(group_in) = tree.and_then(|t| t.nodes.iter_mut().find(|n| n.name == "In")) {
        group_in.outputs.push(sock("Socket_1", "Float"));
    }
    base.project.scene_frame = Some(30.0);
    base.project.inputs = vec![input(
        "Opening",
        "Socket_1",
        ValueType::Float,
        SocketValue::Float(0.0),
    )];
    base.project.modifier_drivers = vec![ModifierInputDriverIr {
        socket_identifier: "Socket_1".to_string(),
        socket_name: "Opening".to_string(),
        variables: BTreeMap::new(),
        expr: DriverExprIr::Binary {
            op: DriverBinOp::Div,
            lhs: Box::new(DriverExprIr::Var("frame".to_string())),
            rhs: Box::new(DriverExprIr::Literal(4.0)),
        },
    }];
    base
}
