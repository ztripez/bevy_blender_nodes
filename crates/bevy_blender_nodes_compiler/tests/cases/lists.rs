//! Function nodes evaluated once per list element, as Blender's `list_function_eval.cc` does.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{analyze_project, codegen::generate_plugin, eval_full_geometry};
use bevy_blender_nodes_core::AttrColumn;
use bevy_blender_nodes_ir::{
    AttrDomainIr as Domain, DiagnosticSeverity, GeoTreeIr, GraphNodeIr, NodeLinkIr, ProjectIr,
    SocketValue,
};
use std::collections::BTreeMap;

fn text(s: &str) -> SocketValue {
    SocketValue::Str(s.into())
}

fn index(name: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeInputIndex",
        &[],
        vec![],
        vec![sock("Index", "NodeSocketInt", None)],
    )
}

/// Field to List with `count` items of `Field_0`, which defaults to `value`.
fn to_list(name: &str, count: i32, ty: &str, value: SocketValue) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeFieldToList",
        &[],
        vec![
            sock("Count", "NodeSocketInt", Some(SocketValue::Int(count))),
            sock("Field_0", ty, Some(value)),
        ],
        vec![sock("List_0", ty, None)],
    )
}

fn get_item(name: &str, socket_type: &str, ty: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeListGetItem",
        &[("socket_type", text(socket_type))],
        vec![
            sock("List", ty, None),
            sock("Index", "NodeSocketInt", Some(SocketValue::Int(0))),
        ],
        vec![sock("Value", ty, None)],
    )
}

fn math(name: &str, op: &str) -> GraphNodeIr {
    node(
        name,
        "ShaderNodeMath",
        &[("operation", text(op))],
        vec![
            sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
            sock(
                "Value_001",
                "NodeSocketFloat",
                Some(SocketValue::Float(0.0)),
            ),
        ],
        vec![sock("Value", "NodeSocketFloat", None)],
    )
}

/// A line of `points` points storing `Value` as point attribute `test` of `data_type`, then
/// `nodes` wired by `links`.
fn project(
    points: i32,
    data_type: &str,
    ty: &str,
    mut nodes: Vec<GraphNodeIr>,
    mut links: Vec<NodeLinkIr>,
) -> ProjectIr {
    let geo = || sock("Geometry", "NodeSocketGeometry", None);
    nodes.push(node(
        "Line",
        "GeometryNodeMeshLine",
        &[("mode", text("OFFSET")), ("count_mode", text("TOTAL"))],
        vec![
            sock("Count", "NodeSocketInt", Some(SocketValue::Int(points))),
            sock(
                "Start Location",
                "NodeSocketVector",
                Some(SocketValue::Vec3([0.0; 3])),
            ),
            sock(
                "Offset",
                "NodeSocketVector",
                Some(SocketValue::Vec3([0.0, 0.0, 1.0])),
            ),
        ],
        vec![sock("Mesh", "NodeSocketGeometry", None)],
    ));
    nodes.push(node(
        "Store",
        "GeometryNodeStoreNamedAttribute",
        &[("data_type", text(data_type)), ("domain", text("POINT"))],
        vec![
            geo(),
            sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
            sock("Name", "NodeSocketString", Some(text("test"))),
            sock("Value", ty, None),
        ],
        vec![geo()],
    ));
    nodes.push(node("Out", "NodeGroupOutput", &[], vec![geo()], vec![]));
    links.push(link("Line", "Mesh", "Store", "Geometry", 0));
    links.push(link("Store", "Geometry", "Out", "Geometry", 0));
    let mut project = ProjectIr::new("Lists", "Main");
    project.geo_trees.insert(
        "Main".into(),
        GeoTreeIr {
            name: "Main".into(),
            interface_inputs: vec![],
            nodes,
            links,
        },
    );
    project
}

fn stored(project: &ProjectIr) -> AttrColumn {
    let bundle = analyze_project(project);
    let errors: Vec<_> = bundle
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    assert!(errors.is_empty(), "unexpected diagnostics: {errors:?}");
    let files = generate_plugin(&bundle, "lists", None, None).unwrap_or_else(|e| panic!("{e}"));
    syn::parse_file(&files.lib_rs).unwrap_or_else(|e| panic!("{e}"));
    let geo = eval_full_geometry(&bundle, &BTreeMap::new());
    geo.points
        .attributes
        .get(&(Domain::Point, "test".into()))
        .cloned()
        .unwrap_or_else(|| panic!("no `test` attribute"))
}

