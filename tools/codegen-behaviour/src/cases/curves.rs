//! Curve setters and curve field inputs.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        curve_handles(),
        curve_nurbs(),
        interpolate(),
        offset_only(),
        star_outer_points(),
    ]
}

fn vector(ident: &str, x: f32, y: f32) -> bevy_blender_nodes_ir::NodeSocketIr {
    value(ident, SocketValue::Vec3([x, y, 0.]))
}

/// Star's `Outer Points` selection, stored as `outer`; the node's own selection attribute
/// stays anonymous.
fn star_outer_points() -> Case {
    case(
        "star_outer_points",
        two_quads(vec![]),
        vec![
            node(
                "Star",
                "GeometryNodeCurveStar",
                &[],
                vec![
                    value("Points", SocketValue::Int(3)),
                    value("Inner Radius", SocketValue::Float(1.0)),
                    value("Outer Radius", SocketValue::Float(2.0)),
                    value("Twist", SocketValue::Float(0.0)),
                ],
                vec![sock("Curve", "Geometry"), sock("Outer Points", "Bool")],
            ),
            store("outer", "POINT", "BOOLEAN", "Bool"),
        ],
        &[
            ("Star.Curve", "outer.Geometry"),
            ("Star.Outer Points", "outer.Value"),
            ("outer.Geometry", "Out.Geometry"),
        ],
    )
}

/// An arch from the origin to `(3, 0, 0)`.
fn bezier() -> GraphNodeIr {
    node(
        "Source",
        "GeometryNodeCurvePrimitiveBezierSegment",
        &[],
        vec![
            value("Resolution", SocketValue::Int(4)),
            vector("Start", 0., 0.),
            vector("Start Handle", 0., 1.),
            vector("End Handle", 3., 1.),
            vector("End", 3., 0.),
        ],
        vec![sock("Curve", "Geometry")],
    )
}

/// A curve setter whose geometry sockets are called `socket`.
fn setter(
    name: &str,
    kind: &str,
    socket: &str,
    props: &[(&str, &str)],
    mut inputs: Vec<bevy_blender_nodes_ir::NodeSocketIr>,
) -> GraphNodeIr {
    inputs.insert(0, sock(socket, "Geometry"));
    node(name, kind, props, inputs, vec![sock(socket, "Geometry")])
}

/// Set Position with only an offset and a selection, on a curve.
fn offset_only() -> Case {
    case(
        "curve_offset",
        two_quads(vec![]),
        vec![
            bezier(),
            node(
                "Set",
                "GeometryNodeSetPosition",
                &[],
                vec![
                    sock("Geometry", "Geometry"),
                    value("Selection", SocketValue::Bool(false)),
                    vector("Offset", 0., 1.),
                ],
                vec![sock("Geometry", "Geometry")],
            ),
            node(
                "Lift",
                "GeometryNodeSetPosition",
                &[],
                vec![sock("Geometry", "Geometry"), vector("Offset", 0., 1.)],
                vec![sock("Geometry", "Geometry")],
            ),
        ],
        &[
            ("Source.Curve", "Set.Geometry"),
            ("Set.Geometry", "Lift.Geometry"),
            ("Lift.Geometry", "Out.Geometry"),
        ],
    )
}

/// One child curve per input point, blended from a single Bezier guide.
fn interpolate() -> Case {
    case(
        "interpolate_curves",
        two_quads(vec![]),
        vec![
            bezier(),
            node(
                "Interpolate",
                "GeometryNodeInterpolateCurves",
                &[],
                vec![
                    sock("Guide Curves", "Geometry"),
                    sock("Points", "Geometry"),
                    value("Max Neighbors", SocketValue::Int(4)),
                ],
                vec![
                    sock("Curves", "Geometry"),
                    sock("Closest Index", "Int"),
                    sock("Closest Weight", "Float"),
                ],
            ),
            store("weight", "CURVE", "FLOAT", "Float"),
        ],
        &[
            ("Source.Curve", "Interpolate.Guide Curves"),
            ("In.Geometry", "Interpolate.Points"),
            ("Interpolate.Curves", "weight.Geometry"),
            ("Interpolate.Closest Weight", "weight.Value"),
            ("weight.Geometry", "Out.Geometry"),
        ],
    )
}

