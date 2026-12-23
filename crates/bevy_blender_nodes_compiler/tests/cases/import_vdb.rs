//! Import VDB reads the grids the exporter packed for its literal `Path`.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::analyze_project;
use bevy_blender_nodes_ir::{
    DiagnosticSeverity, GeoTreeIr, GraphNodeIr, GridIr, NodeLinkIr, ProjectIr, SocketValue,
};

const PATH: &str = "/data/cloud.vdb";

fn density(blocks: Vec<[i32; 4]>) -> GridIr {
    let count = blocks.len();
    let mut transform = [0.0; 16];
    for i in 0..4 {
        transform[i * 5] = 1.0;
    }
    GridIr {
        name: "density".into(),
        value_type: "FLOAT".into(),
        class: "FOG_VOLUME".into(),
        transform,
        background: vec![0.0],
        blocks,
        active: vec![true; count],
        values: vec![1.0; count],
    }
}

/// Error diagnostics of an Import VDB node feeding the group output.
fn errors(grids: Option<Vec<GridIr>>, extra: Vec<GraphNodeIr>, links: Vec<NodeLinkIr>) -> String {
    let mut nodes = extra;
    nodes.push(node(
        "Import",
        "GeometryNodeImportVDB",
        &[("bbn_resolved_path", SocketValue::Str(PATH.into()))],
        vec![sock(
            "Path",
            "NodeSocketString",
            Some(SocketValue::Str(PATH.into())),
        )],
        vec![sock("Volume", "NodeSocketGeometry", None)],
    ));
    nodes.push(node(
        "Out",
        "NodeGroupOutput",
        &[],
        vec![sock("Geometry", "NodeSocketGeometry", None)],
        vec![],
    ));
    let mut links = links;
    links.push(link("Import", "Volume", "Out", "Geometry", 0));
    let mut project = ProjectIr::new("vdb", "Tree");
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes,
        links,
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    if let Some(grids) = grids {
        project.volume_files.insert(PATH.into(), grids);
    }
    analyze_project(&project)
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| d.message.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn import_vdb_reads_exported_grids_and_rejects_what_it_cannot_carry() {
    let exported = vec![density(vec![[0, 0, 0, 1], [8, 0, 0, 8]])];
    assert_eq!(errors(Some(exported), vec![], vec![]), "");

    let missing = errors(None, vec![], vec![]);
    assert!(
        missing.contains("the grids of `/data/cloud.vdb` were not exported"),
        "{missing}"
    );

    let unaligned = errors(Some(vec![density(vec![[3, 0, 0, 8]])]), vec![], vec![]);
    assert!(!unaligned.is_empty(), "an unaligned tile must be rejected");

    let path = node(
        "Name",
        "FunctionNodeInputString",
        &[("string", SocketValue::Str(PATH.into()))],
        vec![],
        vec![sock("String", "NodeSocketString", None)],
    );
    let linked = errors(
        Some(vec![density(vec![])]),
        vec![path],
        vec![link("Name", "String", "Import", "Path", 0)],
    );
    assert!(linked.contains("`Path` must be a literal"), "{linked}");
}