#[test]
fn math_runs_per_list_item_and_repeats_the_shorter_list() {
    // [0, 1, 2] + [10; 5] is [10, 11, 12, 10, 11]: the shorter list starts over.
    let project = project(
        6,
        "FLOAT",
        "NodeSocketFloat",
        vec![
            index("Index"),
            index("Index.001"),
            to_list("Short", 3, "NodeSocketFloat", SocketValue::Float(0.0)),
            to_list("Long", 5, "NodeSocketFloat", SocketValue::Float(10.0)),
            math("Add", "ADD"),
            get_item("Get", "FLOAT", "NodeSocketFloat"),
        ],
        vec![
            link("Index", "Index", "Short", "Field_0", 0),
            link("Short", "List_0", "Add", "Value", 0),
            link("Long", "List_0", "Add", "Value_001", 0),
            link("Add", "Value", "Get", "List", 0),
            link("Index.001", "Index", "Get", "Index", 0),
            link("Get", "Value", "Store", "Value", 0),
        ],
    );
    let AttrColumn::Float(values) = stored(&project) else {
        panic!("expected a float column")
    };
    assert_eq!(values, [10.0, 11.0, 12.0, 10.0, 11.0, 0.0]);
}

#[test]
fn a_field_operand_reads_the_list_index() {
    // [1; 4] * Index, with Index the list element's index: [0, 1, 2, 3].
    let project = project(
        4,
        "FLOAT",
        "NodeSocketFloat",
        vec![
            index("Index"),
            index("Index.001"),
            to_list("Ones", 4, "NodeSocketFloat", SocketValue::Float(1.0)),
            math("Scale", "MULTIPLY"),
            get_item("Get", "FLOAT", "NodeSocketFloat"),
        ],
        vec![
            link("Ones", "List_0", "Scale", "Value", 0),
            link("Index", "Index", "Scale", "Value_001", 0),
            link("Scale", "Value", "Get", "List", 0),
            link("Index.001", "Index", "Get", "Index", 0),
            link("Get", "Value", "Store", "Value", 0),
        ],
    );
    let AttrColumn::Float(values) = stored(&project) else {
        panic!("expected a float column")
    };
    assert_eq!(values, [0.0, 1.0, 2.0, 3.0]);
}

#[test]
fn get_item_with_a_list_index_gives_a_list() {
    // Items [7, 3, 9, 1] read at the indices [3, 0, 5] give [1, 7, 0]; 5 is out of range.
    let project = project(
        4,
        "INT",
        "NodeSocketInt",
        vec![
            index("Index"),
            index("Index.001"),
            index("Index.002"),
            to_list("Items", 4, "NodeSocketInt", SocketValue::Int(0)),
            to_list("Picks", 3, "NodeSocketInt", SocketValue::Int(0)),
            node(
                "Values",
                "GeometryNodeIndexSwitch",
                &[("data_type", text("INT"))],
                vec![
                    sock("Index", "NodeSocketInt", Some(SocketValue::Int(0))),
                    sock("Item_0", "NodeSocketInt", Some(SocketValue::Int(7))),
                    sock("Item_1", "NodeSocketInt", Some(SocketValue::Int(3))),
                    sock("Item_2", "NodeSocketInt", Some(SocketValue::Int(9))),
                    sock("Item_3", "NodeSocketInt", Some(SocketValue::Int(1))),
                ],
                vec![sock("Output", "NodeSocketInt", None)],
            ),
            node(
                "Picked",
                "GeometryNodeIndexSwitch",
                &[("data_type", text("INT"))],
                vec![
                    sock("Index", "NodeSocketInt", Some(SocketValue::Int(0))),
                    sock("Item_0", "NodeSocketInt", Some(SocketValue::Int(3))),
                    sock("Item_1", "NodeSocketInt", Some(SocketValue::Int(0))),
                    sock("Item_2", "NodeSocketInt", Some(SocketValue::Int(5))),
                ],
                vec![sock("Output", "NodeSocketInt", None)],
            ),
            get_item("Gather", "INT", "NodeSocketInt"),
            get_item("Get", "INT", "NodeSocketInt"),
        ],
        vec![
            link("Index", "Index", "Values", "Index", 0),
            link("Values", "Output", "Items", "Field_0", 0),
            link("Index.001", "Index", "Picked", "Index", 0),
            link("Picked", "Output", "Picks", "Field_0", 0),
            link("Items", "List_0", "Gather", "List", 0),
            link("Picks", "List_0", "Gather", "Index", 0),
            link("Gather", "Value", "Get", "List", 0),
            link("Index.002", "Index", "Get", "Index", 0),
            link("Get", "Value", "Store", "Value", 0),
        ],
    );
    let AttrColumn::Int(values) = stored(&project) else {
        panic!("expected an int column")
    };
    assert_eq!(values, [1, 7, 0, 0]);
}

