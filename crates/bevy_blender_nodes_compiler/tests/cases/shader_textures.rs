//! Procedural textures and Mapping in shader trees. Expected texture values were evaluated by
//! Blender `5.2.0` (see `openpbr-core/tests/patterns.rs`); unlisted sockets take the node
//! defaults, as they do when Blender does not export a disabled socket.

use super::shader_support::*;
use super::{link, node};
use bevy_blender_nodes_compiler::shader_lower::LoweredBlenderMaterial;
use bevy_blender_nodes_ir::{GraphNodeIr, MaterialTextureSlotIr, NodeSocketIr, SocketValue};
use bevy_math::Vec3;
use openpbr_core::{SurfaceSampleCtx, WrapMode, expr::ExprNode, images::SampledImage};
use std::sync::Arc;

fn coordinate(point: [f32; 3]) -> GraphNodeIr {
    node(
        "Coord",
        "ShaderNodeCombineXYZ",
        &[],
        vec![
            float("X", point[0]),
            float("Y", point[1]),
            float("Z", point[2]),
        ],
        vec![out("Vector", "NodeSocketVector")],
    )
}

fn texture(bl_idname: &str, properties: &[(&str, SocketValue)], outputs: &[&str]) -> GraphNodeIr {
    let outputs = outputs
        .iter()
        .map(|name| out(name, "NodeSocketFloat"))
        .collect();
    let inputs = vec![vector("Vector", [0.0; 3])];
    node("Node", bl_idname, properties, inputs, outputs)
}

/// Output `socket` of a texture whose `Vector` is linked to `point`.
fn at(point: [f32; 3], source: GraphNodeIr, socket: &str) -> Vec3 {
    let feed = link("Coord", "Vector", "Node", "Vector", 0);
    let lowered = emission(
        vec![coordinate(point), source],
        vec![feed],
        ("Node", socket),
    );
    sample(&lowered, &SurfaceSampleCtx::standard_test())
}

#[test]
fn pattern_textures_use_blender_defaults() {
    let p = [0.1, 0.2, 0.3];
    let magic = || texture("ShaderNodeTexMagic", &[], &["Color", "Fac"]);
    let color = Vec3::new(0.887_124, 0.903_017, 1.0);
    close(at(p, magic(), "Color"), color);
    close(
        at(p, magic(), "Fac"),
        Vec3::splat(color.element_sum() / 3.0),
    );

    let brick = || texture("ShaderNodeTexBrick", &[], &["Color", "Fac"]);
    let body = [0.73, -0.41, 1.9];
    close(at(body, brick(), "Color"), Vec3::splat(0.682_374));
    close(at(body, brick(), "Fac"), Vec3::ZERO);

    let gabor = || texture("ShaderNodeTexGabor", &[], &["Value", "Phase", "Intensity"]);
    close(at(p, gabor(), "Value"), Vec3::splat(0.423_616));
    close(at(p, gabor(), "Phase"), Vec3::splat(0.224_545));
    close(at(p, gabor(), "Intensity"), Vec3::splat(0.154_744));

    let white = || texture("ShaderNodeTexWhiteNoise", &[], &["Value", "Color"]);
    close(at(p, white(), "Value"), Vec3::splat(0.374_318));
    close(
        at(p, white(), "Color"),
        Vec3::new(0.374_318, 0.088_669, 0.189_994),
    );
}

#[test]
fn unlinked_white_noise_reads_its_socket_value() {
    let mut source = texture("ShaderNodeTexWhiteNoise", &[], &["Value"]);
    source.inputs = vec![vector("Vector", [0.1, 0.2, 0.3])];
    let lowered = emission(vec![source], vec![], ("Node", "Value"));
    let got = sample(&lowered, &SurfaceSampleCtx::standard_test());
    close(got, Vec3::splat(0.374_318));
}

