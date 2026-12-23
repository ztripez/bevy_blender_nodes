//! Item names of exposed Menu inputs, found at the Menu Switch nodes they select.

use bevy_blender_nodes_ir::{GeoTreeIr, ProjectIr, SocketValue};
use std::{collections::BTreeSet, fmt::Write};

const MAX_DEPTH: usize = 32;

/// Item names a root Menu input on socket `identifier` can select, in first-seen order.
pub(super) fn menu_items(project: &ProjectIr, identifier: &str) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(root) = project.geo_trees.get(&project.root_geo_tree) {
        let mut seen = BTreeSet::new();
        visit_group_input(project, root, identifier, &mut names, &mut seen, 0);
    }
    names
}

fn visit_group_input(
    project: &ProjectIr,
    tree: &GeoTreeIr,
    identifier: &str,
    names: &mut Vec<String>,
    seen: &mut BTreeSet<(String, String)>,
    depth: usize,
) {
    for node in tree
        .nodes
        .iter()
        .filter(|n| n.bl_idname == "NodeGroupInput")
    {
        visit_output(project, tree, &node.name, identifier, names, seen, depth);
    }
}

fn visit_output(
    project: &ProjectIr,
    tree: &GeoTreeIr,
    node: &str,
    socket: &str,
    names: &mut Vec<String>,
    seen: &mut BTreeSet<(String, String)>,
    depth: usize,
) {
    if depth > MAX_DEPTH || !seen.insert((tree.name.clone(), format!("{node}\0{socket}"))) {
        return;
    }
    for link in tree
        .links
        .iter()
        .filter(|l| l.from_node == node && l.from_socket == socket)
    {
        let Some(target) = tree.nodes.iter().find(|n| n.name == link.to_node) else {
            continue;
        };
        match target.bl_idname.as_str() {
            "GeometryNodeMenuSwitch" => {
                for item in &target.dynamic_items {
                    if !names.contains(&item.name) {
                        names.push(item.name.clone());
                    }
                }
            }
            "NodeReroute" => {
                let out = target
                    .outputs
                    .first()
                    .map_or("Output", |s| s.identifier.as_str());
                visit_output(project, tree, &target.name, out, names, seen, depth + 1);
            }
            "GeometryNodeGroup" => {
                let sub = target
                    .properties
                    .get("node_tree")
                    .and_then(SocketValue::as_str);
                if let Some(sub_tree) = sub.and_then(|s| project.geo_trees.get(s)) {
                    visit_group_input(project, sub_tree, &link.to_socket, names, seen, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// `SCREAMING_SNAKE_CASE` constant name for item `item` of the Menu field `field`.
fn const_name(field: &str, item: &str) -> String {
    let mut out = String::new();
    for c in format!("{field}_{item}").chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_owned();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

/// Associated `i32` constants naming each selectable item of Menu field `field`.
pub(super) fn menu_constants(
    project: &ProjectIr,
    identifier: &str,
    field: &str,
    input_name: &str,
    used: &mut BTreeSet<String>,
) -> String {
    let mut out = String::new();
    for item in menu_items(project, identifier) {
        let base = const_name(field, &item);
        let mut name = base.clone();
        let mut n = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        let tag = bevy_blender_nodes_core::menu_tag(&item);
        let doc = format!("Item `{item}` of the Blender menu input `{input_name}`.");
        let _ = writeln!(
            out,
            "    #[doc = {doc:?}]\n    pub const {name}: i32 = {tag}_i32;"
        );
    }
    out
}
