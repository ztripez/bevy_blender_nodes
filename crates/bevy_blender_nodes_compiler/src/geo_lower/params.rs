//! Modifier inputs whose values the field interpreter cannot carry as plain scalars.

use super::{GeoInstr, GeoReg, GeoSsaProgram, ProjectIr, SocketValue};
use bevy_blender_nodes_ir::{AssetInputIr, GraphNodeIr, InputSourceIr, NodeSocketIr, ValueType};

/// Pushes the instruction for a Menu, Matrix or String input, or `None` for other types.
///
/// A Menu keeps its exact [`bevy_blender_nodes_core::menu_tag`], which an `f32` would round.
pub(super) fn push_typed_param(inp: &AssetInputIr, prog: &mut GeoSsaProgram) -> Option<GeoReg> {
    let instr = match inp.value_type {
        ValueType::Menu => GeoInstr::MenuParam {
            name: inp.name.clone(),
            rust_ident: inp.rust_ident.clone(),
            default_tag: bevy_blender_nodes_core::menu_tag(
                inp.default_value.as_str().unwrap_or_default(),
            ),
        },
        ValueType::Matrix => GeoInstr::MatrixParam {
            name: inp.name.clone(),
            rust_ident: inp.rust_ident.clone(),
            default_value: match inp.default_value {
                SocketValue::Mat4(m) => m,
                _ => bevy_math::Mat4::IDENTITY.to_cols_array(),
            },
        },
        ValueType::String => GeoInstr::ZonesVol(Box::new(
            super::zones_vol::ZonesVolInstr::ConstString(string_value(inp)),
        )),
        _ => return None,
    };
    Some(prog.push(instr))
}

fn string_value(inp: &AssetInputIr) -> String {
    inp.default_value.as_str().unwrap_or_default().to_owned()
}

/// Copy of `project` whose root String inputs feed String nodes holding their exported value.
///
/// String nodes fold to constants while lowering, so a String input is fixed at export.
/// Returns `None` when no root link reads a String input.
pub(super) fn bake_root_strings(project: &ProjectIr) -> Option<ProjectIr> {
    let root = project.geo_trees.get(&project.root_geo_tree)?;
    let strings: Vec<(&str, String)> = project
        .inputs
        .iter()
        .filter(|inp| inp.value_type == ValueType::String)
        .filter_map(|inp| match &inp.source {
            InputSourceIr::ModifierSocket { identifier } => {
                Some((identifier.as_str(), string_value(inp)))
            }
            _ => None,
        })
        .collect();
    let group_inputs: Vec<&str> = root
        .nodes
        .iter()
        .filter(|n| n.bl_idname == "NodeGroupInput")
        .map(|n| n.name.as_str())
        .collect();
    let reads = |identifier: &str| {
        root.links
            .iter()
            .any(|l| l.from_socket == identifier && group_inputs.contains(&l.from_node.as_str()))
    };
    if !strings.iter().any(|(identifier, _)| reads(identifier)) {
        return None;
    }
    let mut baked = project.clone();
    let tree = baked.geo_trees.get_mut(&project.root_geo_tree)?;
    for (identifier, value) in strings {
        let node_name = format!("__bbn_string_input_{identifier}");
        let mut used = false;
        for link in &mut tree.links {
            if link.from_socket == identifier && group_inputs.contains(&link.from_node.as_str()) {
                link.from_node.clone_from(&node_name);
                "String".clone_into(&mut link.from_socket);
                "String".clone_into(&mut link.from_socket_name);
                used = true;
            }
        }
        if used {
            tree.nodes.push(string_node(node_name, value));
        }
    }
    Some(baked)
}

fn string_node(name: String, value: String) -> GraphNodeIr {
    GraphNodeIr {
        name,
        label: String::new(),
        bl_idname: "FunctionNodeInputString".into(),
        properties: [("string".to_owned(), SocketValue::Str(value))].into(),
        inputs: Vec::new(),
        outputs: vec![NodeSocketIr {
            identifier: "String".into(),
            name: "String".into(),
            bl_idname: "NodeSocketString".into(),
            default_value: None,
        }],
        color_ramp: None,
        curve_map: None,
        dynamic_items: Vec::new(),
        paired_output_node: None,
    }
}
