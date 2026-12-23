//! Integration tests for `openpbr-core` MaterialX 1.39 import, layer compositing,
//! compile-time UV baking, and WESL code generation.
// Exact values: these inputs are copied or evaluated on lattice points.
#![allow(clippy::float_cmp)]

use bevy_math::{Vec2, Vec3};
use openpbr_core::{
    AttributeBinding, Input, NormalSpace, OpenPbrSurface, SurfaceSampleCtx, TextureBinding,
    TextureEncoding,
    cycles::{cycles_principled_socket_to_openpbr, openpbr_to_cycles_principled_socket},
    expr::{
        ColorBlendMode, ColorRampStop, ExprGraph, ExprNode, GeometryInput, MapRangeInterp,
        RampInterp, ScalarBinaryOp,
    },
    layers::{SurfaceLayer, compose_layer_stack},
    materialx::{MaterialXError, import_materialx_str, list_materialx_materials},
    math::{
        bake_uv_expression_rgba8, bake_uv_height_to_normal_rgba8, evaluate_openpbr,
        map_openpbr_to_bevy_pbr, rnm, thin_film_airy,
    },
    wesl::{WeslBindingResolver, emit_openpbr_pbr_input_body, emit_scalar_input_wesl},
};

const FINISHES_MTLX: &str = r#"<?xml version="1.0"?>
<materialx version="1.39" colorspace="lin_rec709_scene">
  <nodegraph name="Liner">
    <checkerboard name="checks" type="color3">
      <input name="color1" type="color3" value="0.023, 0.185, 0.238"/>
      <input name="color2" type="color3" value="0.77, 0.57, 0.245"/>
      <input name="uvtiling" type="vector2" value="21, 12"/>
      <input name="uvoffset" type="vector2" value="0.125, 0.25"/>
    </checkerboard>
    <constant name="satin" type="float">
      <input name="value" type="float" value="0.5"/>
    </constant>
    <multiply name="grain" type="float">
      <input name="in1" type="float" nodename="satin"/>
      <input name="in2" type="float" value="0.75"/>
    </multiply>
    <add name="finish" type="float">
      <input name="in1" type="float" nodename="grain"/>
      <input name="in2" type="float" value="0.125"/>
    </add>
    <output name="pattern" type="color3" nodename="checks"/>
    <output name="rough" type="float" nodename="finish"/>
  </nodegraph>
  <open_pbr_surface name="Lining" type="surfaceshader" version="1.1.1">
    <input name="base_color" type="color3" nodegraph="Liner" output="pattern"/>
    <input name="specular_roughness" type="float" nodegraph="Liner" output="rough"/>
    <input name="fuzz_weight" type="float" value="0.34"/>
    <input name="fuzz_color" type="color3" value="0.5, 0.4, 0.25"/>
  </open_pbr_surface>
  <surfacematerial name="Canvas" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="Lining"/>
  </surfacematerial>
  <open_pbr_surface name="Prism" type="surfaceshader" version="1.1.1">
    <input name="transmission_weight" type="float" value="1.0"/>
    <input name="transmission_dispersion_scale" type="float" value="0.65"/>
  </open_pbr_surface>
  <surfacematerial name="Crystal" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="Prism"/>
  </surfacematerial>
</materialx>"#;

struct MockWeslResolver;

impl WeslBindingResolver for MockWeslResolver {
    fn resolve_param(&self, name: &str, _default_value: f32) -> String {
        format!("uniforms.{name}")
    }

    fn resolve_attribute(&self, attr: &AttributeBinding) -> String {
        format!("attr_{}", attr.name)
    }

    fn resolve_texture_vec3(&self, tex: &TextureBinding) -> String {
        format!("tex_{}_rgb", tex.slot_name)
    }

    fn resolve_texture_scalar(&self, tex: &TextureBinding) -> String {
        format!("tex_{}_s", tex.slot_name)
    }
    fn resolve_texture_at(&self, _tex: &TextureBinding, _uv: &str, _closest: bool) -> String {
        "vec4<f32>(0.0)".into()
    }

