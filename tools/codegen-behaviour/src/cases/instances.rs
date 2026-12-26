//! Instance and geometry component nodes.

use super::{Case, attribute, case, node, read, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{AttrDomainIr, AttributeValuesIr, GraphNodeIr, MeshIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        instance_fields(),
        split_instances(),
        split_curve_points(),
        components(),
        set_instance_position(),
        instance_pivots(),
        pick_instance_by_index(),
        instance_on_nested_points(),
        index_switch_out_of_range(),
        instance_on_curve_points(),
        material_index_on_instances(),
        join_attribute_on_two_domains(),
        realize_attribute_of_mesh_and_instance(),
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

fn cube(name: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeMeshCube",
        &[],
        vec![vector("Size", [0.25; 3])],
        vec![sock("Mesh", "Geometry")],
    )
}

fn place(name: &str, pick_instance: bool) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeInstanceOnPoints",
        &[],
        vec![
            sock("Points", "Geometry"),
            sock("Instance", "Geometry"),
            value("Pick Instance", SocketValue::Bool(pick_instance)),
            sock("Instance Index", "Int"),
        ],
        vec![sock("Instances", "Geometry")],
    )
}

fn realize() -> GraphNodeIr {
    node(
        "Realize",
        "GeometryNodeRealizeInstances",
        &[],
        vec![sock("Geometry", "Geometry")],
        vec![sock("Geometry", "Geometry")],
    )
}

/// Picks from a cube and the two quads by the unlinked `Instance Index`, which is the point
/// index, so the six points alternate between the two pieces.
fn pick_instance_by_index() -> Case {
    case(
        "pick_instance_by_index",
        two_quads(vec![]),
        vec![
            cube("Cube"),
            node(
                "Pieces",
                "GeometryNodeGeometryToInstance",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Instances", "Geometry")],
            ),
            place("Place", true),
            realize(),
        ],
        &[
            ("Cube.Mesh", "Pieces.Geometry"),
            ("In.Geometry", "Pieces.Geometry"),
            ("In.Geometry", "Place.Points"),
            ("Pieces.Instances", "Place.Instance"),
            ("Place.Instances", "Realize.Geometry"),
            ("Realize.Geometry", "Out.Geometry"),
        ],
    )
}

/// Cubes on the quads joined after the quads, then cubes again on every point: the points of
/// the nested cubes get instances too, and the quads' new instances follow the old ones.
fn instance_on_nested_points() -> Case {
    case(
        "instance_on_nested_points",
        two_quads(vec![]),
        vec![
            cube("Cube"),
            place("First", false),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
            place("Second", false),
            realize(),
        ],
        &[
            ("In.Geometry", "First.Points"),
            ("Cube.Mesh", "First.Instance"),
            ("In.Geometry", "Join.Geometry"),
            ("First.Instances", "Join.Geometry"),
            ("Join.Geometry", "Second.Points"),
            ("Cube.Mesh", "Second.Instance"),
            ("Second.Instances", "Realize.Geometry"),
            ("Realize.Geometry", "Out.Geometry"),
        ],
    )
}

/// An Index Switch whose index is past its two items outputs the type's default, 0.
fn index_switch_out_of_range() -> Case {
    case(
        "index_switch_out_of_range",
        two_quads(vec![]),
        vec![
            source("Index", "GeometryNodeInputIndex", "Index", "Int"),
            node(
                "Pick",
                "GeometryNodeIndexSwitch",
                &[("data_type", "INT")],
                vec![
                    sock("Index", "Int"),
                    value("Item_0", SocketValue::Int(7)),
                    value("Item_1", SocketValue::Int(9)),
                ],
                vec![sock("Output", "Int")],
            ),
            store("picked", "POINT", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "picked.Geometry"),
            ("Index.Index", "Pick.Index"),
            ("Pick.Output", "picked.Value"),
            ("picked.Geometry", "Out.Geometry"),
        ],
    )
}

