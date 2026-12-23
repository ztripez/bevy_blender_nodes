//! Regressions for surface data that the lowering or the generated shader used to drop.

use super::node;
use super::shader_support::*;
use bevy_math::Vec3;
use openpbr_core::{
    SurfaceSampleCtx,
    math::{eval_input_vec3, evaluate_openpbr, map_openpbr_to_bevy_pbr},
};

fn attribute_outputs() -> Vec<bevy_blender_nodes_ir::NodeSocketIr> {
    vec![
        out("Color", "NodeSocketColor"),
        out("Vector", "NodeSocketVector"),
        out("Fac", "NodeSocketFloat"),
        out("Alpha", "NodeSocketFloat"),
    ]
}

fn attribute_context() -> SurfaceSampleCtx {
    let mut ctx = SurfaceSampleCtx::standard_test();
    ctx.vec_attributes
        .insert("paint".into(), Vec3::new(0.9, 0.3, 0.6));
    ctx.attribute_alpha.insert("paint".into(), 0.25);
    ctx
}

#[test]
fn attribute_alpha_is_the_fourth_channel() {
    let attribute = || {
        node(
            "Attr",
            "ShaderNodeAttribute",
            &[("attribute_name", text("paint"))],
            vec![],
            attribute_outputs(),
        )
    };
    let vertex_color = node(
        "Attr",
        "ShaderNodeVertexColor",
        &[("layer_name", text("paint"))],
        vec![],
        vec![
            out("Color", "NodeSocketColor"),
            out("Alpha", "NodeSocketFloat"),
        ],
    );
    for source in [attribute(), vertex_color] {
        let lowered = emission(vec![source], vec![], ("Attr", "Alpha"));
        close(sample(&lowered, &attribute_context()), Vec3::splat(0.25));
    }
    // Blender averages the color channels for `Fac`.
    let lowered = emission(vec![attribute()], vec![], ("Attr", "Fac"));
    close(sample(&lowered, &attribute_context()), Vec3::splat(0.6));
}

#[test]
fn attribute_alpha_reaches_the_shader_as_w() {
    let attribute = node(
        "Attr",
        "ShaderNodeAttribute",
        &[("attribute_name", text("paint"))],
        vec![],
        attribute_outputs(),
    );
    let emit = node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
        vec![shader_out()],
    );
    let surface = tree(
        vec![attribute, emit],
        vec![
            super::link("Attr", "Alpha", "Emit", "Color", 0),
            super::link("Emit", "BSDF", "Output", "Surface", 0),
        ],
    );
    let (vertex, fragment) = shaders(surface.clone());
    assert!(vertex.contains("custom_attr_0: vec4<f32>"), "{vertex}");
    assert!(fragment.contains("bbn_attr_0.w"), "{fragment}");
    let files = generated(surface);
    assert!(
        files
            .lib_rs
            .contains("format: AttributeFormatIr::Float32x4"),
        "{}",
        files.lib_rs
    );
}

fn surface_node(
    bl_idname: &str,
    inputs: Vec<bevy_blender_nodes_ir::NodeSocketIr>,
) -> bevy_blender_nodes_compiler::shader_lower::LoweredBlenderMaterial {
    lower(
        vec![node("BSDF", bl_idname, &[], inputs, vec![shader_out()])],
        vec![super::link("BSDF", "BSDF", "Output", "Surface", 0)],
    )
}

#[test]
fn subsurface_albedo_follows_the_authored_color() {
    let red = [0.8, 0.1, 0.05];
    for (bl_idname, inputs) in [
        ("ShaderNodeSubsurfaceScattering", vec![color("Color", red)]),
        ("ShaderNodeBsdfTranslucent", vec![color("Color", red)]),
        (
            "ShaderNodeBsdfPrincipled",
            vec![color("Base Color", red), float("Subsurface Weight", 1.0)],
        ),
    ] {
        let lowered = surface_node(bl_idname, inputs);
        assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
        close(
            eval_input_vec3(
                &lowered.surface.subsurface_color,
                &lowered.expressions,
                &SurfaceSampleCtx::standard_test(),
            ),
            Vec3::from_array(red),
        );
    }
}

