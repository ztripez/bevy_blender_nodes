//! Inputs the compiler cannot evaluate must be diagnosed, never replaced by a default.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::analyze_project;
use bevy_blender_nodes_ir::{
    DiagnosticSeverity, GeoTreeIr, GraphNodeIr, NodeLinkIr, NodeSocketIr, ProjectIr, SocketValue,
};

fn geo(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn literal(name: &str, bl_idname: &str, value: &str) -> NodeSocketIr {
    sock(name, bl_idname, Some(SocketValue::Str(value.into())))
}

fn text(value: &str) -> SocketValue {
    SocketValue::Str(value.into())
}

fn cube() -> GraphNodeIr {
    node(
        "Cube",
        "GeometryNodeMeshCube",
        &[],
        vec![],
        vec![geo("Mesh")],
    )
}

/// Errors reported for `nodes`, with `result` feeding the group output.
fn errors(mut nodes: Vec<GraphNodeIr>, mut links: Vec<NodeLinkIr>, result: (&str, &str)) -> String {
    nodes.push(node(
        "Out",
        "NodeGroupOutput",
        &[],
        vec![geo("Geometry")],
        vec![],
    ));
    links.push(link(result.0, result.1, "Out", "Geometry", 0));
    let mut project = ProjectIr::new("unsupported", "Tree");
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes,
        links,
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    analyze_project(&project)
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| [d.node.as_str(), d.message.as_str()].join(": "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn store_on(domain: &str) -> String {
    let store = node(
        "Store",
        "GeometryNodeStoreNamedAttribute",
        &[("domain", text(domain)), ("data_type", text("FLOAT"))],
        vec![
            geo("Geometry"),
            literal("Name", "NodeSocketString", "a"),
            sock("Value", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
        ],
        vec![geo("Geometry")],
    );
    errors(
        vec![cube(), store],
        vec![link("Cube", "Mesh", "Store", "Geometry", 0)],
        ("Store", "Geometry"),
    )
}

#[test]
fn unknown_attribute_domain_is_diagnosed() {
    assert!(store_on("POINT").is_empty(), "{}", store_on("POINT"));
    assert!(store_on("LAYER").is_empty(), "{}", store_on("LAYER"));
    assert!(
        store_on("VOLUME").contains("VOLUME"),
        "{}",
        store_on("VOLUME")
    );
}

fn set_material(socket: NodeSocketIr, extra: Vec<GraphNodeIr>, links: Vec<NodeLinkIr>) -> String {
    let set = node(
        "SetMaterial",
        "GeometryNodeSetMaterial",
        &[],
        vec![geo("Geometry"), socket],
        vec![geo("Geometry")],
    );
    let mut nodes = vec![cube(), set];
    nodes.extend(extra);
    let mut all_links = vec![link("Cube", "Mesh", "SetMaterial", "Geometry", 0)];
    all_links.extend(links);
    errors(nodes, all_links, ("SetMaterial", "Geometry"))
}

#[test]
fn unknown_material_name_is_diagnosed() {
    let message = set_material(
        literal("Material", "NodeSocketMaterial", "Missing"),
        vec![],
        vec![],
    );
    assert!(message.contains("Missing"), "{message}");
}

#[test]
fn linked_set_material_input_is_diagnosed() {
    let pick = node(
        "Pick",
        "GeometryNodeInputMaterial",
        &[],
        vec![],
        vec![sock("Material", "NodeSocketMaterial", None)],
    );
    let message = set_material(
        sock("Material", "NodeSocketMaterial", None),
        vec![pick],
        vec![link("Pick", "Material", "SetMaterial", "Material", 0)],
    );
    assert!(message.contains("linked `Material`"), "{message}");
}

#[test]
fn unknown_replacement_material_is_diagnosed() {
    let replace = node(
        "Replace",
        "GeometryNodeReplaceMaterial",
        &[],
        vec![
            geo("Geometry"),
            literal("Old", "NodeSocketMaterial", ""),
            literal("New", "NodeSocketMaterial", "Missing"),
        ],
        vec![geo("Geometry")],
    );
    let message = errors(
        vec![cube(), replace],
        vec![link("Cube", "Mesh", "Replace", "Geometry", 0)],
        ("Replace", "Geometry"),
    );
    assert!(message.contains("Missing"), "{message}");
}

#[test]
fn closure_that_is_not_known_at_compile_time_is_diagnosed() {
    // A closure read out of a bundle cannot be inlined.
    let bundle = node(
        "Get",
        "NodeGetBundleItem",
        &[("socket_type", text("CLOSURE"))],
        vec![
            sock("Bundle", "NodeSocketBundle", None),
            literal("Path", "NodeSocketString", "f"),
        ],
        vec![sock("Item", "NodeSocketClosure", None)],
    );
    let evaluate = node(
        "Evaluate",
        "NodeEvaluateClosure",
        &[],
        vec![sock("Closure", "NodeSocketClosure", None), geo("Item_0")],
        vec![geo("Item_0")],
    );
    let message = errors(
        vec![bundle, evaluate, cube()],
        vec![
            link("Get", "Item", "Evaluate", "Closure", 0),
            link("Cube", "Mesh", "Evaluate", "Item_0", 0),
        ],
        ("Evaluate", "Item_0"),
    );
    assert!(message.contains("closure"), "{message}");
}

#[test]
fn nested_bundle_paths_by_bundle_type_are_diagnosed() {
    let paths = node(
        "Paths",
        "NodeGetNestedBundlePaths",
        &[],
        vec![
            sock("Bundle", "NodeSocketBundle", None),
            literal("Mode", "NodeSocketMenu", "Bundle Type"),
        ],
        vec![sock("Paths", "NodeSocketString", None)],
    );
    let length = node(
        "Length",
        "GeometryNodeListLength",
        &[],
        vec![sock("List", "NodeSocketString", None)],
        vec![sock("Length", "NodeSocketInt", None)],
    );
    let line = node(
        "Line",
        "GeometryNodeMeshLine",
        &[],
        vec![sock("Count", "NodeSocketInt", None)],
        vec![geo("Mesh")],
    );
    let message = errors(
        vec![paths, length, line],
        vec![
            link("Paths", "Paths", "Length", "List", 0),
            link("Length", "Length", "Line", "Count", 0),
        ],
        ("Line", "Mesh"),
    );
    assert!(message.contains("Bundle Type"), "{message}");
}
