//! Converter and vector nodes, checked against values from the Cycles kernels.

use super::node;
use super::shader_support::*;
use bevy_blender_nodes_compiler::shader_lower::DisplacementSpace;
use bevy_blender_nodes_ir::{GraphNodeIr, NodeSocketIr, RawShaderTreeIr, SocketValue};
use bevy_math::{Affine3A, Quat, Vec3, Vec3A};
use openpbr_core::{SurfaceSampleCtx, math::eval_expr_vec3};

/// Evaluates output `socket` of `source` through an Emission shader.
fn value(source: GraphNodeIr, socket: &str) -> Vec3 {
    let lowered = emission(vec![source], vec![], ("Node", socket));
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    sample(&lowered, &SurfaceSampleCtx::standard_test())
}

fn converter(
    bl_idname: &str,
    properties: &[(&str, SocketValue)],
    inputs: Vec<NodeSocketIr>,
    outputs: &[&str],
) -> GraphNodeIr {
    let outputs = outputs
        .iter()
        .map(|name| out(name, "NodeSocketFloat"))
        .collect();
    node("Node", bl_idname, properties, inputs, outputs)
}

#[test]
fn squeeze_is_a_logistic_step() {
    let squeeze = converter(
        "ShaderNodeSqueeze",
        &[],
        vec![
            float("Value", 1.0),
            float("Width", 2.0),
            float("Center", 0.5),
        ],
        &["Value"],
    );
    close(value(squeeze, "Value"), Vec3::splat(0.731_058_6));
}

#[test]
fn normal_returns_its_direction_and_dot() {
    let normal = || {
        let mut n = converter(
            "ShaderNodeNormal",
            &[],
            vec![vector("Normal", [0.0, 3.0, 4.0])],
            &["Normal", "Dot"],
        );
        n.outputs[0].default_value = Some(SocketValue::Vec3([0.0, 0.0, 2.0]));
        n
    };
    close(value(normal(), "Normal"), Vec3::Z);
    close(value(normal(), "Dot"), Vec3::splat(0.8));
}

fn rotate(mode: &str, invert: bool, rotation: [f32; 3]) -> GraphNodeIr {
    converter(
        "ShaderNodeVectorRotate",
        &[
            ("rotation_type", text(mode)),
            ("invert", SocketValue::Bool(invert)),
        ],
        vec![
            vector("Vector", [2.0, 1.0, 1.0]),
            vector("Center", [1.0, 1.0, 1.0]),
            vector("Axis", [0.0, 0.0, 5.0]),
            float("Angle", std::f32::consts::FRAC_PI_2),
            vector("Rotation", rotation),
        ],
        &["Vector"],
    )
}

#[test]
fn vector_rotate_modes() {
    let quarter = std::f32::consts::FRAC_PI_2;
    close(
        value(rotate("AXIS_ANGLE", false, [0.0; 3]), "Vector"),
        Vec3::new(1.0, 2.0, 1.0),
    );
    close(
        value(rotate("Z_AXIS", true, [0.0; 3]), "Vector"),
        Vec3::new(1.0, 0.0, 1.0),
    );
    // X first leaves +X alone, then Y turns it to -Z.
    close(
        value(
            rotate("EULER_XYZ", false, [quarter, quarter, 0.0]),
            "Vector",
        ),
        Vec3::new(1.0, 1.0, 0.0),
    );
}

#[test]
fn blackbody_matches_the_cycles_fit() {
    let blackbody = converter(
        "ShaderNodeBlackbody",
        &[],
        vec![float("Temperature", 6500.0)],
        &["Color"],
    );
    close(
        value(blackbody, "Color"),
        Vec3::new(1.042_55, 0.984_05, 1.035_27),
    );
}

#[test]
fn wavelength_samples_the_cie_table() {
    let at = |nm: f32| {
        converter(
            "ShaderNodeWavelength",
            &[],
            vec![float("Wavelength", nm)],
            &["Color"],
        )
    };
    // XYZ at 600 nm is (1.0622, 0.6310, 0.0008).
    close(value(at(600.0), "Color"), Vec3::new(0.981_1, 0.061_1, 0.0));
    close(value(at(900.0), "Color"), Vec3::ZERO);
}

fn tiling(sides: f32, roundness: f32) -> GraphNodeIr {
    converter(
        "ShaderNodeRadialTiling",
        &[("normalize", SocketValue::Bool(false))],
        vec![
            vector("Vector", [0.0, 1.0, 0.0]),
            float("Sides", sides),
            float("Roundness", roundness),
        ],
        &[
            "Segment Coordinates",
            "Segment ID",
            "Segment Width",
            "Segment Rotation",
        ],
    )
}