fn curve_handles() -> Case {
    case(
        "curve_handles",
        two_quads(vec![]),
        vec![
            bezier(),
            setter(
                "Move",
                "GeometryNodeSetCurveHandlePositions",
                "Curve",
                &[("mode", "RIGHT")],
                vec![vector("Offset", 1., 0.)],
            ),
            setter(
                "Kind",
                "GeometryNodeCurveSetHandles",
                "Curve",
                &[("mode", "LEFT"), ("handle_type", "VECTOR")],
                vec![],
            ),
            node(
                "Handles",
                "GeometryNodeInputCurveHandlePositions",
                &[],
                vec![value("Relative", SocketValue::Bool(true))],
                vec![sock("Left", "Vector"), sock("Right", "Vector")],
            ),
            node(
                "Vector",
                "GeometryNodeCurveHandleTypeSelection",
                &[("mode", "LEFT"), ("handle_type", "VECTOR")],
                vec![],
                vec![sock("Selection", "Bool")],
            ),
            node(
                "Tangent",
                "GeometryNodeInputTangent",
                &[],
                vec![],
                vec![sock("Tangent", "Vector")],
            ),
            node(
                "Points",
                "GeometryNodePointsOfCurve",
                &[],
                vec![
                    value("Sort Index", SocketValue::Int(1)),
                    sock("Weights", "Float"),
                ],
                vec![sock("Point Index", "Int"), sock("Total", "Int")],
            ),
            store("right", "POINT", "FLOAT_VECTOR", "Vector"),
            store("vector", "POINT", "BOOLEAN", "Bool"),
            store("tangent", "POINT", "FLOAT_VECTOR", "Vector"),
            store("sorted", "POINT", "INT", "Int"),
        ],
        &[
            ("Source.Curve", "Move.Curve"),
            ("Move.Curve", "Kind.Curve"),
            ("Kind.Curve", "right.Geometry"),
            ("Handles.Right", "right.Value"),
            ("right.Geometry", "vector.Geometry"),
            ("Vector.Selection", "vector.Value"),
            ("vector.Geometry", "tangent.Geometry"),
            ("Tangent.Tangent", "tangent.Value"),
            ("tangent.Geometry", "sorted.Geometry"),
            ("Points.Point Index", "sorted.Value"),
            ("sorted.Geometry", "Out.Geometry"),
        ],
    )
}

fn curve_nurbs() -> Case {
    case(
        "curve_nurbs",
        two_quads(vec![]),
        vec![
            bezier(),
            setter(
                "Convert",
                "GeometryNodeCurveSplineType",
                "Curve",
                &[("spline_type", "NURBS")],
                vec![],
            ),
            setter(
                "Order",
                "GeometryNodeSetNURBSOrder",
                "Curves",
                &[],
                vec![value("Order", SocketValue::Int(3))],
            ),
            setter(
                "Weight",
                "GeometryNodeSetNURBSWeight",
                "Curves",
                &[],
                vec![value("Weight", SocketValue::Float(2.0))],
            ),
            setter(
                "Normal",
                "GeometryNodeSetCurveNormal",
                "Curve",
                &[],
                vec![
                    value("Mode", SocketValue::Str("FREE".into())),
                    vector("Normal", 0., 1.),
                ],
            ),
        ],
        &[
            ("Source.Curve", "Convert.Curve"),
            ("Convert.Curve", "Order.Curves"),
            ("Order.Curves", "Weight.Curves"),
            ("Weight.Curves", "Normal.Curve"),
            ("Normal.Curve", "Out.Geometry"),
        ],
    )
}
