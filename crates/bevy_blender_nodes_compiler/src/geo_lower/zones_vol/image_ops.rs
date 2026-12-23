//! Geometry `Image Texture` and `Image Info` over images exported in `ProjectIr::geo_images`.

use super::ZonesVolInstr;
use crate::codegen::rust_ssa::{self, RustValKind};
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket_in, has_incoming_link,
    node_error, node_prop_str, sockets,
};
use crate::interpreter::{EvalContext, FieldVal, InterpState};
use bevy_blender_nodes_core::image_sample as img;
use bevy_blender_nodes_core::volume;
use bevy_math::Vec3;

/// Sampling settings of a [`ZonesVolInstr::ImageTexture`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImageSampler {
    /// Exported image name.
    pub image: String,
    /// [`img::INTERP_LINEAR`], [`img::INTERP_CLOSEST`] or [`img::INTERP_CUBIC`].
    pub interpolation: u8,
    /// [`img::EXT_REPEAT`], [`img::EXT_EXTEND`], [`img::EXT_CLIP`] or [`img::EXT_MIRROR`].
    pub extension: u8,
    /// `true` for the `Alpha` output, else `Color`.
    pub alpha: bool,
}

fn image_name(
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<String> {
    match crate::geo_lower::fields_attrs::datablock_name(scope.tree, node, "Image") {
        Ok(name) => Some(name),
        Err(message) => {
            node_error(message, node, scope, ctx);
            None
        }
    }
}

/// Looks up exported image `name`, reporting a missing or animated image.
fn exported<'p>(
    name: &str,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'p>,
) -> Option<&'p bevy_blender_nodes_ir::GeoImageIr> {
    let project = ctx.project;
    let Some(image) = project.geo_images.get(name) else {
        node_error(format!("image `{name}` was not exported"), node, scope, ctx);
        return None;
    };
    if image.frame_count > 1 && node.bl_idname == "GeometryNodeImageTexture" {
        node_error(
            format!("animated image `{name}` is unsupported"),
            node,
            scope,
            ctx,
        );
        return None;
    }
    Some(image)
}

fn lower_texture(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let alpha = out_ident == "Alpha";
    let name = image_name(node, scope, ctx)?;
    if name.is_empty() {
        // Blender outputs the defaults without an image.
        return Some(ctx.prog.push(if alpha {
            GeoInstr::ConstFloat(0.0)
        } else {
            GeoInstr::ConstVec3([0.0; 3])
        }));
    }
    exported(&name, node, scope, ctx)?;
    let interpolation = match node_prop_str(node, "interpolation", "Linear") {
        "Closest" => img::INTERP_CLOSEST,
        "Cubic" | "Smart" => img::INTERP_CUBIC,
        _ => img::INTERP_LINEAR,
    };
    let extension = match node_prop_str(node, "extension", "REPEAT") {
        "EXTEND" => img::EXT_EXTEND,
        "CLIP" => img::EXT_CLIP,
        "MIRROR" => img::EXT_MIRROR,
        _ => img::EXT_REPEAT,
    };
    let linked = sockets::input(node, "Vector")
        .is_some_and(|s| has_incoming_link(scope.tree, &node.name, &s.identifier));
    let vector = if linked {
        eval_geo_socket_in(node, "Vector", 1, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::FieldPosition)
    };
    let sampler = ImageSampler {
        image: name,
        interpolation,
        extension,
        alpha,
    };
    Some(
        ctx.prog
            .push(GeoInstr::ZonesVol(Box::new(ZonesVolInstr::ImageTexture {
                sampler: Box::new(sampler),
                vector,
            }))),
    )
}

fn lower_info(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<GeoReg> {
    let name = image_name(node, scope, ctx)?;
    let instr = if name.is_empty() {
        match out_ident {
            "Has Alpha" => GeoInstr::ConstBool(false),
            "FPS" => GeoInstr::ConstFloat(0.0),
            _ => GeoInstr::ConstInt(0),
        }
    } else {
        let image = exported(&name, node, scope, ctx)?;
        match out_ident {
            "Width" => GeoInstr::ConstInt(i32::try_from(image.width).unwrap_or(i32::MAX)),
            "Height" => GeoInstr::ConstInt(i32::try_from(image.height).unwrap_or(i32::MAX)),
            "Has Alpha" => GeoInstr::ConstBool(image.has_alpha),
            "Frame Count" => GeoInstr::ConstInt(image.frame_count),
            "FPS" => GeoInstr::ConstFloat(image.fps),
            other => {
                node_error(format!("unknown output `{other}`"), node, scope, ctx);
                return None;
            }
        }
    };
    Some(ctx.prog.push(instr))
}

/// Lowers `GeometryNodeImageTexture` and `GeometryNodeImageInfo`.
pub(super) fn lower(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeImageTexture" => lower_texture(node, out_ident, scope, ctx, depth),
        "GeometryNodeImageInfo" => lower_info(node, out_ident, scope, ctx),
        _ => None,
    }
}

fn pick(c: [f32; 4], alpha: bool) -> FieldVal {
    if alpha {
        FieldVal::Float(c[3])
    } else {
        FieldVal::Vec3(Vec3::new(c[0], c[1], c[2]))
    }
}

/// Interpreter evaluation.
pub(super) fn eval_field(
    state: &InterpState<'_>,
    sampler: &ImageSampler,
    vector: GeoReg,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let uv = crate::interpreter::eval_field(state, vector, ectx).as_vec3();
    let image = state.project.geo_images.get(&sampler.image);
    let c = volume::sample_geo_image(image, sampler.interpolation, sampler.extension, uv);
    pick(c, sampler.alpha)
}

/// Kind of the produced value in generated Rust.
pub(super) const fn rust_kind(sampler: &ImageSampler) -> RustValKind {
    if sampler.alpha {
        RustValKind::Float
    } else {
        RustValKind::Vec3
    }
}

/// Generated Rust expression of `out_kind`.
pub(super) fn rust_expr(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    sampler: &ImageSampler,
    vector: GeoReg,
) -> String {
    let uv = rust_ssa::call_field_as(vector, kinds, RustValKind::Vec3, "g", "dom", "i");
    let sample = format!(
        "volume::sample_geo_image(ctx.geo_images.get({:?}), {}, {}, {uv})",
        sampler.image, sampler.interpolation, sampler.extension
    );
    let raw = if sampler.alpha {
        format!("({sample})[3]")
    } else {
        format!("{{ let c = {sample}; Vec3::new(c[0], c[1], c[2]) }}")
    };
    rust_ssa::coerce_expr(&raw, rust_kind(sampler), out_kind)
}
