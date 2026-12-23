//! Object Info of an object whose Geometry Nodes modifier changes it.

use super::{Case, case, links, node, sock, two_quads};
use bevy_blender_nodes_ir::{
    AssetInputIr, GeoTreeIr, InputSourceIr, NodeSocketIr, ObjectModifierIr, SocketValue, ValueType,
};

pub(super) fn all() -> Vec<Case> {
    vec![object_info_modifier()]
}

/// Object Info reads `Source`, whose modifier `Lift` offsets it by its `Offset` input, set to
/// (0, 0, 2) on the modifier.
fn object_info_modifier() -> Case {
    let object = NodeSocketIr {
        default_value: Some(SocketValue::Str("Source".to_string())),
        ..sock("Object", "Object")
    };
    let mut case = case(
        "object_info_modifier",
        two_quads(vec![]),
        vec![node(
            "Info",
            "GeometryNodeObjectInfo",
            &[("transform_space", "ORIGINAL")],
            vec![object],
            vec![sock("Geometry", "Geometry")],
        )],
        &[("Info.Geometry", "Out.Geometry")],
    );
    let lift = GeoTreeIr {
        name: "Lift".to_string(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![sock("Socket_0", "Geometry"), sock("Socket_1", "Vector")],
            ),
            node(
                "Set",
                "GeometryNodeSetPosition",
                &[],
                vec![sock("Geometry", "Geometry"), sock("Offset", "Vector")],
                vec![sock("Geometry", "Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![sock("Socket_2", "Geometry")],
                vec![],
            ),
        ],
        links: links(&[
            ("In.Socket_0", "Set.Geometry"),
            ("In.Socket_1", "Set.Offset"),
            ("Set.Geometry", "Out.Socket_2"),
        ]),
    };
    let project = &mut case.project;
    project.geo_trees.insert(lift.name.clone(), lift);
    project
        .referenced_meshes
        .insert("Source".to_string(), two_quads(vec![]));
    project.referenced_modifiers.insert(
        "Source".to_string(),
        ObjectModifierIr {
            tree: "Lift".to_string(),
            inputs: vec![AssetInputIr {
                name: "Offset".to_string(),
                rust_ident: "offset".to_string(),
                panel: None,
                value_type: ValueType::Vec3,
                default_value: SocketValue::Vec3([0.0, 0.0, 2.0]),
                min_value: None,
                max_value: None,
                description: String::new(),
                hidden: false,
                source: InputSourceIr::ModifierSocket {
                    identifier: "Socket_1".to_string(),
                },
            }],
        },
    );
    case
}