#[test]
fn radial_tiling_sharp_square() {
    let quarter = std::f32::consts::FRAC_PI_4;
    // +Y starts the second quadrant, 45 degrees before its bisector.
    close(value(tiling(4.0, 0.0), "Segment ID"), Vec3::splat(1.0));
    close(value(tiling(4.0, 0.0), "Segment Width"), Vec3::splat(1.0));
    close(
        value(tiling(4.0, 0.0), "Segment Rotation"),
        Vec3::splat(3.0 * quarter),
    );
    let half = std::f32::consts::FRAC_1_SQRT_2;
    close(
        value(tiling(4.0, 0.0), "Segment Coordinates"),
        Vec3::new(-half, half, 0.0),
    );
}

#[test]
fn rounded_radial_tiling_is_rejected() {
    let lowered = emission(vec![tiling(4.0, 0.5)], vec![], ("Node", "Segment ID"));
    assert_ne!(errors(&lowered), [] as [String; 0]);
}

/// A sample one unit above the origin, seen by a camera looking down from `z = 5`.
fn viewed_context() -> SurfaceSampleCtx {
    let mut ctx = SurfaceSampleCtx::standard_test();
    ctx.world_position = Vec3::new(0.0, 0.0, 1.0);
    ctx.object_position = Vec3::new(1.0, 0.0, 0.0);
    ctx.camera_from_world =
        Affine3A::from_cols(Vec3A::X, Vec3A::Y, Vec3A::NEG_Z, Vec3A::new(0.0, 0.0, 5.0));
    ctx.world_from_object = Affine3A::from_scale_rotation_translation(
        Vec3::splat(2.0),
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        Vec3::new(10.0, 0.0, 0.0),
    );
    ctx
}

fn viewed(source: GraphNodeIr, socket: &str) -> Vec3 {
    let lowered = emission(vec![source], vec![], ("Node", socket));
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    sample(&lowered, &viewed_context())
}

#[test]
fn camera_data_is_in_cycles_camera_space() {
    let camera = || {
        converter(
            "ShaderNodeCameraData",
            &[],
            vec![],
            &["View Vector", "View Z Depth", "View Distance"],
        )
    };
    close(viewed(camera(), "View Vector"), Vec3::Z);
    close(viewed(camera(), "View Z Depth"), Vec3::splat(4.0));
    close(viewed(camera(), "View Distance"), Vec3::splat(4.0));
}

#[test]
fn vector_transform_follows_the_object_matrix() {
    let transform = |kind: &str, from: &str, to: &str, value: [f32; 3]| {
        converter(
            "ShaderNodeVectorTransform",
            &[
                ("vector_type", text(kind)),
                ("convert_from", text(from)),
                ("convert_to", text(to)),
            ],
            vec![vector("Vector", value)],
            &["Vector"],
        )
    };
    let x = [1.0, 0.0, 0.0];
    for (kind, expected) in [
        ("POINT", Vec3::new(10.0, 2.0, 0.0)),
        ("VECTOR", Vec3::new(0.0, 2.0, 0.0)),
        ("NORMAL", Vec3::Y),
    ] {
        close(
            viewed(transform(kind, "OBJECT", "WORLD", x), "Vector"),
            expected,
        );
    }
    let point = [10.0, 2.0, 0.0];
    close(
        viewed(transform("POINT", "WORLD", "OBJECT", point), "Vector"),
        Vec3::X,
    );
    close(
        viewed(transform("POINT", "WORLD", "CAMERA", [0.0; 3]), "Vector"),
        Vec3::new(0.0, 0.0, 5.0),
    );
}

#[test]
fn object_info_and_light_path() {
    let info = converter("ShaderNodeObjectInfo", &[], vec![], &["Location", "Alpha"]);
    close(viewed(info, "Location"), Vec3::new(10.0, 0.0, 0.0));
    let index = converter("ShaderNodeObjectInfo", &[], vec![], &["Material Index"]);
    let index = emission(vec![index], vec![], ("Node", "Material Index"));
    assert!(!errors(&index).is_empty(), "{index:?}");
    let path = || {
        converter(
            "ShaderNodeLightPath",
            &[],
            vec![],
            &["Is Camera Ray", "Is Shadow Ray"],
        )
    };
    close(viewed(path(), "Is Camera Ray"), Vec3::ONE);
    let shadow = emission(vec![path()], vec![], ("Node", "Is Shadow Ray"));
    assert!(warnings(&shadow).contains("always 0"), "{shadow:?}");
}