    fn resolve_geometry(&self, input: GeometryInput) -> String {
        match input {
            GeometryInput::Uv0 => "vec3<f32>(in.uv, 0.0)".to_string(),
            GeometryInput::ObjectPosition | GeometryInput::WorldPosition => {
                "in.world_position.xyz".to_string()
            }
            GeometryInput::WorldNormal => "normalize(in.world_normal)".to_string(),
            GeometryInput::UpComponent => "vec3<f32>(normalize(in.world_normal).y)".to_string(),
            GeometryInput::Backfacing | GeometryInput::ObjectRandom => "vec3<f32>(0.0)".to_string(),
            GeometryInput::BakedAmbientOcclusion => "vec3<f32>(1.0)".to_string(),
            GeometryInput::WorldTangent => "in.world_tangent.xyz".to_string(),
        }
    }
}

#[test]
fn finishes_mtlx_canvas_folds_and_crystal_rejects() {
    let Ok(names) = list_materialx_materials(FINISHES_MTLX) else {
        panic!("expected valid MaterialX header");
    };
    assert_eq!(names, vec!["Canvas".to_string(), "Crystal".to_string()]);

    let Ok(canvas) = import_materialx_str(FINISHES_MTLX, "Canvas") else {
        panic!("expected Canvas to import cleanly");
    };
    assert_eq!(canvas.surface.specular_roughness, Input::Constant(0.5));
    assert_eq!(canvas.surface.fuzz_weight, Input::Constant(0.34));
    assert_eq!(canvas.surface.fuzz_color, Input::Constant([0.5, 0.4, 0.25]));
    assert!(canvas.surface.base_color.is_procedural());

    let mut ctx_a = SurfaceSampleCtx::standard_test();
    ctx_a.uv = Vec2::new(0.01, 0.03);
    let mut ctx_b = SurfaceSampleCtx::standard_test();
    ctx_b.uv = Vec2::new(0.06, 0.03);
    let eval_a = evaluate_openpbr(&canvas.surface, &canvas.expressions, &ctx_a);
    let eval_b = evaluate_openpbr(&canvas.surface, &canvas.expressions, &ctx_b);
    assert_ne!(eval_a.base_color, eval_b.base_color);

    let Err(crystal_err) = import_materialx_str(FINISHES_MTLX, "Crystal") else {
        panic!("expected dispersion to be rejected");
    };
    assert!(matches!(
        crystal_err,
        MaterialXError::UnsupportedOpenPbrInput { ref port, .. }
            if port == "transmission_dispersion_scale"
    ));
}

