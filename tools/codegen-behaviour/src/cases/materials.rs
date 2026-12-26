//! Material slots: each mesh has a slot list of its own, and its faces store slot numbers.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{
    AlphaModeIr, GraphNodeIr, MaterialIr, MeshIr, NodeSocketIr, SocketValue,
};

pub(super) fn all() -> Vec<Case> {
    vec![
        material_nodes(),
        material_join(),
        material_of_a_curve(),
        material_index_in_part(),
        material_index_on_instances(),
    ]
}

/// The materials of every fixture here. The first entry stands for an empty slot.
const MATERIALS: [&str; 4] = ["", "Zinc", "Amber", "Moss"];

fn with_materials(mut base: Case) -> Case {
    base.project.materials = MATERIALS.map(material).to_vec();
    base
}

fn material(name: &str) -> MaterialIr {
    MaterialIr {
        name: name.to_string(),
        double_sided: false,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: vec![],
        raw_blender_tree: None,
        openpbr: None,
        expressions: None,
    }
}

/// Two quads with the slots Moss and Zinc. The first one shows Zinc.
fn painted() -> MeshIr {
    MeshIr {
        material_slots: Some(vec![3, 1]),
        face_materials: vec![1, 0],
        ..two_quads(vec![])
    }
}

fn choice(socket: &str, material: &str) -> NodeSocketIr {
    NodeSocketIr {
        default_value: Some(SocketValue::Str(material.to_string())),
        ..sock(socket, "Material")
    }
}

/// Set Material, on the faces for which `Selection` is true.
fn set_material(name: &str, material: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeSetMaterial",
        &[],
        vec![
            sock("Geometry", "Geometry"),
            value("Selection", SocketValue::Bool(true)),
            choice("Material", material),
        ],
        vec![sock("Geometry", "Geometry")],
    )
}

fn material_index() -> GraphNodeIr {
    node(
        "Slot",
        "GeometryNodeInputMaterialIndex",
        &[],
        vec![],
        vec![sock("Material Index", "Int")],
    )
}

fn selection_of(material: &str) -> GraphNodeIr {
    node(
        "Shows",
        "GeometryNodeMaterialSelection",
        &[],
        vec![choice("Material", material)],
        vec![sock("Selection", "Bool")],
    )
}

fn join() -> GraphNodeIr {
    node(
        "Join",
        "GeometryNodeJoinGeometry",
        &[],
        vec![sock("Geometry", "Geometry")],
        vec![sock("Geometry", "Geometry")],
    )
}

fn cube() -> GraphNodeIr {
    let count = |axis: &str| value(axis, SocketValue::Int(2));
    node(
        "Cube",
        "GeometryNodeMeshCube",
        &[],
        vec![
            value("Size", SocketValue::Vec3([0.5; 3])),
            count("Vertices X"),
            count("Vertices Y"),
            count("Vertices Z"),
        ],
        vec![sock("Mesh", "Geometry")],
    )
}

/// Set Material gives Amber a new slot and puts the Zinc face there. Replace Material then
/// changes the Moss slot to Zinc, which the other face shows.
fn material_nodes() -> Case {
    let replace = node(
        "Replace",
        "GeometryNodeReplaceMaterial",
        &[],
        vec![
            sock("Geometry", "Geometry"),
            choice("Old", "Moss"),
            choice("New", "Zinc"),
        ],
        vec![sock("Geometry", "Geometry")],
    );
    with_materials(case(
        "material_nodes",
        painted(),
        vec![
            selection_of("Zinc"),
            material_index(),
            set_material("Set", "Amber"),
            replace,
            store("slot", "FACE", "INT", "Int"),
            store("shows_zinc", "FACE", "BOOLEAN", "Bool"),
        ],
        &[
            ("In.Geometry", "Set.Geometry"),
            ("Shows.Selection", "Set.Selection"),
            ("Set.Geometry", "Replace.Geometry"),
            ("Replace.Geometry", "slot.Geometry"),
            ("Slot.Material Index", "slot.Value"),
            ("slot.Geometry", "shows_zinc.Geometry"),
            ("Shows.Selection", "shows_zinc.Value"),
            ("shows_zinc.Geometry", "Out.Geometry"),
        ],
    ))
}

