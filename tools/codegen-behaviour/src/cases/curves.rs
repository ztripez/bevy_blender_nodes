//! Curve setters and curve field inputs.

use super::{Case, case, node, read, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![
        curve_handles(),
        curve_nurbs(),
        fillet_fields(),
        interpolate(),
        offset_only(),
        star_outer_points(),
        sweep_scale(),
        sweep_named_radius(),
        stored_tilt(),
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

/// `Index * factor + offset`, a float field called `name`.
fn index_field(name: &str, factor: f32, offset: f32) -> GraphNodeIr {
    node(
        name,
        "ShaderNodeMath",
        &[("operation", "MULTIPLY_ADD")],
        vec![
            sock("Value", "Float"),
            value("Value_001", SocketValue::Float(factor)),
            value("Value_002", SocketValue::Float(offset)),
        ],
        vec![sock("Value", "Float")],
    )
}

fn index() -> GraphNodeIr {
    let output = vec![sock("Index", "Int")];
    node("Index", "GeometryNodeInputIndex", &[], vec![], output)
}

/// A 2 x 2 square.
fn square() -> GraphNodeIr {
    node(
        "Square",
        "GeometryNodeCurvePrimitiveQuadrilateral",
        &[("mode", "RECTANGLE")],
        vec![
            value("Width", SocketValue::Float(2.0)),
            value("Height", SocketValue::Float(2.0)),
        ],
        vec![sock("Curve", "Geometry")],
    )
}

fn curve_to_mesh(inputs: Vec<bevy_blender_nodes_ir::NodeSocketIr>) -> GraphNodeIr {
    let output = vec![sock("Mesh", "Geometry")];
    node("Mesh", "GeometryNodeCurveToMesh", &[], inputs, output)
}

/// Curve to Mesh with a scale field, on a line whose radius must have no effect.
fn sweep_scale() -> Case {
    case(
        "sweep_scale",
        two_quads(vec![]),
        vec![
            line(),
            setter(
                "Thick",
                "GeometryNodeSetCurveRadius",
                "Curve",
                &[],
                vec![value("Radius", SocketValue::Float(7.0))],
            ),
            square(),
            index(),
            index_field("Scale", 0.3, 0.2),
            curve_to_mesh(vec![
                sock("Curve", "Geometry"),
                sock("Profile Curve", "Geometry"),
                sock("Scale", "Float"),
                value("Fill Caps", SocketValue::Bool(false)),
            ]),
        ],
        &[
            ("Line.Curve", "Thick.Curve"),
            ("Thick.Curve", "Mesh.Curve"),
            ("Square.Curve", "Mesh.Profile Curve"),
            ("Index.Index", "Scale.Value"),
            ("Scale.Value", "Mesh.Scale"),
            ("Mesh.Mesh", "Out.Geometry"),
        ],
    )
}

fn line() -> GraphNodeIr {
    node(
        "Line",
        "GeometryNodeCurvePrimitiveLine",
        &[("mode", "POINTS")],
        vec![vector("Start", 0., 0.), vector("End", 0., 3.)],
        vec![sock("Curve", "Geometry")],
    )
}

/// How Blender upgrades files from before the Scale input: the scale is the named attribute
/// `radius` where that exists, and otherwise one. The first line has no radius.
fn sweep_named_radius() -> Case {
    let mut radius = read("radius", "FLOAT", "Float");
    radius.name = "Radius".into();
    radius.outputs.push(sock("Exists", "Bool"));
    let size = node(
        "Size",
        "GeometryNodeSwitch",
        &[("input_type", "FLOAT")],
        vec![
            sock("Switch", "Bool"),
            value("False", SocketValue::Float(1.0)),
            sock("True", "Float"),
        ],
        vec![sock("Output", "Float")],
    );
    let sweep = |name: &str| GraphNodeIr {
        name: name.into(),
        ..curve_to_mesh(vec![
            sock("Curve", "Geometry"),
            sock("Profile Curve", "Geometry"),
            sock("Scale", "Float"),
            value("Fill Caps", SocketValue::Bool(false)),
        ])
    };
    let join = node(
        "Join",
        "GeometryNodeJoinGeometry",
        &[],
        vec![sock("Geometry", "Geometry")],
        vec![sock("Geometry", "Geometry")],
    );
    case(
        "sweep_named_radius",
        two_quads(vec![]),
        vec![
            line(),
            square(),
            index(),
            index_field("Ramp", 0.3, 0.2),
            store("radius", "POINT", "FLOAT", "Float"),
            radius,
            size,
            sweep("Plain"),
            sweep("Stored"),
            join,
        ],
        &[
            ("Radius.Exists", "Size.Switch"),
            ("Radius.Attribute", "Size.True"),
            ("Line.Curve", "Plain.Curve"),
            ("Square.Curve", "Plain.Profile Curve"),
            ("Size.Output", "Plain.Scale"),
            ("Index.Index", "Ramp.Value"),
            ("Line.Curve", "radius.Geometry"),
            ("Ramp.Value", "radius.Value"),
            ("radius.Geometry", "Stored.Curve"),
            ("Square.Curve", "Stored.Profile Curve"),
            ("Size.Output", "Stored.Scale"),
            ("Plain.Mesh", "Join.Geometry"),
            ("Stored.Mesh", "Join.Geometry"),
            ("Join.Geometry", "Out.Geometry"),
        ],
    )
}

/// The named attribute `tilt`, stored on the first two corners of a square only.
fn stored_tilt() -> Case {
    let early = node(
        "Early",
        "FunctionNodeCompare",
        &[("data_type", "INT"), ("operation", "LESS_THAN")],
        vec![sock("A_INT", "Int"), value("B_INT", SocketValue::Int(2))],
        vec![sock("Result", "Bool")],
    );
    let mut tilt = store("tilt", "POINT", "FLOAT", "Float");
    tilt.inputs.push(sock("Selection", "Bool"));
    case(
        "stored_tilt",
        two_quads(vec![]),
        vec![
            square(),
            index(),
            index_field("Ramp", 0.3, 0.2),
            early,
            tilt,
        ],
        &[
            ("Square.Curve", "tilt.Geometry"),
            ("Index.Index", "Ramp.Value"),
            ("Index.Index", "Early.A_INT"),
            ("Early.Result", "tilt.Selection"),
            ("Ramp.Value", "tilt.Value"),
            ("tilt.Geometry", "Out.Geometry"),
        ],
    )
}

/// Fillet Curve in Poly mode with radius and count fields on the four corners of a square. The
/// count of the first two corners is below one.
fn fillet_fields() -> Case {
    case(
        "fillet_fields",
        two_quads(vec![]),
        vec![
            square(),
            index(),
            index_field("Radius", 0.1, 0.1),
            index_field("Count", 1.0, -1.0),
            node(
                "Fillet",
                "GeometryNodeFilletCurve",
                &[],
                vec![
                    sock("Curve", "Geometry"),
                    sock("Radius", "Float"),
                    value("Limit Radius", SocketValue::Bool(false)),
                    value("Mode", SocketValue::Str("Poly".into())),
                    sock("Count", "Int"),
                ],
                vec![sock("Curve", "Geometry")],
            ),
            curve_to_mesh(vec![sock("Curve", "Geometry")]),
        ],
        &[
            ("Square.Curve", "Fillet.Curve"),
            ("Index.Index", "Radius.Value"),
            ("Index.Index", "Count.Value"),
            ("Radius.Value", "Fillet.Radius"),
            ("Count.Value", "Fillet.Count"),
            ("Fillet.Curve", "Mesh.Curve"),
            ("Mesh.Mesh", "Out.Geometry"),
        ],
    )
}