#[test]
fn forestry_truck_layered_openpbr_weathers_with_simulation_inputs() {
    let mut graph = ExprGraph::new();

    let mut paint = OpenPbrSurface::new("ForestGreenEnamel");
    paint.base_color = Input::Constant([0.09, 0.24, 0.11]);
    paint.base_metalness = Input::Constant(0.0);
    paint.specular_roughness = Input::Constant(0.28);
    paint.coat_weight = Input::Constant(0.85);
    paint.coat_roughness = Input::Constant(0.08);

    let mut steel = OpenPbrSurface::new("ExposedSteel");
    steel.base_color = Input::Constant([0.52, 0.55, 0.58]);
    steel.base_metalness = Input::Constant(1.0);
    steel.specular_roughness = Input::Constant(0.32);
    steel.coat_weight = Input::Constant(0.0);

    let mut rust = OpenPbrSurface::new("HydratedRust");
    rust.base_color = Input::Constant([0.27, 0.069, 0.017]);
    rust.base_metalness = Input::Constant(0.0);
    rust.specular_roughness = Input::Constant(0.78);
    rust.coat_weight = Input::Constant(0.0);

    let mut mud = OpenPbrSurface::new("WheelSprayMud");
    mud.base_color = Input::Constant([0.11, 0.07, 0.035]);
    mud.base_metalness = Input::Constant(0.0);
    mud.specular_roughness = Input::Constant(0.62);
    mud.coat_weight = Input::Constant(0.0);

    let wear_attr = graph.push(ExprNode::Attribute(AttributeBinding::channel(
        "edge_wear",
        0,
    )));
    let moisture_param = graph.param("retained_moisture", 0.0);
    let spray_param = graph.param("wheel_spray", 0.0);
    let rust_mask = graph.binary(ScalarBinaryOp::Multiply, wear_attr, moisture_param, true);

    let l_paint = SurfaceLayer::new("Paint", paint);
    let mut l_steel = SurfaceLayer::new("EdgeWearSteel", steel);
    l_steel.mask = Input::Expression(wear_attr);
    let mut l_rust = SurfaceLayer::new("Corrosion", rust);
    l_rust.mask = Input::Expression(rust_mask);
    let mut l_mud = SurfaceLayer::new("MudSpray", mud);
    l_mud.mask = Input::Expression(spray_param);
    l_mud.height_mm = [0.65, 0.0];

    let composed = compose_layer_stack(
        "ForestryTruckPanel",
        &[l_paint, l_steel, l_rust, l_mud],
        &mut graph,
    );

    let mut ctx_clean = SurfaceSampleCtx::standard_test();
    ctx_clean
        .vec_attributes
        .insert("edge_wear".to_string(), Vec3::new(0.0, 0.0, 0.0));
    let ev_clean = evaluate_openpbr(&composed, &graph, &ctx_clean);
    assert!((ev_clean.coat_weight - 0.85).abs() < 1e-5);
    assert!(ev_clean.base_metalness < 1e-5);

    let mut ctx_worn = ctx_clean.clone();
    ctx_worn
        .vec_attributes
        .insert("edge_wear".to_string(), Vec3::new(1.0, 0.0, 0.0));
    let ev_worn = evaluate_openpbr(&composed, &graph, &ctx_worn);
    assert!((ev_worn.base_metalness - 1.0).abs() < 1e-5);
    assert!(ev_worn.coat_weight < 1e-5);

    let mut ctx_rusted = ctx_worn;
    ctx_rusted
        .params
        .insert("retained_moisture".to_string(), 1.0);
    let ev_rusted = evaluate_openpbr(&composed, &graph, &ctx_rusted);
    assert!(ev_rusted.base_metalness < 1e-5);
    assert!(ev_rusted.specular_roughness > 0.75);
    let bevy_sample = map_openpbr_to_bevy_pbr(&ev_rusted, 0.8);
    assert!(bevy_sample.perceptual_roughness > 0.75);

    let wgsl = emit_openpbr_pbr_input_body(&composed, &graph, &MockWeslResolver);
    assert!(wgsl.contains("uniforms.retained_moisture"));
    assert!(wgsl.contains("attr_edge_wear"));
    let (vtx_setup, vtx_disp) =
        emit_scalar_input_wesl(&composed.base_height, &graph, "vh", &MockWeslResolver);
    assert!(vtx_setup.contains("uniforms.wheel_spray"));
    assert!(vtx_disp.starts_with("vh"));
}

#[test]
fn signed_grooves_perturb_only_the_connected_normal_on_dry_steel() {
    let mut graph = ExprGraph::new();
    let base = graph.push(ExprNode::Geometry(GeometryInput::WorldNormal));
    let uv = graph.push(ExprNode::Geometry(GeometryInput::Uv0));
    let slope = graph.param("groove", -4.0);
    let height = graph.binary(ScalarBinaryOp::Multiply, uv, slope, false);
    let strength = graph.const_f32(0.5);
    let distance = graph.const_f32(0.25);
    let bump = graph.push(ExprNode::BumpNormal {
        base_normal: base,
        height,
        strength,
        distance,
        invert: false,
    });
    let mut steel = OpenPbrSurface::new("Grooved steel");
    steel.base_metalness = Input::Constant(1.0);
    steel.specular_roughness = Input::Constant(0.72);
    let fragment = |s: &OpenPbrSurface| emit_openpbr_pbr_input_body(s, &graph, &MockWeslResolver);
    assert!(!fragment(&steel).contains("uniforms.groove"));

    steel.geometry_normal = Input::Expression(bump);
    steel.geometry_normal_space = NormalSpace::BlenderWorld;
    let body = fragment(&steel);
    assert_eq!(body.matches("= openpbr_bump_world_normal(").count(), 1);
    assert!(body.contains(&format!(
        "e{}.x, e{}.x * 1.0, e{}.x);",
        height.0, distance.0, strength.0
    )));
    assert_eq!(body.matches("pbr_input.N =").count(), 1);
    assert!(!body.contains("pbr_input.clearcoat_N ="));
    assert!(body.contains("let opbr_coat_w = clamp(0.0, 0.0, 1.0)"));
    assert_eq!(body.matches("pbr_input.material.clearcoat =").count(), 1);
    assert!(body.contains("pbr_input.material.clearcoat = opbr_coat_w;"));
    assert_eq!(
        body.matches("pbr_input.material.perceptual_roughness =")
            .count(),
        1
    );

    let mut ctx = SurfaceSampleCtx::standard_test();
    ctx.world_normal = Vec3::Y;
    ctx.world_tangent = [0.0, 0.0, 1.0, -1.0];
    let perturbed = evaluate_openpbr(&steel, &graph, &ctx);
    let expected = Vec3::Z
        .lerp(Vec3::new(1.0, 0.0, 1.0).normalize(), 0.5)
        .normalize();
    assert!(perturbed.geometry_normal.distance(expected) < 1e-4);
    assert_eq!(perturbed.geometry_coat_normal, Vec3::Z);
    assert_eq!(perturbed.coat_weight, 0.0);
    assert_eq!(perturbed.specular_roughness, 0.72);

    steel.geometry_normal = Input::Constant([0.0, 0.0, 1.0]);
    steel.geometry_normal_space = NormalSpace::Tangent;
    steel.geometry_coat_normal = Input::Expression(bump);
    steel.geometry_coat_normal_space = NormalSpace::BlenderWorld;
    let coat = fragment(&steel);
    assert!(!coat.contains("pbr_input.N ="));
    assert_eq!(coat.matches("pbr_input.clearcoat_N =").count(), 1);
}