#[test]
fn geometry_outputs_are_not_substituted() {
    let geometry = || {
        converter(
            "ShaderNodeNewGeometry",
            &[],
            vec![],
            &["Incoming", "Tangent", "Pointiness"],
        )
    };
    close(viewed(geometry(), "Incoming"), Vec3::Z);
    // Radial around object Z at object +X points along object +Y, turned by the object.
    close(viewed(geometry(), "Tangent"), Vec3::NEG_X);
    let pointiness = emission(vec![geometry()], vec![], ("Node", "Pointiness"));
    assert_ne!(errors(&pointiness), [] as [String; 0]);
}

#[test]
fn input_nodes_bind_matrices_in_the_generated_shader() {
    let camera = converter("ShaderNodeCameraData", &[], vec![], &["View Vector"]);
    let emit = node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
        vec![shader_out()],
    );
    let (_, fragment) = shaders(tree(
        vec![camera, emit],
        vec![
            super::link("Node", "View Vector", "Emit", "Color", 0),
            super::link("Emit", "BSDF", "Output", "Surface", 0),
        ],
    ));
    assert!(
        fragment.contains("bbn_model, view.view_from_world, 0u, 2u, 0u)"),
        "{fragment}"
    );
    assert!(
        fragment
            .parse::<wgsl_parse::syntax::TranslationUnit>()
            .is_ok(),
        "{fragment}"
    );
}

fn displaced(space: &str) -> RawShaderTreeIr {
    let displacement = node(
        "Disp",
        "ShaderNodeVectorDisplacement",
        &[("space", text(space))],
        vec![
            color("Vector", [1.0, 2.0, 3.0]),
            float("Midlevel", 1.0),
            float("Scale", 2.0),
        ],
        vec![out("Displacement", "NodeSocketVector")],
    );
    let emit = node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.5; 3]), float("Strength", 1.0)],
        vec![shader_out()],
    );
    tree(
        vec![displacement, emit],
        vec![
            super::link("Emit", "BSDF", "Output", "Surface", 0),
            super::link("Disp", "Displacement", "Output", "Displacement", 0),
        ],
    )
}

#[test]
fn vector_displacement_offsets_vertices() {
    // (vector - midlevel) * scale = (0, 2, 4).
    for (space, expected) in [
        ("WORLD", Vec3::new(0.0, 2.0, 4.0)),
        ("OBJECT", Vec3::new(-4.0, 0.0, 8.0)),
        // Tangent +X, normal +Z: `y` follows the normal and `z` the bitangent.
        ("TANGENT", Vec3::new(0.0, 8.0, 4.0)),
    ] {
        let surface = displaced(space);
        let material = bundle(surface).materials.remove(0);
        let DisplacementSpace::Vector { offset } = material.displacement_space else {
            panic!("expected vector displacement");
        };
        let mut ctx = viewed_context();
        if space == "TANGENT" {
            ctx.world_from_object = Affine3A::from_scale(Vec3::splat(2.0));
        }
        close(
            eval_expr_vec3(offset, &material.expressions, &ctx),
            expected,
        );
    }
    let (vertex, _) = shaders(displaced("TANGENT"));
    assert!(
        vertex.contains("world_pos.xyz + vec3<f32>(vh_m0_"),
        "{vertex}"
    );
    assert!(
        vertex
            .parse::<wgsl_parse::syntax::TranslationUnit>()
            .is_ok(),
        "{vertex}"
    );
}

#[test]
fn light_falloff_bevel_hair_info_and_shader_to_rgb() {
    let falloff = || {
        converter(
            "ShaderNodeLightFalloff",
            &[],
            vec![float("Strength", 10.0), float("Smooth", 16.0)],
            &["Quadratic", "Linear", "Constant"],
        )
    };
    // Camera distance at `viewed_context()` is `4.0`, so `sq / (16 + sq) = 16 / 32 = 0.5`.
    close(viewed(falloff(), "Quadratic"), Vec3::splat(5.0));
    close(viewed(falloff(), "Linear"), Vec3::splat(20.0));
    close(viewed(falloff(), "Constant"), Vec3::splat(80.0));

    let bevel = converter(
        "ShaderNodeBevel",
        &[("samples", bevy_blender_nodes_ir::SocketValue::Int(4))],
        vec![float("Radius", 0.05), vector("Normal", [0.0; 3])],
        &["Normal"],
    );
    let bevel_out = emission(vec![bevel], vec![], ("Node", "Normal"));
    assert!(errors(&bevel_out).is_empty(), "{:?}", bevel_out.diagnostics);
    assert!(warnings(&bevel_out).contains("Cycles-only"));
    close(sample(&bevel_out, &viewed_context()), Vec3::Z);

    let hair_info = converter(
        "ShaderNodeHairInfo",
        &[],
        vec![],
        &["Is Strand", "Tangent Normal"],
    );
    close(viewed(hair_info.clone(), "Is Strand"), Vec3::ZERO);
    close(viewed(hair_info, "Tangent Normal"), Vec3::Z);

    let diffuse = node(
        "Diff",
        "ShaderNodeBsdfDiffuse",
        &[],
        vec![color("Color", [0.25, 0.5, 0.75]), float("Roughness", 0.2)],
        vec![shader_out()],
    );
    let s2rgb = node(
        "ToRgb",
        "ShaderNodeShaderToRGB",
        &[],
        vec![super::sock("Shader", "NodeSocketShader", None)],
        vec![
            out("Color", "NodeSocketColor"),
            out("Alpha", "NodeSocketFloat"),
        ],
    );
    let lowered = emission(
        vec![diffuse, s2rgb],
        vec![super::link("Diff", "BSDF", "ToRgb", "Shader", 0)],
        ("ToRgb", "Color"),
    );
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    close(
        sample(&lowered, &SurfaceSampleCtx::standard_test()),
        Vec3::new(0.25, 0.5, 0.75),
    );
}

