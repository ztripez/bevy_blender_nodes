//! Modifier output attributes: root group output fields stored by name on the result.

use super::{Case, attribute, case, node, read, sock, two_quads};
use bevy_blender_nodes_ir::{AttrDomainIr, AttributeValuesIr, OutputAttributeIr};

pub(super) fn all() -> Vec<Case> {
    vec![output_attribute_corner(), output_attributes_staged()]
}

/// Adds field outputs `(identifier, socket type, attribute name, domain)` to the group output
/// node `Out` and stores each one as a modifier output attribute.
fn with_outputs(mut case: Case, outputs: &[(&str, &str, &str, AttrDomainIr)]) -> Case {
    let tree = case.project.geo_trees.get_mut("Tree");
    if let Some(out) = tree.and_then(|t| t.nodes.iter_mut().find(|n| n.name == "Out")) {
        for (identifier, ty, _, _) in outputs {
            out.inputs.push(sock(identifier, ty));
        }
    }
    case.project.output_attributes = outputs
        .iter()
        .map(|(identifier, ty, name, domain)| OutputAttributeIr {
            identifier: (*identifier).to_string(),
            attribute_name: (*name).to_string(),
            domain: *domain,
            socket_type: format!("NodeSocket{ty}"),
        })
        .collect();
    case
}

/// A point field (position x) stored on the corner domain as `corner_x`.
fn output_attribute_corner() -> Case {
    let base = case(
        "output_attribute_corner",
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
        ],
        &[
            ("In.Geometry", "Out.Geometry"),
            ("Position.Position", "Separate.Vector"),
            ("Separate.X", "Out.Output_2"),
        ],
    );
    with_outputs(
        base,
        &[("Output_2", "Float", "corner_x", AttrDomainIr::Corner)],
    )
}

/// Output `a` overwrites the input attribute `a` with the index while output `b` reads `a`:
/// Blender evaluates both before storing either, so `b` keeps the input values.
fn output_attributes_staged() -> Case {
    let input = attribute(
        "a",
        AttrDomainIr::Point,
        AttributeValuesIr::Int(vec![10, 11, 12, 13, 14, 15]),
    );
    let base = case(
        "output_attributes_staged",
        two_quads(vec![input]),
        vec![
            node(
                "Index",
                "GeometryNodeInputIndex",
                &[],
                vec![],
                vec![sock("Index", "Int")],
            ),
            read("a", "INT", "Int"),
        ],
        &[
            ("In.Geometry", "Out.Geometry"),
            ("Index.Index", "Out.Output_2"),
            ("a.Attribute", "Out.Output_3"),
        ],
    );
    with_outputs(
        base,
        &[
            ("Output_2", "Int", "a", AttrDomainIr::Point),
            ("Output_3", "Int", "b", AttrDomainIr::Point),
        ],
    )
}
