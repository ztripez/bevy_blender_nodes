//! Lowering of procedural texture nodes onto the shared texture kernel.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket,
    eval_geo_socket_optional,
};
use crate::{sockets, textures};
use openpbr_core::textures::TextureSocket;

pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let kernel = textures::kernel(node)?;
    let output = textures::output(out_name);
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
