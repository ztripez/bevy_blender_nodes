//! Blender identifiers are unique per node and direction. Labels are for display and may
//! repeat or even spell another socket's identifier. Never mix the two in a binding table.

use bevy_blender_nodes_ir::{
    CompilerDiagnostic, DiagnosticSeverity, GraphNodeIr, InputSourceIr, ModifierInputDriverIr,
    NodeLinkIr, NodeSocketIr, ProjectIr, RawShaderTreeIr, ShaderSocketDriverIr, SocketValue,
};
use std::collections::{BTreeMap, BTreeSet};

/// Resolve a built-in port (e.g. "Scale"). Some Blender variants use a type-specific ID
/// for the same semantic label. Positional operands are handled separately by the caller.
pub(super) fn input<'a>(node: &'a GraphNodeIr, key: &str) -> Option<&'a NodeSocketIr> {
    node.inputs
        .iter()
        .find(|s| s.identifier == key)
        .or_else(|| {
            let mut matches = node.inputs.iter().filter(|s| s.name == key);
            matches.next().filter(|_| matches.next().is_none())
        })
}

fn error(tree: &str, node: &str, kind: &str, message: String) -> CompilerDiagnostic {
    CompilerDiagnostic {
        severity: DiagnosticSeverity::Error,
        tree: tree.into(),
        node: node.into(),
        bl_idname: kind.into(),
        message,
    }
}

/// Check both ends of each edge before lowering. The names on an edge can be stale.
pub(super) fn validate(
    tree: &str,
    nodes: &[GraphNodeIr],
    links: &[NodeLinkIr],
    diagnostics: &mut Vec<CompilerDiagnostic>,
) {
    let mut inputs = BTreeSet::new();
    let mut outputs = BTreeSet::new();
    for node in nodes {
        for (direction, sockets, seen) in [
            ("input", &node.inputs, &mut inputs),
            ("output", &node.outputs, &mut outputs),
        ] {
            for socket in sockets {
                let id = &socket.identifier;
                if id.is_empty() || !seen.insert((&node.name, id)) {
                    diagnostics.push(error(
                        tree,
                        &node.name,
                        &node.bl_idname,
                        format!("empty or duplicate {direction} socket identifier {id:?}"),
                    ));
                }
            }
        }
    }
    for link in links {
        for (direction, node, id, valid) in [
            ("output", &link.from_node, &link.from_socket, &outputs),
            ("input", &link.to_node, &link.to_socket, &inputs),
        ] {
            if !valid.contains(&(node, id)) {
                diagnostics.push(error(
                    tree,
                    node,
                    "NodeLink",
                    format!("unknown {direction} socket identifier {id:?}"),
                ));
            }
        }
    }
}

/// Explicit driver IDs must match exactly. Older drivers without IDs may use a unique label.
fn driver_target<'a>(
    mut ports: impl Iterator<Item = (&'a str, &'a str)>,
    id: &str,
    name: &str,
) -> Result<&'a str, String> {
    if !id.is_empty() {
        return ports
            .find(|(key, _)| *key == id)
            .map(|p| p.0)
            .ok_or_else(|| format!("unknown driver socket identifier {id:?}"));
    }
    let mut matches = ports.filter(|(_, label)| *label == name);
    match (matches.next(), matches.next()) {
        (Some((key, _)), None) => Ok(key),
        (None, _) => Err(format!("unknown driver socket name {name:?}")),
        _ => Err(format!(
            "ambiguous driver socket name {name:?}, supply its identifier"
        )),
    }
}

pub(super) fn modifier_drivers<'a>(
    project: &'a ProjectIr,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> BTreeMap<&'a str, &'a ModifierInputDriverIr> {
    let mut drivers = BTreeMap::new();
    let mut ports = BTreeMap::new();
    let mut report = |msg| {
        diagnostics.push(error(
            &project.root_geo_tree,
            "<modifier>",
            "NodesModifier",
            msg,
        ));
    };
    for input in &project.inputs {
        if let InputSourceIr::ModifierSocket { identifier } = &input.source
            && (identifier.is_empty()
                || ports
                    .insert(identifier.as_str(), input.name.as_str())
                    .is_some())
        {
            report(format!(
                "empty or duplicate modifier socket identifier {identifier:?}"
            ));
        }
    }
    for driver in &project.modifier_drivers {
        match driver_target(
            ports.iter().map(|(&id, &name)| (id, name)),
            &driver.socket_identifier,
            &driver.socket_name,
        ) {
            Ok(id) => {
                if drivers.insert(id, driver).is_some() {
                    report(format!("duplicate driver for modifier socket {id:?}"));
                }
            }
            Err(msg) => report(msg),
        }
    }
    drivers
}

