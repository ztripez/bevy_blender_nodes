//! Reads the settings of procedural texture nodes, for both Shader and Geometry lowering.
//!
//! Enum identifiers are taken verbatim from Blender `rna_nodetree.cc` (`v5.2.0`).

use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::textures::{
    BlenderNoiseType, BrickLayout, TextureKernel, TextureOutput, VoronoiFeature, VoronoiMetric,
    WaveBandsDir, WaveKind, WaveProfile, WaveRingsDir,
};

fn prop<'a>(node: &'a GraphNodeIr, key: &str, default: &'a str) -> &'a str {
    node.properties
        .get(key)
        .and_then(SocketValue::as_str)
        .unwrap_or(default)
}

fn number(node: &GraphNodeIr, key: &str, default: f32) -> f32 {
    node.properties
        .get(key)
        .map_or(default, SocketValue::as_f32)
}

fn flag(node: &GraphNodeIr, key: &str, default: bool) -> bool {
    node.properties
        .get(key)
        .map_or(default, SocketValue::as_bool)
}

fn dimensions(node: &GraphNodeIr, key: &str) -> u8 {
    match prop(node, key, "3D") {
        "1D" => 1,
        "2D" => 2,
        "4D" => 4,
        _ => 3,
    }
}

fn noise(node: &GraphNodeIr) -> TextureKernel {
    TextureKernel::Noise {
        dimensions: dimensions(node, "noise_dimensions"),
        noise_type: match prop(node, "noise_type", "FBM") {
            "MULTIFRACTAL" => BlenderNoiseType::Multifractal,
            "RIDGED_MULTIFRACTAL" => BlenderNoiseType::RidgedMultifractal,
            "HYBRID_MULTIFRACTAL" => BlenderNoiseType::HybridMultifractal,
            "HETERO_TERRAIN" => BlenderNoiseType::HeteroTerrain,
            _ => BlenderNoiseType::Fbm,
        },
        normalize: flag(node, "normalize", true),
    }
}

fn voronoi(node: &GraphNodeIr) -> TextureKernel {
    TextureKernel::Voronoi {
        dimensions: dimensions(node, "voronoi_dimensions"),
        feature: match prop(node, "feature", "F1") {
            "F2" => VoronoiFeature::F2,
            "SMOOTH_F1" => VoronoiFeature::SmoothF1,
            "DISTANCE_TO_EDGE" => VoronoiFeature::DistanceToEdge,
            "N_SPHERE_RADIUS" => VoronoiFeature::NSphereRadius,
            _ => VoronoiFeature::F1,
        },
        metric: match prop(node, "distance", "EUCLIDEAN") {
            "MANHATTAN" => VoronoiMetric::Manhattan,
            "CHEBYCHEV" => VoronoiMetric::Chebychev,
            "MINKOWSKI" => VoronoiMetric::Minkowski,
            _ => VoronoiMetric::Euclidean,
        },
        normalize: flag(node, "normalize", false),
    }
}

fn wave(node: &GraphNodeIr) -> TextureKernel {
    TextureKernel::Wave {
        kind: match prop(node, "wave_type", "BANDS") {
            "RINGS" => WaveKind::Rings,
            _ => WaveKind::Bands,
        },
        bands_dir: match prop(node, "bands_direction", "X") {
            "Y" => WaveBandsDir::Y,
            "Z" => WaveBandsDir::Z,
            "DIAGONAL" => WaveBandsDir::Diagonal,
            _ => WaveBandsDir::X,
        },
        rings_dir: match prop(node, "rings_direction", "X") {
            "Y" => WaveRingsDir::Y,
            "Z" => WaveRingsDir::Z,
            "SPHERICAL" => WaveRingsDir::Spherical,
            _ => WaveRingsDir::X,
        },
        profile: match prop(node, "wave_profile", "SIN") {
            "SAW" => WaveProfile::Saw,
            "TRI" => WaveProfile::Triangle,
            _ => WaveProfile::Sine,
        },
    }
}

fn brick(node: &GraphNodeIr) -> TextureKernel {
    let default = BrickLayout::default();
    #[expect(clippy::cast_possible_truncation)]
    let frequency = |key, fallback: i32| {
        node.properties
            .get(key)
            .map_or(fallback, |value| value.as_f32() as i32)
    };
    TextureKernel::Brick {
        layout: BrickLayout {
            offset: number(node, "offset", default.offset),
            offset_frequency: frequency("offset_frequency", default.offset_frequency),
            squash: number(node, "squash", default.squash),
            squash_frequency: frequency("squash_frequency", default.squash_frequency),
        },
    }
}

/// The texture described by `node`, or `None` for any other node.
pub(crate) fn kernel(node: &GraphNodeIr) -> Option<TextureKernel> {
    Some(match node.bl_idname.as_str() {
        "ShaderNodeTexNoise" => noise(node),
        "ShaderNodeTexVoronoi" => voronoi(node),
        "ShaderNodeTexWave" => wave(node),
        "ShaderNodeTexWhiteNoise" => TextureKernel::WhiteNoise {
            dimensions: dimensions(node, "noise_dimensions"),
        },
        "ShaderNodeTexMagic" => {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let depth = number(node, "turbulence_depth", 2.0).clamp(0.0, 10.0) as u8;
            TextureKernel::Magic { depth }
        }
        "ShaderNodeTexBrick" => brick(node),
        "ShaderNodeTexGabor" => TextureKernel::Gabor {
            three_d: prop(node, "gabor_type", "2D") == "3D",
        },
        _ => return None,
    })
}

/// The output selected by a socket identifier.
pub(crate) fn output(socket: &str) -> TextureOutput {
    match socket {
        "Color" => TextureOutput::Color,
        "Phase" => TextureOutput::Phase,
        "Intensity" => TextureOutput::Intensity,
        "Position" => TextureOutput::Position,
        "W" => TextureOutput::W,
        "Radius" => TextureOutput::Radius,
        _ => TextureOutput::Scalar,
    }
}