/// Bevy's diffuse transmission lights the back face. Blender's subsurface on a solid object
/// exits near where it entered, so only translucency and thin walls may transmit.
#[test]
fn only_thin_surfaces_transmit_diffuse_light() {
    let ctx = SurfaceSampleCtx::standard_test();
    for (bl_idname, inputs, transmits) in [
        ("ShaderNodeSubsurfaceScattering", vec![], false),
        ("ShaderNodeBsdfTranslucent", vec![], true),
        (
            "ShaderNodeBsdfPrincipled",
            vec![float("Subsurface Weight", 1.0)],
            false,
        ),
    ] {
        let lowered = surface_node(bl_idname, inputs.clone());
        assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
        let evaluated = evaluate_openpbr(&lowered.surface, &lowered.expressions, &ctx);
        let transmission = map_openpbr_to_bevy_pbr(&evaluated, ctx.ndotv).diffuse_transmission;
        assert!(
            (transmission - if transmits { 1.0 } else { 0.0 }).abs() < 1e-6,
            "{bl_idname}: {transmission}"
        );
        let (_, fragment) = shaders(tree(
            vec![node("BSDF", bl_idname, &[], inputs, vec![shader_out()])],
            vec![super::link("BSDF", "BSDF", "Output", "Surface", 0)],
        ));
        let expected = format!("select(0.0, opbr_sss_w, {transmits})");
        assert!(fragment.contains(&expected), "{bl_idname}: no {expected}");
    }
}

fn bevy_base_color(
    lowered: &bevy_blender_nodes_compiler::shader_lower::LoweredBlenderMaterial,
) -> Vec3 {
    let ctx = SurfaceSampleCtx::standard_test();
    let evaluated = evaluate_openpbr(&lowered.surface, &lowered.expressions, &ctx);
    let [r, g, b, _] = map_openpbr_to_bevy_pbr(&evaluated, ctx.ndotv).base_color;
    Vec3::new(r, g, b)
}

#[test]
fn transmission_tint_reaches_bevy_base_color() {
    let tint = [0.2, 0.7, 0.4];
    for bl_idname in [
        "ShaderNodeBsdfGlass",
        "ShaderNodeBsdfRefraction",
        "ShaderNodeBsdfTransparent",
    ] {
        let lowered = surface_node(bl_idname, vec![color("Color", tint)]);
        assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
        close(bevy_base_color(&lowered), Vec3::from_array(tint));
    }
    let principled = surface_node(
        "ShaderNodeBsdfPrincipled",
        vec![color("Base Color", tint), float("Transmission Weight", 1.0)],
    );
    close(bevy_base_color(&principled), Vec3::from_array(tint));
}

#[test]
fn glass_color_and_lobes_are_in_the_generated_crate() {
    let glass = node(
        "BSDF",
        "ShaderNodeBsdfGlass",
        &[],
        vec![color("Color", [0.21, 0.71, 0.41])],
        vec![shader_out()],
    );
    let surface = tree(
        vec![glass],
        vec![super::link("BSDF", "BSDF", "Output", "Surface", 0)],
    );
    let (_, fragment) = shaders(surface.clone());
    assert!(
        fragment.contains("opbr_base = mix(opbr_base, vec3<f32>(0.21, 0.71, 0.41)"),
        "{fragment}"
    );
    // Bevy compiles a lobe only when the base `StandardMaterial` enables it.
    let files = generated(surface);
    assert!(
        files
            .static_asset_json
            .contains("\"specular_transmission_factor\":1.0"),
        "{}",
        files.static_asset_json
    );
}

