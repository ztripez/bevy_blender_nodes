//! Lowering of procedural texture nodes. The default Noise and Voronoi modes keep their own
//! instructions (Noise also runs on the GPU); everything else uses the shared texture kernel.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket, eval_geo_socket_in,
    eval_geo_socket_optional, has_incoming_link,
};
use crate::{sockets, textures};
use openpbr_core::textures::{
    BlenderNoiseType, TextureKernel, TextureOutput, TextureSocket, VoronoiFeature, VoronoiMetric,
};

/// `true` when `name` is absent or an unlinked zero.
fn is_zero(node: &GraphNodeIr, scope: &TreeScope<'_>, name: &str) -> bool {
    sockets::input(node, name).is_none_or(|socket| {
        !has_incoming_link(scope.tree, &node.name, &socket.identifier)
            && socket
                .default_value
                .as_ref()
                .is_none_or(|value| value.as_f32() == 0.0)
    })
}

fn default_noise(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
    output: TextureOutput,
) -> GeoReg {
    let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
    let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
    let detail = eval_geo_socket_in(node, "Detail", 3, scope, ctx, depth + 1);
    let roughness = eval_geo_socket_in(node, "Roughness", 4, scope, ctx, depth + 1);
    let lacunarity = eval_geo_socket_in(node, "Lacunarity", 5, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::NoiseTexture3d {
        vector,
        scale,
        detail,
        roughness,
        lacunarity,
        color_output: output == TextureOutput::Color,
    })
}

fn default_voronoi(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
    let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
    let randomness = eval_geo_socket_in(node, "Randomness", 5, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::VoronoiTexture3d {
        vector,
        scale,
        randomness,
    })
}

pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let kernel = textures::kernel(node)?;
    let output = textures::output(out_name);
    match kernel {
        TextureKernel::Noise {
            dimensions: 3,
            noise_type: BlenderNoiseType::Fbm,
            normalize: true,
        } if is_zero(node, scope, "Distortion") => {
            return Some(default_noise(node, scope, ctx, depth, output));
        }
        TextureKernel::Voronoi {
            dimensions: 3,
            feature: VoronoiFeature::F1,
            metric: VoronoiMetric::Euclidean,
            normalize: false,
        } if output == TextureOutput::Scalar && is_zero(node, scope, "Detail") => {
            return Some(default_voronoi(node, scope, ctx, depth));
        }
        _ => {}
    }
    let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
    let inputs = kernel
        .sockets()
        .iter()
        .map(|&(name, default)| match sockets::input(node, name) {
            Some(socket) => eval_geo_socket(node, socket, scope, ctx, depth + 1),
            None => ctx.prog.push(match default {
                TextureSocket::Float(value) => GeoInstr::ConstFloat(value),
                TextureSocket::Vector(value) => GeoInstr::ConstVec3(value),
            }),
        })
        .collect();
    Some(ctx.prog.push(GeoInstr::ProceduralTexture {
        kernel,
        output,
        vector,
        inputs,
    }))
}
