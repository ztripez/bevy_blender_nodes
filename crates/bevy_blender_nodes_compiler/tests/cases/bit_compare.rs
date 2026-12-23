//! Integer and comparison fields should agree across interpretation and generated Rust.

use super::{eval_and_check_two_stage, link, node, single_node_project, sock};
use bevy_blender_nodes_compiler::{analyze_project, generate_bevy_plugin_crate};
use bevy_blender_nodes_core::AttrValue;
use bevy_blender_nodes_ir::{AttrDomainIr, GraphNodeIr, NodeSocketIr, SocketValue};
use std::path::Path;

fn int(name: &str, value: i32) -> NodeSocketIr {
    sock(name, "NodeSocketInt", Some(SocketValue::Int(value)))
}

fn float(name: &str, value: f32) -> NodeSocketIr {
    sock(name, "NodeSocketFloat", Some(SocketValue::Float(value)))
}

fn probe(function: GraphNodeIr, ty: &str, method: &str) -> AttrValue {
    probe_graph(function, ty, method, |_| {})
}

fn probe_graph(
    function: GraphNodeIr,
    ty: &str,
    method: &str,
    edit: impl FnOnce(&mut bevy_blender_nodes_ir::GeoTreeIr),
) -> AttrValue {
    probe_project(function, ty, method, edit, |_| {})
}

fn probe_project(
    function: GraphNodeIr,
    ty: &str,
    method: &str,
    edit: impl FnOnce(&mut bevy_blender_nodes_ir::GeoTreeIr),
    edit_project: impl FnOnce(&mut bevy_blender_nodes_ir::ProjectIr),
) -> AttrValue {
    let result = &function.outputs[0];
    let geometry = || sock("Geometry", "NodeSocketGeometry", None);
    let mut project = single_node_project(
        "FunctionProbe",
        "GeometryNodeStoreNamedAttribute",
        &[("data_type", SocketValue::Str(ty.into()))],
        vec![
            geometry(),
            sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
            sock(
                "Name",
                "NodeSocketString",
                Some(SocketValue::Str("probe".into())),
            ),
            sock("Value", &result.bl_idname, None),
        ],
        "Geometry",
    );
    let tree = project
        .geo_trees
        .get_mut("ParityTree")
        .unwrap_or_else(|| panic!("fixture geometry tree missing"));
    tree.nodes.push(node(
        "Line",
        "GeometryNodeMeshLine",
        &[],
        vec![int("Count", 2)],
        vec![geometry()],
    ));
    tree.links
        .push(link("Line", "Geometry", "Op", "Geometry", 0));
    tree.links
        .push(link("Fn", &result.identifier, "Op", "Value", 0));
    tree.nodes.push(function);
    edit(tree);
    edit_project(&mut project);
    let geo = eval_and_check_two_stage(&project);
    let files = generate_bevy_plugin_crate(
        &analyze_project(&project),
        "function_probe",
        Path::new("../.."),
    )
    .unwrap_or_else(|e| panic!("code generation failed: {e}"));
    assert!(files.lib_rs.contains(method), "{method}");
    geo.attr_on_domain(AttrDomainIr::Point, "probe", 0)
}

#[test]
fn bit_math_uses_logical_shifts_and_wraps_rotations() {
    for (op, a, b, expected) in [
        ("AND", 6, 3, 2),
        ("OR", 6, 3, 7),
        ("XOR", 6, 3, 5),
        ("NOT", 6, 0, -7),
        ("SHIFT", -1, -1, i32::MAX),
        ("SHIFT", 1, 31, i32::MIN),
        ("SHIFT", 1, 32, 0),
        ("SHIFT", -1, i32::MIN, 0),
        ("ROTATE", 1, -1, i32::MIN),
        ("ROTATE", i32::MIN, 33, 1),
    ] {
        let mut inputs = vec![int("A", a)];
        match op {
            "NOT" => (),
            "SHIFT" | "ROTATE" => inputs.push(int("Shift", b)),
            _ => inputs.push(int("B", b)),
        }
        let function = node(
            "Fn",
            "FunctionNodeBitMath",
            &[("operation", SocketValue::Str(op.into()))],
            inputs,
            vec![int("Value", 0)],
        );
        assert_eq!(
            probe(function, "INT", "IntegerMathOp::Bit"),
            AttrValue::Int(expected),
            "{op}"
        );
    }
}

/// Data type, mode, operation, inputs, expected result and generated method.
type CompareCase = (
    &'static str,
    &'static str,
    &'static str,
    Vec<NodeSocketIr>,
    bool,
    &'static str,
);