#[test]
fn principled_anisotropy_tangent_and_thin_wall_are_emitted() {
    let principled = node(
        "BSDF",
        "ShaderNodeBsdfPrincipled",
        &[],
        vec![
            float("Anisotropic", 0.7),
            float("Transmission Weight", 1.0),
            super::sock(
                "Thin Wall",
                "NodeSocketBool",
                Some(bevy_blender_nodes_ir::SocketValue::Bool(true)),
            ),
        ],
        vec![shader_out()],
    );
    let surface = tree(
        vec![principled],
        vec![super::link("BSDF", "BSDF", "Output", "Surface", 0)],
    );
    let (_, fragment) = shaders(surface.clone());
    for needle in [
        "pbr_input.anisotropy_strength",
        "pbr_input.anisotropy_T",
        "pbr_input.anisotropy_B",
        "pbr_input.material.thickness = 0.0",
    ] {
        assert!(fragment.contains(needle), "missing {needle}: {fragment}");
    }
    let files = generated(surface);
    assert!(
        files
            .static_asset_json
            .contains("\"anisotropy_factor\":0.7"),
        "{}",
        files.static_asset_json
    );
}

#[test]
fn anisotropic_rotation_turns_the_tangent() {
    let lowered = surface_node(
        "ShaderNodeBsdfPrincipled",
        vec![
            float("Anisotropic", 0.5),
            float("Anisotropic Rotation", 0.25),
        ],
    );
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    let mut ctx = SurfaceSampleCtx::standard_test();
    ctx.world_normal = Vec3::Z;
    ctx.world_tangent = [1.0, 0.0, 0.0, 1.0];
    close(
        eval_input_vec3(
            &lowered.surface.geometry_tangent,
            &lowered.expressions,
            &ctx,
        ),
        Vec3::Y,
    );
}

#[test]
fn subsurface_scattering_distances_are_diagnosed() {
    let lowered = surface_node(
        "ShaderNodeSubsurfaceScattering",
        vec![color("Color", [0.5; 3]), float("Scale", 0.1)],
    );
    let text = warnings(&lowered);
    assert!(text.contains("Subsurface"), "{text}");
    let plain = surface_node("ShaderNodeBsdfPrincipled", vec![float("Metallic", 0.0)]);
    assert!(warnings(&plain).is_empty(), "{:?}", plain.diagnostics);
}

#[test]
fn mixed_closures_keep_values_outside_zero_to_one() {
    let emit = |name: &str, value: [f32; 3]| {
        node(
            name,
            "ShaderNodeEmission",
            &[],
            vec![color("Color", value), float("Strength", 1.0)],
            vec![shader_out()],
        )
    };
    let mix = node(
        "Mix",
        "ShaderNodeMixShader",
        &[],
        vec![
            float("Fac", 0.5),
            super::sock("Shader", "NodeSocketShader", None),
            super::sock("Shader_001", "NodeSocketShader", None),
        ],
        vec![out("Shader", "NodeSocketShader")],
    );
    let lowered = lower(
        vec![emit("A", [4.0, 0.0, 0.0]), emit("B", [0.0, 2.0, 0.0]), mix],
        vec![
            super::link("A", "BSDF", "Mix", "Shader", 0),
            super::link("B", "BSDF", "Mix", "Shader_001", 0),
            super::link("Mix", "Shader", "Output", "Surface", 0),
        ],
    );
    close(
        sample(&lowered, &SurfaceSampleCtx::standard_test()),
        Vec3::new(2.0, 1.0, 0.0),
    );
}

/// A duplicate declaration makes Bevy reject every generated material shader.
#[test]
fn shader_library_declares_each_function_once() {
    let mut seen = std::collections::BTreeSet::new();
    let duplicates: Vec<&str> = openpbr_core::wesl::openpbr_wesl_library()
        .lines()
        .filter_map(|line| line.strip_prefix("fn ")?.split('(').next())
        .filter(|name| !seen.insert(*name))
        .collect();
    assert!(duplicates.is_empty(), "{duplicates:?}");
}