#[test]
fn hair_principled_ray_portal_sky_and_interior_volume_compile_to_valid_wgsl() {
    let sky = node(
        "Sky",
        "ShaderNodeTexSky",
        &[("sky_type", text("MULTIPLE_SCATTERING"))],
        vec![vector("Vector", [0.0; 3])],
        vec![out("Color", "NodeSocketColor")],
    );
    let hair = node(
        "Hair",
        "ShaderNodeBsdfHairPrincipled",
        &[("parametrization", text("MELANIN"))],
        vec![
            float("Melanin", 0.6),
            float("Melanin Redness", 0.5),
            color("Tint", [1.0, 0.9, 0.8]),
            float("Roughness", 0.25),
            float("Radial Roughness", 0.45),
            float("Coat", 0.2),
            float("IOR", 1.55),
        ],
        vec![shader_out()],
    );
    let portal = node(
        "Portal",
        "ShaderNodeBsdfRayPortal",
        &[],
        vec![color("Color", [0.8, 0.9, 1.0])],
        vec![shader_out()],
    );
    let mix = node(
        "Mix",
        "ShaderNodeMixShader",
        &[],
        vec![
            float("Fac", 0.25),
            super::sock("Shader", "NodeSocketShader", None),
            super::sock("Shader_001", "NodeSocketShader", None),
        ],
        vec![shader_out()],
    );
    let vol = node(
        "Vol",
        "ShaderNodeVolumePrincipled",
        &[],
        vec![color("Color", [0.5, 0.7, 0.9]), float("Density", 2.0)],
        vec![out("Volume", "NodeSocketShader")],
    );
    let mut raw = tree(
        vec![sky, hair, portal, mix, vol],
        vec![
            super::link("Sky", "Color", "Hair", "Tint", 0),
            super::link("Hair", "BSDF", "Mix", "Shader", 0),
            super::link("Portal", "BSDF", "Mix", "Shader_001", 0),
            super::link("Mix", "BSDF", "Output", "Surface", 0),
            super::link("Vol", "Volume", "Output", "Volume", 0),
        ],
    );
    if let Some(out_node) = raw.nodes.iter_mut().find(|n| n.name == "Output") {
        out_node
            .inputs
            .push(super::sock("Volume", "NodeSocketShader", None));
    }
    let (_, fragment) = shaders(raw);
    assert!(
        fragment
            .parse::<wgsl_parse::syntax::TranslationUnit>()
            .is_ok(),
        "{fragment}"
    );
}

#[test]
fn hair_bsdf_and_volume_closures_lower_cleanly() {
    let hair_simple = node(
        "HairSimple",
        "ShaderNodeBsdfHair",
        &[("component", text("Transmission"))],
        vec![
            color("Color", [0.4, 0.2, 0.1]),
            float("RoughnessU", 0.2),
            float("RoughnessV", 0.7),
        ],
        vec![shader_out()],
    );
    let vol_abs = node(
        "VolAbs",
        "ShaderNodeVolumeAbsorption",
        &[],
        vec![color("Color", [0.5, 0.8, 1.0]), float("Density", 4.0)],
        vec![out("Volume", "NodeSocketShader")],
    );
    let mut raw = tree(
        vec![hair_simple, vol_abs],
        vec![
            super::link("HairSimple", "BSDF", "Output", "Surface", 0),
            super::link("VolAbs", "Volume", "Output", "Volume", 0),
        ],
    );
    if let Some(out_node) = raw.nodes.iter_mut().find(|n| n.name == "Output") {
        out_node
            .inputs
            .push(super::sock("Volume", "NodeSocketShader", None));
    }
    let (_, fragment) = shaders(raw);
    assert!(
        fragment
            .parse::<wgsl_parse::syntax::TranslationUnit>()
            .is_ok(),
        "{fragment}"
    );
}
