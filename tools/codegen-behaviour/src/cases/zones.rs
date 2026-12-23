//! Split Edges, Field at Index, Index of Nearest and For Each Element.

use super::{Case, attribute, case, node, read, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{AttrDomainIr as Domain, AttributeValuesIr as Values, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        split_edges(),
        field_at_index(),
        index_of_nearest(),
        for_each(),
        closure_anonymous_attributes(),
        closure_recursion(),
    ]
}

/// Splits only the edges whose `cut` attribute is set, here the shared one.
fn split_edges() -> Case {
    let mut cut = vec![false; 7];
    cut[5] = true;
    case(
        "split_edges",
        two_quads(vec![attribute("cut", Domain::Edge, Values::Bool(cut))]),
        vec![
            read("cut", "BOOLEAN", "Bool"),
            node(
                "Split",
                "GeometryNodeSplitEdges",
                &[],
                vec![sock("Mesh", "Geometry"), sock("Selection", "Bool")],
                vec![sock("Mesh", "Geometry")],
            ),
        ],
        &[
            ("In.Geometry", "Split.Mesh"),
            ("cut.Attribute", "Split.Selection"),
            ("Split.Mesh", "Out.Geometry"),
        ],
    )
}

fn at_index(name: &str, data_type: &str, ty: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    node(
        name,
        "GeometryNodeFieldAtIndex",
        &[("data_type", data_type), ("domain", "POINT")],
        vec![sock("Value", ty), sock("Index", "Int")],
        vec![sock("Value", ty)],
    )
}

