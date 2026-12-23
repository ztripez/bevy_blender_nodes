//! Function nodes with list operands, which run once per list item.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{DynamicItemIr, GraphNodeIr, NodeSocketIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![list_math(), list_gather(), list_repeat(), list_text()]
}

fn index(name: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeInputIndex",
        &[],
        vec![],
        vec![sock("Index", "Int")],
    )
}

fn to_list(name: &str, count: i32, field: SocketValue) -> GraphNodeIr {
    let ty = if matches!(field, SocketValue::Int(_)) {
        "Int"
    } else {
        "Float"
    };
    node(
        name,
        "GeometryNodeFieldToList",
        &[],
        vec![
            value("Count", SocketValue::Int(count)),
            value("Field_0", field),
        ],
        vec![sock("List_0", ty)],
    )
}

fn get_item(name: &str, socket_type: &str, ty: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeListGetItem",
        &[("socket_type", socket_type)],
        vec![sock("List", ty), value("Index", SocketValue::Int(0))],
        vec![sock("Value", ty)],
    )
}

fn math(name: &str, op: &str) -> GraphNodeIr {
    node(
        name,
        "ShaderNodeMath",
        &[("operation", op)],
        vec![
            value("Value", SocketValue::Float(0.0)),
            value("Value_001", SocketValue::Float(0.0)),
        ],
        vec![sock("Value", "Float")],
    )
}