/// Cubes on a curve line's two control points, joined after the quads: each component's points
/// get their own instances, the mesh's first.
fn instance_on_curve_points() -> Case {
    case(
        "instance_on_curve_points",
        two_quads(vec![]),
        vec![
            node(
                "Line",
                "GeometryNodeCurvePrimitiveLine",
                &[("mode", "POINTS")],
                vec![
                    vector("Start", [0.0, 0.0, 5.0]),
                    vector("End", [1.0, 0.0, 5.0]),
                ],
                vec![sock("Curve", "Geometry")],
            ),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
            cube("Cube"),
            place("Place", false),
            realize(),
        ],
        &[
            ("In.Geometry", "Join.Geometry"),
            ("Line.Curve", "Join.Geometry"),
            ("Join.Geometry", "Place.Points"),
            ("Cube.Mesh", "Place.Instance"),
            ("Place.Instances", "Realize.Geometry"),
            ("Realize.Geometry", "Out.Geometry"),
        ],
    )
}

/// Set Material Index after Instance on Points: each instanced cube takes its own face index,
/// as Blender's `foreach_real_geometry` evaluates the field on every real mesh.
fn material_index_on_instances() -> Case {
    case(
        "material_index_on_instances",
        two_quads(vec![]),
        vec![
            cube("Cube"),
            place("Place", false),
            source("Index", "GeometryNodeInputIndex", "Index", "Int"),
            node(
                "Material",
                "GeometryNodeSetMaterialIndex",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    value("Selection", SocketValue::Bool(true)),
                    sock("Material Index", "Int"),
                ],
                vec![sock("Geometry", "Geometry")],
            ),
            realize(),
        ],
        &[
            ("In.Geometry", "Place.Points"),
            ("Cube.Mesh", "Place.Instance"),
            ("Place.Instances", "Material.Geometry"),
            ("Index.Index", "Material.Material Index"),
            ("Material.Geometry", "Realize.Geometry"),
            ("Realize.Geometry", "Out.Geometry"),
        ],
    )
}

/// Two quads whose faces hold the integers 2 and 4 as `mix`.
fn face_mix() -> MeshIr {
    let values = AttributeValuesIr::Int(vec![2, 4]);
    two_quads(vec![attribute("mix", AttrDomainIr::Face, values)])
}

/// The input, which has `mix` on its faces, joined after a copy that stores it on the edges as
/// a number. The points then read it as `seen`.
fn join_attribute_on_two_domains() -> Case {
    let mut mix = read("mix", "FLOAT", "Float");
    mix.name = "Mix".to_string();
    case(
        "join_attribute_on_two_domains",
        face_mix(),
        vec![
            source("Index", "GeometryNodeInputIndex", "Index", "Int"),
            store("mix", "EDGE", "FLOAT", "Float"),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
            mix,
            store("seen", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("In.Geometry", "mix.Geometry"),
            ("Index.Index", "mix.Value"),
            ("mix.Geometry", "Join.Geometry"),
            ("In.Geometry", "Join.Geometry"),
            ("Join.Geometry", "seen.Geometry"),
            ("Mix.Attribute", "seen.Value"),
            ("seen.Geometry", "Out.Geometry"),
        ],
    )
}

/// The input on its own points, realized while the instances hold `mix` as a vector.
fn realize_attribute_of_mesh_and_instance() -> Case {
    case(
        "realize_attribute_of_mesh_and_instance",
        face_mix(),
        vec![
            node(
                "Place",
                "GeometryNodeInstanceOnPoints",
                &[],
                vec![sock("Points", "Geometry"), sock("Instance", "Geometry")],
                vec![sock("Instances", "Geometry")],
            ),
            source(
                "Position",
                "GeometryNodeInputPosition",
                "Position",
                "Vector",
            ),
            store("mix", "INSTANCE", "FLOAT_VECTOR", "Vector"),
            node(
                "Realize",
                "GeometryNodeRealizeInstances",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
        ],
        &[
            ("In.Geometry", "Place.Points"),
            ("In.Geometry", "Place.Instance"),
            ("Place.Instances", "mix.Geometry"),
            ("Position.Position", "mix.Value"),
            ("mix.Geometry", "Realize.Geometry"),
            ("Realize.Geometry", "Out.Geometry"),
        ],
    )
}
