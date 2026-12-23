//! Colors with alpha.

use super::{Case, case, node, read, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{ColorRampIr, ColorRampStopIr, GraphNodeIr, NodeSocketIr, SocketValue};

pub(super) fn all() -> Vec<Case> {
    vec![color_alpha(), color_mix_alpha()]
}

/// Unlinked color input holding `rgba`.
fn color(ident: &str, rgba: [f32; 4]) -> NodeSocketIr {
    NodeSocketIr {
        default_value: Some(SocketValue::Vec4(rgba)),
        ..sock(ident, "Color")
    }
}

/// `ShaderNodeMix` on colors with blend mode `blend` and factor 0.5.
fn mix(name: &str, blend: &str, b: [f32; 4]) -> GraphNodeIr {
    node(
        name,
        "ShaderNodeMix",
        &[("data_type", "RGBA"), ("blend_type", blend)],
        vec![
            value("Factor_Float", SocketValue::Float(0.5)),
            sock("A_Color", "Color"),
            color("B_Color", b),
        ],
        vec![sock("Result_Color", "Color")],
    )
}

/// The alpha of a color Mix (interpolated by `MIX`, taken from `A` by `ADD`) and of a
/// Color Ramp whose stops are not opaque; Gamma keeps the input alpha.
fn color_mix_alpha() -> Case {
    let alpha_of = |name: &str| {
        node(
            name,
            "FunctionNodeSeparateColor",
            &[("mode", "RGB")],
            vec![sock("Color", "Color")],
            vec![sock("Alpha", "Float")],
        )
    };
    let mut source = node(
        "Source",
        "FunctionNodeInputColor",
        &[],
        vec![],
        vec![sock("Color", "Color")],
    );
    source.properties.insert(
        "value".to_string(),
        SocketValue::Vec4([0.2, 0.4, 0.6, 0.25]),
    );
    let mut ramp = node(
        "Ramp",
        "ShaderNodeValToRGB",
        &[],
        vec![value("Fac", SocketValue::Float(0.25))],
        vec![sock("Color", "Color"), sock("Alpha", "Float")],
    );
    ramp.color_ramp = Some(ColorRampIr {
        interpolation: "LINEAR".to_string(),
        stops: [(0.0, [0.0; 4]), (1.0, [1.0; 4])]
            .map(|(position, color)| ColorRampStopIr { position, color })
            .to_vec(),
    });
    case(
        "color_mix_alpha",
        two_quads(vec![]),
        vec![
            source,
            mix("Blend", "MIX", [1., 1., 1., 0.75]),
            mix("Add", "ADD", [1., 1., 1., 0.75]),
            alpha_of("BlendAlpha"),
            alpha_of("AddAlpha"),
            store("mixed", "POINT", "FLOAT", "Float"),
            store("added", "POINT", "FLOAT", "Float"),
            ramp,
            alpha_of("RampColorAlpha"),
            store("ramp_alpha", "POINT", "FLOAT", "Float"),
            store("ramp_color_alpha", "POINT", "FLOAT", "Float"),
            node(
                "Gamma",
                "ShaderNodeGamma",
                &[],
                vec![
                    sock("Color", "Color"),
                    value("Gamma", SocketValue::Float(2.0)),
                ],
                vec![sock("Color", "Color")],
            ),
            alpha_of("GammaAlpha"),
            store("gamma_alpha", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("Source.Color", "Blend.A_Color"),
            ("Source.Color", "Add.A_Color"),
            ("Blend.Result_Color", "BlendAlpha.Color"),
            ("Add.Result_Color", "AddAlpha.Color"),
            ("In.Geometry", "mixed.Geometry"),
            ("BlendAlpha.Alpha", "mixed.Value"),
            ("mixed.Geometry", "added.Geometry"),
            ("AddAlpha.Alpha", "added.Value"),
            ("added.Geometry", "ramp_alpha.Geometry"),
            ("Ramp.Alpha", "ramp_alpha.Value"),
            ("ramp_alpha.Geometry", "ramp_color_alpha.Geometry"),
            ("Ramp.Color", "RampColorAlpha.Color"),
            ("RampColorAlpha.Alpha", "ramp_color_alpha.Value"),
            ("ramp_color_alpha.Geometry", "gamma_alpha.Geometry"),
            ("Source.Color", "Gamma.Color"),
            ("Gamma.Color", "GammaAlpha.Color"),
            ("GammaAlpha.Alpha", "gamma_alpha.Value"),
            ("gamma_alpha.Geometry", "Out.Geometry"),
        ],
    )
}

/// A color with a linked alpha of 0.25 stored, read back and split again.
fn color_alpha() -> Case {
    let float = |ident: &str, v: f32| value(ident, SocketValue::Float(v));
    let mut read_back = read("col", "FLOAT_COLOR", "Color");
    read_back.name = "Read".to_string();
    case(
        "color_alpha",
        two_quads(vec![]),
        vec![
            node(
                "Quarter",
                "ShaderNodeValue",
                &[],
                vec![],
                vec![float("Value", 0.25)],
            ),
            node(
                "Combine",
                "FunctionNodeCombineColor",
                &[("mode", "RGB")],
                vec![
                    float("Red", 0.1),
                    float("Green", 0.2),
                    float("Blue", 0.3),
                    sock("Alpha", "Float"),
                ],
                vec![sock("Color", "Color")],
            ),
            node(
                "Pick",
                "GeometryNodeSwitch",
                &[("input_type", "RGBA")],
                vec![
                    value("Switch", SocketValue::Bool(true)),
                    sock("False", "Color"),
                    sock("True", "Color"),
                ],
                vec![sock("Output", "Color")],
            ),
            store("col", "POINT", "FLOAT_COLOR", "Color"),
            read_back,
            node(
                "Split",
                "FunctionNodeSeparateColor",
                &[("mode", "RGB")],
                vec![sock("Color", "Color")],
                vec![
                    sock("Red", "Float"),
                    sock("Green", "Float"),
                    sock("Blue", "Float"),
                    sock("Alpha", "Float"),
                ],
            ),
            store("alpha", "POINT", "FLOAT", "Float"),
        ],
        &[
            ("Quarter.Value", "Combine.Alpha"),
            ("Combine.Color", "Pick.True"),
            ("In.Geometry", "col.Geometry"),
            ("Pick.Output", "col.Value"),
            ("col.Geometry", "alpha.Geometry"),
            ("Read.Attribute", "Split.Color"),
            ("Split.Alpha", "alpha.Value"),
            ("alpha.Geometry", "Out.Geometry"),
        ],
    )
}
