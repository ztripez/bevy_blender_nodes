//! Spatial proximity and surface-sampling nodes.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![
        proximity_and_sample_surface(),
        raycast_and_sample_uv(),
        convex_hull_and_normals(),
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