fn check_compare<const N: usize>(cases: [CompareCase; N]) {
    for (ty, mode, op, inputs, expected, method) in cases {
        let function = node(
            "Fn",
            "FunctionNodeCompare",
            &[
                ("operation", SocketValue::Str(op.into())),
                ("data_type", SocketValue::Str(ty.into())),
                ("mode", SocketValue::Str(mode.into())),
            ],
            inputs,
            vec![sock("Result", "NodeSocketBool", None)],
        );
        assert_eq!(
            probe(function, "BOOLEAN", method),
            AttrValue::Bool(expected),
            "{ty} {mode} {op}"
        );
    }
}

#[test]
fn compare_preserves_integer_precision() {
    let string = |name, s: &str| sock(name, "NodeSocketString", Some(SocketValue::Str(s.into())));
    check_compare([
        (
            "INT",
            "ELEMENT",
            "GREATER_THAN",
            vec![int("A", 16_777_217), int("B", 16_777_216)],
            true,
            "eval_compare_i32",
        ),
        (
            "FLOAT",
            "ELEMENT",
            "EQUAL",
            vec![float("A", 1.0), float("B", 1.0), float("Epsilon", -0.5)],
            false,
            "eval_compare_f32",
        ),
        (
            "STRING",
            "ELEMENT",
            "NOT_EQUAL",
            vec![string("A", "berry"), string("B", "Berry")],
            true,
            "true",
        ),
    ]);
}

#[test]
fn compare_uses_vector_modes() {
    let vec = |name, v| sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)));
    let ab = || [vec("A", [1.0, 0.0, 0.0]), vec("B", [0.0, 2.0, 0.0])];
    check_compare([
        (
            "VECTOR",
            "ELEMENT",
            "GREATER_THAN",
            ab().to_vec(),
            false,
            "VectorCompareMode::Element",
        ),
        (
            "VECTOR",
            "ELEMENT",
            "NOT_EQUAL",
            ab().to_vec(),
            true,
            "VectorCompareMode::Element",
        ),
        (
            "VECTOR",
            "AVERAGE",
            "LESS_THAN",
            ab().to_vec(),
            true,
            "VectorCompareMode::Average",
        ),
        (
            "VECTOR",
            "LENGTH",
            "LESS_THAN",
            ab().to_vec(),
            true,
            "VectorCompareMode::Length",
        ),
        (
            "VECTOR",
            "DOT_PRODUCT",
            "LESS_THAN",
            vec![ab()[0].clone(), ab()[1].clone(), float("C", 0.5)],
            true,
            "VectorCompareMode::DotProduct",
        ),
        (
            "VECTOR",
            "DIRECTION",
            "EQUAL",
            vec![
                ab()[0].clone(),
                ab()[1].clone(),
                float("Angle", std::f32::consts::FRAC_PI_2),
                float("Epsilon", 1e-5),
            ],
            true,
            "VectorCompareMode::Direction",
        ),
        (
            "RGBA",
            "ELEMENT",
            "DARKER",
            ab().to_vec(),
            true,
            "VectorCompareMode::Luminance",
        ),
    ]);
}

#[test]
fn float_to_int_rounds_negative_ties_away_from_zero() {
    for (mode, method, value, expected) in [
        ("ROUND", ".round()", -2.5, -3),
        ("ROUND", ".round()", 2.5, 3),
        ("FLOOR", ".floor()", -2.1, -3),
        ("CEILING", ".ceil()", -2.9, -2),
        ("TRUNCATE", ".trunc()", -2.9, -2),
    ] {
        let function = node(
            "Fn",
            "FunctionNodeFloatToInt",
            &[("rounding_mode", SocketValue::Str(mode.into()))],
            vec![sock(
                "Float",
                "NodeSocketFloat",
                Some(SocketValue::Float(value)),
            )],
            vec![int("Integer", 0)],
        );
        assert_eq!(probe(function, "INT", method), AttrValue::Int(expected));
    }
}

fn text(id: &str, value: &str) -> NodeSocketIr {
    sock(id, "NodeSocketString", Some(SocketValue::Str(value.into())))
}