#[test]
fn noise_voronoi_and_wave_lower_every_setting() {
    let cases = [
        (
            "ShaderNodeTexNoise",
            vec![
                ("noise_dimensions", text("4D")),
                ("noise_type", text("HYBRID_MULTIFRACTAL")),
            ],
            "Color",
        ),
        (
            "ShaderNodeTexVoronoi",
            vec![
                ("voronoi_dimensions", text("2D")),
                ("feature", text("SMOOTH_F1")),
                ("distance", text("MINKOWSKI")),
            ],
            "Position",
        ),
        (
            "ShaderNodeTexWave",
            vec![
                ("wave_type", text("RINGS")),
                ("rings_direction", text("SPHERICAL")),
                ("wave_profile", text("TRI")),
            ],
            "Color",
        ),
    ];
    for (bl_idname, properties, socket) in cases {
        let source = texture(bl_idname, &properties, &[socket]);
        assert!(
            at([0.3, 0.7, 0.9], source, socket).is_finite(),
            "{bl_idname}"
        );
    }
}

fn mapping(vector_type: &str, inputs: Vec<NodeSocketIr>) -> GraphNodeIr {
    node(
        "Node",
        "ShaderNodeMapping",
        &[("vector_type", text(vector_type))],
        inputs,
        vec![out("Vector", "NodeSocketVector")],
    )
}

fn transform_inputs(rotation: [f32; 3]) -> Vec<NodeSocketIr> {
    vec![
        vector("Vector", [1.0, 2.0, 3.0]),
        vector("Location", [10.0, 0.0, 0.0]),
        vector("Rotation", rotation),
        vector("Scale", [2.0, 2.0, 2.0]),
    ]
}

#[test]
fn mapping_applies_a_linked_non_constant_transform() {
    let position = node(
        "Geo",
        "ShaderNodeNewGeometry",
        &[],
        vec![],
        vec![out("Position", "NodeSocketVector")],
    );
    let ctx = SurfaceSampleCtx::standard_test();
    let position_value = sample(
        &emission(vec![position.clone()], vec![], ("Geo", "Position")),
        &ctx,
    );
    let lowered = emission(
        vec![position, mapping("POINT", transform_inputs([0.0; 3]))],
        vec![link("Geo", "Position", "Node", "Scale", 0)],
        ("Node", "Vector"),
    );
    assert!(
        lowered
            .expressions
            .nodes
            .iter()
            .any(|node| matches!(node, ExprNode::VectorMapping { .. })),
        "expected a dynamic mapping"
    );
    let expected = Vec3::new(1.0, 2.0, 3.0) * position_value + Vec3::X * 10.0;
    close(sample(&lowered, &ctx), expected);
}

#[test]
fn mapping_vector_type_ignores_location() {
    let lowered = emission(
        vec![mapping("VECTOR", transform_inputs([0.0; 3]))],
        vec![],
        ("Node", "Vector"),
    );
    let got = sample(&lowered, &SurfaceSampleCtx::standard_test());
    close(got, Vec3::new(2.0, 4.0, 6.0));
}

fn image(properties: &[(&str, SocketValue)]) -> GraphNodeIr {
    let mut properties = properties.to_vec();
    properties.push(("colorspace", text("Non-Color")));
    node(
        "Image",
        "ShaderNodeTexImage",
        &properties,
        vec![vector("Vector", [0.0; 3])],
        vec![out("Color", "NodeSocketColor")],
    )
}

const RED: [f32; 4] = [0.2, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 0.6, 1.0];

/// A context whose `Image` slot is a 2x1 image, red then blue.
fn image_ctx() -> SurfaceSampleCtx {
    let mut ctx = SurfaceSampleCtx::standard_test();
    let texels = vec![RED, BLUE];
    let image = SampledImage {
        width: 2,
        height: 1,
        texels,
    };
    ctx.images.insert("Image".into(), Arc::new(image));
    ctx
}

/// The Image Texture `Color` at a linked constant coordinate.
fn image_at(point: [f32; 3], properties: &[(&str, SocketValue)]) -> LoweredBlenderMaterial {
    emission(
        vec![coordinate(point), image(properties)],
        vec![link("Coord", "Vector", "Image", "Vector", 0)],
        ("Image", "Color"),
    )
}

fn has_image_sample(lowered: &LoweredBlenderMaterial) -> bool {
    lowered
        .expressions
        .nodes
        .iter()
        .any(|node| matches!(node, ExprNode::ImageTexture { .. }))
}

