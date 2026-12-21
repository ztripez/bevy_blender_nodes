//! Procedural textures and Mapping in shader trees. Expected texture values were evaluated by
//! Blender `5.2.0` (see `openpbr-core/tests/patterns.rs`); unlisted sockets take the node
//! defaults, as they do when Blender does not export a disabled socket.

use super::shader_support::*;
use super::{link, node};
use bevy_blender_nodes_ir::{GraphNodeIr, NodeSocketIr, SocketValue};
use bevy_math::Vec3;
use openpbr_core::{SurfaceSampleCtx, expr::ExprNode};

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

#[test]
fn image_texture_applies_rotated_mapping_and_projections() {
    let image = node(
        "Image",
        "ShaderNodeTexImage",
        &[("projection", text("TUBE"))],
        vec![vector("Vector", [0.0; 3])],
        vec![out("Color", "NodeSocketColor")],
    );
    let lowered = emission(
        vec![mapping("POINT", transform_inputs([0.0, 0.0, 1.0])), image],
        vec![link("Node", "Vector", "Image", "Vector", 0)],
        ("Image", "Color"),
    );
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    let mut ctx = SurfaceSampleCtx::standard_test();
    ctx.images.insert(
        "Image".to_string(),
        openpbr_core::image_sample::SampledImage2d {
            width: 2,
            height: 2,
            pixels: vec![
                [0.2, 0.4, 0.6, 1.0],
                [0.8, 0.2, 0.1, 1.0],
                [0.1, 0.9, 0.3, 1.0],
                [0.5, 0.5, 0.5, 1.0],
            ],
        },
    );
    assert!(sample(&lowered, &ctx).is_finite());
}
