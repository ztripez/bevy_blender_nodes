//! Volume and grid nodes.

use super::{Case, case, node, sock, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        volume_sphere(),
        named_grid_sphere(),
        points_to_sdf_and_volume(),
        mesh_to_sdf_density_and_volume(),
    ]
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

/// Points -> SDF Grid -> Grid to Mesh joined with Points -> Volume -> Volume to Mesh.
fn points_to_sdf_and_volume() -> Case {
    let nodes = vec![
        node(
            "Pts",
            "GeometryNodePoints",
            &[],
            vec![
                value("Count", SocketValue::Int(2)),
                value("Position", SocketValue::Vec3([0.0, 0.0, 0.0])),
                value("Radius", SocketValue::Float(0.6)),
            ],
            vec![sock("Points", "Geometry")],
        ),
        node(
            "PtsSdf",
            "GeometryNodePointsToSDFGrid",
            &[],
            vec![
                sock("Points", "Geometry"),
                value("Radius", SocketValue::Float(0.6)),
                value("Voxel Size", SocketValue::Float(0.15)),
            ],
            vec![sock("SDF Grid", "Float")],
        ),
        node(
            "SdfMesh",
            "GeometryNodeGridToMesh",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Threshold", SocketValue::Float(0.0)),
                value("Adaptivity", SocketValue::Float(0.0)),
            ],
            vec![sock("Mesh", "Geometry")],
        ),
        node(
            "PtsVol",
            "GeometryNodePointsToVolume",
            &[],
            vec![
                sock("Points", "Geometry"),
                value("Density", SocketValue::Float(1.0)),
                value("Resolution Mode", SocketValue::Str("VOXEL_SIZE".into())),
                value("Voxel Size", SocketValue::Float(0.15)),
                value("Radius", SocketValue::Float(0.6)),
            ],
            vec![sock("Volume", "Geometry")],
        ),
        node(
            "VolMesh",
            "GeometryNodeVolumeToMesh",
            &[],
            vec![
                sock("Volume", "Geometry"),
                value("Resolution Mode", SocketValue::Str("GRID".into())),
                value("Threshold", SocketValue::Float(0.2)),
                value("Adaptivity", SocketValue::Float(0.0)),
            ],
            vec![sock("Mesh", "Geometry")],
        ),
        node(
            "Join",
            "GeometryNodeJoinGeometry",
            &[],
            vec![sock("Geometry", "Geometry")],
            vec![sock("Geometry", "Geometry")],
        ),
    ];
    let wires = vec![
        ("Pts.Points", "PtsSdf.Points"),
        ("PtsSdf.SDF Grid", "SdfMesh.Grid"),
        ("Pts.Points", "PtsVol.Points"),
        ("PtsVol.Volume", "VolMesh.Volume"),
        ("SdfMesh.Mesh", "Join.Geometry"),
        ("VolMesh.Mesh", "Join.Geometry"),
        ("Join.Geometry", "Out.Geometry"),
    ];
    case("points_to_sdf_and_volume", two_quads(vec![]), nodes, &wires)
}

fn grid_to_mesh_node(name: &str, threshold: f32) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeGridToMesh",
        &[],
        vec![
            sock("Grid", "Float"),
            value("Threshold", SocketValue::Float(threshold)),
            value("Adaptivity", SocketValue::Float(0.0)),
        ],
        vec![sock("Mesh", "Geometry")],
    )
}

/// Cube mesh -> SDF Grid, Density Grid, and Volume, each meshed and joined.
fn mesh_to_sdf_density_and_volume() -> Case {
    let nodes = vec![
        node(
            "Cube",
            "GeometryNodeMeshCube",
            &[],
            vec![
                value("Size", SocketValue::Vec3([1.2, 1.2, 1.2])),
                value("Vertices X", SocketValue::Int(2)),
                value("Vertices Y", SocketValue::Int(2)),
                value("Vertices Z", SocketValue::Int(2)),
            ],
            vec![sock("Mesh", "Geometry")],
        ),
        node(
            "ToSdf",
            "GeometryNodeMeshToSDFGrid",
            &[],
            vec![
                sock("Mesh", "Geometry"),
                value("Voxel Size", SocketValue::Float(0.2)),
                value("Band Width", SocketValue::Int(3)),
            ],
            vec![sock("SDF Grid", "Float")],
        ),
        grid_to_mesh_node("SdfMesh", 0.0),
        node(
            "ToDen",
            "GeometryNodeMeshToDensityGrid",
            &[],
            vec![
                sock("Mesh", "Geometry"),
                value("Density", SocketValue::Float(1.0)),
                value("Voxel Size", SocketValue::Float(0.2)),
                value("Gradient Width", SocketValue::Float(0.2)),
            ],
            vec![sock("Density Grid", "Float")],
        ),
        grid_to_mesh_node("DenMesh", 0.1),
        node(
            "ToVol",
            "GeometryNodeMeshToVolume",
            &[],
            vec![
                sock("Mesh", "Geometry"),
                value("Density", SocketValue::Float(1.0)),
                value("Resolution Mode", SocketValue::Str("VOXEL_AMOUNT".into())),
                value("Voxel Amount", SocketValue::Float(10.0)),
                value("Interior Band Width", SocketValue::Float(0.2)),
            ],
            vec![sock("Volume", "Geometry")],
        ),
        node(
            "VolMesh",
            "GeometryNodeVolumeToMesh",
            &[],
            vec![
                sock("Volume", "Geometry"),
                value("Resolution Mode", SocketValue::Str("GRID".into())),
                value("Threshold", SocketValue::Float(0.1)),
                value("Adaptivity", SocketValue::Float(0.0)),
            ],
            vec![sock("Mesh", "Geometry")],
        ),
        node(
            "Join",
            "GeometryNodeJoinGeometry",
            &[],
            vec![sock("Geometry", "Geometry")],
            vec![sock("Geometry", "Geometry")],
        ),
    ];
    let wires = vec![
        ("Cube.Mesh", "ToSdf.Mesh"),
        ("ToSdf.SDF Grid", "SdfMesh.Grid"),
        ("Cube.Mesh", "ToDen.Mesh"),
        ("ToDen.Density Grid", "DenMesh.Grid"),
        ("Cube.Mesh", "ToVol.Mesh"),
        ("ToVol.Volume", "VolMesh.Volume"),
        ("SdfMesh.Mesh", "Join.Geometry"),
        ("DenMesh.Mesh", "Join.Geometry"),
        ("VolMesh.Mesh", "Join.Geometry"),
        ("Join.Geometry", "Out.Geometry"),
    ];
    case(
        "mesh_to_sdf_density_and_volume",
        two_quads(vec![]),
        nodes,
        &wires,
    )
}
