//! Lowering of the Cycles-exact procedural texture nodes (`ShaderNodeTexNoise`,
//! `ShaderNodeTexVoronoi`, `ShaderNodeTexWave`) and the general `ShaderNodeMapping` transform.
//!
//! Enum identifiers are taken verbatim from Blender `rna_nodetree.cc` (`v5.2.0`).

use super::{
    LowerCtx, ScopeEnv, eval_coord_or_default, eval_socket_const_vec3, eval_socket_in,
    is_socket_linked,
};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::{
    BlenderNoiseType, ExprId, ExprNode, VectorMappingType, VoronoiFeature, VoronoiMetric,
    VoronoiOutput, WaveBandsDir, WaveKind, WaveProfile, WaveRingsDir,
};

fn prop<'a>(node: &'a GraphNodeIr, key: &str, default: &'a str) -> &'a str {
    node.properties
        .get(key)
        .and_then(SocketValue::as_str)
        .unwrap_or(default)
}

fn dimensions(node: &GraphNodeIr, key: &str) -> u8 {
    match prop(node, key, "3D") {
        "1D" => 1,
        "2D" => 2,
        "4D" => 4,
        _ => 3,
    }
}

fn vector_input(
    node: &GraphNodeIr,
    dims: u8,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if dims == 1 {
        ctx.graph.const_vec3([0.0; 3])
    } else {
        eval_coord_or_default(node, "Vector", env, ctx, depth + 1)
    }
}

fn w_input(
    node: &GraphNodeIr,
    dims: u8,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    if dims == 1 || dims == 4 {
        eval_socket_in(node, "W", 1, env, ctx, depth + 1)
    } else {
        ctx.graph.const_f32(0.0)
    }
}

/// `ShaderNodeTexNoise`: `Fac` (scalar) and `Color` outputs.
pub(super) fn lower_tex_noise(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let dimensions = dimensions(node, "noise_dimensions");
    let noise_type = match prop(node, "noise_type", "FBM") {
        "MULTIFRACTAL" => BlenderNoiseType::Multifractal,
        "RIDGED_MULTIFRACTAL" => BlenderNoiseType::RidgedMultifractal,
        "HYBRID_MULTIFRACTAL" => BlenderNoiseType::HybridMultifractal,
        "HETERO_TERRAIN" => BlenderNoiseType::HeteroTerrain,
        _ => BlenderNoiseType::Fbm,
    };
    let normalize = node
        .properties
        .get("normalize")
        .is_none_or(SocketValue::as_bool);
    let vector = vector_input(node, dimensions, env, ctx, depth);
    let w = w_input(node, dimensions, env, ctx, depth);
    let scale = eval_socket_in(node, "Scale", 2, env, ctx, depth + 1);
    let detail = eval_socket_in(node, "Detail", 3, env, ctx, depth + 1);
    let roughness = eval_socket_in(node, "Roughness", 4, env, ctx, depth + 1);
    let lacunarity = eval_socket_in(node, "Lacunarity", 5, env, ctx, depth + 1);
    let offset = eval_socket_in(node, "Offset", 6, env, ctx, depth + 1);
    let gain = eval_socket_in(node, "Gain", 7, env, ctx, depth + 1);
    let distortion = eval_socket_in(node, "Distortion", 8, env, ctx, depth + 1);
    ctx.graph.push(ExprNode::BlenderNoise {
        vector,
        w,
        scale,
        detail,
        roughness,
        lacunarity,
        offset,
        gain,
        distortion,
        dimensions,
        noise_type,
        normalize,
        output_color: output == "Color",
    })
}

/// `ShaderNodeTexVoronoi`: `Distance`, `Color`, `Position`, `W`, `Radius` outputs.
pub(super) fn lower_tex_voronoi(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let dimensions = dimensions(node, "voronoi_dimensions");
    let feature = match prop(node, "feature", "F1") {
        "F2" => VoronoiFeature::F2,
        "SMOOTH_F1" => VoronoiFeature::SmoothF1,
        "DISTANCE_TO_EDGE" => VoronoiFeature::DistanceToEdge,
        "N_SPHERE_RADIUS" => VoronoiFeature::NSphereRadius,
        _ => VoronoiFeature::F1,
    };
    let metric = match prop(node, "distance", "EUCLIDEAN") {
        "MANHATTAN" => VoronoiMetric::Manhattan,
        "CHEBYCHEV" => VoronoiMetric::Chebychev,
        "MINKOWSKI" => VoronoiMetric::Minkowski,
        _ => VoronoiMetric::Euclidean,
    };
    let output = match output {
        "Color" => VoronoiOutput::Color,
        "Position" => VoronoiOutput::Position,
        "W" => VoronoiOutput::W,
        "Radius" => VoronoiOutput::Radius,
        _ => VoronoiOutput::Distance,
    };
    let normalize = node
        .properties
        .get("normalize")
        .is_some_and(SocketValue::as_bool);
    let vector = vector_input(node, dimensions, env, ctx, depth);
    let w = w_input(node, dimensions, env, ctx, depth);
    let scale = eval_socket_in(node, "Scale", 2, env, ctx, depth + 1);
    let detail = eval_socket_in(node, "Detail", 3, env, ctx, depth + 1);
    let roughness = eval_socket_in(node, "Roughness", 4, env, ctx, depth + 1);
    let lacunarity = eval_socket_in(node, "Lacunarity", 5, env, ctx, depth + 1);
    let smoothness = eval_socket_in(node, "Smoothness", 6, env, ctx, depth + 1);
    let exponent = eval_socket_in(node, "Exponent", 7, env, ctx, depth + 1);
    let randomness = eval_socket_in(node, "Randomness", 8, env, ctx, depth + 1);
    ctx.graph.push(ExprNode::BlenderVoronoi {
        vector,
        w,
        scale,
        detail,
        roughness,
        lacunarity,
        smoothness,
        exponent,
        randomness,
        dimensions,
        feature,
        metric,
        normalize,
        output,
    })
}