#[test]
fn string_graph_folds_into_a_named_attribute_and_unicode_length() {
    let length = node(
        "Fn",
        "FunctionNodeStringLength",
        &[],
        vec![text("String", "")],
        vec![int("Length", 0)],
    );
    let value = probe_graph(length, "INT", "probe", |tree| {
        let input = |name, value: &str| {
            node(
                name,
                "FunctionNodeInputString",
                &[("string", SocketValue::Str(value.into()))],
                vec![],
                vec![text("String", "")],
            )
        };
        let op = |name, kind, inputs| node(name, kind, &[], inputs, vec![text("String", "")]);
        tree.nodes.extend([
            input("Prefix", "pro"),
            input("Suffix", "be"),
            op(
                "Name",
                "GeometryNodeStringJoin",
                vec![text("Delimiter", ""), text("Strings", "")],
            ),
            input("Raw", "  å😀XY  "),
            op("Trim", "FunctionNodeTrimString", vec![text("String", "")]),
            op(
                "Reverse",
                "FunctionNodeReverseString",
                vec![text("String", "")],
            ),
            op(
                "Slice",
                "FunctionNodeSliceString",
                vec![text("String", ""), int("Position", 1), int("Length", 3)],
            ),
            op(
                "Upper",
                "FunctionNodeSetStringCase",
                vec![text("String", "")],
            ),
            op(
                "Replace",
                "FunctionNodeReplaceString",
                vec![
                    text("String", ""),
                    text("Find", "X😀Å"),
                    text("Replace", "é🦀"),
                ],
            ),
            node(
                "Tab",
                "FunctionNodeInputSpecialCharacters",
                &[],
                vec![],
                vec![text("Tab", "")],
            ),
            op(
                "Join",
                "GeometryNodeStringJoin",
                vec![text("Delimiter", ""), text("Strings", "")],
            ),
        ]);
        tree.links.extend([
            link("Suffix", "String", "Name", "Strings", 1),
            link("Prefix", "String", "Name", "Strings", 0),
            link("Name", "String", "Op", "Name", 0),
            link("Raw", "String", "Trim", "String", 0),
            link("Trim", "String", "Reverse", "String", 0),
            link("Reverse", "String", "Slice", "String", 0),
            link("Slice", "String", "Upper", "String", 0),
            link("Upper", "String", "Replace", "String", 0),
            link("Tab", "Tab", "Join", "Delimiter", 0),
            link("Replace", "String", "Join", "Strings", 0),
            link("Suffix", "String", "Join", "Strings", 1),
            link("Join", "String", "Fn", "String", 0),
        ]);
        tree.nodes
            .iter_mut()
            .find(|n| n.name == "Op")
            .unwrap_or_else(|| panic!("missing store"))
            .inputs[2] = text("Name", "unused");
    });
    assert_eq!(value, AttrValue::Int(5));
}

#[test]
fn string_queries_use_character_positions_and_non_overlapping_matches() {
    for (port, expected) in [("First Found", 3), ("Count", 2)] {
        let search = node(
            "Fn",
            "FunctionNodeFindInString",
            &[],
            vec![
                text("String", "éaaaa"),
                text("Search", "aa"),
                text("Mode", "From End"),
            ],
            vec![int(port, 0)],
        );
        assert_eq!(probe(search, "INT", "probe"), AttrValue::Int(expected));
    }
    for (mode, expected) in [
        ("Starts With", false),
        ("Ends With", true),
        ("Contains", true),
    ] {
        let matches = node(
            "Fn",
            "FunctionNodeMatchString",
            &[],
            vec![
                text("String", "café"),
                text("Key", "fé"),
                text("Operation", mode),
            ],
            vec![sock("Result", "NodeSocketBool", None)],
        );
        assert_eq!(
            probe(matches, "BOOLEAN", "probe"),
            AttrValue::Bool(expected)
        );
    }
}

fn split_then_parse(data_type: &str, port: &str, csv: &str) -> AttrValue {
    let parse = node(
        "Fn",
        "FunctionNodeStringToValue",
        &[("data_type", SocketValue::Str(data_type.into()))],
        vec![text("String", ""), int("Base", 16)],
        vec![
            if data_type == "INT" {
                int("Value", 0)
            } else {
                float("Value", 0.0)
            },
            int("Length", 0),
        ],
    );
    let ty = if data_type == "INT" || port == "Length" {
        "INT"
    } else {
        "FLOAT"
    };
    let mut parse = parse;
    parse.outputs.retain(|s| s.identifier == port);
    probe_graph(parse, ty, "volume::split_string", |tree| {
        tree.nodes.extend([
            node(
                "Split",
                "FunctionNodeSplitString",
                &[],
                vec![text("String", csv), text("Separator", ";")],
                vec![text("List", "")],
            ),
            node(
                "Get",
                "GeometryNodeListGetItem",
                &[("socket_type", SocketValue::Str("STRING".into()))],
                vec![text("List", ""), int("Index", 1)],
                vec![text("Value", "")],
            ),
        ]);
        tree.links.extend([
            link("Split", "List", "Get", "List", 0),
            link("Get", "Value", "Fn", "String", 0),
        ]);
    })
}

