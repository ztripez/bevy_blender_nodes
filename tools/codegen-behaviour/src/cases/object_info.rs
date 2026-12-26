//! Object Info transform outputs and empty targets.

use super::{Case, attribute, case, node, sock, two_quads};
use bevy_blender_nodes_ir::{
    AttrDomainIr, AttributeValuesIr, BezierPointIr, BezierSplineIr, CurveObjectIr, SocketValue,
};

pub(super) fn all() -> Vec<Case> {
    vec![object_info_transform(), object_info_curves()]
}

/// Object Info node reading `target`, with only a Geometry output.
fn info_of(target: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    let mut info = node(
        "Info",
        "GeometryNodeObjectInfo",
        &[("transform_space", "ORIGINAL")],
        vec![],
        vec![sock("Geometry", "Geometry")],
    );
    info.properties.insert(
        "object_name".to_string(),
        SocketValue::Str(target.to_string()),
    );
    info
}

/// Object Info on a `CURVES` target: a poly and a Catmull-Rom curve with a point and a curve
/// attribute, which travel with the curves.
fn object_info_curves() -> Case {
    let spline = |kind: &str, cyclic, points: &[[f32; 3]]| BezierSplineIr {
        spline_type: Some(kind.to_string()),
        resolution_u: 12,
        cyclic,
        points: points
            .iter()
            .map(|&co| BezierPointIr {
                co,
                handle_left: co,
                handle_right: co,
                radius: 0.5,
                ..BezierPointIr::default()
            })
            .collect(),
        ..BezierSplineIr::default()
    };
    let mut base = case(
        "object_info_curves",
        two_quads(vec![]),
        vec![info_of("Strands")],
        &[("Info.Geometry", "Out.Geometry")],
    );
    base.project.referenced_curves.insert(
        "Strands".to_string(),
        CurveObjectIr {
            material_slots: vec![],
            without_radius: false,
            name: "Strands".to_string(),
            splines: vec![
                spline("POLY", false, &[[0., 0., 0.], [1., 0., 0.], [1., 1., 0.]]),
                spline(
                    "CATMULL_ROM",
                    true,
                    &[[0., 0., 1.], [0., 0., 2.], [1., 0., 2.]],
                ),
            ],
            attributes: vec![
                attribute(
                    "weight",
                    AttrDomainIr::Point,
                    AttributeValuesIr::Float(vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6]),
                ),
                attribute(
                    "group",
                    AttrDomainIr::Curve,
                    AttributeValuesIr::Int(vec![7, 9]),
                ),
            ],
        },
    );
    base
}

/// Object Info on an empty `Target`, whose world matrix scales by 2 and translates by
/// (1, 2, 3). Its Location offsets every point and its Scale is stored; joining its
/// geometry adds nothing.
fn object_info_transform() -> Case {
    let mut info = node(
        "Info",
        "GeometryNodeObjectInfo",
        &[("transform_space", "ORIGINAL")],
        vec![],
        vec![
            sock("Transform", "Matrix"),
            sock("Location", "Vector"),
            sock("Rotation", "Rotation"),
            sock("Scale", "Vector"),
            sock("Geometry", "Geometry"),
        ],
    );
    info.properties.insert(
        "object_name".to_string(),
        SocketValue::Str("Target".to_string()),
    );
    let mut base = case(
        "object_info_transform",
        two_quads(vec![]),
        vec![
            info,
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![sock("Geometry", "Geometry")],
                vec![sock("Geometry", "Geometry")],
            ),
            node(
                "Move",
                "GeometryNodeSetPosition",
                &[],
                vec![sock("Geometry", "Geometry"), sock("Offset", "Vector")],
                vec![sock("Geometry", "Geometry")],
            ),
            super::store("scale", "POINT", "FLOAT_VECTOR", "Vector"),
        ],
        &[
            ("In.Geometry", "Join.Geometry"),
            ("Info.Geometry", "Join.Geometry"),
            ("Join.Geometry", "Move.Geometry"),
            ("Info.Location", "Move.Offset"),
            ("Move.Geometry", "scale.Geometry"),
            ("Info.Scale", "scale.Value"),
            ("scale.Geometry", "Out.Geometry"),
        ],
    );
    base.project.object_world_transforms.insert(
        "Target".to_string(),
        [
            2., 0., 0., 0., 0., 2., 0., 0., 0., 0., 2., 0., 1., 2., 3., 1.,
        ],
    );
    base
}
