//! Split Edges, Field at Index, Index of Nearest and For Each Element.

use super::{Case, attribute, case, node, read, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{AttrDomainIr as Domain, AttributeValuesIr as Values, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        split_edges(),
        field_at_index(),
        index_of_nearest(),
        for_each(),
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
