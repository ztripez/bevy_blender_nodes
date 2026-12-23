//! Spatial proximity and surface-sampling nodes.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![
        proximity_and_sample_surface(),
        raycast_and_sample_uv(),
        convex_hull_and_normals(),
        edge_paths_and_curves(),
        cluster_nodes(),
        uv_nodes(),
        distribute_on_faces(),
    ]
}

fn proximity_and_sample_surface() -> Case {
    case(
        "proximity_and_sample_surface",
        two_quads(vec![]),
        vec![
            node(
                "Target",
                "GeometryNodeMeshCube",
                &[],
                vec![value("Size", SocketValue::Vec3([2., 2., 2.]))],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "Prox",
                "GeometryNodeProximity",
                &[("target_element", "FACES")],
                vec![
                    sock("Target", "Geometry"),
                    sock("Group ID", "Int"),
                    sock("Source Position", "Vector"),
                    value("Sample Group ID", SocketValue::Int(0)),
                ],
                vec![
                    sock("Position", "Vector"),
                    sock("Distance", "Float"),
                    sock("Is Valid", "Bool"),
                ],
            ),
            node(
                "Pos",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            node(
                "SampleSurf",
                "GeometryNodeSampleNearestSurface",
                &[("data_type", "FLOAT_VECTOR")],
                vec![
                    sock("Mesh", "Geometry"),
                    sock("Value", "Vector"),
                    sock("Group ID", "Int"),
                    sock("Sample Position", "Vector"),
                    value("Sample Group ID", SocketValue::Int(0)),
                ],
                vec![sock("Value", "Vector"), sock("Is Valid", "Bool")],
            ),
            store("dist", "POINT", "FLOAT", "Float"),
            store("pvalid", "POINT", "BOOLEAN", "Bool"),
            store("surf", "POINT", "FLOAT_VECTOR", "Vector"),
            store("svalid", "POINT", "BOOLEAN", "Bool"),
        ],
        &[
            ("Target.Mesh", "Prox.Target"),
            ("Target.Mesh", "SampleSurf.Mesh"),
            ("Pos.Position", "SampleSurf.Value"),
            ("In.Geometry", "dist.Geometry"),
            ("Prox.Distance", "dist.Value"),
            ("dist.Geometry", "pvalid.Geometry"),
            ("Prox.Is Valid", "pvalid.Value"),
            ("pvalid.Geometry", "surf.Geometry"),
            ("SampleSurf.Value", "surf.Value"),
            ("surf.Geometry", "svalid.Geometry"),
            ("SampleSurf.Is Valid", "svalid.Value"),
            ("svalid.Geometry", "Out.Geometry"),
        ],
    )
}

fn raycast_and_sample_uv() -> Case {
    case(
        "raycast_and_sample_uv",
        two_quads(vec![]),
        vec![
            node(
                "Grid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    value("Size X", SocketValue::Float(4.0)),
                    value("Size Y", SocketValue::Float(4.0)),
                    value("Vertices X", SocketValue::Int(2)),
                    value("Vertices Y", SocketValue::Int(2)),
                ],
                vec![sock("Mesh", "Geometry"), sock("UV Map", "Vector")],
            ),
            node(
                "Pos",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            node(
                "Orig",
                "ShaderNodeVectorMath",
                &[("operation", "ADD")],
                vec![
                    sock("Vector", "Vector"),
                    value("Vector_001", SocketValue::Vec3([0.0, 0.0, 3.0])),
                ],
                vec![sock("Vector", "Vector")],
            ),
            node(
                "Ray",
                "GeometryNodeRaycast",
                &[("data_type", "FLOAT_VECTOR")],
                vec![
                    sock("Target Geometry", "Geometry"),
                    sock("Attribute", "Vector"),
                    value("Interpolation", SocketValue::Str("INTERPOLATED".into())),
                    sock("Source Position", "Vector"),
                    value("Ray Direction", SocketValue::Vec3([0.0, 0.0, -1.0])),
                    value("Ray Length", SocketValue::Float(10.0)),
                ],
                vec![
                    sock("Is Hit", "Bool"),
                    sock("Hit Position", "Vector"),
                    sock("Hit Normal", "Vector"),
                    sock("Hit Distance", "Float"),
                    sock("Attribute", "Vector"),
                ],
            ),
            node(
                "SampleUV",
                "GeometryNodeSampleUVSurface",
                &[("data_type", "FLOAT_VECTOR")],
                vec![
                    sock("Mesh", "Geometry"),
                    sock("Value", "Vector"),
                    sock("Source UV Map", "Vector"),
                    value("Sample UV", SocketValue::Vec3([0.5, 0.5, 0.0])),
                ],
                vec![sock("Value", "Vector"), sock("Is Valid", "Bool")],
            ),
            store("hit", "POINT", "BOOLEAN", "Bool"),
            store("hdist", "POINT", "FLOAT", "Float"),
            store("hattr", "POINT", "FLOAT_VECTOR", "Vector"),
            store("uvok", "POINT", "BOOLEAN", "Bool"),
            store("uvval", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("Pos.Position", "Orig.Vector"),
            ("Grid.Mesh", "Ray.Target Geometry"),
            ("Pos.Position", "Ray.Attribute"),
            ("Orig.Vector", "Ray.Source Position"),
            ("Grid.Mesh", "SampleUV.Mesh"),
            ("Pos.Position", "SampleUV.Value"),
            ("Grid.UV Map", "SampleUV.Source UV Map"),
            ("In.Geometry", "hit.Geometry"),
            ("Ray.Is Hit", "hit.Value"),
            ("hit.Geometry", "hdist.Geometry"),
            ("Ray.Hit Distance", "hdist.Value"),
            ("hdist.Geometry", "hattr.Geometry"),
            ("Ray.Attribute", "hattr.Value"),
            ("hattr.Geometry", "uvok.Geometry"),
            ("SampleUV.Is Valid", "uvok.Value"),
            ("uvok.Geometry", "uvval.Geometry"),
            ("SampleUV.Value", "uvval.Value"),
            ("uvval.Geometry", "Out.Geometry"),
        ],
    )
}

fn convex_hull_and_normals() -> Case {
    case(
        "convex_hull_and_normals",
        two_quads(vec![]),
        vec![
            node(
                "Hull",
                "GeometryNodeConvexHull",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Convex Hull", "Geometry")],
            ),
            node(
                "Sharp",
                "GeometryNodeSetMeshNormal",
                &[("mode", "SHARPNESS")],
                vec![
                    sock("Mesh", "Geometry"),
                    value("Remove Custom", SocketValue::Bool(true)),
                    value("Edge Sharpness", SocketValue::Bool(true)),
                    value("Face Sharpness", SocketValue::Bool(false)),
                ],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "Free",
                "GeometryNodeSetMeshNormal",
                &[("mode", "FREE"), ("domain", "POINT")],
                vec![
                    sock("Mesh", "Geometry"),
                    value("Custom Normal", SocketValue::Vec3([0.0, 0.0, 1.0])),
                ],
                vec![sock("Mesh", "Geometry")],
            ),
            node(
                "N",
                "GeometryNodeInputNormal",
                &[],
                vec![],
                vec![sock("Normal", "Vector")],
            ),
            store("out_n", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("In.Geometry", "Hull.Geometry"),
            ("Hull.Convex Hull", "Sharp.Mesh"),
            ("Sharp.Mesh", "Free.Mesh"),
            ("Free.Mesh", "out_n.Geometry"),
            ("N.Normal", "out_n.Value"),
            ("out_n.Geometry", "Out.Geometry"),
        ],
    )
}

fn edge_paths_and_curves() -> Case {
    case(
        "edge_paths_and_curves",
        two_quads(vec![]),
        vec![
            node(
                "Idx",
                "GeometryNodeInputIndex",
                &[],
                vec![],
                vec![sock("Index", "Int")],
            ),
            node(
                "IsEnd",
                "FunctionNodeCompare",
                &[("data_type", "INT"), ("operation", "EQUAL")],
                vec![sock("A", "Int"), value("B", SocketValue::Int(5))],
                vec![sock("Result", "Bool")],
            ),
            node(
                "IsStart",
                "FunctionNodeCompare",
                &[("data_type", "INT"), ("operation", "EQUAL")],
                vec![sock("A", "Int"), value("B", SocketValue::Int(0))],
                vec![sock("Result", "Bool")],
            ),
            node(
                "Paths",
                "GeometryNodeInputShortestEdgePaths",
                &[],
                vec![
                    sock("End Vertex", "Bool"),
                    value("Edge Cost", SocketValue::Float(1.0)),
                ],
                vec![
                    sock("Next Vertex Index", "Int"),
                    sock("Total Cost", "Float"),
                ],
            ),
            node(
                "PathSel",
                "GeometryNodeEdgePathsToSelection",
                &[],
                vec![
                    sock("Start Vertices", "Bool"),
                    sock("Next Vertex Index", "Int"),
                ],
                vec![sock("Selection", "Bool")],
            ),
            node(
                "ToCurves",
                "GeometryNodeEdgePathsToCurves",
                &[],
                vec![
                    sock("Mesh", "Geometry"),
                    sock("Start Vertices", "Bool"),
                    sock("Next Vertex Index", "Int"),
                ],
                vec![sock("Curves", "Geometry")],
            ),
            store("cost", "POINT", "FLOAT", "Float"),
            store("esel", "EDGE", "BOOLEAN", "Bool"),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
        ],
        &[
            ("Idx.Index", "IsEnd.A"),
            ("Idx.Index", "IsStart.A"),
            ("IsEnd.Result", "Paths.End Vertex"),
            ("IsStart.Result", "PathSel.Start Vertices"),
            ("Paths.Next Vertex Index", "PathSel.Next Vertex Index"),
            ("In.Geometry", "cost.Geometry"),
            ("Paths.Total Cost", "cost.Value"),
            ("cost.Geometry", "esel.Geometry"),
            ("PathSel.Selection", "esel.Value"),
            ("esel.Geometry", "ToCurves.Mesh"),
            ("IsStart.Result", "ToCurves.Start Vertices"),
            ("Paths.Next Vertex Index", "ToCurves.Next Vertex Index"),
            ("esel.Geometry", "Join.Geometry"),
            ("ToCurves.Curves", "Join.Geometry"),
            ("Join.Geometry", "Out.Geometry"),
        ],
    )
}

fn cluster_nodes() -> Case {
    case(
        "cluster_nodes",
        two_quads(vec![]),
        vec![
            node(
                "Conn",
                "GeometryNodeClusterByConnected",
                &[],
                vec![
                    value("Selection", SocketValue::Bool(true)),
                    sock("Position", "Vector"),
                    value("Distance", SocketValue::Float(1.1)),
                ],
                vec![sock("Cluster ID", "Int")],
            ),
            node(
                "Dist",
                "GeometryNodeClusterByDistance",
                &[],
                vec![
                    value("Selection", SocketValue::Bool(true)),
                    value("Group ID", SocketValue::Int(0)),
                    sock("Position", "Vector"),
                    value("Distance", SocketValue::Float(1.1)),
                ],
                vec![sock("Cluster ID", "Int")],
            ),
            store("conn_id", "POINT", "INT", "Int"),
            store("dist_id", "POINT", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "conn_id.Geometry"),
            ("Conn.Cluster ID", "conn_id.Value"),
            ("conn_id.Geometry", "dist_id.Geometry"),
            ("Dist.Cluster ID", "dist_id.Value"),
            ("dist_id.Geometry", "Out.Geometry"),
        ],
    )
}

fn uv_nodes() -> Case {
    case(
        "uv_nodes",
        two_quads(vec![]),
        vec![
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
            ),
            node(
                "Pack",
                "GeometryNodeUVPackIslands",
                &[],
                vec![
                    sock("UV", "Vector"),
                    value("Selection", SocketValue::Bool(true)),
                    value("Margin", SocketValue::Float(0.05)),
                    value("Rotate", SocketValue::Bool(false)),
                    value("Bottom Left", SocketValue::Vec3([0.2, 0.2, 0.0])),
                    value("Top Right", SocketValue::Vec3([0.8, 0.8, 0.0])),
                ],
                vec![sock("UV", "Vector")],
            ),
            node(
                "Tan",
                "GeometryNodeUVTangent",
                &[],
                vec![sock("UV", "Vector")],
                vec![sock("Tangent", "Vector")],
            ),
            store("uv_out", "CORNER", "FLOAT_VECTOR", "Vector"),
            store("tan_out", "CORNER", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("Unwrap.UV", "Pack.UV"),
            ("Pack.UV", "Tan.UV"),
            ("In.Geometry", "uv_out.Geometry"),
            ("Pack.UV", "uv_out.Value"),
            ("uv_out.Geometry", "tan_out.Geometry"),
            ("Tan.Tangent", "tan_out.Value"),
            ("tan_out.Geometry", "Out.Geometry"),
        ],
    )
}

/// Distribute Points on Faces over the corners with x < 1.5 (density 20, seed 3), storing the
/// anonymous Normal output as `n`.
fn distribute_on_faces() -> Case {
    case(
        "distribute_on_faces",
        two_quads(vec![]),
        vec![
            node(
                "Position",
                "GeometryNodeInputPosition",
                &[],
                vec![],
                vec![sock("Position", "Vector")],
            ),
            node(
                "Separate",
                "ShaderNodeSeparateXYZ",
                &[],
                vec![sock("Vector", "Vector")],
                vec![sock("X", "Float"), sock("Y", "Float"), sock("Z", "Float")],
            ),
            node(
                "Less",
                "FunctionNodeCompare",
                &[("data_type", "FLOAT"), ("operation", "LESS_THAN")],
                vec![sock("A", "Float"), value("B", SocketValue::Float(1.5))],
                vec![sock("Result", "Bool")],
            ),
            node(
                "Distribute",
                "GeometryNodeDistributePointsOnFaces",
                &[("distribute_method", "RANDOM")],
                vec![
                    sock("Mesh", "Geometry"),
                    sock("Selection", "Bool"),
                    value("Distance Min", SocketValue::Float(0.0)),
                    value("Density Max", SocketValue::Float(10.0)),
                    value("Density", SocketValue::Float(20.0)),
                    value("Density Factor", SocketValue::Float(1.0)),
                    value("Seed", SocketValue::Int(3)),
                ],
                vec![
                    sock("Points", "Geometry"),
                    sock("Normal", "Vector"),
                    sock("Rotation", "Rotation"),
                ],
            ),
            store("n", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("Position.Position", "Separate.Vector"),
            ("Separate.X", "Less.A"),
            ("Less.Result", "Distribute.Selection"),
            ("In.Geometry", "Distribute.Mesh"),
            ("Distribute.Points", "n.Geometry"),
            ("Distribute.Normal", "n.Value"),
            ("n.Geometry", "Out.Geometry"),
        ],
    )
}
