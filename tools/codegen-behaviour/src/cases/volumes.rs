//! Volume and grid nodes.

use super::{Case, case, node, sock, two_quads, value};
use bevy_blender_nodes_ir::{DynamicItemIr, GraphNodeIr, GridIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        volume_sphere(),
        named_grid_sphere(),
        points_to_sdf_and_volume(),
        mesh_to_sdf_density_and_volume(),
        cube_field_grid_to_points(),
        distribute_in_volume_and_grid(),
        grid_edits(),
        sample_grids(),
        grid_morphology(),
        grid_derivatives(),
        sdf_filters(),
        sdf_booleans(),
        advect_sdf(),
        grid_math_switch_repeat(),
        import_vdb(),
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

/// A float grid of the distance from the origin on a 6³ cube topology.
fn length_field_grid() -> Vec<GraphNodeIr> {
    let int = SocketValue::Int;
    vec![
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([-1.0, -1.0, -1.0])),
                value("Bounds Max", SocketValue::Vec3([1.0, 1.0, 1.0])),
                value("Resolution X", int(6)),
                value("Resolution Y", int(6)),
                value("Resolution Z", int(6)),
                value("Min X", int(0)),
                value("Min Y", int(0)),
                value("Min Z", int(0)),
            ],
            vec![sock("Topology", "Bool")],
        ),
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
            "F2G",
            "GeometryNodeFieldToGrid",
            &[("data_type", "FLOAT")],
            vec![sock("Topology", "Bool"), sock("Field_0", "Float")],
            vec![sock("Grid_0", "Float")],
        ),
    ]
}

fn grid_info(name: &str, ty: &str, socket: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeGridInfo",
        &[("data_type", ty)],
        vec![sock("Grid", socket)],
        vec![
            sock("Transform", "Matrix"),
            sock("Background Value", socket),
        ],
    )
}

fn store_point_attribute(name: &str, ty: &str, attribute: &str, socket: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeStoreNamedAttribute",
        &[("data_type", ty), ("domain", "POINT")],
        vec![
            sock("Geometry", "Geometry"),
            value("Selection", SocketValue::Bool(true)),
            value("Name", SocketValue::Str(attribute.into())),
            sock("Value", socket),
        ],
        vec![sock("Geometry", "Geometry")],
    )
}

/// A topology grid through Set Grid Background, Prune, Clip and Set Grid Transform, with
/// Grid Info values stored on the resulting grid points.
fn grid_edits() -> Case {
    let int = SocketValue::Int;
    let grid_node = |name: &str, kind: &str, ty: &str, mut inputs: Vec<_>, outputs| {
        inputs.insert(0, sock("Grid", "Float"));
        node(name, kind, &[("data_type", ty)], inputs, outputs)
    };
    let mut nodes = length_field_grid();
    nodes.extend([
        grid_node(
            "SetBg",
            "GeometryNodeSetGridBackground",
            "FLOAT",
            vec![
                value("Background", SocketValue::Float(2.0)),
                value("Update Inactive", SocketValue::Bool(true)),
            ],
            vec![sock("Grid", "Float")],
        ),
        grid_node(
            "Prune",
            "GeometryNodeGridPrune",
            "FLOAT",
            vec![
                value("Mode", SocketValue::Str("THRESHOLD".into())),
                value("Threshold", SocketValue::Float(0.5)),
            ],
            vec![sock("Grid", "Float")],
        ),
        grid_node(
            "Clip",
            "GeometryNodeGridClip",
            "FLOAT",
            vec![
                value("Min X", int(1)),
                value("Min Y", int(1)),
                value("Min Z", int(1)),
                value("Max X", int(4)),
                value("Max Y", int(4)),
                value("Max Z", int(4)),
            ],
            vec![sock("Grid", "Float")],
        ),
        grid_info("Info", "FLOAT", "Float"),
        node(
            "Square",
            "FunctionNodeMatrixMultiply",
            &[],
            vec![sock("Matrix", "Matrix"), sock("Matrix_001", "Matrix")],
            vec![sock("Matrix", "Matrix")],
        ),
        grid_node(
            "SetT",
            "GeometryNodeSetGridTransform",
            "FLOAT",
            vec![sock("Transform", "Matrix")],
            vec![sock("Is Valid", "Bool"), sock("Grid", "Float")],
        ),
        grid_info("Info2", "INT", "Int"),
        grid_node(
            "G2P",
            "GeometryNodeGridToPoints",
            "FLOAT",
            vec![],
            vec![sock("Points", "Geometry"), sock("Value", "Float")],
        ),
        store_point_attribute("StoreBg", "INT", "bg", "Int"),
        store_point_attribute("StoreValid", "BOOLEAN", "valid", "Bool"),
    ]);
    let wires = vec![
        ("Topo.Topology", "F2G.Topology"),
        ("Position.Position", "Length.Vector"),
        ("Length.Value", "F2G.Field_0"),
        ("F2G.Grid_0", "SetBg.Grid"),
        ("SetBg.Grid", "Prune.Grid"),
        ("Prune.Grid", "Clip.Grid"),
        ("Clip.Grid", "Info.Grid"),
        ("Info.Transform", "Square.Matrix"),
        ("Info.Transform", "Square.Matrix_001"),
        ("Clip.Grid", "SetT.Grid"),
        ("Square.Matrix", "SetT.Transform"),
        ("SetT.Grid", "Info2.Grid"),
        ("SetT.Grid", "G2P.Grid"),
        ("G2P.Points", "StoreBg.Geometry"),
        ("Info2.Background Value", "StoreBg.Value"),
        ("StoreBg.Geometry", "StoreValid.Geometry"),
        ("SetT.Is Valid", "StoreValid.Value"),
        ("StoreValid.Geometry", "Out.Geometry"),
    ];
    case("grid_edits", two_quads(vec![]), nodes, &wires)
}

