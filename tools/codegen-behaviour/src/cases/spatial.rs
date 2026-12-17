//! Spatial proximity and surface-sampling nodes.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![proximity_and_sample_surface()]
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