#[test]
fn image_texture_samples_at_a_computed_coordinate() {
    // Cycles' linear interpolation reads texel centres at `u * width - 0.5`.
    let lowered = image_at([0.6, 0.5, 0.0], &[]);
    assert!(has_image_sample(&lowered));
    let red = Vec3::from_slice(&RED);
    let blue = Vec3::from_slice(&BLUE);
    close(sample(&lowered, &image_ctx()), red.lerp(blue, 0.7));

    let closest = image_at([0.6, 0.5, 0.0], &[("interpolation", text("Closest"))]);
    close(sample(&closest, &image_ctx()), blue);
}

#[test]
fn image_texture_applies_a_rotated_mapping() {
    let inputs = vec![
        vector("Vector", [0.25, 0.5, 0.0]),
        vector("Location", [0.0; 3]),
        vector("Rotation", [0.0, 0.0, std::f32::consts::PI]),
        vector("Scale", [1.0; 3]),
    ];
    // A half turn about Z takes u = 0.25 to -0.25, the right texel's centre once repeated.
    let lowered = emission(
        vec![mapping("POINT", inputs), image(&[])],
        vec![link("Node", "Vector", "Image", "Vector", 0)],
        ("Image", "Color"),
    );
    close(sample(&lowered, &image_ctx()), Vec3::from_slice(&BLUE));
}

#[test]
fn image_texture_projects_onto_a_sphere_and_a_box() {
    // `texco_remap_square` takes the point to `(-1, 0, 0)`, which both map to u = 0.75:
    // the right texel's centre.
    let tube = image_at([0.0, 0.5, 0.5], &[("projection", text("TUBE"))]);
    let sphere = image_at([0.0, 0.5, 0.5], &[("projection", text("SPHERE"))]);
    for lowered in [&tube, &sphere] {
        assert!(
            lowered
                .expressions
                .nodes
                .iter()
                .any(|node| matches!(node, ExprNode::TexProjection { .. }))
        );
        assert!(has_image_sample(lowered));
    }
    close(sample(&tube, &image_ctx()), Vec3::from_slice(&BLUE));
    close(sample(&sphere, &image_ctx()), Vec3::from_slice(&BLUE));

    let boxed = image_at(
        [0.25, 0.5, 0.5],
        &[
            ("projection", text("BOX")),
            ("projection_blend", SocketValue::Float(0.2)),
        ],
    );
    assert!(
        boxed
            .expressions
            .nodes
            .iter()
            .any(|node| matches!(node, ExprNode::ImageBox { .. }))
    );
    assert!(sample(&boxed, &image_ctx()).is_finite());
}

#[test]
fn image_texture_warns_that_cubic_is_sampled_as_linear() {
    let lowered = image_at([0.6, 0.5, 0.0], &[("interpolation", text("Cubic"))]);
    assert!(warnings(&lowered).contains("sampled as Linear"));
}

#[test]
fn computed_image_coordinates_reach_the_shader() {
    for projection in ["FLAT", "BOX"] {
        let mut nodes = vec![
            coordinate([0.6, 0.5, 0.0]),
            image(&[
                ("projection", text(projection)),
                ("interpolation", text("Closest")),
            ]),
        ];
        nodes.push(node(
            "Emit",
            "ShaderNodeEmission",
            &[],
            vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
            vec![out("Emission", "NodeSocketShader")],
        ));
        let links = vec![
            link("Coord", "Vector", "Image", "Vector", 0),
            link("Image", "Color", "Emit", "Color", 0),
            link("Emit", "Emission", "Output", "Surface", 0),
        ];
        let mut mat = material(tree(nodes, links));
        mat.textures = vec![MaterialTextureSlotIr {
            node_name: "Image".into(),
            image_name: "Checker".into(),
            relative_path: "textures/0_Checker.png".into(),
            is_srgb: false,
            wrap: WrapMode::Periodic,
        }];
        let (_, fragment) = material_shaders(mat);
        assert!(
            fragment.contains("openpbr_texel_closest(extra_tex_0"),
            "{projection}: {fragment}"
        );
    }
}