/// Vector, integer and rotation values at another index, including an invalid index.
fn field_at_index() -> Case {
    let attributes = vec![
        attribute(
            "target",
            Domain::Point,
            Values::Int(vec![5, 4, 3, 2, -1, 99]),
        ),
        attribute("weight", Domain::Point, Values::Int((10..16).collect())),
    ];
    case(
        "field_at_index",
        two_quads(attributes),
        vec![
            read("target", "INT", "Int"),
            read("weight", "INT", "Int"),
            node(
                "Position",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            node(
                "Turn",
                "FunctionNodeEulerToRotation",
                &[],
                vec![sock("Euler", "Vector")],
                vec![sock("Rotation", "Rotation")],
            ),
            at_index("Moved", "FLOAT_VECTOR", "Vector"),
            at_index("Weight", "INT", "Int"),
            at_index("Turned", "QUATERNION", "Rotation"),
            store("moved", "POINT", "FLOAT_VECTOR", "Vector"),
            store("picked", "POINT", "INT", "Int"),
            store("turned", "POINT", "QUATERNION", "Rotation"),
        ],
        &[
            ("Position.Position", "Moved.Value"),
            ("target.Attribute", "Moved.Index"),
            ("weight.Attribute", "Weight.Value"),
            ("target.Attribute", "Weight.Index"),
            ("Position.Position", "Turn.Euler"),
            ("Turn.Rotation", "Turned.Value"),
            ("target.Attribute", "Turned.Index"),
            ("In.Geometry", "moved.Geometry"),
            ("Moved.Value", "moved.Value"),
            ("moved.Geometry", "picked.Geometry"),
            ("Weight.Value", "picked.Value"),
            ("picked.Geometry", "turned.Geometry"),
            ("Turned.Value", "turned.Value"),
            ("turned.Geometry", "Out.Geometry"),
        ],
    )
}

/// Nearest other point inside each group; point 5 is alone in its group.
fn index_of_nearest() -> Case {
    let nearest = |name: &str| {
        node(
            name,
            "GeometryNodeIndexOfNearest",
            &[],
            vec![sock("Position", "Vector"), sock("Group ID", "Int")],
            vec![sock("Index", "Int"), sock("Has Neighbor", "Bool")],
        )
    };
    case(
        "index_of_nearest",
        two_quads(vec![attribute(
            "group",
            Domain::Point,
            Values::Int(vec![0, 0, 0, 1, 1, 2]),
        )]),
        vec![
            read("group", "INT", "Int"),
            nearest("Nearest"),
            store("near", "POINT", "INT", "Int"),
            store("has", "POINT", "BOOLEAN", "Bool"),
        ],
        &[
            ("group.Attribute", "Nearest.Group ID"),
            ("In.Geometry", "near.Geometry"),
            ("Nearest.Index", "near.Value"),
            ("near.Geometry", "has.Geometry"),
            ("Nearest.Has Neighbor", "has.Value"),
            ("has.Geometry", "Out.Geometry"),
        ],
    )
}

/// Each selected face yields a copy of itself and writes values back to the source faces.
fn for_each() -> Case {
    let mut zone_in = node(
        "Each",
        "GeometryNodeForeachGeometryElementInput",
        &[],
        vec![
            sock("Geometry", "Geometry"),
            value("Selection", SocketValue::Bool(true)),
            sock("Input_1", "Int"),
        ],
        vec![
            sock("Index", "Int"),
            sock("Element", "Geometry"),
            sock("Input_1", "Int"),
        ],
    );
    zone_in.paired_output_node = Some("Done".to_string());
    let done = node(
        "Done",
        "GeometryNodeForeachGeometryElementOutput",
        &[("domain", "FACE"), ("generation_domains", "POINT,POINT")],
        vec![
            sock("Main_0", "Int"),
            sock("Generation_0", "Geometry"),
            sock("Generation_1", "Int"),
        ],
        vec![
            sock("Geometry", "Geometry"),
            sock("Main_0", "Int"),
            sock("Generation_0", "Geometry"),
            sock("Generation_1", "Int"),
        ],
    );
    case(
        "for_each",
        two_quads(vec![attribute("id", Domain::Face, Values::Int(vec![7, 9]))]),
        vec![
            read("id", "INT", "Int"),
            zone_in,
            done,
            store("main", "FACE", "INT", "Int"),
            store("piece", "POINT", "INT", "Int"),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
        ],
        &[
            ("In.Geometry", "Each.Geometry"),
            ("id.Attribute", "Each.Input_1"),
            ("Each.Input_1", "Done.Main_0"),
            ("Each.Element", "Done.Generation_0"),
            ("Each.Index", "Done.Generation_1"),
            ("Done.Geometry", "main.Geometry"),
            ("Done.Main_0", "main.Value"),
            ("Done.Generation_0", "piece.Geometry"),
            ("Done.Generation_1", "piece.Value"),
            ("main.Geometry", "Join.Geometry"),
            ("piece.Geometry", "Join.Geometry"),
            ("Join.Geometry", "Out.Geometry"),
        ],
    )
}

/// Closure item socket: identifier `Item_<index>`, display name `name`.
fn item(index: usize, name: &str, ty: &str) -> bevy_blender_nodes_ir::NodeSocketIr {
    bevy_blender_nodes_ir::NodeSocketIr {
        identifier: format!("Item_{index}"),
        ..sock(name, ty)
    }
}

/// A closure whose body offsets by a value captured outside it and captures the moved
/// positions, read after the evaluation: both anonymous attributes must reach the right
/// geometry.
fn closure_anonymous_attributes() -> Case {
    let capture = |name: &str| {
        let mut n = node(
            name,
            "GeometryNodeCaptureAttribute",
            &[("domain", "POINT")],
            vec![sock("Geometry", "Geometry"), item(0, "Value", "Vector")],
            vec![sock("Geometry", "Geometry"), item(0, "Value", "Vector")],
        );
        n.dynamic_items = vec![bevy_blender_nodes_ir::DynamicItemIr {
            identifier: "Item_0".to_string(),
            name: "Value".to_string(),
            data_type: "FLOAT_VECTOR".to_string(),
        }];
        n
    };
    let mut lift = capture("Lift");
    lift.inputs[1].default_value = Some(SocketValue::Vec3([0.0, 0.0, 1.0]));
    let mut body_in = node(
        "BodyIn",
        "NodeClosureInput",
        &[],
        vec![],
        vec![item(0, "Geometry", "Geometry")],
    );
    body_in.paired_output_node = Some("BodyOut".to_string());
    let set_position = |name: &str| {
        node(
            name,
            "GeometryNodeSetPosition",
            &[],
            vec![sock("Geometry", "Geometry"), sock("Offset", "Vector")],
            vec![sock("Geometry", "Geometry")],
        )
    };
    let mut raise = set_position("Raise");
    raise.inputs[1].default_value = Some(SocketValue::Vec3([0.0, 0.0, 1.0]));
    case(
        "closure_anonymous_attributes",
        two_quads(vec![]),
        vec![
            lift,
            body_in,
            set_position("Move"),
            node(
                "Position",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            capture("Before"),
            node(
                "BodyOut",
                "NodeClosureOutput",
                &[],
                vec![item(0, "Geometry", "Geometry"), item(1, "Moved", "Vector")],
                vec![sock("Closure", "Closure")],
            ),
            node(
                "Eval",
                "NodeEvaluateClosure",
                &[],
                vec![sock("Closure", "Closure"), item(0, "Geometry", "Geometry")],
                vec![item(0, "Geometry", "Geometry"), item(1, "Moved", "Vector")],
            ),
            raise,
            store("moved", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("In.Geometry", "Lift.Geometry"),
            ("BodyIn.Item_0", "Move.Geometry"),
            ("Lift.Item_0", "Move.Offset"),
            ("Move.Geometry", "Before.Geometry"),
            ("Position.Position", "Before.Item_0"),
            ("Before.Geometry", "BodyOut.Item_0"),
            ("Before.Item_0", "BodyOut.Item_1"),
            ("BodyOut.Closure", "Eval.Closure"),
            ("Lift.Geometry", "Eval.Item_0"),
            ("Eval.Item_0", "Raise.Geometry"),
            ("Raise.Geometry", "moved.Geometry"),
            ("Eval.Item_1", "moved.Value"),
            ("moved.Geometry", "Out.Geometry"),
        ],
    )
}

/// A closure that evaluates itself and then moves the result up by 0.02, like Blender's
/// `closure/recursive_closure` test: the recursion stops at Blender's stack limit.
fn closure_recursion() -> Case {
    let mut body_in = node(
        "BodyIn",
        "NodeClosureInput",
        &[],
        vec![],
        vec![item(0, "Self", "Closure"), item(1, "Geometry", "Geometry")],
    );
    body_in.paired_output_node = Some("BodyOut".to_string());
    let evaluate = |name: &str| {
        node(
            name,
            "NodeEvaluateClosure",
            &[],
            vec![
                sock("Closure", "Closure"),
                item(0, "Geometry", "Geometry"),
                item(1, "Self", "Closure"),
            ],
            vec![item(0, "Geometry", "Geometry")],
        )
    };
    case(
        "closure_recursion",
        two_quads(vec![]),
        vec![
            body_in,
            evaluate("Inner"),
            node(
                "Lift",
                "GeometryNodeTransform",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    value("Translation", SocketValue::Vec3([0.0, 0.0, 0.02])),
                    value("Rotation", SocketValue::Vec3([0.0, 0.0, 0.0])),
                    value("Scale", SocketValue::Vec3([1.0, 1.0, 1.0])),
                ],
                vec![sock("Geometry", "Geometry")],
            ),
            node(
                "BodyOut",
                "NodeClosureOutput",
                &[],
                vec![item(0, "Geometry", "Geometry")],
                vec![sock("Closure", "Closure")],
            ),
            evaluate("Outer"),
        ],
        &[
            ("BodyIn.Item_0", "Inner.Closure"),
            ("BodyIn.Item_1", "Inner.Item_0"),
            ("BodyIn.Item_0", "Inner.Item_1"),
            ("Inner.Item_0", "Lift.Geometry"),
            ("Lift.Geometry", "BodyOut.Item_0"),
            ("BodyOut.Closure", "Outer.Closure"),
            ("In.Geometry", "Outer.Item_0"),
            ("BodyOut.Closure", "Outer.Item_1"),
            ("Outer.Item_0", "Out.Geometry"),
        ],
    )
}
