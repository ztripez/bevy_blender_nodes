//! Volume and grid nodes.

use super::{Case, case, node, sock, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![volume_sphere(), named_grid_sphere()]
}

/// Nodes and links producing a sphere-shaped density in a Volume Cube called `Cube`.
fn sphere_cube() -> (Vec<GraphNodeIr>, Vec<(&'static str, &'static str)>) {
    let int = |v| SocketValue::Int(v);
    let nodes = vec![
        node(
            "Position",
            "GeometryNodeInputPosition",
            &[],
            vec![],
            vec![sock("Position", "Vector")],
        ),
        node(
            "Length",
            "ShaderNodeVectorMath",
            &[("operation", "LENGTH")],
            vec![sock("Vector", "Vector")],
            vec![sock("Value", "Float")],
        ),
        node(
            "Falloff",
            "ShaderNodeMath",
            &[("operation", "SUBTRACT")],
            vec![
                value("Value", SocketValue::Float(1.0)),
                sock("Value_001", "Float"),
            ],
            vec![sock("Value", "Float")],
        ),
        node(
            "Cube",
            "GeometryNodeVolumeCube",
            &[],
            vec![
                sock("Density", "Float"),
                value("Background", SocketValue::Float(0.0)),
                value("Min", SocketValue::Vec3([-1.3, -1.3, -1.3])),
                value("Max", SocketValue::Vec3([1.3, 1.3, 1.3])),
                value("Resolution X", int(9)),
                value("Resolution Y", int(8)),
                value("Resolution Z", int(7)),
            ],
            vec![sock("Volume", "Geometry")],
        ),
    ];
    let wires = vec![
        ("Position.Position", "Length.Vector"),
        ("Length.Value", "Falloff.Value_001"),
        ("Falloff.Value", "Cube.Density"),
    ];
    (nodes, wires)
}

fn threshold_inputs() -> [bevy_blender_nodes_ir::NodeSocketIr; 2] {
    [
        value("Threshold", SocketValue::Float(0.1)),
        value("Adaptivity", SocketValue::Float(0.2)),
    ]
}

/// Volume Cube meshed at a requested voxel amount.
fn volume_sphere() -> Case {
    let (mut nodes, mut wires) = sphere_cube();
    let [threshold, adaptivity] = threshold_inputs();
    nodes.push(node(
        "Mesh",
        "GeometryNodeVolumeToMesh",
        &[],
        vec![
            sock("Volume", "Geometry"),
            value("Resolution Mode", SocketValue::Str("VOXEL_AMOUNT".into())),
            value("Voxel Amount", SocketValue::Float(6.0)),
            threshold,
            adaptivity,
        ],
        vec![sock("Mesh", "Geometry")],
    ));
    wires.extend([
        ("Cube.Volume", "Mesh.Volume"),
        ("Mesh.Mesh", "Out.Geometry"),
    ]);
    case("volume_sphere", two_quads(vec![]), nodes, &wires)
}

/// The density grid read back by name, stored under another and meshed.
fn named_grid_sphere() -> Case {
    let (mut nodes, mut wires) = sphere_cube();
    let get = |name: &str, grid: &str| {
        node(
            name,
            "GeometryNodeGetNamedGrid",
            &[("data_type", "FLOAT")],
            vec![
                sock("Volume", "Geometry"),
                value("Name", SocketValue::Str(grid.into())),
                value("Remove", SocketValue::Bool(true)),
            ],
            vec![sock("Volume", "Geometry"), sock("Grid", "Float")],
        )
    };
    let [threshold, adaptivity] = threshold_inputs();
    nodes.extend([
        get("Get", "density"),
        node(
            "Store",
            "GeometryNodeStoreNamedGrid",
            &[("data_type", "FLOAT")],
            vec![
                sock("Volume", "Geometry"),
                value("Name", SocketValue::Str("copy".into())),
                sock("Grid", "Float"),
            ],
            vec![sock("Volume", "Geometry")],
        ),
        get("Again", "copy"),
        node(
            "Mesh",
            "GeometryNodeGridToMesh",
            &[],
            vec![sock("Grid", "Float"), threshold, adaptivity],
            vec![sock("Mesh", "Geometry")],
        ),
    ]);
    wires.extend([
        ("Cube.Volume", "Get.Volume"),
        ("Get.Volume", "Store.Volume"),
        ("Get.Grid", "Store.Grid"),
        ("Store.Volume", "Again.Volume"),
        ("Again.Grid", "Mesh.Grid"),
        ("Mesh.Mesh", "Out.Geometry"),
    ]);
    case("named_grid_sphere", two_quads(vec![]), nodes, &wires)
}
