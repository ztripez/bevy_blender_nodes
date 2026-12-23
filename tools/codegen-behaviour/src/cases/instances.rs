//! Instance and geometry component nodes.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        instance_fields(),
        split_instances(),
        split_curve_points(),
        components(),
        set_instance_position(),
        instance_pivots(),
    ]
}

fn vector(ident: &str, v: [f32; 3]) -> bevy_blender_nodes_ir::NodeSocketIr {
    value(ident, SocketValue::Vec3(v))
}

/// A node without inputs whose only output is `output`.
fn source(name: &str, kind: &str, output: &str, ty: &str) -> GraphNodeIr {
    node(name, kind, &[], vec![], vec![sock(output, ty)])
}

/// Cubes placed on the input points, moved, then read back on the instance domain.
fn instance_fields() -> Case {
    case(
        "instance_fields",
        two_quads(vec![]),
        vec![
            node(
                "Cube",
                "GeometryNodeMeshCube",
                &[],
                vec![vector("Size", [1.; 3])],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "Place",
                "GeometryNodeInstanceOnPoints",
                &[],
                vec![sock("Points", "Geometry"), sock("Instance", "Geometry")],
                vec![sock("Instances", "Geometry")],
            ),
            node(
                "Combine",
                "FunctionNodeCombineTransform",
                &[],
                vec![
                    vector("Translation", [1., 2., 3.]),
                    vector("Rotation", [0.; 3]),
                    vector("Scale", [2.; 3]),
                ],
                vec![sock("Transform", "Matrix")],
            ),
            node(
                "Move",
                "GeometryNodeSetInstanceTransform",
                &[],
                vec![sock("Instances", "Geometry"), sock("Transform", "Matrix")],
                vec![sock("Instances", "Geometry")],
            ),
            source(
                "Current",
                "GeometryNodeInstanceTransform",
                "Transform",
                "Matrix",
            ),
            node(
                "Separate",
                "FunctionNodeSeparateTransform",
                &[],
                vec![sock("Transform", "Matrix")],
                vec![
                    sock("Translation", "Vector"),
                    sock("Rotation", "Rotation"),
                    sock("Scale", "Vector"),
                ],
            ),
            node(
                "Bounds",
                "GeometryNodeInputInstanceBounds",
                &[],
                vec![value("Use Radius", SocketValue::Bool(true))],
                vec![sock("Min", "Vector"), sock("Max", "Vector")],
            ),
            source(
                "Reference",
                "GeometryNodeInputInstanceReference",
                "Reference Index",
                "Int",
            ),
            store("moved", "INSTANCE", "FLOAT_VECTOR", "Vector"),
            store("top", "INSTANCE", "FLOAT_VECTOR", "Vector"),
            store("reference", "INSTANCE", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "Place.Points"),
            ("Cube.Mesh", "Place.Instance"),
            ("Place.Instances", "Move.Instances"),
            ("Combine.Transform", "Move.Transform"),
            ("Move.Instances", "moved.Geometry"),
            ("Current.Transform", "Separate.Transform"),
            ("Separate.Translation", "moved.Value"),
            ("moved.Geometry", "top.Geometry"),
            ("Bounds.Max", "top.Value"),
            ("top.Geometry", "reference.Geometry"),
            ("Reference.Reference Index", "reference.Value"),
            ("reference.Geometry", "Out.Geometry"),
        ],
    )
}

/// One instance per face, carrying its group ID.
fn split_instances() -> Case {
    case(
        "split_instances",
        two_quads(vec![]),
        vec![
            node(
                "Split",
                "GeometryNodeSplitToInstances",
                &[("domain", "FACE")],
                vec![sock("Geometry", "Geometry"), sock("Group ID", "Int")],
                vec![sock("Instances", "Geometry"), sock("Group ID", "Int")],
            ),
            source("Index", "GeometryNodeInputIndex", "Index", "Int"),
            store("group", "INSTANCE", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "Split.Geometry"),
            ("Index.Index", "Split.Group ID"),
            ("Split.Instances", "group.Geometry"),
            ("Split.Group ID", "group.Value"),
            ("group.Geometry", "Out.Geometry"),
        ],
    )
}

