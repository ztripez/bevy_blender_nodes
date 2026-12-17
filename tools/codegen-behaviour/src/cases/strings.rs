//! Strings that are only known at run time.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![string_join()]
}

/// Stores a bundle item under `"7-B"`, joined from links listed against their socket order,
/// and reads it back under that literal path.
fn string_join() -> Case {
    let text = |ident: &str, text: &str| value(ident, SocketValue::Str(text.to_string()));
    let mut fixture = case(
        "string_join",
        two_quads(vec![]),
        vec![
            node(
                "Suffix",
                "FunctionNodeInputString",
                &[("string", "B")],
                vec![],
                vec![sock("String", "String")],
            ),
            node(
                "Number",
                "FunctionNodeValueToString",
                &[("data_type", "FLOAT")],
                vec![
                    value("Value", SocketValue::Float(7.0)),
                    value("Decimals", SocketValue::Int(0)),
                ],
                vec![sock("String", "String")],
            ),
            node(
                "Join",
                "GeometryNodeStringJoin",
                &[],
                vec![text("Delimiter", "-"), sock("Strings", "String")],
                vec![sock("String", "String")],
            ),
            node(
                "Put",
                "NodeStoreBundleItem",
                &[("socket_type", "INT")],
                vec![
                    sock("Bundle", "Bundle"),
                    sock("Path", "String"),
                    value("Item", SocketValue::Int(5)),
                ],
                vec![sock("Bundle", "Bundle")],
            ),
            node(
                "Get",
                "NodeGetBundleItem",
                &[("socket_type", "INT")],
                vec![sock("Bundle", "Bundle"), text("Path", "7-B")],
                vec![sock("Item", "Int")],
            ),
            store("found", "POINT", "INT", "Int"),
        ],
        &[
            ("Suffix.String", "Join.Strings"),
            ("Number.String", "Join.Strings"),
            ("Join.String", "Put.Path"),
            ("Put.Bundle", "Get.Bundle"),
            ("In.Geometry", "found.Geometry"),
            ("Get.Item", "found.Value"),
            ("found.Geometry", "Out.Geometry"),
        ],
    );
    for tree in fixture.project.geo_trees.values_mut() {
        for link in tree.links.iter_mut().filter(|l| l.to_node == "Join") {
            link.multi_input_sort_id = u32::from(link.from_node == "Suffix");
        }
    }
    fixture
}