#[test]
fn an_unconnected_surface_shades_black() {
    let lowered = lower(vec![], vec![]);
    assert!(errors(&lowered).is_empty(), "{:?}", errors(&lowered));
    let ctx = SurfaceSampleCtx::standard_test();
    let base = eval_input_vec3(&lowered.surface.base_color, &lowered.expressions, &ctx);
    let emission = eval_input_vec3(&lowered.surface.emission_color, &lowered.expressions, &ctx);
    assert_eq!((base, emission), (Vec3::ZERO, Vec3::ZERO));
}

fn bevy_reflectance(
    lowered: &bevy_blender_nodes_compiler::shader_lower::LoweredBlenderMaterial,
) -> Vec3 {
    let ctx = SurfaceSampleCtx::standard_test();
    let evaluated = evaluate_openpbr(&lowered.surface, &lowered.expressions, &ctx);
    Vec3::from_array(map_openpbr_to_bevy_pbr(&evaluated, ctx.ndotv).reflectance)
}

/// Blender scales the dielectric reflectance at normal incidence by `Specular Tint`.
#[test]
fn specular_tint_scales_dielectric_reflectance() {
    let tint = [1.0, 0.25, 0.0];
    let white = surface_node("ShaderNodeBsdfPrincipled", vec![float("IOR", 1.5)]);
    let tinted = surface_node(
        "ShaderNodeBsdfPrincipled",
        vec![float("IOR", 1.5), color("Specular Tint", tint)],
    );
    assert!(errors(&tinted).is_empty(), "{:?}", tinted.diagnostics);
    assert!(warnings(&tinted).is_empty(), "{:?}", tinted.diagnostics);
    assert_eq!(tinted.surface.specular_color.as_constant(), Some(tint));
    // Bevy's F0 is `0.16 * reflectance^2`, so the reflectance scales by the tint's square root.
    let expected = bevy_reflectance(&white) * Vec3::from_array(tint).map(f32::sqrt);
    close(bevy_reflectance(&tinted), expected);

    let mut principled = node(
        "BSDF",
        "ShaderNodeBsdfPrincipled",
        &[],
        vec![color("Specular Tint", [1.0; 3])],
        vec![shader_out()],
    );
    principled.inputs.push(float("Metallic", 1.0));
    let rgb = node(
        "Tint",
        "ShaderNodeRGB",
        &[],
        vec![],
        vec![super::sock(
            "Color",
            "NodeSocketColor",
            Some(bevy_blender_nodes_ir::SocketValue::Vec4([
                0.5, 0.5, 1.0, 1.0,
            ])),
        )],
    );
    let surface = tree(
        vec![rgb, principled],
        vec![
            super::link("Tint", "Color", "BSDF", "Specular Tint", 0),
            super::link("BSDF", "BSDF", "Output", "Surface", 0),
        ],
    );
    let linked = bevy_blender_nodes_compiler::lower_blender_material(
        &material(surface.clone()),
        &std::collections::BTreeMap::new(),
    );
    assert!(errors(&linked).is_empty(), "{:?}", linked.diagnostics);
    close(
        eval_input_vec3(
            &linked.surface.specular_color,
            &linked.expressions,
            &SurfaceSampleCtx::standard_test(),
        ),
        Vec3::new(0.5, 0.5, 1.0),
    );
    // Metals tint at grazing angles in Blender (F82), which Bevy cannot express.
    assert!(
        warnings(&linked).contains("F82"),
        "{:?}",
        linked.diagnostics
    );
    let (_, fragment) = shaders(surface);
    assert!(
        fragment.contains("openpbr_normal_reflectance(opbr_ior)) * max(vec3<f32>(0.0), "),
        "{fragment}"
    );
}

#[test]
fn specular_ior_level_is_diagnosed() {
    let lowered = surface_node(
        "ShaderNodeBsdfPrincipled",
        vec![float("Specular IOR Level", 0.8)],
    );
    assert!(
        warnings(&lowered).contains("Specular IOR Level"),
        "{:?}",
        lowered.diagnostics
    );
}