/// A curve split by points keeps the points of each group.
fn split_curve_points() -> Case {
    case(
        "split_curve_points",
        two_quads(vec![]),
        vec![
            node(
                "Line",
                "GeometryNodeCurvePrimitiveLine",
                &[("mode", "POINTS")],
                vec![vector("Start", [0.; 3]), vector("End", [1., 0., 0.])],
                vec![sock("Curve", "Geometry")],
            ),
            node(
                "Split",
                "GeometryNodeSplitToInstances",
                &[("domain", "POINT")],
                vec![sock("Geometry", "Geometry"), sock("Group ID", "Int")],
                vec![sock("Instances", "Geometry"), sock("Group ID", "Int")],
            ),
            source("Index", "GeometryNodeInputIndex", "Index", "Int"),
        ],
        &[
            ("Line.Curve", "Split.Geometry"),
            ("Index.Index", "Split.Group ID"),
            ("Split.Instances", "Out.Geometry"),
        ],
    )
}

/// The mesh component passed through Bake and Set Geometry Name, with flags stored on it.
fn components() -> Case {
    case(
        "components",
        two_quads(vec![]),
        vec![
            node(
                "Get",
                "GeometryNodeGetGeometryComponent",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    value("Type", SocketValue::Str("MESH".into())),
                    value("Remove", SocketValue::Bool(true)),
                ],
                vec![
                    sock("Geometry", "Geometry"),
                    sock("Component", "Geometry"),
                    sock("Exists", "Bool"),
                ],
            ),
            node(
                "Bake",
                "GeometryNodeBake",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
            node(
                "Name",
                "GeometryNodeSetGeometryName",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    value("Name", SocketValue::Str("part".into())),
                ],
                vec![sock("Geometry", "Geometry")],
            ),
            source("Viewport", "GeometryNodeIsViewport", "Is Viewport", "Bool"),
            store("exists", "POINT", "BOOLEAN", "Bool"),
            store("viewport", "POINT", "BOOLEAN", "Bool"),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
        ],
        &[
            ("In.Geometry", "Get.Geometry"),
            ("Get.Component", "Bake.Geometry"),
            ("Bake.Geometry", "Name.Geometry"),
            ("Name.Geometry", "exists.Geometry"),
            ("Get.Exists", "exists.Value"),
            ("exists.Geometry", "viewport.Geometry"),
            ("Viewport.Is Viewport", "viewport.Value"),
            // The remainder is empty, so joining it adds nothing.
            ("viewport.Geometry", "Join.Geometry"),
            ("Get.Geometry", "Join.Geometry"),
            ("Join.Geometry", "Out.Geometry"),
        ],
    )
}