/// `ShaderNodeTexWave`: `Color` and `Fac` outputs (identical scalar value).
pub(super) fn lower_tex_wave(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let kind = match prop(node, "wave_type", "BANDS") {
        "RINGS" => WaveKind::Rings,
        _ => WaveKind::Bands,
    };
    let bands_dir = match prop(node, "bands_direction", "X") {
        "Y" => WaveBandsDir::Y,
        "Z" => WaveBandsDir::Z,
        "DIAGONAL" => WaveBandsDir::Diagonal,
        _ => WaveBandsDir::X,
    };
    let rings_dir = match prop(node, "rings_direction", "X") {
        "Y" => WaveRingsDir::Y,
        "Z" => WaveRingsDir::Z,
        "SPHERICAL" => WaveRingsDir::Spherical,
        _ => WaveRingsDir::X,
    };
    let profile = match prop(node, "wave_profile", "SIN") {
        "SAW" => WaveProfile::Saw,
        "TRI" => WaveProfile::Triangle,
        _ => WaveProfile::Sine,
    };
    let vector = eval_coord_or_default(node, "Vector", env, ctx, depth + 1);
    let scale = eval_socket_in(node, "Scale", 1, env, ctx, depth + 1);
    let distortion = eval_socket_in(node, "Distortion", 2, env, ctx, depth + 1);
    let detail = eval_socket_in(node, "Detail", 3, env, ctx, depth + 1);
    let detail_scale = eval_socket_in(node, "Detail Scale", 4, env, ctx, depth + 1);
    let detail_roughness = eval_socket_in(node, "Detail Roughness", 5, env, ctx, depth + 1);
    let phase_offset = eval_socket_in(node, "Phase Offset", 6, env, ctx, depth + 1);
    ctx.graph.push(ExprNode::BlenderWave {
        vector,
        scale,
        distortion,
        detail,
        detail_scale,
        detail_roughness,
        phase_offset,
        kind,
        bands_dir,
        rings_dir,
        profile,
    })
}

/// `ShaderNodeMapping`: point mappings with constant transform inputs keep the affine
/// [`ExprNode::UvMapping`] form (so image-texture UV scale/offset folding still applies); every
/// other configuration lowers to the dynamic [`ExprNode::VectorMapping`].
pub(super) fn lower_mapping(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let kind = match prop(node, "vector_type", "POINT") {
        "TEXTURE" => VectorMappingType::Texture,
        "VECTOR" => VectorMappingType::Vector,
        "NORMAL" => VectorMappingType::Normal,
        _ => VectorMappingType::Point,
    };
    let vector = eval_socket_in(node, "Vector", 0, env, ctx, depth + 1);
    let linked = ["Location", "Rotation", "Scale"]
        .iter()
        .any(|name| is_socket_linked(node, name, env));
    if kind == VectorMappingType::Point && !linked {
        let location = eval_socket_const_vec3(node, "Location", 1, [0.0; 3], env, ctx, depth + 1);
        let rotation = eval_socket_const_vec3(node, "Rotation", 2, [0.0; 3], env, ctx, depth + 1);
        let scale = eval_socket_const_vec3(node, "Scale", 3, [1.0; 3], env, ctx, depth + 1);
        return ctx.graph.push(ExprNode::UvMapping {
            vector,
            location,
            rotation,
            scale,
        });
    }
    let location = eval_socket_in(node, "Location", 1, env, ctx, depth + 1);
    let rotation = eval_socket_in(node, "Rotation", 2, env, ctx, depth + 1);
    let scale = eval_socket_in(node, "Scale", 3, env, ctx, depth + 1);
    ctx.graph.push(ExprNode::VectorMapping {
        vector,
        location,
        rotation,
        scale,
        kind,
    })
}
