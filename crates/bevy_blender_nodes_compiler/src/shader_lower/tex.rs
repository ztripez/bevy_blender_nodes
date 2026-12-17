//! Lowering of the Cycles procedural texture nodes (Noise, Voronoi, Wave, White Noise, Magic,
//! Brick, Gabor) and of the `ShaderNodeMapping` transform.
//!
//! Enum identifiers are taken verbatim from Blender `rna_nodetree.cc` (`v5.2.0`). Blender does
//! not export disabled sockets, so inputs are found by name and never by position.

use super::{LowerCtx, ScopeEnv, eval_coord_or_default, eval_socket};
use crate::sockets;
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::{
    BlenderNoiseType, ExprId, ExprNode, VectorMappingType, VoronoiFeature, VoronoiMetric,
    VoronoiOutput, WaveBandsDir, WaveKind, WaveProfile, WaveRingsDir,
};
use openpbr_core::patterns::{BrickLayout, GaborOutput};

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

fn dimensions(node: &GraphNodeIr, key: &str) -> u8 {
    match prop(node, key, "3D") {
        "1D" => 1,
        "2D" => 2,
        "4D" => 4,
        _ => 3,
    }
}

/// One texture node being lowered.
struct Inputs<'n, 'e, 'c, 'm, 'k> {
    node: &'n GraphNodeIr,
    env: &'e mut ScopeEnv<'m>,
    ctx: &'c mut LowerCtx<'k>,
    depth: usize,
}

impl Inputs<'_, '_, '_, '_, '_> {
    fn linked_or_default(&mut self, name: &str) -> Option<ExprId> {
        let socket = sockets::input(self.node, name)?;
        Some(eval_socket(
            self.node,
            socket,
            self.env,
            self.ctx,
            self.depth + 1,
        ))
    }

    fn float(&mut self, name: &str, default: f32) -> ExprId {
        self.linked_or_default(name)
            .unwrap_or_else(|| self.ctx.graph.const_f32(default))
    }

    fn vec3(&mut self, name: &str, default: [f32; 3]) -> ExprId {
        self.linked_or_default(name)
            .unwrap_or_else(|| self.ctx.graph.const_vec3(default))
    }

    /// An unlinked texture `Vector` reads Generated coordinates.
    fn coordinates(&mut self) -> ExprId {
        eval_coord_or_default(self.node, "Vector", self.env, self.ctx, self.depth + 1)
    }

    fn vector_and_w(&mut self, dimensions: u8) -> (ExprId, ExprId) {
        let vector = if dimensions == 1 {
            self.ctx.graph.const_vec3([0.0; 3])
        } else {
            self.coordinates()
        };
        let w = if dimensions == 1 || dimensions == 4 {
            self.float("W", 0.0)
        } else {
            self.ctx.graph.const_f32(0.0)
        };
        (vector, w)
    }
}

/// Lowers a procedural texture node, or returns `None` for any other node.
pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    let mut inputs = Inputs {
        node,
        env,
        ctx,
        depth,
    };
    Some(match node.bl_idname.as_str() {
        "ShaderNodeTexNoise" => noise(&mut inputs, output),
        "ShaderNodeTexVoronoi" => voronoi(&mut inputs, output),
        "ShaderNodeTexWave" => wave(&mut inputs),
        "ShaderNodeTexWhiteNoise" => white_noise(&mut inputs, output),
        "ShaderNodeTexMagic" => magic(&mut inputs, output),
        "ShaderNodeTexBrick" => brick(&mut inputs, output),
        "ShaderNodeTexGabor" => gabor(&mut inputs, output),
        "ShaderNodeMapping" => mapping(&mut inputs),
        _ => return None,
    })
}