#[test]
fn split_string_items_parse_like_blender() {
    assert_eq!(
        split_then_parse("FLOAT", "Value", "1;2.5e1x;3"),
        AttrValue::Float(25.0)
    );
    assert_eq!(
        split_then_parse("FLOAT", "Length", "1;2.5e1x;3"),
        AttrValue::Int(5)
    );
    assert_eq!(
        split_then_parse("INT", "Value", "1;fF;3"),
        AttrValue::Int(255)
    );
    assert_eq!(split_then_parse("INT", "Length", ";-7g"), AttrValue::Int(2));
    assert_eq!(
        split_then_parse("FLOAT", "Value", "only"),
        AttrValue::Float(0.0)
    );
}

#[test]
fn constant_string_to_value_folds() {
    let parse = node(
        "Fn",
        "FunctionNodeStringToValue",
        &[],
        vec![text("String", "-0.25e1!")],
        vec![float("Value", 0.0)],
    );
    assert_eq!(probe(parse, "FLOAT", "probe"), AttrValue::Float(-2.5));
}

#[test]
fn enable_output_passes_or_defaults_on_a_single_enable() {
    for (enable, expected) in [(true, 2.5), (false, 0.0)] {
        let gate = node(
            "Fn",
            "NodeEnableOutput",
            &[("data_type", SocketValue::Str("FLOAT".into()))],
            vec![
                sock("Enable", "NodeSocketBool", Some(SocketValue::Bool(enable))),
                float("Value", 2.5),
            ],
            vec![float("Value", 0.0)],
        );
        assert_eq!(probe(gate, "FLOAT", "probe"), AttrValue::Float(expected));
    }
}

fn image_probe(port: &str, interpolation: &str, alpha_mode: &str) -> AttrValue {
    let texture = node(
        "Fn",
        "GeometryNodeImageTexture",
        &[
            ("interpolation", SocketValue::Str(interpolation.into())),
            ("extension", SocketValue::Str("EXTEND".into())),
        ],
        vec![
            sock(
                "Image",
                "NodeSocketImage",
                Some(SocketValue::Str("Pic".into())),
            ),
            sock("Vector", "NodeSocketVector", None),
        ],
        vec![if port == "Alpha" {
            float("Alpha", 0.0)
        } else {
            sock("Color", "NodeSocketColor", None)
        }],
    );
    let ty = if port == "Alpha" {
        "FLOAT"
    } else {
        "FLOAT_VECTOR"
    };
    probe_project(
        texture,
        ty,
        "volume::sample_geo_image",
        |tree| {
            tree.nodes.push(node(
                "UV",
                "FunctionNodeInputVector",
                &[("vector", SocketValue::Vec3([0.5, 0.25, 0.0]))],
                vec![],
                vec![sock("Vector", "NodeSocketVector", None)],
            ));
            tree.links.push(link("UV", "Vector", "Fn", "Vector", 0));
        },
        |project| {
            project.geo_images.insert(
                "Pic".into(),
                bevy_blender_nodes_ir::GeoImageIr {
                    width: 2,
                    height: 1,
                    pixels: vec![1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.5],
                    alpha_mode: alpha_mode.into(),
                    has_alpha: true,
                    frame_count: 1,
                    fps: 0.0,
                },
            );
        },
    )
}

#[test]
fn geometry_image_texture_samples_exported_pixels() {
    assert_eq!(
        image_probe("Alpha", "Linear", "PREMUL"),
        AttrValue::Float(0.75)
    );
    assert_eq!(
        image_probe("Alpha", "Closest", "NONE"),
        AttrValue::Float(1.0)
    );
    assert_eq!(
        image_probe("Color", "Closest", "STRAIGHT"),
        AttrValue::Vec3(bevy_math::Vec3::new(0.0, 0.5, 0.0))
    );
}

#[test]
fn runtime_string_compare_checks_split_items() {
    for (operation, expected) in [("EQUAL", true), ("NOT_EQUAL", false)] {
        let compare = node(
            "Fn",
            "FunctionNodeCompare",
            &[
                ("data_type", SocketValue::Str("STRING".into())),
                ("operation", SocketValue::Str(operation.into())),
            ],
            vec![text("A", ""), text("B", "é b")],
            vec![sock("Result", "NodeSocketBool", None)],
        );
        let value = probe_graph(compare, "BOOLEAN", "as_string() ==", |tree| {
            tree.nodes.extend([
                node(
                    "Split",
                    "FunctionNodeSplitString",
                    &[],
                    vec![text("String", "a;é b"), text("Separator", ";")],
                    vec![text("List", "")],
                ),
                node(
                    "Get",
                    "GeometryNodeListGetItem",
                    &[("socket_type", SocketValue::Str("STRING".into()))],
                    vec![text("List", ""), int("Index", 1)],
                    vec![text("Value", "")],
                ),
            ]);
            tree.links.extend([
                link("Split", "List", "Get", "List", 0),
                link("Get", "Value", "Fn", "A", 0),
            ]);
        });
        assert_eq!(value, AttrValue::Bool(expected), "{operation}");
    }
}