/// A cube, which has an empty slot, joined before the two quads.
fn material_join() -> Case {
    with_materials(case(
        "material_join",
        painted(),
        vec![
            cube(),
            join(),
            material_index(),
            store("slot", "FACE", "INT", "Int"),
        ],
        &[
            ("Cube.Mesh", "Join.Geometry"),
            ("In.Geometry", "Join.Geometry"),
            ("Join.Geometry", "slot.Geometry"),
            ("Slot.Material Index", "slot.Value"),
            ("slot.Geometry", "Out.Geometry"),
        ],
    ))
}

/// The named attribute `material_index` is stored on the face that shows Moss and kept on the
/// other one.
fn material_index_in_part() -> Case {
    let mut stored = store("material_index", "FACE", "INT", "Int");
    stored.inputs[2] = value("Value", SocketValue::Int(4));
    stored.inputs.push(sock("Selection", "Bool"));
    with_materials(case(
        "material_index_in_part",
        painted(),
        vec![selection_of("Moss"), stored],
        &[
            ("In.Geometry", "material_index.Geometry"),
            ("Shows.Selection", "material_index.Selection"),
            ("material_index.Geometry", "Out.Geometry"),
        ],
    ))
}

/// The material that Set Material gives a curve is on the mesh of Curve to Mesh.
fn material_of_a_curve() -> Case {
    let line = node(
        "Line",
        "GeometryNodeCurvePrimitiveLine",
        &[("mode", "POINTS")],
        vec![
            value("Start", SocketValue::Vec3([0.; 3])),
            value("End", SocketValue::Vec3([0., 0., 1.])),
        ],
        vec![sock("Curve", "Geometry")],
    );
    let circle = node(
        "Circle",
        "GeometryNodeCurvePrimitiveCircle",
        &[("mode", "RADIUS")],
        vec![
            value("Resolution", SocketValue::Int(4)),
            value("Radius", SocketValue::Float(1.)),
        ],
        vec![sock("Curve", "Geometry")],
    );
    let sweep = node(
        "Sweep",
        "GeometryNodeCurveToMesh",
        &[],
        vec![
            sock("Curve", "Geometry"),
            sock("Profile Curve", "Geometry"),
            value("Scale", SocketValue::Float(1.)),
            value("Fill Caps", SocketValue::Bool(false)),
        ],
        vec![sock("Mesh", "Geometry")],
    );
    with_materials(case(
        "material_of_a_curve",
        painted(),
        vec![line, circle, set_material("Set", "Amber"), sweep],
        &[
            ("Line.Curve", "Set.Geometry"),
            ("Set.Geometry", "Sweep.Curve"),
            ("Circle.Curve", "Sweep.Profile Curve"),
            ("Sweep.Mesh", "Out.Geometry"),
        ],
    ))
}

/// Set Material Index after Instance on Points: each instanced cube takes its own face index,
/// as Blender's `foreach_real_geometry` evaluates the field on every real mesh. A cube has one
/// slot, so that the numbers past it are gone after Realize Instances.
fn material_index_on_instances() -> Case {
    let place = node(
        "Place",
        "GeometryNodeInstanceOnPoints",
        &[],
        vec![sock("Points", "Geometry"), sock("Instance", "Geometry")],
        vec![sock("Instances", "Geometry")],
    );
    let set = node(
        "Set",
        "GeometryNodeSetMaterialIndex",
        &[],
        vec![
            sock("Geometry", "Geometry"),
            value("Selection", SocketValue::Bool(true)),
            sock("Material Index", "Int"),
        ],
        vec![sock("Geometry", "Geometry")],
    );
    let geometry = || vec![sock("Geometry", "Geometry")];
    with_materials(case(
        "material_index_on_instances",
        two_quads(vec![]),
        vec![
            cube(),
            place,
            node(
                "Index",
                "GeometryNodeInputIndex",
                &[],
                vec![],
                vec![sock("Index", "Int")],
            ),
            set,
            material_index(),
            store("slot", "FACE", "INT", "Int"),
            node(
                "Realize",
                "GeometryNodeRealizeInstances",
                &[],
                geometry(),
                geometry(),
            ),
        ],
        &[
            ("In.Geometry", "Place.Points"),
            ("Cube.Mesh", "Place.Instance"),
            ("Place.Instances", "Set.Geometry"),
            ("Index.Index", "Set.Material Index"),
            ("Set.Geometry", "slot.Geometry"),
            ("Slot.Material Index", "slot.Value"),
            ("slot.Geometry", "Realize.Geometry"),
            ("Realize.Geometry", "Out.Geometry"),
        ],
    ))
}
