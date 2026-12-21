//! Volume and grid nodes.

use super::{Case, case, node, sock, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        volume_sphere(),
        named_grid_sphere(),
        points_to_sdf_and_volume(),
        mesh_to_sdf_density_and_volume(),
        cube_field_grid_to_points(),
        distribute_in_volume_and_grid(),
        grid_dilate_erode(),
        grid_mean(),
        grid_median(),
        grid_advect(),
        grid_gradient(),
        grid_laplacian(),
        grid_divergence(),
        grid_curl(),
        sdf_grid_boolean(),
        sdf_grid_fillet(),
        sdf_grid_laplacian(),
        sdf_grid_mean(),
        sdf_grid_mean_curvature(),
        sdf_grid_median(),
        sdf_grid_offset(),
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

/// Cube Grid Topology -> Field to Grid (using Position + Voxel Index) -> Grid to Points.
fn cube_field_grid_to_points() -> Case {
    let nodes = vec![
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([-1.0, -1.0, -1.0])),
                value("Bounds Max", SocketValue::Vec3([1.0, 1.0, 1.0])),
                value("Resolution X", SocketValue::Int(6)),
                value("Resolution Y", SocketValue::Int(6)),
                value("Resolution Z", SocketValue::Int(6)),
                value("Min X", SocketValue::Int(0)),
                value("Min Y", SocketValue::Int(0)),
                value("Min Z", SocketValue::Int(0)),
            ],
            vec![sock("Topology", "Bool")],
        ),
        node(
            "VIdx",
            "GeometryNodeInputVoxelIndex",
            &[],
            vec![],
            vec![
                sock("X", "Int"),
                sock("Y", "Int"),
                sock("Z", "Int"),
                sock("Is Tile", "Bool"),
                sock("Extent X", "Int"),
            ],
        ),
        node(
            "AddX",
            "ShaderNodeMath",
            &[("operation", "ADD")],
            vec![sock("Value", "Float"), sock("Value_001", "Float")],
            vec![sock("Value", "Float")],
        ),
        node(
            "F2G",
            "GeometryNodeFieldToGrid",
            &[("data_type", "BOOLEAN")],
            vec![sock("Topology", "Bool"), sock("Field_0", "Float")],
            vec![sock("Grid_0", "Float")],
        ),
        node(
            "G2P",
            "GeometryNodeGridToPoints",
            &[("data_type", "FLOAT")],
            vec![sock("Grid", "Float")],
            vec![
                sock("Points", "Geometry"),
                sock("Value", "Float"),
                sock("X", "Int"),
                sock("Is Tile", "Bool"),
                sock("Extent", "Int"),
            ],
        ),
        node(
            "StoreVal",
            "GeometryNodeStoreNamedAttribute",
            &[("data_type", "FLOAT"), ("domain", "POINT")],
            vec![
                sock("Geometry", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value("Name", SocketValue::Str("grid_val".into())),
                sock("Value", "Float"),
            ],
            vec![sock("Geometry", "Geometry")],
        ),
    ];
    let wires = vec![
        ("VIdx.X", "AddX.Value"),
        ("VIdx.Extent X", "AddX.Value_001"),
        ("Topo.Topology", "F2G.Topology"),
        ("AddX.Value", "F2G.Field_0"),
        ("F2G.Grid_0", "G2P.Grid"),
        ("G2P.Points", "StoreVal.Geometry"),
        ("G2P.Value", "StoreVal.Value"),
        ("StoreVal.Geometry", "Out.Geometry"),
    ];
    case(
        "cube_field_grid_to_points",
        two_quads(vec![]),
        nodes,
        &wires,
    )
}

/// Volume Cube -> Distribute Points in Volume + Distribute Points in Grid.
fn distribute_in_volume_and_grid() -> Case {
    let (mut nodes, mut wires) = sphere_cube();
    nodes.extend([
        node(
            "Get",
            "GeometryNodeGetNamedGrid",
            &[("data_type", "FLOAT")],
            vec![
                sock("Volume", "Geometry"),
                value("Name", SocketValue::Str("density".into())),
                value("Remove", SocketValue::Bool(false)),
            ],
            vec![sock("Volume", "Geometry"), sock("Grid", "Float")],
        ),
        node(
            "DistVol",
            "GeometryNodeDistributePointsInVolume",
            &[],
            vec![
                sock("Volume", "Geometry"),
                value("Mode", SocketValue::Str("DENSITY_RANDOM".into())),
                value("Density", SocketValue::Float(5.0)),
                value("Seed", SocketValue::Int(7)),
                value("Spacing", SocketValue::Vec3([0.5, 0.5, 0.5])),
                value("Threshold", SocketValue::Float(0.1)),
            ],
            vec![sock("Points", "Geometry")],
        ),
        node(
            "DistGrid",
            "GeometryNodeDistributePointsInGrid",
            &[("mode", "DENSITY_GRID")],
            vec![
                sock("Grid", "Float"),
                value("Density", SocketValue::Float(5.0)),
                value("Seed", SocketValue::Int(7)),
                value("Spacing", SocketValue::Vec3([0.5, 0.5, 0.5])),
                value("Threshold", SocketValue::Float(0.1)),
            ],
            vec![sock("Points", "Geometry")],
        ),
        node(
            "Join",
            "GeometryNodeJoinGeometry",
            &[],
            vec![sock("Geometry", "Geometry")],
            vec![sock("Geometry", "Geometry")],
        ),
    ]);
    wires.extend([
        ("Cube.Volume", "Get.Volume"),
        ("Get.Volume", "DistVol.Volume"),
        ("Get.Grid", "DistGrid.Grid"),
        ("DistVol.Points", "Join.Geometry"),
        ("DistGrid.Points", "Join.Geometry"),
        ("Join.Geometry", "Out.Geometry"),
    ]);
    case(
        "distribute_in_volume_and_grid",
        two_quads(vec![]),
        nodes,
        &wires,
    )
}