#[test]
fn a_node_that_cannot_run_per_item_rejects_a_list() {
    let project = project(
        2,
        "FLOAT",
        "NodeSocketFloat",
        vec![
            to_list("Items", 2, "NodeSocketFloat", SocketValue::Float(1.0)),
            node(
                "Pick",
                "GeometryNodeSwitch",
                &[("input_type", text("FLOAT"))],
                vec![
                    sock("Switch", "NodeSocketBool", Some(SocketValue::Bool(true))),
                    sock("False", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                    sock("True", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                ],
                vec![sock("Output", "NodeSocketFloat", None)],
            ),
        ],
        vec![
            link("Items", "List_0", "Pick", "True", 0),
            link("Pick", "Output", "Store", "Value", 0),
        ],
    );
    let bundle = analyze_project(&project);
    let found: Vec<String> = bundle
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| format!("{}: {}", d.node, d.message))
        .collect();
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("Pick: a list linked into this node is unsupported")),
        "{found:?}"
    );
}

#[test]
fn value_to_string_formats_each_list_item() {
    // Index * 3 as text, ["0", "3", "6"], read back per point: [0, 3, 6, 0]; the last point
    // is past the end of the list and reads the empty string.
    let project = project(
        4,
        "INT",
        "NodeSocketInt",
        vec![
            index("Index"),
            index("Index.001"),
            to_list("Items", 3, "NodeSocketFloat", SocketValue::Float(0.0)),
            math("Scale", "MULTIPLY"),
            node(
                "Round",
                "FunctionNodeFloatToInt",
                &[("rounding_mode", text("ROUND"))],
                vec![sock(
                    "Float",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(0.0)),
                )],
                vec![sock("Integer", "NodeSocketInt", None)],
            ),
            node(
                "Text",
                "FunctionNodeValueToString",
                &[("data_type", text("INT"))],
                vec![
                    sock("Value", "NodeSocketInt", Some(SocketValue::Int(0))),
                    sock("Decimals", "NodeSocketInt", Some(SocketValue::Int(0))),
                    sock("Base", "NodeSocketInt", Some(SocketValue::Int(10))),
                    sock("Padding", "NodeSocketInt", Some(SocketValue::Int(0))),
                ],
                vec![sock("String", "NodeSocketString", None)],
            ),
            get_item("Get", "STRING", "NodeSocketString"),
            node(
                "Parse",
                "FunctionNodeStringToValue",
                &[("data_type", text("INT"))],
                vec![
                    sock("String", "NodeSocketString", Some(text(""))),
                    sock("Base", "NodeSocketInt", Some(SocketValue::Int(10))),
                ],
                vec![
                    sock("Value", "NodeSocketInt", None),
                    sock("Length", "NodeSocketInt", None),
                ],
            ),
        ],
        vec![
            link("Index", "Index", "Items", "Field_0", 0),
            link("Items", "List_0", "Scale", "Value", 0),
            link("Round", "Integer", "Text", "Value", 0),
            link("Scale", "Value", "Round", "Float", 0),
            link("Text", "String", "Get", "List", 0),
            link("Index.001", "Index", "Get", "Index", 0),
            link("Get", "Value", "Parse", "String", 0),
            link("Parse", "Value", "Store", "Value", 0),
        ],
    );
    let mut project = project;
    if let Some(tree) = project.geo_trees.get_mut("Main")
        && let Some(scale) = tree.nodes.iter_mut().find(|n| n.name == "Scale")
    {
        scale.inputs[1].default_value = Some(SocketValue::Float(3.0));
    }
    let AttrColumn::Int(values) = stored(&project) else {
        panic!("expected an int column")
    };
    assert_eq!(values, [0, 3, 6, 0]);
}
