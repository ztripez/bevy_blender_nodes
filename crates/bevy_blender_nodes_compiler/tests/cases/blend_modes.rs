//! Shared Blender Mix and curve probes covering material and geometry lowering.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, eval_full_geometry, generate_bevy_plugin_crate,
};
use bevy_blender_nodes_ir::{
    AlphaModeIr, CurveMapIr, GeoTreeIr, GraphNodeIr, MaterialIr, ProjectIr, RawShaderTreeIr,
    SocketValue,
};
use bevy_math::Vec3;
use openpbr_core::{SurfaceSampleCtx, math::eval_input_vec3};
use std::{collections::BTreeMap, path::Path};

fn mix_project(mode: &str, legacy: bool, t: f32, clamp: bool) -> ProjectIr {
    let (kind, fac, a, b, result, clamp_key) = if legacy {
        (
            "ShaderNodeMixRGB",
            "Fac",
            "Color1",
            "Color2",
            "Color",
            "use_clamp",
        )
    } else {
        (
            "ShaderNodeMix",
            "Factor",
            "A",
            "B",
            "Result",
            "clamp_result",
        )
    };
    let mut props = vec![
        ("blend_type", SocketValue::Str(mode.into())),
        (clamp_key, SocketValue::Bool(clamp)),
    ];
    if !legacy {
        props.push(("data_type", SocketValue::Str("RGBA".into())));
        props.push(("clamp_factor", SocketValue::Bool(false)));
    }
    let mix = node(
        "Mix",
        kind,
        &props,
        vec![
            sock(fac, "NodeSocketFloatFactor", Some(SocketValue::Float(t))),
            sock(
                a,
                "NodeSocketColor",
                Some(SocketValue::Vec4([0.18, 0.67, 0.35, 1.0])),
            ),
            sock(
                b,
                "NodeSocketColor",
                Some(SocketValue::Vec4([0.83, 0.24, 0.72, 1.0])),
            ),
        ],
        vec![sock(result, "NodeSocketColor", None)],
    );
    field_project(mix, result)
}