/// Sample Grid and Sample Grid Index read a field grid on the input mesh's points.
fn sample_grids() -> Case {
    let int = SocketValue::Int;
    let store = |name: &str| {
        node(
            name,
            "GeometryNodeStoreNamedAttribute",
            &[("data_type", "FLOAT"), ("domain", "POINT")],
            vec![
                sock("Geometry", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value("Name", SocketValue::Str(name.into())),
                sock("Value", "Float"),
            ],
            vec![sock("Geometry", "Geometry")],
        )
    };
    let nodes = vec![
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([-1.0, -1.0, -1.0])),
                value("Bounds Max", SocketValue::Vec3([1.0, 1.0, 1.0])),
                value("Resolution X", int(5)),
                value("Resolution Y", int(5)),
                value("Resolution Z", int(5)),
                value("Min X", int(0)),
                value("Min Y", int(0)),
                value("Min Z", int(0)),
            ],
            vec![sock("Topology", "Bool")],
        ),
        node(
            "Position",
            "GeometryNodeInputPosition",
            &[],
            vec![],
            vec![sock("Position", "Vector")],
        ),
        node(
            "F2G",
            "GeometryNodeFieldToGrid",
            &[("data_type", "FLOAT_VECTOR")],
            vec![sock("Topology", "Bool"), sock("Field_0", "Vector")],
            vec![sock("Grid_0", "Vector")],
        ),
        node(
            "Sample",
            "GeometryNodeSampleGrid",
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                value("Interpolation", SocketValue::Str("TRIQUADRATIC".into())),
            ],
            vec![sock("Value", "Float")],
        ),
        node(
            "Index",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![sock("Index", "Int")],
        ),
        node(
            "SampleIndex",
            "GeometryNodeSampleGridIndex",
            &[("data_type", "INT")],
            vec![
                sock("Grid", "Float"),
                sock("X", "Int"),
                value("Y", int(2)),
                value("Z", int(1)),
            ],
            vec![sock("Value", "Int")],
        ),
        store("s"),
        store("si"),
    ];
    let wires = vec![
        ("Topo.Topology", "F2G.Topology"),
        ("Position.Position", "F2G.Field_0"),
        ("F2G.Grid_0", "Sample.Grid"),
        ("F2G.Grid_0", "SampleIndex.Grid"),
        ("Index.Index", "SampleIndex.X"),
        ("In.Geometry", "s.Geometry"),
        ("Sample.Value", "s.Value"),
        ("s.Geometry", "si.Geometry"),
        ("SampleIndex.Value", "si.Value"),
        ("si.Geometry", "Out.Geometry"),
    ];
    case("sample_grids", two_quads(vec![]), nodes, &wires)
}