/// `([Index; 3] + random) - [1; 5]`, read back per point: the random value runs in the list
/// context, and the shorter list repeats from its start.
fn list_math() -> Case {
    case(
        "list_math",
        two_quads(vec![]),
        vec![
            index("Index"),
            index("IndexB"),
            to_list("Short", 3, SocketValue::Float(0.0)),
            to_list("Ones", 5, SocketValue::Float(1.0)),
            node(
                "Random",
                "FunctionNodeRandomValue",
                &[("data_type", "FLOAT")],
                vec![
                    value("Min", SocketValue::Float(0.0)),
                    value("Max", SocketValue::Float(1.0)),
                    value("ID", SocketValue::Int(0)),
                    value("Seed", SocketValue::Int(0)),
                ],
                vec![sock("Value", "Float")],
            ),
            math("Add", "ADD"),
            math("Sub", "SUBTRACT"),
            get_item("Get", "FLOAT", "Float"),
            store("picked", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("In.Geometry", "picked.Geometry"),
            ("Index.Index", "Short.Field_0"),
            ("Short.List_0", "Add.Value"),
            ("Random.Value", "Add.Value_001"),
            ("Add.Value", "Sub.Value"),
            ("Ones.List_0", "Sub.Value_001"),
            ("Sub.Value", "Get.List"),
            ("IndexB.Index", "Get.Index"),
            ("Get.Value", "picked.Value"),
            ("picked.Geometry", "Out.Geometry"),
        ],
    )
}

/// Get List Item with a list `Index` gathers `[Index * 2; 4]` at `[3 - Index; 3]`.
fn list_gather() -> Case {
    case(
        "list_gather",
        two_quads(vec![]),
        vec![
            index("Index"),
            index("IndexB"),
            index("IndexC"),
            node(
                "Double",
                "FunctionNodeIntegerMath",
                &[("operation", "MULTIPLY")],
                vec![
                    value("Value", SocketValue::Int(0)),
                    value("Value_001", SocketValue::Int(2)),
                ],
                vec![sock("Value", "Int")],
            ),
            node(
                "Reverse",
                "FunctionNodeIntegerMath",
                &[("operation", "SUBTRACT")],
                vec![
                    value("Value", SocketValue::Int(3)),
                    value("Value_001", SocketValue::Int(0)),
                ],
                vec![sock("Value", "Int")],
            ),
            to_list("Items", 4, SocketValue::Int(0)),
            to_list("Picks", 3, SocketValue::Int(0)),
            get_item("Gather", "INT", "Int"),
            get_item("Get", "INT", "Int"),
            store("gathered", "POINT", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "gathered.Geometry"),
            ("Index.Index", "Double.Value"),
            ("Double.Value", "Items.Field_0"),
            ("IndexB.Index", "Reverse.Value_001"),
            ("Reverse.Value", "Picks.Field_0"),
            ("Items.List_0", "Gather.List"),
            ("Picks.List_0", "Gather.Index"),
            ("Gather.Value", "Get.List"),
            ("IndexC.Index", "Get.Index"),
            ("Get.Value", "gathered.Value"),
            ("gathered.Geometry", "Out.Geometry"),
        ],
    )
}

fn item(identifier: &str, name: &str, ty: &str) -> NodeSocketIr {
    NodeSocketIr {
        name: name.to_string(),
        ..sock(identifier, ty)
    }
}

/// A list carried through two Repeat zone iterations that each add 1 to every item.
fn list_repeat() -> Case {
    let items = || {
        vec![
            item("Item_0", "Geometry", "Geometry"),
            item("Item_1", "Values", "Float"),
        ]
    };
    let mut inputs = vec![value("Iterations", SocketValue::Int(2))];
    inputs.extend(items());
    let mut outputs = vec![sock("Iteration", "Int")];
    outputs.extend(items());
    let mut start = node("Start", "GeometryNodeRepeatInput", &[], inputs, outputs);
    start.paired_output_node = Some("End".to_string());
    let mut end = node("End", "GeometryNodeRepeatOutput", &[], items(), items());
    end.dynamic_items = vec![
        DynamicItemIr {
            name: "Geometry".to_string(),
            identifier: "Item_0".to_string(),
            data_type: "GEOMETRY".to_string(),
        },
        DynamicItemIr {
            name: "Values".to_string(),
            identifier: "Item_1".to_string(),
            data_type: "FLOAT".to_string(),
        },
    ];
    let mut add = math("Add", "ADD");
    add.inputs[1].default_value = Some(SocketValue::Float(1.0));
    case(
        "list_repeat",
        two_quads(vec![]),
        vec![
            index("Index"),
            index("IndexB"),
            to_list("Values", 3, SocketValue::Float(0.0)),
            start,
            end,
            add,
            get_item("Get", "FLOAT", "Float"),
            store("picked", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("Index.Index", "Values.Field_0"),
            ("In.Geometry", "Start.Item_0"),
            ("Values.List_0", "Start.Item_1"),
            ("Start.Item_0", "End.Item_0"),
            ("Start.Item_1", "Add.Value"),
            ("Add.Value", "End.Item_1"),
            ("End.Item_0", "picked.Geometry"),
            ("End.Item_1", "Get.List"),
            ("IndexB.Index", "Get.Index"),
            ("Get.Value", "picked.Value"),
            ("picked.Geometry", "Out.Geometry"),
        ],
    )
}

/// `[Index * 3; 3]` as text, read back per point and parsed as an integer.
fn list_text() -> Case {
    case(
        "list_text",
        two_quads(vec![]),
        vec![
            index("Index"),
            index("IndexB"),
            to_list("Items", 3, SocketValue::Int(0)),
            node(
                "Triple",
                "FunctionNodeIntegerMath",
                &[("operation", "MULTIPLY")],
                vec![
                    value("Value", SocketValue::Int(0)),
                    value("Value_001", SocketValue::Int(3)),
                ],
                vec![sock("Value", "Int")],
            ),
            node(
                "Text",
                "FunctionNodeValueToString",
                &[("data_type", "INT")],
                vec![
                    value("Value", SocketValue::Int(0)),
                    value("Decimals", SocketValue::Int(0)),
                    value("Base", SocketValue::Int(10)),
                    value("Padding", SocketValue::Int(0)),
                ],
                vec![sock("String", "String")],
            ),
            get_item("Get", "STRING", "String"),
            node(
                "Parse",
                "FunctionNodeStringToValue",
                &[("data_type", "INT")],
                vec![
                    value("String", SocketValue::Str(String::new())),
                    value("Base", SocketValue::Int(10)),
                ],
                vec![sock("Value", "Int"), sock("Length", "Int")],
            ),
            store("parsed", "POINT", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "parsed.Geometry"),
            ("Index.Index", "Items.Field_0"),
            ("Items.List_0", "Triple.Value"),
            ("Triple.Value", "Text.Value"),
            ("Text.String", "Get.List"),
            ("IndexB.Index", "Get.Index"),
            ("Get.Value", "Parse.String"),
            ("Parse.Value", "parsed.Value"),
            ("parsed.Geometry", "Out.Geometry"),
        ],
    )
}