fn field_project(mix: GraphNodeIr, result: &str) -> ProjectIr {
    let mut project = ProjectIr::new("Blends", "Root");
    let geo = |name| sock(name, "NodeSocketGeometry", None);
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            mix.clone(),
            node(
                "Point",
                "GeometryNodePoints",
                &[],
                vec![
                    sock("Count", "NodeSocketInt", Some(SocketValue::Int(1))),
                    sock("Position", "NodeSocketVector", None),
                    sock("Radius", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                ],
                vec![geo("Points")],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geo("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Mix", result, "Point", "Position", 0),
            link("Point", "Points", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let shader = |name| sock(name, "NodeSocketShader", None);
    let material = RawShaderTreeIr {
        name: "Color".into(),
        interface_inputs: vec![],
        interface_outputs: vec![],
        nodes: vec![
            mix,
            node(
                "Principled",
                "ShaderNodeBsdfPrincipled",
                &[],
                vec![sock("Base Color", "NodeSocketColor", None)],
                vec![shader("BSDF")],
            ),
            node(
                "Out",
                "ShaderNodeOutputMaterial",
                &[("is_active_output", SocketValue::Bool(true))],
                vec![shader("Surface")],
                vec![],
            ),
        ],
        links: vec![
            link("Mix", result, "Principled", "Base Color", 0),
            link("Principled", "BSDF", "Out", "Surface", 0),
        ],
        driven_inputs: BTreeMap::new(),
        drivers: vec![],
    };
    project.materials.push(MaterialIr {
        name: material.name.clone(),
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        double_sided: true,
        textures: vec![],
        raw_blender_tree: Some(material),
        openpbr: None,
        expressions: None,
    });
    project
}

fn check_mix(mode: &str, legacy: bool, t: f32, clamp: bool, expected: [f32; 3]) {
    check_field(&mix_project(mode, legacy, t, clamp), expected, mode);
}

fn check_field(project: &ProjectIr, expected: [f32; 3], mode: &str) {
    let bundle = analyze_project(project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let geo = eval_full_geometry(&bundle, &BTreeMap::new());
    let mat = &bundle.materials[0];
    let color = eval_input_vec3(
        &mat.surface.base_color,
        &mat.expressions,
        &SurfaceSampleCtx::default(),
    );
    let point = geo
        .cloud_points()
        .unwrap_or_else(|| panic!("missing point"))
        .positions[0];
    for actual in [point, color] {
        assert!(
            actual.abs_diff_eq(Vec3::from_array(expected), 2e-6),
            "{mode} actual={actual:?} expected={expected:?}"
        );
    }
}

#[test]
fn blender_53_rgb_mix_modes() {
    // Blender 5.3 Geometry Nodes results for the two colors above, at an interior weight.
    for (mode, expected) in [
        ("MIX", [0.4075, 0.5195, 0.4795]),
        ("DARKEN", [0.18, 0.5195, 0.35]),
        ("MULTIPLY", [0.16929, 0.49178, 0.3157]),
        ("BURN", [0.128_123_3, 0.550_408_7, 0.279_379_1]),
        ("LIGHTEN", [0.4075, 0.67, 0.4795]),
        ("SCREEN", [0.41821, 0.69772, 0.5138]),
        ("DODGE", [0.253_699_8, 0.731_441_1, 0.467_914_4]),
        ("ADD", [0.4705, 0.754, 0.602]),
        ("OVERLAY", [0.22158, 0.60994, 0.4039]),
        ("SOFT_LIGHT", [0.214_095_6, 0.629_759_8, 0.385_035]),
        ("LINEAR_LIGHT", [0.411, 0.488, 0.504]),
        ("DIFFERENCE", [0.3445, 0.586, 0.357]),
        ("EXCLUSION", [0.36592, 0.64144, 0.4256]),
        ("SUBTRACT", [-0.1105, 0.586, 0.098]),
        ("DIVIDE", [0.192_903_6, 1.412_583_4, 0.397_638_9]),
        ("HUE", [0.3515, 0.4985, 0.430_025_5]),
        ("SATURATION", [0.184_807_2, 0.67, 0.353_139_5]),
        ("COLOR", [0.3515, 0.503_307_2, 0.430_921_7]),
        ("VALUE", [0.195_044_8, 0.726, 0.379_253_7]),
    ] {
        for legacy in [false, true] {
            check_mix(mode, legacy, 0.35, false, expected);
        }
    }
}

#[test]
fn factor_and_result_clamps_are_independent() {
    check_mix("ADD", false, 1.5, false, [1.425, 1.03, 1.43]);
    check_mix("ADD", false, 1.5, true, [1.0, 1.0, 1.0]);
    check_mix("ADD", true, 1.5, false, [1.01, 0.91, 1.07]);
    check_mix("ADD", true, 1.5, true, [1.0, 0.91, 1.0]);
}

#[test]
fn blend_diagnostics_and_codegen() {
    let invalid = analyze_project(&mix_project("INVALID", false, 0.5, false));
    assert!(invalid.report.has_errors());
    let bundle = analyze_project(&mix_project("BURN", false, 0.5, false));
    super::assert_valid_shader_syntax(&bundle);
    let files = generate_bevy_plugin_crate(
        &bundle,
        "blend_example",
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(files.lib_rs.contains("ColorBlendMode::Burn"));
    assert!(files.fragment_wesl.contains(" = openpbr_burn("));
}

#[test]
fn vector_and_rgb_curves_apply_all_channels_before_factor() {
    use openpbr_core::curve::CurveTable;
    for (kind, input, expected) in [
        ("ShaderNodeVectorCurve", "Vector", [0.3, 0.5, 0.525]),
        ("ShaderNodeRGBCurve", "Color", [0.2, 0.6, 0.4875]),
    ] {
        let socket = if input == "Color" {
            "NodeSocketColor"
        } else {
            "NodeSocketVector"
        };
        let mut op = node(
            "Mix",
            kind,
            &[],
            vec![
                sock(
                    "Fac",
                    "NodeSocketFloatFactor",
                    Some(SocketValue::Float(0.5)),
                ),
                sock(input, socket, Some(SocketValue::Vec3([0.2, 0.4, 0.7]))),
            ],
            vec![sock(input, socket, None)],
        );
        let mut tables = vec![vec![0.0, 2.0], vec![1.0, 0.0], vec![0.0, 0.5]];
        if input == "Color" {
            tables.push(vec![0.0, 0.25, 1.0]);
        }
        op.curve_map = Some(CurveMapIr {
            curves: vec![vec![[0.0, 0.0], [1.0, 1.0]]; tables.len()],
            tables: tables
                .into_iter()
                .map(|samples| CurveTable {
                    range: [0.0, 1.0],
                    slopes: [0.0, 0.0],
                    clip: None,
                    samples,
                })
                .collect(),
        });
        let project = field_project(op, input);
        check_field(&project, expected, kind);
        let bundle = analyze_project(&project);
        super::assert_valid_shader_syntax(&bundle);
        let files = generate_bevy_plugin_crate(
            &bundle,
            "curve_example",
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(files.lib_rs.contains("curve::eval_table"));
        assert!(files.fragment_wesl.contains("_lut = array<f32"));
    }
}

#[test]
fn vector_map_range_uses_distinct_bounds_and_steps_per_channel() {
    let inputs = [
        ("Vector", [0.25, 1.0, 3.0]),
        ("From_Min_FLOAT3", [0.0, 0.0, 1.0]),
        ("From_Max_FLOAT3", [1.0, 2.0, 2.0]),
        ("To_Min_FLOAT3", [1.0, 4.0, 5.0]),
        ("To_Max_FLOAT3", [3.0, 0.0, 7.0]),
        ("Steps_FLOAT3", [2.0, 3.0, 4.0]),
    ]
    .map(|(id, v)| sock(id, "NodeSocketVector", Some(SocketValue::Vec3(v))));
    for (mode, expected) in [
        ("LINEAR", [1.5, 2.0, 7.0]),
        ("STEPPED", [1.0, 4.0 / 3.0, 7.0]),
        ("SMOOTHSTEP", [1.3125, 2.0, 7.0]),
        ("SMOOTHERSTEP", [1.207_031_3, 2.0, 7.0]),
    ] {
        let map = node(
            "Mix",
            "ShaderNodeMapRange",
            &[
                ("data_type", SocketValue::Str("FLOAT_VECTOR".into())),
                ("interpolation_type", SocketValue::Str(mode.into())),
            ],
            inputs.to_vec(),
            vec![sock("Vector", "NodeSocketVector", None)],
        );
        check_field(&field_project(map, "Vector"), expected, mode);
    }
}

#[test]
fn radial_gradient_uses_angle_in_both_trees() {
    let gradient = node(
        "Mix",
        "ShaderNodeTexGradient",
        &[("gradient_type", SocketValue::Str("RADIAL".into()))],
        vec![sock("Vector", "NodeSocketVector", None)],
        vec![sock("Fac", "NodeSocketFloat", None)],
    );
    let mut project = field_project(gradient, "Fac");
    let source = node(
        "Axis",
        "ShaderNodeCombineXYZ",
        &[],
        ["X", "Y", "Z"]
            .map(|id| {
                sock(
                    id,
                    "NodeSocketFloat",
                    Some(SocketValue::Float(if id == "Y" { 1. } else { 0. })),
                )
            })
            .to_vec(),
        vec![sock("Vector", "NodeSocketVector", None)],
    );
    let edge = link("Axis", "Vector", "Mix", "Vector", 0);
    for tree in project.geo_trees.values_mut() {
        tree.nodes.push(source.clone());
        tree.links.push(edge.clone());
    }
    let tree = project.materials[0]
        .raw_blender_tree
        .as_mut()
        .unwrap_or_else(|| panic!("missing material tree"));
    tree.nodes.push(source);
    tree.links.push(edge);
    check_field(&project, [0.75; 3], "RADIAL");
}
