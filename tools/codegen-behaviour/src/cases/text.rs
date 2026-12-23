//! Text layout and string nodes whose input is only known at run time.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{
    BezierPointIr, BezierSplineIr, CurveObjectIr, FontIr, GlyphIr, NodeSocketIr, SocketValue,
};

pub(super) fn all() -> Vec<Case> {
    vec![runtime_string_case(), string_to_curves()]
}

fn text(ident: &str, text: &str) -> NodeSocketIr {
    value(ident, SocketValue::Str(text.to_string()))
}

fn menu(ident: &str, item: &str) -> NodeSocketIr {
    NodeSocketIr {
        default_value: Some(SocketValue::Str(item.to_string())),
        ..sock(ident, "Menu")
    }
}

fn compare(name: &str, b: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    node(
        name,
        "FunctionNodeCompare",
        &[("data_type", "STRING"), ("operation", "EQUAL")],
        vec![sock("A", "String"), text("B", b)],
        vec![sock("Result", "Bool")],
    )
}

fn set_case(name: &str, case: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    node(
        name,
        "FunctionNodeSetStringCase",
        &[],
        vec![sock("String", "String"), menu("Case", case)],
        vec![sock("String", "String")],
    )
}

/// Set String Case and Slice String on a string picked by the face count of the input mesh.
fn runtime_string_case() -> Case {
    let size = node(
        "Size",
        "GeometryNodeAttributeDomainSize",
        &[("component", "MESH")],
        vec![sock("Geometry", "Geometry")],
        vec![sock("Face Count", "Int")],
    );
    case(
        "runtime_string_case",
        two_quads(vec![]),
        vec![
            size,
            node(
                "Pick",
                "GeometryNodeIndexSwitch",
                &[("data_type", "STRING")],
                vec![
                    sock("Index", "Int"),
                    text("Item_0", "x"),
                    text("Item_1", "y"),
                    text("Item_2", "Hello Wörld"),
                ],
                vec![sock("Output", "String")],
            ),
            set_case("Upper", "Uppercase"),
            node(
                "Slice",
                "FunctionNodeSliceString",
                &[],
                vec![
                    sock("String", "String"),
                    value("Position", SocketValue::Int(7)),
                    value("Length", SocketValue::Int(40)),
                ],
                vec![sock("String", "String")],
            ),
            set_case("Lower", "Lowercase"),
            compare("IsUpper", "ÖRLD"),
            compare("IsLower", "hello wörld"),
            store("upper", "POINT", "BOOLEAN", "Bool"),
            store("lower", "POINT", "BOOLEAN", "Bool"),
        ],
        &[
            ("In.Geometry", "Size.Geometry"),
            ("Size.Face Count", "Pick.Index"),
            ("Pick.Output", "Upper.String"),
            ("Upper.String", "Slice.String"),
            ("Slice.String", "IsUpper.A"),
            ("Pick.Output", "Lower.String"),
            ("Lower.String", "IsLower.A"),
            ("In.Geometry", "upper.Geometry"),
            ("IsUpper.Result", "upper.Value"),
            ("upper.Geometry", "lower.Geometry"),
            ("IsLower.Result", "lower.Value"),
            ("lower.Geometry", "Out.Geometry"),
        ],
    )
}

/// A glyph `width` wide. Narrow glyphs are Bezier squares, wide ones poly triangles, and the
/// one in between (the space) has no outline.
fn glyph(width: f32) -> GlyphIr {
    let corner = |x: f32, y: f32| BezierPointIr {
        co: [x, y, 0.0],
        handle_left: [x, y, 0.0],
        handle_right: [x, y, 0.0],
        radius: 1.0,
        ..BezierPointIr::default()
    };
    let splines = if width < 0.3 {
        vec![BezierSplineIr {
            spline_type: Some("BEZIER".into()),
            resolution_u: 12,
            cyclic: true,
            points: vec![
                corner(0.0, 0.0),
                corner(width, 0.0),
                corner(width, 0.7),
                corner(0.0, 0.7),
            ],
            normal_mode: Some("Z_UP".into()),
            ..BezierSplineIr::default()
        }]
    } else if width < 0.4 {
        Vec::new()
    } else {
        vec![BezierSplineIr {
            spline_type: Some("POLY".into()),
            resolution_u: 12,
            cyclic: true,
            points: vec![corner(0.0, 0.0), corner(width, 0.0), corner(width, 0.5)],
            ..BezierSplineIr::default()
        }]
    };
    GlyphIr {
        width: Some(width),
        outline: CurveObjectIr {
            name: String::new(),
            splines,
            ..CurveObjectIr::default()
        },
    }
}

fn text_node(
    name: &str,
    string: &str,
    overflow: &str,
    box_size: [f32; 2],
) -> bevy_blender_nodes_ir::GraphNodeIr {
    let float = |ident: &str, v: f32| value(ident, SocketValue::Float(v));
    node(
        name,
        "GeometryNodeStringToCurves",
        &[],
        vec![
            text("String", string),
            float("Size", 2.0),
            float("Character Spacing", 1.0),
            float("Word Spacing", 1.5),
            float("Line Spacing", 1.0),
            float("Text Box Width", box_size[0]),
            float("Text Box Height", box_size[1]),
            menu("Align X", "Center"),
            menu("Align Y", "Top Baseline"),
            menu("Overflow", overflow),
            menu("Pivot Point", "Top Right"),
            sock("Font", "Font"),
        ],
        vec![
            sock("Curve Instances", "Geometry"),
            sock("Remainder", "String"),
            sock("Line", "Int"),
            sock("Pivot Point", "Vector"),
        ],
    )
}

/// String to Curves with a linked Font node: the instances, their Line and Pivot Point, and the
/// Remainder of a truncated layout.
fn string_to_curves() -> Case {
    let mut font = node(
        "Font",
        "GeometryNodeInputFont",
        &[],
        vec![],
        vec![sock("Font", "Font")],
    );
    font.properties
        .insert("font".to_string(), SocketValue::Str("Squares".to_string()));
    let mut fixture = case(
        "string_to_curves",
        two_quads(vec![]),
        vec![
            font,
            text_node("Text", "ab a\nb", "Overflow", [0.0, 0.0]),
            text_node("Cut", "ab ab ab", "Truncate", [2.4, 5.0]),
            compare("Rest", "ab"),
            store("line", "INSTANCE", "INT", "Int"),
            store("pivot", "INSTANCE", "FLOAT_VECTOR", "Vector"),
            store("rest", "INSTANCE", "BOOLEAN", "Bool"),
        ],
        &[
            ("Font.Font", "Text.Font"),
            ("Font.Font", "Cut.Font"),
            ("Text.Curve Instances", "line.Geometry"),
            ("Text.Line", "line.Value"),
            ("line.Geometry", "pivot.Geometry"),
            ("Text.Pivot Point", "pivot.Value"),
            ("pivot.Geometry", "rest.Geometry"),
            ("Cut.Remainder", "Rest.A"),
            ("Rest.Result", "rest.Value"),
            ("rest.Geometry", "Out.Geometry"),
        ],
    );
    let glyphs = [('a', 0.5), ('b', 0.25), (' ', 0.3)]
        .into_iter()
        .map(|(c, w)| (u32::from(c), glyph(w)))
        .collect();
    fixture.project.fonts.insert(
        "Squares".to_string(),
        FontIr {
            builtin: false,
            ascent: 0.8,
            descent: 0.2,
            glyphs,
        },
    );
    fixture
}