/// A topology grid dilated, eroded and voxelized, then turned into points.
fn grid_morphology() -> Case {
    let int = SocketValue::Int;
    let morph = |name: &str, steps: i32| {
        node(
            name,
            "GeometryNodeGridDilateAndErode",
            &[("data_type", "BOOLEAN")],
            vec![
                sock("Grid", "Bool"),
                value("Connectivity", SocketValue::Str("FACE_EDGE".into())),
                value("Tiles", SocketValue::Str("EXPAND".into())),
                value("Steps", int(steps)),
            ],
            vec![sock("Grid", "Bool")],
        )
    };
    let nodes = vec![
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([-1.0, -1.0, -1.0])),
                value("Bounds Max", SocketValue::Vec3([1.0, 1.0, 1.0])),
                value("Resolution X", int(9)),
                value("Resolution Y", int(3)),
                value("Resolution Z", int(3)),
                value("Min X", int(0)),
                value("Min Y", int(0)),
                value("Min Z", int(0)),
            ],
            vec![sock("Topology", "Bool")],
        ),
        morph("Dilate", 2),
        morph("Erode", -1),
        node(
            "Voxelize",
            "GeometryNodeGridVoxelize",
            &[("data_type", "BOOLEAN")],
            vec![sock("Grid", "Bool")],
            vec![sock("Grid", "Bool")],
        ),
        node(
            "G2P",
            "GeometryNodeGridToPoints",
            &[("data_type", "BOOLEAN")],
            vec![sock("Grid", "Bool")],
            vec![sock("Points", "Geometry")],
        ),
    ];
    let wires = vec![
        ("Topo.Topology", "Dilate.Grid"),
        ("Dilate.Grid", "Erode.Grid"),
        ("Erode.Grid", "Voxelize.Grid"),
        ("Voxelize.Grid", "G2P.Grid"),
        ("G2P.Points", "Out.Geometry"),
    ];
    case("grid_morphology", two_quads(vec![]), nodes, &wires)
}

/// The sphere density through Gradient, Curl, Divergence and Laplacian, meshed.
fn grid_derivatives() -> Case {
    let (mut nodes, mut wires) = sphere_cube();
    let op = |name: &str, kind: &str, input: &str, output: (&str, &str)| {
        node(
            name,
            kind,
            &[],
            vec![sock("Grid", input)],
            vec![sock(output.0, output.1)],
        )
    };
    let [threshold, adaptivity] = threshold_inputs();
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
            "Mean",
            "GeometryNodeGridMean",
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                value("Width", SocketValue::Int(1)),
                value("Iterations", SocketValue::Int(2)),
            ],
            vec![sock("Grid", "Float")],
        ),
        node(
            "Median",
            "GeometryNodeGridMedian",
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                value("Width", SocketValue::Int(1)),
                value("Iterations", SocketValue::Int(1)),
            ],
            vec![sock("Grid", "Float")],
        ),
        op(
            "Gradient",
            "GeometryNodeGridGradient",
            "Float",
            ("Gradient", "Vector"),
        ),
        op("Curl", "GeometryNodeGridCurl", "Vector", ("Curl", "Vector")),
        op(
            "Divergence",
            "GeometryNodeGridDivergence",
            "Vector",
            ("Divergence", "Float"),
        ),
        op(
            "Laplacian",
            "GeometryNodeGridLaplacian",
            "Float",
            ("Laplacian", "Float"),
        ),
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
        ("Get.Grid", "Mean.Grid"),
        ("Mean.Grid", "Median.Grid"),
        ("Median.Grid", "Gradient.Grid"),
        ("Gradient.Gradient", "Curl.Grid"),
        ("Curl.Curl", "Divergence.Grid"),
        ("Gradient.Gradient", "Laplacian.Grid"),
        ("Laplacian.Laplacian", "Mesh.Grid"),
        ("Mesh.Mesh", "Out.Geometry"),
    ]);
    case("grid_derivatives", two_quads(vec![]), nodes, &wires)
}

