//! Attribute Statistic over more than one component.

use super::{Case, case, node, sock, store, two_quads};

pub(super) fn all() -> Vec<Case> {
    vec![vector_statistic()]
}

/// The largest position is taken per component.
fn vector_statistic() -> Case {
    case(
        "vector_statistic",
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
                "Statistic",
                "GeometryNodeAttributeStatistic",
                &[("data_type", "FLOAT_VECTOR"), ("domain", "POINT")],
                vec![
                    sock("Geometry", "Geometry"),
                    sock("Selection", "Bool"),
                    sock("Attribute", "Vector"),
                ],
                vec![sock("Max", "Vector")],
            ),
            store("largest", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("In.Geometry", "Statistic.Geometry"),
            ("Position.Position", "Statistic.Attribute"),
            ("In.Geometry", "largest.Geometry"),
            ("Statistic.Max", "largest.Value"),
            ("largest.Geometry", "Out.Geometry"),
        ],
    )
}
