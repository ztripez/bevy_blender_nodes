//! Lowering of the Cycles procedural texture nodes (Noise, Voronoi, Wave, White Noise, Magic,
//! Brick, Gabor) and of the `ShaderNodeMapping` transform.
//!
//! Blender does not export disabled sockets, so inputs are found by name, never by position.

use super::{LowerCtx, ScopeEnv, eval_coord_or_default, eval_socket};
use crate::{sockets, textures};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::{ExprId, ExprNode, VectorMappingType};
use openpbr_core::patterns::GaborOutput;
use openpbr_core::textures::{TextureKernel, TextureOutput, TextureSocket, VoronoiOutput};

/// One texture node being lowered.
struct Inputs<'n, 'e, 'c, 'm, 'k> {
    node: &'n GraphNodeIr,
    env: &'e mut ScopeEnv<'m>,
    ctx: &'c mut LowerCtx<'k>,
    depth: usize,
}

impl Inputs<'_, '_, '_, '_, '_> {
    fn socket(&mut self, name: &str, default: TextureSocket) -> ExprId {
        if let Some(socket) = sockets::input(self.node, name) {
            return eval_socket(self.node, socket, self.env, self.ctx, self.depth + 1);
        }
        match default {
            TextureSocket::Float(value) => self.ctx.graph.const_f32(value),
            TextureSocket::Vector(value) => self.ctx.graph.const_vec3(value),
        }
    }

    /// An unlinked texture `Vector` reads Generated coordinates.
    fn coordinates(&mut self) -> ExprId {
        eval_coord_or_default(self.node, "Vector", self.env, self.ctx, self.depth + 1)
    }
}

/// Lowers a procedural texture or Mapping node, or returns `None` for any other node.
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
    if node.bl_idname == "ShaderNodeMapping" {
        return Some(mapping(&mut inputs));
    }
    let kernel = textures::kernel(node)?;
    let dimensions = match kernel {
        TextureKernel::Noise { dimensions, .. }
        | TextureKernel::Voronoi { dimensions, .. }
        | TextureKernel::WhiteNoise { dimensions } => dimensions,
        _ => 3,
    };
    // Cycles links Generated coordinates to every unlinked texture `Vector` except White
    // Noise, which reads the socket value.
    let white_noise = matches!(kernel, TextureKernel::WhiteNoise { .. });
    let vector = if dimensions == 1 || white_noise {
        inputs.socket("Vector", TextureSocket::Vector([0.0; 3]))
    } else {
        inputs.coordinates()
    };
    let values: Vec<ExprId> = kernel
        .sockets()
        .iter()
        .map(|&(name, default)| {
            // Blender disables `W` outside 1D and 4D.
            if name == "W" && !matches!(dimensions, 1 | 4) {
                inputs.ctx.graph.const_f32(0.0)
            } else {
                inputs.socket(name, default)
            }
        })
        .collect();
    let node = expression(kernel, textures::output(output), vector, &values);
    Some(inputs.ctx.graph.push(node))
}

/// The expression node for `kernel`; `values` follow [`TextureKernel::sockets`].
fn expression(
    kernel: TextureKernel,
    output: TextureOutput,
    vector: ExprId,
    values: &[ExprId],
) -> ExprNode {
    let v = |i: usize| values[i];
    let output_color = output == TextureOutput::Color;
    match kernel {
        TextureKernel::Noise {
            dimensions,
            noise_type,
            normalize,
        } => ExprNode::BlenderNoise {
            vector,
            w: v(0),
            scale: v(1),
            detail: v(2),
            roughness: v(3),
            lacunarity: v(4),
            offset: v(5),
            gain: v(6),
            distortion: v(7),
            dimensions,
            noise_type,
            normalize,
            output_color,
        },
        TextureKernel::Voronoi {
            dimensions,
            feature,
            metric,
            normalize,
        } => ExprNode::BlenderVoronoi {
            vector,
            w: v(0),
            scale: v(1),
            detail: v(2),
            roughness: v(3),
            lacunarity: v(4),
            smoothness: v(5),
            exponent: v(6),
            randomness: v(7),
            dimensions,
            feature,
            metric,
            normalize,
            output: match output {
                TextureOutput::Color => VoronoiOutput::Color,
                TextureOutput::Position => VoronoiOutput::Position,
                TextureOutput::W => VoronoiOutput::W,
                TextureOutput::Radius => VoronoiOutput::Radius,
                _ => VoronoiOutput::Distance,
            },
        },
        TextureKernel::Wave {
            kind,
            bands_dir,
            rings_dir,
            profile,
        } => ExprNode::BlenderWave {
            vector,
            scale: v(0),
            distortion: v(1),
            detail: v(2),
            detail_scale: v(3),
            detail_roughness: v(4),
            phase_offset: v(5),
            kind,
            bands_dir,
            rings_dir,
            profile,
        },
        other => pattern_expression(other, output, vector, values),
    }
}

/// [`expression`] for White Noise, Magic, Brick and Gabor.
fn pattern_expression(
    kernel: TextureKernel,
    output: TextureOutput,
    vector: ExprId,
    values: &[ExprId],
) -> ExprNode {
    let v = |i: usize| values[i];
    let output_color = output == TextureOutput::Color;
    match kernel {
        TextureKernel::Noise { .. }
        | TextureKernel::Voronoi { .. }
        | TextureKernel::Wave { .. } => expression(kernel, output, vector, values),
        TextureKernel::WhiteNoise { dimensions } => ExprNode::WhiteNoise {
            vector,
            w: v(0),
            dimensions,
            output_color,
        },
        TextureKernel::Magic { depth } => ExprNode::Magic {
            vector,
            scale: v(0),
            distortion: v(1),
            depth,
            output_color,
        },
        TextureKernel::Brick { layout } => ExprNode::Brick {
            vector,
            color1: v(0),
            color2: v(1),
            mortar: v(2),
            scale: v(3),
            mortar_size: v(4),
            mortar_smooth: v(5),
            bias: v(6),
            brick_width: v(7),
            row_height: v(8),
            layout,
            output_fac: !output_color,
        },
        TextureKernel::Gabor { three_d } => ExprNode::Gabor {
            vector,
            scale: v(0),
            frequency: v(1),
            anisotropy: v(2),
            orientation: v(3),
            three_d,
            output: match output {
                TextureOutput::Phase => GaborOutput::Phase,
                TextureOutput::Intensity => GaborOutput::Intensity,
                _ => GaborOutput::Value,
            },
        },
    }
}

/// Point mappings with constant transforms keep the affine [`ExprNode::UvMapping`] form, so
/// image-texture UV folding still applies. Everything else is the dynamic
/// [`ExprNode::VectorMapping`].
fn mapping(inputs: &mut Inputs<'_, '_, '_, '_, '_>) -> ExprId {
    let kind = match inputs
        .node
        .properties
        .get("vector_type")
        .and_then(SocketValue::as_str)
    {
        Some("TEXTURE") => VectorMappingType::Texture,
        Some("VECTOR") => VectorMappingType::Vector,
        Some("NORMAL") => VectorMappingType::Normal,
        _ => VectorMappingType::Point,
    };
    let vector = inputs.socket("Vector", TextureSocket::Vector([0.0; 3]));
    let location = inputs.socket("Location", TextureSocket::Vector([0.0; 3]));
    let rotation = inputs.socket("Rotation", TextureSocket::Vector([0.0; 3]));
    let scale = inputs.socket("Scale", TextureSocket::Vector([1.0; 3]));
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