#[test]
fn static_uv_noise_and_normal_baker_produces_nonuniform_textures() {
    let mut graph = ExprGraph::new();
    let uv = graph.push(ExprNode::Geometry(GeometryInput::Uv0));
    let scale = graph.const_f32(8.0);
    let detail = graph.const_f32(3.0);
    let rough = graph.const_f32(0.5);
    let lac = graph.const_f32(2.0);
    let noise = graph.push(ExprNode::Noise3d {
        vector: uv,
        scale,
        detail,
        roughness: rough,
        lacunarity: lac,
        color_output: false,
    });
    let zero = graph.const_f32(0.2);
    let one = graph.const_f32(0.8);
    let d0 = graph.const_f32(0.0);
    let d1 = graph.const_f32(1.0);
    let steps = graph.const_f32(4.0);
    let remapped = graph.push(ExprNode::MapRange {
        value: noise,
        from_min: zero,
        from_max: one,
        to_min: d0,
        to_max: d1,
        steps,
        interp: MapRangeInterp::Smoothstep,
        clamp: true,
    });
    let ramp = graph.push(ExprNode::ColorRamp {
        factor: remapped,
        stops: vec![
            ColorRampStop {
                position: 0.0,
                color: [0.05, 0.08, 0.12],
                alpha: 1.0,
            },
            ColorRampStop {
                position: 1.0,
                color: [0.85, 0.72, 0.45],
                alpha: 1.0,
            },
        ],
        interp: RampInterp::Ease,
    });

    assert!(graph.dependencies(ramp).is_compile_time_bakeable());
    assert!(!graph.dependencies(ramp).is_constant());

    let baked_color = bake_uv_expression_rgba8(&graph, ramp, 32, 32, true);
    assert_eq!(baked_color.encoding, TextureEncoding::Srgb);
    assert_eq!(baked_color.rgba8.len(), 32 * 32 * 4);
    let (pixels, _) = baked_color.rgba8.as_chunks::<4>();
    let min_r = pixels.iter().map(|px| px[0]).min().unwrap_or(0);
    let max_r = pixels.iter().map(|px| px[0]).max().unwrap_or(0);
    assert!(max_r > min_r + 20);

    let baked_normal = bake_uv_height_to_normal_rgba8(&graph, remapped, 1.0, 0.25, false, 32, 32);
    assert_eq!(baked_normal.encoding, TextureEncoding::TangentNormal);
    let (norm_pixels, _) = baked_normal.rgba8.as_chunks::<4>();
    let non_flat = norm_pixels
        .iter()
        .any(|px| px[0].abs_diff(128) > 3 || px[1].abs_diff(128) > 3);
    assert!(non_flat, "expected perturbed normal texels");
}