/// `ShaderNodeTexNoise`: `Fac` (scalar) and `Color` outputs.
fn noise(inputs: &mut Inputs<'_, '_, '_, '_, '_>, output: &str) -> ExprId {
    let node = inputs.node;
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
    let (vector, w) = inputs.vector_and_w(dimensions);
    let scale = inputs.float("Scale", 5.0);
    let detail = inputs.float("Detail", 2.0);
    let roughness = inputs.float("Roughness", 0.5);
    let lacunarity = inputs.float("Lacunarity", 2.0);
    let offset = inputs.float("Offset", 0.0);
    let gain = inputs.float("Gain", 1.0);
    let distortion = inputs.float("Distortion", 0.0);
    inputs.ctx.graph.push(ExprNode::BlenderNoise {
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
fn voronoi(inputs: &mut Inputs<'_, '_, '_, '_, '_>, output: &str) -> ExprId {
    let node = inputs.node;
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
    let (vector, w) = inputs.vector_and_w(dimensions);
    let scale = inputs.float("Scale", 5.0);
    let detail = inputs.float("Detail", 0.0);
    let roughness = inputs.float("Roughness", 0.5);
    let lacunarity = inputs.float("Lacunarity", 2.0);
    let smoothness = inputs.float("Smoothness", 1.0);
    let exponent = inputs.float("Exponent", 0.5);
    let randomness = inputs.float("Randomness", 1.0);
    inputs.ctx.graph.push(ExprNode::BlenderVoronoi {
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
fn wave(inputs: &mut Inputs<'_, '_, '_, '_, '_>) -> ExprId {
    let node = inputs.node;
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
    let vector = inputs.coordinates();
    let scale = inputs.float("Scale", 5.0);
    let distortion = inputs.float("Distortion", 0.0);
    let detail = inputs.float("Detail", 2.0);
    let detail_scale = inputs.float("Detail Scale", 1.0);
    let detail_roughness = inputs.float("Detail Roughness", 0.5);
    let phase_offset = inputs.float("Phase Offset", 0.0);
    inputs.ctx.graph.push(ExprNode::BlenderWave {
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

fn white_noise(inputs: &mut Inputs<'_, '_, '_, '_, '_>, output: &str) -> ExprId {
    let dimensions = dimensions(inputs.node, "noise_dimensions");
    let (vector, w) = inputs.vector_and_w(dimensions);
    inputs.ctx.graph.push(ExprNode::WhiteNoise {
        vector,
        w,
        dimensions,
        output_color: output == "Color",
    })
}

fn magic(inputs: &mut Inputs<'_, '_, '_, '_, '_>, output: &str) -> ExprId {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let depth = number(inputs.node, "turbulence_depth", 2.0).clamp(0.0, 10.0) as u8;
    let vector = inputs.coordinates();
    let scale = inputs.float("Scale", 5.0);
    let distortion = inputs.float("Distortion", 1.0);
    inputs.ctx.graph.push(ExprNode::Magic {
        vector,
        scale,
        distortion,
        depth,
        output_color: output == "Color",
    })
}

fn brick_layout(node: &GraphNodeIr) -> BrickLayout {
    let default = BrickLayout::default();
    #[expect(clippy::cast_possible_truncation)]
    let frequency = |key, fallback: i32| {
        node.properties
            .get(key)
            .map_or(fallback, |value| value.as_f32() as i32)
    };
    BrickLayout {
        offset: number(node, "offset", default.offset),
        offset_frequency: frequency("offset_frequency", default.offset_frequency),
        squash: number(node, "squash", default.squash),
        squash_frequency: frequency("squash_frequency", default.squash_frequency),
    }
}

fn brick(inputs: &mut Inputs<'_, '_, '_, '_, '_>, output: &str) -> ExprId {
    let layout = brick_layout(inputs.node);
    let vector = inputs.coordinates();
    let color1 = inputs.vec3("Color1", [0.8; 3]);
    let color2 = inputs.vec3("Color2", [0.2; 3]);
    let mortar = inputs.vec3("Mortar", [0.0; 3]);
    let scale = inputs.float("Scale", 5.0);
    let mortar_size = inputs.float("Mortar Size", 0.02);
    let mortar_smooth = inputs.float("Mortar Smooth", 0.1);
    let bias = inputs.float("Bias", 0.0);
    let brick_width = inputs.float("Brick Width", 0.5);
    let row_height = inputs.float("Row Height", 0.25);
    inputs.ctx.graph.push(ExprNode::Brick {
        vector,
        color1,
        color2,
        mortar,
        scale,
        mortar_size,
        mortar_smooth,
        bias,
        brick_width,
        row_height,
        layout,
        output_fac: output == "Fac",
    })
}

fn gabor(inputs: &mut Inputs<'_, '_, '_, '_, '_>, output: &str) -> ExprId {
    let three_d = prop(inputs.node, "gabor_type", "2D") == "3D";
    let output = match output {
        "Phase" => GaborOutput::Phase,
        "Intensity" => GaborOutput::Intensity,
        _ => GaborOutput::Value,
    };
    let vector = inputs.coordinates();
    let scale = inputs.float("Scale", 5.0);
    let frequency = inputs.float("Frequency", 2.0);
    let anisotropy = inputs.float("Anisotropy", 1.0);
    let orientation = if three_d {
        let diagonal = std::f32::consts::SQRT_2;
        inputs.vec3("Orientation 3D", [diagonal, diagonal, 0.0])
    } else {
        inputs.float("Orientation 2D", std::f32::consts::FRAC_PI_4)
    };
    inputs.ctx.graph.push(ExprNode::Gabor {
        vector,
        scale,
        frequency,
        anisotropy,
        orientation,
        three_d,
        output,
    })
}

/// Point mappings with constant transforms keep the affine [`ExprNode::UvMapping`] form, so
/// image-texture UV folding still applies. Everything else is the dynamic
/// [`ExprNode::VectorMapping`].
fn mapping(inputs: &mut Inputs<'_, '_, '_, '_, '_>) -> ExprId {
    let kind = match prop(inputs.node, "vector_type", "POINT") {
        "TEXTURE" => VectorMappingType::Texture,
        "VECTOR" => VectorMappingType::Vector,
        "NORMAL" => VectorMappingType::Normal,
        _ => VectorMappingType::Point,
    };
    let vector = inputs.vec3("Vector", [0.0; 3]);
    let location = inputs.vec3("Location", [0.0; 3]);
    let rotation = inputs.vec3("Rotation", [0.0; 3]);
    let scale = inputs.vec3("Scale", [1.0; 3]);
    let constant = |id: ExprId| match inputs.ctx.graph.get(id) {
        Some(&ExprNode::ConstVec3(v)) => Some(v),
        Some(&ExprNode::ConstFloat(v)) => Some([v; 3]),
        _ => None,
    };
    let affine = match (constant(location), constant(rotation), constant(scale)) {
        (Some(location), Some(rotation), Some(scale)) if kind == VectorMappingType::Point => {
            Some(ExprNode::UvMapping {
                vector,
                location,
                rotation,
                scale,
            })
        }
        _ => None,
    };
    inputs
        .ctx
        .graph
        .push(affine.unwrap_or(ExprNode::VectorMapping {
            vector,
            location,
            rotation,
            scale,
            kind,
        }))
}