fn texture_coordinate(
    properties: &[(&str, bevy_blender_nodes_ir::SocketValue)],
) -> bevy_blender_nodes_ir::GraphNodeIr {
    node(
        "TexCo",
        "ShaderNodeTexCoord",
        properties,
        vec![],
        vec![out("Object", "NodeSocketVector")],
    )
}

#[test]
fn texture_coordinate_object_is_relative_to_the_reference_object() {
    use bevy_blender_nodes_ir::SocketValue;
    use bevy_math::{Mat4, Quat};
    // A rotated, non-uniformly scaled and moved reference, as in Blender's
    // `texture_coordinate_object_with_reference` test.
    let reference = Mat4::from_scale_rotation_translation(
        Vec3::new(2.0, 0.5, 1.5),
        Quat::from_euler(bevy_math::EulerRot::XYZ, 0.3, -0.7, 1.1),
        Vec3::new(0.4, -1.2, 0.8),
    );
    let lowered = emission(
        vec![texture_coordinate(&[
            ("object", text("Reference")),
            (
                "object_matrix_world",
                SocketValue::Mat4(reference.to_cols_array()),
            ),
        ])],
        vec![],
        ("TexCo", "Object"),
    );
    let mut ctx = SurfaceSampleCtx::standard_test();
    ctx.world_position = Vec3::new(0.31, 0.81, -0.2);
    ctx.object_position = Vec3::new(9.0, 9.0, 9.0);
    close(
        sample(&lowered, &ctx),
        reference.inverse().transform_point3(ctx.world_position),
    );

    // Without its matrix the output cannot be computed, so lowering reports an error.
    let missing = lower(
        vec![
            texture_coordinate(&[("object", text("Reference"))]),
            node(
                "Emit",
                "ShaderNodeEmission",
                &[],
                vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
                vec![shader_out()],
            ),
        ],
        vec![
            super::link("TexCo", "Object", "Emit", "Color", 0),
            super::link("Emit", "BSDF", "Output", "Surface", 0),
        ],
    );
    assert!(
        errors(&missing).iter().any(|e| e.contains("re-export")),
        "{:?}",
        missing.diagnostics
    );
}

#[test]
fn texture_coordinate_object_reference_reaches_the_shader() {
    use bevy_blender_nodes_ir::SocketValue;
    let emit = node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
        vec![shader_out()],
    );
    let matrix = bevy_math::Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0));
    let surface = tree(
        vec![
            texture_coordinate(&[
                ("object", text("Reference")),
                (
                    "object_matrix_world",
                    SocketValue::Mat4(matrix.to_cols_array()),
                ),
            ]),
            emit,
        ],
        vec![
            super::link("TexCo", "Object", "Emit", "Color", 0),
            super::link("Emit", "BSDF", "Output", "Surface", 0),
        ],
    );
    // `shaders` parses the WGSL with naga; the fragment shader reads the world position.
    let (_, fragment) = shaders(surface);
    assert!(fragment.contains("in.world_position"), "{fragment}");
}

/// The Normal Map output for a constant `color`, on the `+Z` normal with tangent `+X`.
fn normal_map(color_value: [f32; 3], strength: f32, convention: &str) -> Vec3 {
    let map = node(
        "Normal Map",
        "ShaderNodeNormalMap",
        &[("space", text("TANGENT")), ("convention", text(convention))],
        vec![float("Strength", strength), color("Color", color_value)],
        vec![out("Normal", "NodeSocketVector")],
    );
    let lowered = emission(vec![map], vec![], ("Normal Map", "Normal"));
    sample(&lowered, &SurfaceSampleCtx::standard_test())
}

#[test]
fn normal_map_strength_scales_the_tangent_xy() {
    // Blender's `node_normal_map`: `(2c - 1).xy *= Strength`, then normalize; Cycles agrees.
    let got = normal_map([0.75, 0.5, 1.0], 2.0, "OPENGL");
    close(got, Vec3::new(1.0, 0.0, 1.0).normalize());
    close(normal_map([0.75, 0.5, 1.0], 0.0, "OPENGL"), Vec3::Z);
}