/// Points -> SDF Grid -> every SDF filter -> Grid to Mesh.
fn sdf_filters() -> Case {
    let filter = |name: &str, kind: &str, inputs: &[(&str, i32)]| {
        let mut sockets = vec![sock("Grid", "Float")];
        sockets.extend(inputs.iter().map(|(n, v)| value(n, SocketValue::Int(*v))));
        node(name, kind, &[], sockets, vec![sock("Grid", "Float")])
    };
    let mut nodes = vec![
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
            "Sdf",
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
            "Offset",
            "GeometryNodeSDFGridOffset",
            &[],
            vec![
                sock("Grid", "Float"),
                value("Distance", SocketValue::Float(0.1)),
            ],
            vec![sock("Grid", "Float")],
        ),
        filter(
            "Mean",
            "GeometryNodeSDFGridMean",
            &[("Width", 1), ("Iterations", 1)],
        ),
        filter(
            "Median",
            "GeometryNodeSDFGridMedian",
            &[("Width", 1), ("Iterations", 1)],
        ),
        filter(
            "Laplacian",
            "GeometryNodeSDFGridLaplacian",
            &[("Iterations", 1)],
        ),
        filter(
            "Curvature",
            "GeometryNodeSDFGridMeanCurvature",
            &[("Iterations", 1)],
        ),
        filter("Fillet", "GeometryNodeSDFGridFillet", &[("Iterations", 1)]),
    ];
    let [threshold, adaptivity] = threshold_inputs();
    nodes.push(node(
        "Mesh",
        "GeometryNodeGridToMesh",
        &[],
        vec![sock("Grid", "Float"), threshold, adaptivity],
        vec![sock("Mesh", "Geometry")],
    ));
    let wires = [
        ("Pts.Points", "Sdf.Points"),
        ("Sdf.SDF Grid", "Offset.Grid"),
        ("Offset.Grid", "Mean.Grid"),
        ("Mean.Grid", "Median.Grid"),
        ("Median.Grid", "Laplacian.Grid"),
        ("Laplacian.Grid", "Curvature.Grid"),
        ("Curvature.Grid", "Fillet.Grid"),
        ("Fillet.Grid", "Mesh.Grid"),
        ("Mesh.Mesh", "Out.Geometry"),
    ];
    case("sdf_filters", two_quads(vec![]), nodes, &wires)
}

/// A sphere SDF grid of radius 0.6 around `position`, from one point.
fn point_sdf(name: &str, position: [f32; 3]) -> [GraphNodeIr; 2] {
    [
        node(
            &format!("{name}Pt"),
            "GeometryNodePoints",
            &[],
            vec![
                value("Count", SocketValue::Int(1)),
                value("Position", SocketValue::Vec3(position)),
                value("Radius", SocketValue::Float(0.6)),
            ],
            vec![sock("Points", "Geometry")],
        ),
        node(
            name,
            "GeometryNodePointsToSDFGrid",
            &[],
            vec![
                sock("Points", "Geometry"),
                value("Radius", SocketValue::Float(0.6)),
                value("Voxel Size", SocketValue::Float(0.15)),
            ],
            vec![sock("SDF Grid", "Float")],
        ),
    ]
}

/// Two spheres joined by SDF Grid Boolean's union, minus a third one, then meshed.
fn sdf_booleans() -> Case {
    let boolean = |name: &str, operation: &str| {
        node(
            name,
            "GeometryNodeSDFGridBoolean",
            &[("operation", operation)],
            vec![sock("Grid 1", "Float"), sock("Grid 2", "Float")],
            vec![sock("Grid", "Float")],
        )
    };
    let mut nodes: Vec<GraphNodeIr> = [
        point_sdf("A", [0.0, 0.0, 0.0]),
        point_sdf("B", [0.7, 0.0, 0.0]),
        point_sdf("C", [0.35, 0.5, 0.0]),
    ]
    .into_iter()
    .flatten()
    .collect();
    let [threshold, adaptivity] = threshold_inputs();
    nodes.extend([
        boolean("Union", "UNION"),
        boolean("Difference", "DIFFERENCE"),
        node(
            "Mesh",
            "GeometryNodeGridToMesh",
            &[],
            vec![sock("Grid", "Float"), threshold, adaptivity],
            vec![sock("Mesh", "Geometry")],
        ),
    ]);
    let wires = [
        ("APt.Points", "A.Points"),
        ("BPt.Points", "B.Points"),
        ("CPt.Points", "C.Points"),
        ("A.SDF Grid", "Union.Grid 2"),
        ("B.SDF Grid", "Union.Grid 2"),
        ("Union.Grid", "Difference.Grid 1"),
        ("C.SDF Grid", "Difference.Grid 2"),
        ("Difference.Grid", "Mesh.Grid"),
        ("Mesh.Mesh", "Out.Geometry"),
    ];
    case("sdf_booleans", two_quads(vec![]), nodes, &wires)
}