#[test]
fn cycles_socket_roundtrip_and_optical_identities() {
    for port in [
        "base_color",
        "specular_roughness",
        "base_metalness",
        "coat_weight",
        "fuzz_weight",
        "subsurface_weight",
    ] {
        let Some(cyc) = openpbr_to_cycles_principled_socket(port) else {
            panic!("unmapped socket {port}");
        };
        assert_eq!(cycles_principled_socket_to_openpbr(cyc), Some(port));
    }

    let base = Vec3::new(0.3, -0.4, 0.866_025_4).normalize();
    let blended = rnm(base, Vec3::Z);
    assert!(base.distance(blended) < 1e-6);

    let f0 = Vec3::splat(0.04);
    assert_eq!(thin_film_airy(f0, 0.8, 0.0, 0.5, 1.4), f0);
    let irid = thin_film_airy(Vec3::splat(0.60), 0.8, 1.0, 0.32, 1.38);
    assert!(
        (irid.max_element() - irid.min_element()) > 0.05,
        "got {irid:?}"
    );
    let _ = ColorBlendMode::Mix;
}

#[test]
fn voronoi_f1_matches_blender_cpu_cycles_float_bake() {
    // Unnormalized 3D Euclidean distance, randomness 1 and detail 0. Both
    // positions and distances are float emission passes from Blender 5.3.
    let samples = [
        ([0.011_876_25, 0.021_877_5, 0.03], 0.709_878_7),
        ([0.014_376_249, 0.031_877_5, 0.03], 0.570_716_1),
        ([0.014_376_249, 0.033_127_498, 0.03], 0.128_677_41),
    ];
    for (pos, expected) in samples {
        let actual =
            openpbr_core::math::voronoi_f1_3d(bevy_math::Vec3::from_array(pos), 986.0, 1.0);
        assert!(
            (actual - expected).abs() < 5e-6,
            "distance {actual}, Blender {expected}"
        );
    }
    let lattice = bevy_math::Vec3::new(-2.0, 0.0, 3.0);
    assert_eq!(openpbr_core::math::voronoi_f1_3d(lattice, 1.0, 0.0), 0.0);
}

#[test]
fn rgb_blend_guard_cases() {
    use openpbr_core::math::blend_rgb;
    let a = Vec3::new(0.0, 0.25, 0.75);
    let gray = Vec3::splat(0.5);
    for mode in [ColorBlendMode::Color, ColorBlendMode::Hue] {
        assert_eq!(blend_rgb(0.7, a, gray, mode, false), a);
    }
    assert_eq!(
        blend_rgb(0.5, gray, a, ColorBlendMode::Saturation, false),
        gray
    );
    assert_eq!(
        blend_rgb(1.0, a, Vec3::ZERO, ColorBlendMode::Divide, false),
        a
    );
    assert_eq!(
        blend_rgb(1.0, a, Vec3::ONE, ColorBlendMode::Dodge, false),
        Vec3::new(0.0, 1.0, 1.0)
    );
    assert_eq!(
        blend_rgb(1.0, Vec3::ONE, Vec3::ZERO, ColorBlendMode::Burn, false),
        Vec3::ZERO
    );
    assert_eq!(
        blend_rgb(
            1.0,
            Vec3::ONE,
            Vec3::splat(2.0),
            ColorBlendMode::Exclusion,
            false
        ),
        Vec3::ZERO
    );
}

#[test]
fn curve_table_extends_clips_then_mixes() {
    use openpbr_core::curve::CurveTable;
    let mut curve = CurveTable {
        range: [-1.0, 1.0],
        slopes: [2.0, -0.5],
        clip: None,
        samples: vec![0.0, 0.25, 1.0],
    };
    assert!(curve.is_valid());
    for (x, expected) in [(-2.0, -2.0), (-0.5, 0.125), (0.5, 0.625), (2.0, 0.5)] {
        assert!((curve.evaluate(1.0, x) - expected).abs() < 1e-6);
    }
    curve.clip = Some([0.0, 0.75]);
    assert!((curve.evaluate(1.5, -2.0) - 1.0).abs() < 1e-6);
    assert!((curve.evaluate(0.5, 1.0) - 0.875).abs() < 1e-6);
}