#[test]
fn directx_normal_maps_invert_green() {
    let directx = normal_map([0.5, 0.25, 1.0], 1.0, "DIRECTX");
    close(directx, Vec3::new(0.0, 0.5, 1.0).normalize());
    let opengl = normal_map([0.5, 0.25, 1.0], 1.0, "OPENGL");
    close(opengl, Vec3::new(0.0, -0.5, 1.0).normalize());
}

#[test]
fn generated_coordinates_read_their_vertex_attribute() {
    let emit = node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
        vec![shader_out()],
    );
    let surface = tree(
        vec![
            node(
                "TexCo",
                "ShaderNodeTexCoord",
                &[],
                vec![],
                vec![out("Generated", "NodeSocketVector")],
            ),
            emit,
        ],
        vec![
            super::link("TexCo", "Generated", "Emit", "Color", 0),
            super::link("Emit", "BSDF", "Output", "Surface", 0),
        ],
    );
    let bundle = bundle(surface.clone());
    assert!(
        bundle
            .gpu_layout
            .custom_attributes
            .iter()
            .any(|a| a == openpbr_core::expr::GENERATED_ATTRIBUTE)
    );
    // Not the raw object position: Blender maps it through the texture space.
    let (_, fragment) = shaders(surface);
    assert!(fragment.contains("bbn_attr_0.xyz"), "{fragment}");
}

fn displaced_diffuse() -> bevy_blender_nodes_ir::RawShaderTreeIr {
    let displacement = node(
        "Disp",
        "ShaderNodeDisplacement",
        &[("space", text("OBJECT"))],
        vec![
            float("Height", 0.5),
            float("Midlevel", 0.0),
            float("Scale", 0.1),
        ],
        vec![out("Displacement", "NodeSocketVector")],
    );
    let diffuse = node(
        "BSDF",
        "ShaderNodeBsdfDiffuse",
        &[],
        vec![color("Color", [0.8; 3])],
        vec![shader_out()],
    );
    tree(
        vec![displacement, diffuse],
        vec![
            super::link("BSDF", "BSDF", "Output", "Surface", 0),
            super::link("Disp", "Displacement", "Output", "Displacement", 0),
        ],
    )
}

/// Blender's default `Bump Only` keeps the vertices and bumps the shading normal.
#[test]
fn displacement_method_chooses_vertices_or_bump() {
    use bevy_blender_nodes_ir::{DiagnosticSeverity, DisplacementMethodIr as Method};
    use openpbr_core::{Input, expr::ExprNode};
    for (method, displaces, warns) in [
        (None, true, true),
        (Some(Method::Displacement), true, false),
        (Some(Method::Both), true, true),
        (Some(Method::Bump), false, false),
    ] {
        let mut mat = material(displaced_diffuse());
        mat.displacement_method = method;
        let lowered = bevy_blender_nodes_compiler::shader_lower::lower_blender_material(
            &mat,
            &std::collections::BTreeMap::new(),
        );
        assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
        let bumped = matches!(
            lowered.surface.geometry_normal,
            Input::Expression(id)
                if matches!(lowered.expressions.get(id), Some(ExprNode::BumpNormal { .. }))
        );
        let warned = lowered.diagnostics.iter().any(|d| {
            d.severity == DiagnosticSeverity::Warning && d.message.contains("Displacement")
        });
        assert_eq!(
            (
                lowered.surface.base_height != Input::Constant(0.0),
                bumped,
                warned
            ),
            (displaces, !displaces, warns),
            "{method:?}: {:?}",
            lowered.diagnostics
        );
    }
    let mut mat = material(displaced_diffuse());
    mat.displacement_method = Some(Method::Bump);
    let (_, fragment) = material_shaders(mat);
    assert!(
        fragment.contains("openpbr_bump_world_normal("),
        "{fragment}"
    );
}