/// A sphere SDF advected along its own gradient with `MAC` and `CLAMP`, then meshed.
fn advect_sdf() -> Case {
    let mut nodes: Vec<GraphNodeIr> = point_sdf("A", [0.0, 0.0, 0.0]).into();
    let [threshold, adaptivity] = threshold_inputs();
    nodes.extend([
        node(
            "Gradient",
            "GeometryNodeGridGradient",
            &[],
            vec![sock("Grid", "Float")],
            vec![sock("Gradient", "Vector")],
        ),
        node(
            "Advect",
            "GeometryNodeGridAdvect",
            &[("data_type", "FLOAT")],
            vec![
                sock("Grid", "Float"),
                sock("Velocity", "Vector"),
                value("Time Step", SocketValue::Float(0.2)),
                value("Integration Scheme", SocketValue::Str("MAC".into())),
                value("Limiter", SocketValue::Str("CLAMP".into())),
            ],
            vec![sock("Grid", "Float")],
        ),
        node(
            "Mesh",
            "GeometryNodeGridToMesh",
            &[],
            vec![sock("Grid", "Float"), threshold, adaptivity],
            vec![sock("Mesh", "Geometry")],
        ),
    ]);
    let wires = [
        ("APt.Points", "A.Points"),
        ("A.SDF Grid", "Gradient.Grid"),
        ("A.SDF Grid", "Advect.Grid"),
        ("Gradient.Gradient", "Advect.Velocity"),
        ("Advect.Grid", "Mesh.Grid"),
        ("Mesh.Mesh", "Out.Geometry"),
    ];
    case("advect_sdf", two_quads(vec![]), nodes, &wires)
}

/// A Repeat zone `Start`/`End` of two iterations carrying one float item, `Item_0`.
fn float_repeat_zone() -> [GraphNodeIr; 2] {
    let mut start = node(
        "Start",
        "GeometryNodeRepeatInput",
        &[],
        vec![
            value("Iterations", SocketValue::Int(2)),
            sock("Item_0", "Float"),
        ],
        vec![sock("Iteration", "Int"), sock("Item_0", "Float")],
    );
    start.paired_output_node = Some("End".to_string());
    let mut end = node(
        "End",
        "GeometryNodeRepeatOutput",
        &[],
        vec![sock("Item_0", "Float")],
        vec![sock("Item_0", "Float")],
    );
    end.dynamic_items = vec![DynamicItemIr {
        name: "Density".to_string(),
        identifier: "Item_0".to_string(),
        data_type: "FLOAT".to_string(),
    }];
    [start, end]
}