#[derive(Clone, Copy)]
pub(super) enum ShaderDriver<'a> {
    Expression(&'a ShaderSocketDriverIr),
    Channels([Option<&'a ShaderSocketDriverIr>; 3]),
    Parameter(&'a str),
}

pub(super) type ShaderDrivers<'a> = BTreeMap<(&'a str, &'a str), ShaderDriver<'a>>;

fn bind_shader_input<'a>(
    bindings: &mut ShaderDrivers<'a>,
    tree: &RawShaderTreeIr,
    node: &'a str,
    id: &'a str,
    driver: ShaderDriver<'a>,
) -> Result<(), String> {
    let key = (node, id);
    if let ShaderDriver::Expression(expr) = driver
        && let Some(index) = expr.array_index
    {
        let socket = tree
            .nodes
            .iter()
            .find(|n| n.name == node)
            .and_then(|n| n.inputs.iter().find(|s| s.identifier == id));
        if !socket.is_some_and(|s| {
            (s.bl_idname.starts_with("NodeSocketColor")
                || s.bl_idname.starts_with("NodeSocketVector"))
                && matches!(
                    s.default_value,
                    Some(SocketValue::Vec3(_) | SocketValue::Vec4(_))
                )
        }) {
            return Err(format!(
                "channel driver requires a color or vector input with defaults at {id:?}"
            ));
        }
        if index >= 3 {
            return Err(format!(
                "unsupported driver channel {index} for input socket {id:?}, expected RGB or XYZ"
            ));
        }
        let ShaderDriver::Channels(channels) = bindings
            .entry(key)
            .or_insert(ShaderDriver::Channels([None; 3]))
        else {
            return Err(format!("duplicate driver for input socket {id:?}"));
        };
        let channel = &mut channels[usize::from(index)];
        if channel.is_some() {
            return Err(format!(
                "duplicate driver for input socket {id:?} channel {index}"
            ));
        }
        *channel = Some(expr);
    } else if let std::collections::btree_map::Entry::Vacant(slot) = bindings.entry(key) {
        slot.insert(driver);
    } else {
        return Err(format!("duplicate driver for input socket {id:?}"));
    }
    Ok(())
}

pub(super) fn shader_drivers<'a>(
    tree: &'a RawShaderTreeIr,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> ShaderDrivers<'a> {
    let mut bindings = BTreeMap::new();
    let mut bind = |node: &'a str, target: Result<&'a str, String>, driver| {
        if let Err(message) =
            target.and_then(|id| bind_shader_input(&mut bindings, tree, node, id, driver))
        {
            diagnostics.push(error(&tree.name, node, "ShaderSocketDriver", message));
        }
    };
    for driver in &tree.drivers {
        let ports = tree
            .nodes
            .iter()
            .filter(|n| n.name == driver.node_name)
            .flat_map(|node| &node.inputs)
            .map(|s| (s.identifier.as_str(), s.name.as_str()));
        let target = driver_target(ports, &driver.socket_identifier, &driver.socket_name);
        bind(&driver.node_name, target, ShaderDriver::Expression(driver));
    }
    // Legacy keys may contain dots on either side of the separator (e.g. "Math.001.Value").
    for (key, parameter) in &tree.driven_inputs {
        let candidates = tree.nodes.iter().flat_map(|node| {
            let suffix = key
                .strip_prefix(&node.name)
                .and_then(|s| s.strip_prefix('.'));
            node.inputs.iter().filter_map(move |socket| {
                let key = suffix?;
                (socket.identifier == key || socket.name == key).then_some((
                    node.name.as_str(),
                    socket.identifier.as_str(),
                    socket.identifier == key,
                ))
            })
        });
        let exact = candidates.clone().any(|(_, _, is_id)| is_id);
        let mut matches = candidates.filter(|(_, _, is_id)| *is_id == exact);
        let (node, target) = match (matches.next(), matches.next()) {
            (Some((node, id, _)), None) => (node, Ok(id)),
            (None, _) => (key.as_str(), Err(format!("unknown socket key {key:?}"))),
            (Some((node, _, _)), Some(_)) => (node, Err(format!("ambiguous socket key {key:?}"))),
        };
        bind(node, target, ShaderDriver::Parameter(parameter));
    }
    bindings
}

/// Function input nodes store their editable value on the node. Their output
/// socket defaults can be unrelated (e.g. gray 0.8 for an authored color).
pub(super) fn function_literal(node: &GraphNodeIr) -> Option<&SocketValue> {
    let property = match node.bl_idname.as_str() {
        "FunctionNodeInputBool" => "boolean",
        "FunctionNodeInputInt" => "integer",
        "FunctionNodeInputVector" => "vector",
        "FunctionNodeInputRotation" => "rotation_euler",
        "FunctionNodeInputColor" => "value",
        _ => return None,
    };
    node.properties.get(property)
}

/// Resolve the exported enum label to a stable item identifier. The visible
/// ordering and active editing index do not determine the selected value.
pub(super) fn selected_menu_item<'a>(
    node: &'a GraphNodeIr,
    nodes: &[GraphNodeIr],
    links: &[NodeLinkIr],
) -> Result<&'a NodeSocketIr, &'static str> {
    let menu = input(node, "Menu").ok_or("missing Menu socket")?;
    let mut name = &node.name;
    let mut key = menu.identifier.as_str();
    let mut visited = BTreeSet::new();
    let choice = loop {
        if !visited.insert(name) {
            return Err("cyclic menu source");
        }
        let Some(link) = links
            .iter()
            .find(|l| &l.to_node == name && l.to_socket == key)
        else {
            if name != &node.name {
                return Err("unconnected menu reroute");
            }
            break menu.default_value.as_ref().and_then(SocketValue::as_str);
        };
        let source = nodes
            .iter()
            .find(|n| n.name == link.from_node)
            .ok_or("missing menu source")?;
        match source.bl_idname.as_str() {
            "FunctionNodeInputMenu" => {
                break source
                    .properties
                    .get("value")
                    .and_then(SocketValue::as_str)
                    .or_else(|| {
                        source
                            .outputs
                            .iter()
                            .find(|s| s.identifier == link.from_socket)?
                            .default_value
                            .as_ref()?
                            .as_str()
                    });
            }
            "NodeReroute" => {
                name = &source.name;
                key = "Input";
            }
            _ => return Err("Menu Switch requires a constant menu selection"),
        }
    }
    .ok_or("missing menu selection")?;
    let mut items = node.dynamic_items.iter().filter(|item| item.name == choice);
    let (Some(item), None) = (items.next(), items.next()) else {
        return Err("Menu Switch requires a unique selected item");
    };
    node.inputs
        .iter()
        .find(|s| s.identifier == item.identifier)
        .ok_or("missing selected menu input")
}
