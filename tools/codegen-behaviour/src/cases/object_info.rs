//! Object Info transform outputs and empty targets.

use super::{Case, case, node, sock, two_quads};
use bevy_blender_nodes_ir::SocketValue;

pub(super) fn all() -> Vec<Case> {
    vec![object_info_transform()]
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