fn sdf_cube_nodes(size: [f32; 3]) -> Vec<GraphNodeIr> {
    vec![
        node(
            "Box",
            "GeometryNodeMeshCube",
            &[],
            vec![
                value("Size", SocketValue::Vec3(size)),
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
    ]
}

fn sdf_filter_case(name: &'static str, filter_node: GraphNodeIr) -> Case {
    let mut nodes = sdf_cube_nodes([1.2, 1.0, 0.8]);
    nodes.extend([filter_node, grid_to_mesh_node("Mesher", 0.0)]);
    let wires = [
        ("Box.Mesh", "ToSdf.Mesh"),
        ("ToSdf.SDF Grid", "Filter.Grid"),
        ("Filter.Grid", "Mesher.Grid"),
        ("Mesher.Mesh", "Out.Geometry"),
    ];
    case(name, two_quads(vec![]), nodes, &wires)
}

fn fog_filter_case(name: &'static str, bl_idname: &'static str) -> Case {
    let (mut nodes, mut wires) = sphere_cube();
    nodes.extend([
        node(
            "Get",
            "GeometryNodeGetNamedGrid",
            &[("data_type", "FLOAT")],
            vec![
                sock("Volume", "Geometry"),
                value("Name", SocketValue::Str("density".into())),
                value("Remove", SocketValue::Bool(false)),
            ],
            vec![sock("Volume", "Geometry"), sock("Grid", "Float")],
        ),
        node(
            "Filter",
            bl_idname,
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                value("Width", SocketValue::Int(1)),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
        grid_to_mesh_node("Mesher", 0.1),
    ]);
    wires.extend([
        ("Cube.Volume", "Get.Volume"),
        ("Get.Grid", "Filter.Grid"),
        ("Filter.Grid", "Mesher.Grid"),
        ("Mesher.Mesh", "Out.Geometry"),
    ]);
    case(name, two_quads(vec![]), nodes, &wires)
}

fn grid_dilate_erode() -> Case {
    sdf_filter_case(
        "grid_dilate_erode",
        node(
            "Filter",
            "GeometryNodeGridDilateAndErode",
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                value("Connectivity", SocketValue::Str("FACE".into())),
                value("Tiles", SocketValue::Str("PRESERVE".into())),
                value("Steps", SocketValue::Int(-1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}

fn grid_mean() -> Case {
    fog_filter_case("grid_mean", "GeometryNodeGridMean")
}

fn grid_median() -> Case {
    fog_filter_case("grid_median", "GeometryNodeGridMedian")
}

fn grid_advect() -> Case {
    let nodes = vec![
        node(
            "Box",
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
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([-1.6, -1.6, -1.6])),
                value("Bounds Max", SocketValue::Vec3([1.6, 1.6, 1.6])),
                value("Resolution X", SocketValue::Int(16)),
                value("Resolution Y", SocketValue::Int(16)),
                value("Resolution Z", SocketValue::Int(16)),
                value("Min X", SocketValue::Int(-8)),
                value("Min Y", SocketValue::Int(-8)),
                value("Min Z", SocketValue::Int(-8)),
            ],
            vec![sock("Topology", "Boolean")],
        ),
        node(
            "Vel",
            "GeometryNodeFieldToGrid",
            &[("data_type", "VECTOR")],
            vec![
                sock("Topology", "Boolean"),
                value("Field_0", SocketValue::Vec3([0.2, 0.0, 0.0])),
            ],
            vec![sock("Grid_0", "Vector")],
        ),
        node(
            "Advect",
            "GeometryNodeGridAdvect",
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                sock("Velocity", "Vector"),
                value("Time Step", SocketValue::Float(1.0)),
                value("Integration Scheme", SocketValue::Str("RK3".into())),
                value("Limiter", SocketValue::Str("CLAMP".into())),
            ],
            vec![sock("Grid", "Float")],
        ),
        grid_to_mesh_node("Mesher", 0.1),
    ];
    let wires = [
        ("Box.Mesh", "ToDen.Mesh"),
        ("Topo.Topology", "Vel.Topology"),
        ("ToDen.Density Grid", "Advect.Grid"),
        ("Vel.Grid_0", "Advect.Velocity"),
        ("Advect.Grid", "Mesher.Grid"),
        ("Mesher.Mesh", "Out.Geometry"),
    ];
    case("grid_advect", two_quads(vec![]), nodes, &wires)
}

fn diff_to_points_case(
    name: &'static str,
    mut nodes: Vec<GraphNodeIr>,
    mut wires: Vec<(&'static str, &'static str)>,
    grid_src: &'static str,
    val_ty: &'static str,
) -> Case {
    let sock_ty = if val_ty == "FLOAT_VECTOR" {
        "Vector"
    } else {
        "Float"
    };
    nodes.extend([
        node(
            "G2P",
            "GeometryNodeGridToPoints",
            &[("data_type", val_ty)],
            vec![sock("Grid", sock_ty)],
            vec![sock("Points", "Geometry"), sock("Value", sock_ty)],
        ),
        node(
            "Store",
            "GeometryNodeStoreNamedAttribute",
            &[("data_type", val_ty), ("domain", "POINT")],
            vec![
                sock("Geometry", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value("Name", SocketValue::Str("val".into())),
                sock("Value", sock_ty),
            ],
            vec![sock("Geometry", "Geometry")],
        ),
    ]);
    wires.extend([
        (grid_src, "G2P.Grid"),
        ("G2P.Points", "Store.Geometry"),
        ("G2P.Value", "Store.Value"),
        ("Store.Geometry", "Out.Geometry"),
    ]);
    case(name, two_quads(vec![]), nodes, &wires)
}

fn grid_gradient() -> Case {
    let mut nodes = sdf_cube_nodes([1.2, 1.0, 0.8]);
    nodes.push(node(
        "Grad",
        "GeometryNodeGridGradient",
        &[],
        vec![sock("Grid", "Float")],
        vec![sock("Gradient", "Vector")],
    ));
    let wires = vec![("Box.Mesh", "ToSdf.Mesh"), ("ToSdf.SDF Grid", "Grad.Grid")];
    diff_to_points_case(
        "grid_gradient",
        nodes,
        wires,
        "Grad.Gradient",
        "FLOAT_VECTOR",
    )
}

fn grid_laplacian() -> Case {
    let mut nodes = sdf_cube_nodes([1.2, 1.0, 0.8]);
    nodes.push(node(
        "Lap",
        "GeometryNodeGridLaplacian",
        &[],
        vec![sock("Grid", "Float")],
        vec![sock("Laplacian", "Float")],
    ));
    let wires = vec![("Box.Mesh", "ToSdf.Mesh"), ("ToSdf.SDF Grid", "Lap.Grid")];
    diff_to_points_case("grid_laplacian", nodes, wires, "Lap.Laplacian", "FLOAT")
}

fn grid_divergence() -> Case {
    let mut nodes = sdf_cube_nodes([1.2, 1.0, 0.8]);
    nodes.extend([
        node(
            "Grad",
            "GeometryNodeGridGradient",
            &[],
            vec![sock("Grid", "Float")],
            vec![sock("Gradient", "Vector")],
        ),
        node(
            "Div",
            "GeometryNodeGridDivergence",
            &[],
            vec![sock("Grid", "Vector")],
            vec![sock("Divergence", "Float")],
        ),
    ]);
    let wires = vec![
        ("Box.Mesh", "ToSdf.Mesh"),
        ("ToSdf.SDF Grid", "Grad.Grid"),
        ("Grad.Gradient", "Div.Grid"),
    ];
    diff_to_points_case("grid_divergence", nodes, wires, "Div.Divergence", "FLOAT")
}

fn grid_curl() -> Case {
    let nodes = vec![
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([-1.0, -1.0, -1.0])),
                value("Bounds Max", SocketValue::Vec3([1.0, 1.0, 1.0])),
                value("Resolution X", SocketValue::Int(6)),
                value("Resolution Y", SocketValue::Int(6)),
                value("Resolution Z", SocketValue::Int(6)),
                value("Min X", SocketValue::Int(0)),
                value("Min Y", SocketValue::Int(0)),
                value("Min Z", SocketValue::Int(0)),
            ],
            vec![sock("Topology", "Boolean")],
        ),
        node(
            "Pos",
            "GeometryNodeInputPosition",
            &[],
            vec![],
            vec![sock("Position", "Vector")],
        ),
        node(
            "Sep",
            "ShaderNodeSeparateXYZ",
            &[],
            vec![sock("Vector", "Vector")],
            vec![sock("X", "Float"), sock("Y", "Float"), sock("Z", "Float")],
        ),
        node(
            "Comb",
            "ShaderNodeCombineXYZ",
            &[],
            vec![
                sock("X", "Float"),
                value("Y", SocketValue::Float(0.0)),
                value("Z", SocketValue::Float(0.0)),
            ],
            vec![sock("Vector", "Vector")],
        ),
        node(
            "F2G",
            "GeometryNodeFieldToGrid",
            &[("data_type", "VECTOR")],
            vec![sock("Topology", "Boolean"), sock("Field_0", "Vector")],
            vec![sock("Grid_0", "Vector")],
        ),
        node(
            "Curl",
            "GeometryNodeGridCurl",
            &[],
            vec![sock("Grid", "Vector")],
            vec![sock("Curl", "Vector")],
        ),
    ];
    let wires = vec![
        ("Pos.Position", "Sep.Vector"),
        ("Sep.Y", "Comb.X"),
        ("Topo.Topology", "F2G.Topology"),
        ("Comb.Vector", "F2G.Field_0"),
        ("F2G.Grid_0", "Curl.Grid"),
    ];
    diff_to_points_case("grid_curl", nodes, wires, "Curl.Curl", "FLOAT_VECTOR")
}

fn sdf_grid_boolean() -> Case {
    let nodes = vec![
        node(
            "Box",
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
            "Move",
            "GeometryNodeTransform",
            &[],
            vec![
                sock("Geometry", "Geometry"),
                value("Translation", SocketValue::Vec3([0.4, 0.2, 0.0])),
                value("Rotation", SocketValue::Vec3([0.0, 0.0, 0.0])),
                value("Scale", SocketValue::Vec3([1.0, 1.0, 1.0])),
            ],
            vec![sock("Geometry", "Geometry")],
        ),
        node(
            "SdfA",
            "GeometryNodeMeshToSDFGrid",
            &[],
            vec![
                sock("Mesh", "Geometry"),
                value("Voxel Size", SocketValue::Float(0.2)),
                value("Band Width", SocketValue::Int(3)),
            ],
            vec![sock("SDF Grid", "Float")],
        ),
        node(
            "SdfB",
            "GeometryNodeMeshToSDFGrid",
            &[],
            vec![
                sock("Mesh", "Geometry"),
                value("Voxel Size", SocketValue::Float(0.2)),
                value("Band Width", SocketValue::Int(3)),
            ],
            vec![sock("SDF Grid", "Float")],
        ),
        node(
            "Bool",
            "GeometryNodeSDFGridBoolean",
            &[("operation", "DIFFERENCE")],
            vec![sock("Grid 1", "Float"), sock("Grid 2", "Float")],
            vec![sock("Grid", "Float")],
        ),
        grid_to_mesh_node("Mesher", 0.0),
    ];
    let wires = [
        ("Box.Mesh", "SdfA.Mesh"),
        ("Box.Mesh", "Move.Geometry"),
        ("Move.Geometry", "SdfB.Mesh"),
        ("SdfA.SDF Grid", "Bool.Grid 1"),
        ("SdfB.SDF Grid", "Bool.Grid 2"),
        ("Bool.Grid", "Mesher.Grid"),
        ("Mesher.Mesh", "Out.Geometry"),
    ];
    case("sdf_grid_boolean", two_quads(vec![]), nodes, &wires)
}

fn sdf_grid_fillet() -> Case {
    sdf_filter_case(
        "sdf_grid_fillet",
        node(
            "Filter",
            "GeometryNodeSDFGridFillet",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}

fn sdf_grid_laplacian() -> Case {
    sdf_filter_case(
        "sdf_grid_laplacian",
        node(
            "Filter",
            "GeometryNodeSDFGridLaplacian",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}

fn sdf_grid_mean() -> Case {
    sdf_filter_case(
        "sdf_grid_mean",
        node(
            "Filter",
            "GeometryNodeSDFGridMean",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Width", SocketValue::Int(1)),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}

fn sdf_grid_mean_curvature() -> Case {
    sdf_filter_case(
        "sdf_grid_mean_curvature",
        node(
            "Filter",
            "GeometryNodeSDFGridMeanCurvature",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}

fn sdf_grid_median() -> Case {
    sdf_filter_case(
        "sdf_grid_median",
        node(
            "Filter",
            "GeometryNodeSDFGridMedian",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Width", SocketValue::Int(1)),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}

fn sdf_grid_offset() -> Case {
    sdf_filter_case(
        "sdf_grid_offset",
        node(
            "Filter",
            "GeometryNodeSDFGridOffset",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Distance", SocketValue::Float(0.1)),
            ],
            vec![sock("Grid", "Float")],
        ),
    )
}
