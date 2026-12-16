//! Blender identifiers are unique per node and direction. Labels are for display and may
//! repeat or even spell another socket's identifier. Never mix the two in a binding table.

use bevy_blender_nodes_ir::{
    CompilerDiagnostic, DiagnosticSeverity, GraphNodeIr, InputSourceIr, ModifierInputDriverIr,
    NodeLinkIr, NodeSocketIr, ProjectIr, RawShaderTreeIr, ShaderSocketDriverIr,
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
    Parameter(&'a str),
}

pub(super) type ShaderDrivers<'a> = BTreeMap<(&'a str, &'a str), ShaderDriver<'a>>;

pub(super) fn shader_drivers<'a>(
    tree: &'a RawShaderTreeIr,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> ShaderDrivers<'a> {
    let mut bindings = BTreeMap::new();
    let mut bind = |node: &'a str, target: Result<&'a str, String>, driver| {
        let message = match target {
            Ok(id) if bindings.insert((node, id), driver).is_none() => return,
            Ok(id) => format!("duplicate driver for input socket {id:?}"),
            Err(msg) => msg,
        };
        diagnostics.push(error(&tree.name, node, "ShaderSocketDriver", message));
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