/// A grid of each voxel's X index, multiplied by 10 with Math, picked by an Index Switch and
/// raised by 1 in each of two Repeat zone iterations, then read back as points.
fn grid_math_switch_repeat() -> Case {
    let int = SocketValue::Int;
    let math = |name: &str, op: &str, b: f32| {
        node(
            name,
            "ShaderNodeMath",
            &[("operation", op)],
            vec![
                sock("Value", "Float"),
                value("Value_001", SocketValue::Float(b)),
            ],
            vec![sock("Value", "Float")],
        )
    };
    let [start, end] = float_repeat_zone();
    let nodes = vec![
        node(
            "Topo",
            "GeometryNodeCubeGridTopology",
            &[],
            vec![
                value("Bounds Min", SocketValue::Vec3([0.0; 3])),
                value("Bounds Max", SocketValue::Vec3([2.0, 1.0, 1.0])),
                value("Resolution X", int(2)),
                value("Resolution Y", int(1)),
                value("Resolution Z", int(1)),
                value("Min X", int(0)),
                value("Min Y", int(0)),
                value("Min Z", int(0)),
            ],
            vec![sock("Topology", "Bool")],
        ),
        node(
            "VIdx",
            "GeometryNodeInputVoxelIndex",
            &[],
            vec![],
            vec![sock("X", "Int")],
        ),
        node(
            "F2G",
            "GeometryNodeFieldToGrid",
            &[("data_type", "FLOAT")],
            vec![sock("Topology", "Bool"), sock("Field_0", "Float")],
            vec![sock("Grid_0", "Float")],
        ),
        math("Times", "MULTIPLY", 10.0),
        node(
            "Pick",
            "GeometryNodeIndexSwitch",
            &[("data_type", "FLOAT")],
            vec![
                value("Index", int(1)),
                sock("Item_0", "Float"),
                sock("Item_1", "Float"),
            ],
            vec![sock("Output", "Float")],
        ),
        start,
        math("Raise", "ADD", 1.0),
        end,
        node(
            "G2P",
            "GeometryNodeGridToPoints",
            &[("data_type", "FLOAT")],
            vec![sock("Grid", "Float")],
            vec![sock("Points", "Geometry"), sock("Value", "Float")],
        ),
        super::store("grid_val", "POINT", "FLOAT", "Float"),
    ];
    let wires = vec![
        ("Topo.Topology", "F2G.Topology"),
        ("VIdx.X", "F2G.Field_0"),
        ("F2G.Grid_0", "Times.Value"),
        ("F2G.Grid_0", "Pick.Item_0"),
        ("Times.Value", "Pick.Item_1"),
        ("Pick.Output", "Start.Item_0"),
        ("Start.Item_0", "Raise.Value"),
        ("Raise.Value", "End.Item_0"),
        ("End.Item_0", "G2P.Grid"),
        ("G2P.Points", "grid_val.Geometry"),
        ("G2P.Value", "grid_val.Value"),
        ("grid_val.Geometry", "Out.Geometry"),
    ];
    case("grid_math_switch_repeat", two_quads(vec![]), nodes, &wires)
}

/// Import VDB -> Get Named Grid -> Grid to Points over a grid the exporter packed: two voxels
/// (one more inactive), and an 8³ tile, with 0.25 voxels.
fn import_vdb() -> Case {
    const PATH: &str = "/data/cloud.vdb";
    let mut transform = [0.0; 16];
    for i in 0..3 {
        transform[i * 5] = 0.25;
    }
    transform[15] = 1.0;
    let grid = GridIr {
        name: "density".into(),
        value_type: "FLOAT".into(),
        class: "FOG_VOLUME".into(),
        transform,
        background: vec![0.5],
        blocks: vec![[1, 2, 3, 1], [4, 2, 3, 1], [-9, 0, 5, 1], [16, 16, 16, 8]],
        active: vec![true, false, true, true],
        values: vec![2.0, 7.0, -1.5, 3.0],
    };
    let nodes = vec![
        node(
            "Import",
            "GeometryNodeImportVDB",
            &[("bbn_resolved_path", PATH)],
            vec![value("Path", SocketValue::Str(PATH.into()))],
            vec![sock("Volume", "Geometry")],
        ),
        node(
            "Get",
            "GeometryNodeGetNamedGrid",
            &[("data_type", "FLOAT")],
            vec![
                sock("Volume", "Geometry"),
                value("Name", SocketValue::Str("density".into())),
                value("Remove", SocketValue::Bool(true)),
            ],
            vec![sock("Volume", "Geometry"), sock("Grid", "Float")],
        ),
        node(
            "G2P",
            "GeometryNodeGridToPoints",
            &[("data_type", "FLOAT")],
            vec![sock("Grid", "Float")],
            vec![sock("Points", "Geometry"), sock("Value", "Float")],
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
    let wires = [
        ("Import.Volume", "Get.Volume"),
        ("Get.Grid", "G2P.Grid"),
        ("G2P.Points", "StoreVal.Geometry"),
        ("G2P.Value", "StoreVal.Value"),
        ("StoreVal.Geometry", "Out.Geometry"),
    ];
    let mut fixture = case("import_vdb", two_quads(vec![]), nodes, &wires);
    fixture.project.volume_files.insert(PATH.into(), vec![grid]);
    fixture
}
