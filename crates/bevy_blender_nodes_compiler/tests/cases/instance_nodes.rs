//! Diagnostics of the instance and geometry component nodes. Their supported
//! behaviour is compared with generated code in `tools/codegen-behaviour`.

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::analyze_project;
use bevy_blender_nodes_ir::{GeoTreeIr, GraphNodeIr, ProjectIr, SocketValue};

/// Messages reported when `tested`'s output `output` reaches the tree output.
fn messages(tested: GraphNodeIr, output: &str) -> Vec<String> {
    let geometry = || sock("Geometry", "NodeSocketGeometry", None);
    let tree = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        links: vec![link(&tested.name, output, "Output", "Geometry", 0)],
        nodes: vec![
            tested,
            node("Output", "NodeGroupOutput", &[], vec![geometry()], vec![]),
        ],
    };
    let mut project = ProjectIr::new("InstanceNodes", "Root");
    project.geo_trees.insert(tree.name.clone(), tree);
    analyze_project(&project)
        .report
        .diagnostics
        .into_iter()
        .map(|d| d.message)
        .collect()
}

#[test]
fn volume_components_are_rejected() -> Result<()> {
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let get = node(
        "Get",
        "GeometryNodeGetGeometryComponent",
        &[],
        vec![
            geometry("Geometry"),
            sock(
                "Type",
                "NodeSocketMenu",
                Some(SocketValue::Str("VOLUME".into())),
            ),
        ],
        vec![geometry("Component")],
    );
    let reported = messages(get, "Component");
    assert!(
        reported.iter().any(|m| m.contains("VOLUME")),
        "{reported:?}"
    );
    Ok(())
}
