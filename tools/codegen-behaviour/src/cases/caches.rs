//! Cached mesh queries evaluated on geometry that changes between evaluations.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{DynamicItemIr, GraphNodeIr, NodeSocketIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![repeat_uv_unwrap(), unrolled_uv_unwrap()]
}

fn grid() -> GraphNodeIr {
    node(
        "Grid",
        "GeometryNodeMeshGrid",
        &[],
        vec![
            value("Size X", SocketValue::Float(2.0)),
            value("Size Y", SocketValue::Float(2.0)),
            value("Vertices X", SocketValue::Int(4)),
            value("Vertices Y", SocketValue::Int(3)),
        ],
        vec![sock("Mesh", "Geometry"), sock("UV Map", "Vector")],
    )
}

/// Position scaled by `(1, 1.5, 1)`, wired into `<name>.Position`.
fn stretch(name: &str) -> Vec<GraphNodeIr> {
    vec![
        node(
            &format!("{name}Pos"),
            "GeometryNodeInputPosition",
            &[],
            vec![],
            vec![sock("Position", "Vector")],
        ),
        node(
            &format!("{name}Scale"),
            "ShaderNodeVectorMath",
            &[("operation", "MULTIPLY")],
            vec![
                sock("Vector", "Vector"),
                value("Vector_001", SocketValue::Vec3([1.0, 1.5, 1.0])),
            ],
            vec![sock("Vector", "Vector")],
        ),
        node(
            name,
            "GeometryNodeSetPosition",
            &[],
            vec![sock("Geometry", "Geometry"), sock("Position", "Vector")],
            vec![sock("Geometry", "Geometry")],
        ),
    ]
}

fn stretch_links(name: &str) -> [(String, String); 2] {
    [
        (format!("{name}Pos.Position"), format!("{name}Scale.Vector")),
        (format!("{name}Scale.Vector"), format!("{name}.Position")),
    ]
}

fn unwrap() -> GraphNodeIr {
    node(
        "Unwrap",
        "GeometryNodeUVUnwrap",
        &[],
        vec![
            value("Selection", SocketValue::Bool(true)),
            value("Seam", SocketValue::Bool(false)),
            value("Margin", SocketValue::Float(0.05)),
        ],
        vec![sock("UV", "Vector")],
    )
}

fn geometry_item(identifier: &str) -> NodeSocketIr {
    NodeSocketIr {
        name: "Geometry".to_string(),
        ..sock(identifier, "Geometry")
    }
}

fn wired(nodes: Vec<GraphNodeIr>, name: &str, wires: &[(String, String)]) -> Case {
    let wires: Vec<(&str, &str)> = wires
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    case(name, two_quads(vec![]), nodes, &wires)
}

/// Three iterations each stretch the grid and store its UV unwrap. Every iteration moves the
/// positions, so each unwrap must see that iteration's mesh.
fn repeat_uv_unwrap() -> Case {
    let mut start = node(
        "Start",
        "GeometryNodeRepeatInput",
        &[],
        vec![
            value("Iterations", SocketValue::Int(3)),
            geometry_item("Item_0"),
        ],
        vec![sock("Iteration", "Int"), geometry_item("Item_0")],
    );
    start.paired_output_node = Some("End".to_string());
    let mut end = node(
        "End",
        "GeometryNodeRepeatOutput",
        &[],
        vec![geometry_item("Item_0")],
        vec![geometry_item("Item_0")],
    );
    end.dynamic_items = vec![DynamicItemIr {
        name: "Geometry".to_string(),
        identifier: "Item_0".to_string(),
        data_type: "GEOMETRY".to_string(),
    }];
    let mut nodes = vec![
        grid(),
        start,
        end,
        unwrap(),
        store("uv", "CORNER", "FLOAT_VECTOR", "Vector"),
    ];
    nodes.extend(stretch("Stretch"));
    let mut wires: Vec<(String, String)> = [
        ("Grid.Mesh", "Start.Item_0"),
        ("Start.Item_0", "Stretch.Geometry"),
        ("Stretch.Geometry", "uv.Geometry"),
        ("Unwrap.UV", "uv.Value"),
        ("uv.Geometry", "End.Item_0"),
        ("End.Item_0", "Out.Geometry"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .to_vec();
    wires.extend(stretch_links("Stretch"));
    wired(nodes, "repeat_uv_unwrap", &wires)
}

/// The same three stretches without a zone, then one unwrap: what the repeat zone must give.
fn unrolled_uv_unwrap() -> Case {
    let mut nodes = vec![
        grid(),
        unwrap(),
        store("uv", "CORNER", "FLOAT_VECTOR", "Vector"),
    ];
    let mut wires = vec![("Grid.Mesh".to_string(), "S0.Geometry".to_string())];
    for k in 0..3 {
        let name = format!("S{k}");
        nodes.extend(stretch(&name));
        wires.extend(stretch_links(&name));
        let next = if k == 2 {
            "uv".to_string()
        } else {
            format!("S{}", k + 1)
        };
        wires.push((format!("{name}.Geometry"), format!("{next}.Geometry")));
    }
    wires.push(("Unwrap.UV".to_string(), "uv.Value".to_string()));
    wires.push(("uv.Geometry".to_string(), "Out.Geometry".to_string()));
    wired(nodes, "unrolled_uv_unwrap", &wires)
}