/// Cubes on a 3 x 3 grid lifted by Set Position, then instance 0 alone moved to (5, 0, 0).
fn set_instance_position() -> Case {
    let set_position = |name: &str, offset: [f32; 3]| {
        node(
            name,
            "GeometryNodeSetPosition",
            &[],
            vec![
                sock("Geometry", "Geometry"),
                sock("Selection", "Bool"),
                sock("Position", "Vector"),
                vector("Offset", offset),
            ],
            vec![sock("Geometry", "Geometry")],
        )
    };
    let mut target = node(
        "Target",
        "FunctionNodeInputVector",
        &[],
        vec![],
        vec![sock("Vector", "Vector")],
    );
    target
        .properties
        .insert("vector".to_string(), SocketValue::Vec3([5., 0., 0.]));
    case(
        "set_instance_position",
        two_quads(vec![]),
        vec![
            node(
                "Grid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    value("Size X", SocketValue::Float(2.0)),
                    value("Size Y", SocketValue::Float(2.0)),
                    value("Vertices X", SocketValue::Int(3)),
                    value("Vertices Y", SocketValue::Int(3)),
                ],
                vec![sock("Mesh", "Geometry"), sock("UV Map", "Vector")],
            ),
            node(
                "Cube",
                "GeometryNodeMeshCube",
                &[],
                vec![vector("Size", [0.5; 3])],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "Place",
                "GeometryNodeInstanceOnPoints",
                &[],
                vec![sock("Points", "Geometry"), sock("Instance", "Geometry")],
                vec![sock("Instances", "Geometry")],
            ),
            set_position("Lift", [0., 0., 1.]),
            source("Index", "GeometryNodeInputIndex", "Index", "Int"),
            node(
                "First",
                "FunctionNodeCompare",
                &[("data_type", "INT"), ("operation", "EQUAL")],
                vec![sock("A", "Int"), value("B", SocketValue::Int(0))],
                vec![sock("Result", "Bool")],
            ),
            target,
            set_position("Reset", [0.; 3]),
        ],
        &[
            ("Grid.Mesh", "Place.Points"),
            ("Cube.Mesh", "Place.Instance"),
            ("Place.Instances", "Lift.Geometry"),
            ("Lift.Geometry", "Reset.Geometry"),
            ("Index.Index", "First.A"),
            ("First.Result", "Reset.Selection"),
            ("Target.Vector", "Reset.Position"),
            ("Reset.Geometry", "Out.Geometry"),
        ],
    )
}

/// Rotate and Scale Instances about pivots, in local and in global space.
fn instance_pivots() -> Case {
    let quarter = std::f32::consts::FRAC_PI_2;
    let edit =
        |name: &str, kind: &str, amount: (&str, [f32; 3]), origin: (&str, [f32; 3]), local| {
            node(
                name,
                kind,
                &[],
                vec![
                    sock("Instances", "Geometry"),
                    vector(amount.0, amount.1),
                    vector(origin.0, origin.1),
                    value("Local Space", SocketValue::Bool(local)),
                ],
                vec![sock("Instances", "Geometry")],
            )
        };
    case(
        "instance_pivots",
        two_quads(vec![]),
        vec![
            node(
                "Cube",
                "GeometryNodeMeshCube",
                &[],
                vec![vector("Size", [1.; 3])],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "Place",
                "GeometryNodeInstanceOnPoints",
                &[],
                vec![
                    sock("Points", "Geometry"),
                    sock("Instance", "Geometry"),
                    vector("Rotation", [0.3, 0.2, 0.1]),
                    vector("Scale", [1.0, 1.5, 0.5]),
                ],
                vec![sock("Instances", "Geometry")],
            ),
            edit(
                "LocalScale",
                "GeometryNodeScaleInstances",
                ("Scale", [2.0, 1.0, 0.5]),
                ("Center", [1.0, 0.0, 0.0]),
                true,
            ),
            edit(
                "LocalTurn",
                "GeometryNodeRotateInstances",
                ("Rotation", [0.4, 0.0, quarter]),
                ("Pivot Point", [0.0, 1.0, 0.0]),
                true,
            ),
            edit(
                "GlobalTurn",
                "GeometryNodeRotateInstances",
                ("Rotation", [0.0, 0.0, quarter]),
                ("Pivot Point", [1.0, 0.0, 0.0]),
                false,
            ),
            edit(
                "GlobalScale",
                "GeometryNodeScaleInstances",
                ("Scale", [2.0, 2.0, 2.0]),
                ("Center", [0.0, 0.0, 1.0]),
                false,
            ),
        ],
        &[
            ("In.Geometry", "Place.Points"),
            ("Cube.Mesh", "Place.Instance"),
            ("Place.Instances", "LocalScale.Instances"),
            ("LocalScale.Instances", "LocalTurn.Instances"),
            ("LocalTurn.Instances", "GlobalTurn.Instances"),
            ("GlobalTurn.Instances", "GlobalScale.Instances"),
            ("GlobalScale.Instances", "Out.Geometry"),
        ],
    )
}
