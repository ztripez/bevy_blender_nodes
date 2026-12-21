//! Lowering of `ShaderNodeTexImage`, `ShaderNodeTexEnvironment`, and `ShaderNodeNormalMap`.

use super::{
    LowerCtx, ScopeEnv, eval_coord_or_default, eval_socket, eval_socket_in, math::Math,
    shader_warning, sockets,
};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::{
    TextureBinding, TextureEncoding, TextureSwizzle, WrapMode,
    expr::{
        CoordinateSpace, ExprGraph, ExprId, ExprNode, GeometryInput, ScalarBinaryOp,
        ScalarTernaryOp, TexProjectionKind, TransformKind, VecBinaryOp, VecTernaryOp,
        VecToScalarOp, VecUnaryOp, VectorMappingType,
    },
    image_sample::{ImageExtension, ImageInterpolation},
};

struct ImageSlotConfig {
    binding: TextureBinding,
    image_name: Option<String>,
    interpolation: ImageInterpolation,
    extension: ImageExtension,
    unassociate_alpha: bool,
}

fn is_linear_or_data_colorspace(cs: &str, is_float: bool) -> bool {
    if is_float {
        return true;
    }
    let lc = cs.to_ascii_lowercase();
    lc.contains("linear")
        || lc.contains("non-color")
        || lc.contains("raw")
        || lc.contains("data")
        || lc.contains("acescg")
        || lc.contains("agx log")
        || lc.contains("filmic log")
}

fn resolve_slot_config(
    node: &GraphNodeIr,
    out_sock_name: &str,
    default_cs: &str,
    env: &ScopeEnv<'_>,
    ctx: &LowerCtx<'_>,
) -> ImageSlotConfig {
    let image_name = node
        .properties
        .get("image_name")
        .and_then(SocketValue::as_str)
        .map(str::to_owned);
    let slot_meta = ctx
        .mat_textures
        .iter()
        .find(|t| t.node_name == node.name)
        .or_else(|| {
            let img = image_name.as_deref()?;
            ctx.mat_textures.iter().find(|t| t.image_name == img)
        });
    let cs = node
        .properties
        .get("colorspace")
        .and_then(SocketValue::as_str)
        .unwrap_or(default_cs);
    let is_float = node
        .properties
        .get("image_is_float")
        .is_some_and(SocketValue::as_bool);
    let is_data = is_linear_or_data_colorspace(cs, is_float);
    let ext_str = node
        .properties
        .get("extension")
        .and_then(SocketValue::as_str)
        .unwrap_or("REPEAT");
    let (wrap_default, extension) = match ext_str {
        "EXTEND" => (WrapMode::Clamp, ImageExtension::Extend),
        "CLIP" => (WrapMode::Clamp, ImageExtension::Clip),
        "MIRROR" => (WrapMode::Mirror, ImageExtension::Mirror),
        _ => (WrapMode::Periodic, ImageExtension::Repeat),
    };
    let (slot_name, relative_path, is_srgb, wrap) = if let Some(meta) = slot_meta {
        (
            meta.node_name.clone(),
            Some(meta.relative_path.clone()),
            meta.is_srgb,
            meta.wrap,
        )
    } else {
        (node.name.clone(), None, !is_data, wrap_default)
    };
    let interpolation = match node
        .properties
        .get("interpolation")
        .and_then(SocketValue::as_str)
        .unwrap_or("Linear")
    {
        "Closest" => ImageInterpolation::Closest,
        "Cubic" | "Smart" => ImageInterpolation::Cubic,
        _ => ImageInterpolation::Linear,
    };
    let alpha_linked = env.tree.links.iter().any(|l| {
        l.from_node == node.name && (l.from_socket == "Alpha" || l.from_socket_name == "Alpha")
    });
    let alpha_mode = node
        .properties
        .get("image_alpha_mode")
        .and_then(SocketValue::as_str)
        .unwrap_or("STRAIGHT");
    let unassociate_alpha =
        alpha_linked && !is_data && !matches!(alpha_mode, "CHANNEL_PACKED" | "NONE");
    let swizzle = if out_sock_name == "Alpha" {
        TextureSwizzle::A
    } else {
        TextureSwizzle::Rgb
    };
    let encoding = if is_srgb {
        TextureEncoding::Srgb
    } else {
        TextureEncoding::Linear
    };
    ImageSlotConfig {
        binding: TextureBinding {
            slot_name,
            relative_path,
            encoding,
            wrap,
            swizzle,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
        },
        image_name,
        interpolation,
        extension,
        unassociate_alpha,
    }
}

pub(super) fn apply_builtin_tex_mapping(
    node: &GraphNodeIr,
    mut vec_id: ExprId,
    graph: &mut ExprGraph,
) -> ExprId {
    let Some(loc) = node
        .properties
        .get("bbn_tex_mapping_translation")
        .map(SocketValue::as_vec3)
    else {
        return vec_id;
    };
    let rot = node
        .properties
        .get("bbn_tex_mapping_rotation")
        .map_or([0.0; 3], SocketValue::as_vec3);
    let scl = node
        .properties
        .get("bbn_tex_mapping_scale")
        .map_or([1.0; 3], SocketValue::as_vec3);
    let kind = match node
        .properties
        .get("bbn_tex_mapping_type")
        .and_then(SocketValue::as_str)
    {
        Some("TEXTURE") => VectorMappingType::Texture,
        Some("VECTOR") => VectorMappingType::Vector,
        Some("NORMAL") => VectorMappingType::Normal,
        _ => VectorMappingType::Point,
    };
    let loc_id = graph.const_vec3(loc);
    let rot_id = graph.const_vec3(rot);
    let scl_id = graph.const_vec3(scl);
    vec_id = graph.push(ExprNode::VectorMapping {
        vector: vec_id,
        location: loc_id,
        rotation: rot_id,
        scale: scl_id,
        kind,
    });
    if let Some(mn) = node
        .properties
        .get("bbn_tex_mapping_min")
        .map(SocketValue::as_vec3)
    {
        let mn_id = graph.const_vec3(mn);
        vec_id = graph.push(ExprNode::VecBinary {
            op: VecBinaryOp::Maximum,
            lhs: vec_id,
            rhs: mn_id,
        });
    }
    if let Some(mx) = node
        .properties
        .get("bbn_tex_mapping_max")
        .map(SocketValue::as_vec3)
    {
        let mx_id = graph.const_vec3(mx);
        vec_id = graph.push(ExprNode::VecBinary {
            op: VecBinaryOp::Minimum,
            lhs: vec_id,
            rhs: mx_id,
        });
    }
    vec_id
}

fn push_image_sample(
    cfg: ImageSlotConfig,
    vector: ExprId,
    box_blend: Option<f32>,
    graph: &mut ExprGraph,
) -> ExprId {
    let mut marker = cfg.binding.clone();
    marker.uv_scale = [0.0, 0.0];
    marker.uv_offset = [0.0, 0.0];
    let tex_node = graph.push(ExprNode::Texture(marker));
    graph.push(ExprNode::ImageSample {
        binding: cfg.binding,
        image_name: cfg.image_name,
        tex_node,
        vector,
        interpolation: cfg.interpolation,
        extension: cfg.extension,
        box_blend,
        unassociate_alpha: cfg.unassociate_alpha,
    })
}

/// Lowers `ShaderNodeTexImage` across `FLAT`, `TUBE`, `SPHERE`, and `BOX` projections.
pub(super) fn lower_tex_image(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let mut cfg = resolve_slot_config(node, out_sock_name, "sRGB", env, ctx);
    let proj = node
        .properties
        .get("projection")
        .and_then(SocketValue::as_str)
        .unwrap_or("FLAT");
    let has_builtin_map = node.properties.contains_key("bbn_tex_mapping_translation");
    let linked_vec = sockets::input(node, "Vector").and_then(|v_sock| {
        env.tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == v_sock.identifier)
            .then(|| eval_socket(node, v_sock, env, ctx, depth + 1))
    });

    let can_use_std_fast_path = proj == "FLAT"
        && !has_builtin_map
        && cfg.interpolation == ImageInterpolation::Linear
        && cfg.extension != ImageExtension::Clip
        && !cfg.unassociate_alpha;

    if can_use_std_fast_path {
        match linked_vec.and_then(|id| ctx.graph.get(id).cloned()) {
            None | Some(ExprNode::Geometry(GeometryInput::Uv0)) => {
                return ctx.graph.push(ExprNode::Texture(cfg.binding));
            }
            Some(ExprNode::UvMapping {
                vector,
                location,
                rotation,
                scale,
            }) if matches!(
                ctx.graph.get(vector),
                Some(ExprNode::Geometry(GeometryInput::Uv0))
            ) && rotation.iter().all(|a| a.abs() <= f32::EPSILON) =>
            {
                cfg.binding.uv_scale = [scale[0], scale[1]];
                cfg.binding.uv_offset = [location[0], location[1]];
                return ctx.graph.push(ExprNode::Texture(cfg.binding));
            }
            _ => {}
        }
    }

    let base_co =
        linked_vec.unwrap_or_else(|| ctx.graph.push(ExprNode::Geometry(GeometryInput::Uv0)));
    let co = apply_builtin_tex_mapping(node, base_co, ctx.graph);
    let (vector, box_blend) = match proj {
        "TUBE" => (
            ctx.graph.push(ExprNode::TexProjection {
                coord: co,
                kind: TexProjectionKind::Tube,
            }),
            None,
        ),
        "SPHERE" => (
            ctx.graph.push(ExprNode::TexProjection {
                coord: co,
                kind: TexProjectionKind::Sphere,
            }),
            None,
        ),
        "BOX" => {
            let blend = node
                .properties
                .get("projection_blend")
                .map_or(0.0, SocketValue::as_f32)
                .clamp(0.0, 1.0);
            (co, Some(blend))
        }
        _ => (co, None),
    };
    push_image_sample(cfg, vector, box_blend, ctx.graph)
}

/// Lowers `ShaderNodeTexSky` (`PREETHAM`, `HOSEK_WILKIE`, `SINGLE_SCATTERING`, `MULTIPLE_SCATTERING`).
pub(super) fn lower_tex_sky(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let base_co = eval_coord_or_default(node, "Vector", env, ctx, depth + 1);
    let co = apply_builtin_tex_mapping(node, base_co, ctx.graph);
    let sky_type = node
        .properties
        .get("sky_type")
        .and_then(SocketValue::as_str)
        .unwrap_or("MULTIPLE_SCATTERING");
    let prop_f = |k: &str, d: f32| node.properties.get(k).map_or(d, SocketValue::as_f32);
    let sun_dir = node
        .properties
        .get("sun_direction")
        .map_or([0.0, 0.0, 1.0], SocketValue::as_vec3);
    let params = match sky_type {
        "PREETHAM" => {
            openpbr_core::sky::SkyModelParams::preetham(sun_dir, prop_f("turbidity", 2.2))
        }
        "HOSEK_WILKIE" => openpbr_core::sky::SkyModelParams::hosek_wilkie(
            sun_dir,
            prop_f("turbidity", 2.2),
            prop_f("ground_albedo", 0.3),
        ),
        other => {
            let sun_disc = node
                .properties
                .get("sun_disc")
                .is_none_or(SocketValue::as_bool);
            openpbr_core::sky::SkyModelParams::Nishita(
                openpbr_core::sky_nishita::NishitaParams::precompute(
                    other == "MULTIPLE_SCATTERING",
                    sun_disc,
                    prop_f("sun_size", 0.009_512_044),
                    prop_f("sun_intensity", 1.0),
                    prop_f("sun_elevation", 15.0_f32.to_radians()),
                    prop_f("sun_rotation", 0.0),
                    prop_f("altitude", 0.0),
                    prop_f("air_density", 1.0),
                    prop_f("aerosol_density", 1.0),
                    prop_f("ozone_density", 1.0),
                ),
            )
        }
    };
    ctx.graph.push(ExprNode::SkyTexture {
        vector: co,
        params: Box::new(params),
    })
}

/// Lowers `ShaderNodeTexEnvironment` (`EQUIRECTANGULAR` and `MIRROR_BALL`).
pub(super) fn lower_tex_environment(
    node: &GraphNodeIr,
    out_sock_name: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let cfg = resolve_slot_config(node, out_sock_name, "Linear Rec.709", env, ctx);
    let linked_vec = sockets::input(node, "Vector").and_then(|v_sock| {
        env.tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == v_sock.identifier)
            .then(|| eval_socket(node, v_sock, env, ctx, depth + 1))
    });
    let base_co = linked_vec.unwrap_or_else(|| {
        ctx.graph
            .push(ExprNode::Geometry(GeometryInput::WorldPosition))
    });
    let co = apply_builtin_tex_mapping(node, base_co, ctx.graph);
    let kind = match node
        .properties
        .get("projection")
        .and_then(SocketValue::as_str)
        .unwrap_or("EQUIRECTANGULAR")
    {
        "MIRROR_BALL" => TexProjectionKind::MirrorBall,
        _ => TexProjectionKind::Equirectangular,
    };
    let uv = ctx.graph.push(ExprNode::TexProjection { coord: co, kind });
    push_image_sample(cfg, uv, None, ctx.graph)
}

/// Lowers `ShaderNodeNormalMap` across all 5 spaces (`TANGENT`, `OBJECT`, `WORLD`,
/// `BLENDER_OBJECT`, `BLENDER_WORLD`) and `OPENGL` / `DIRECTX` conventions.
pub(super) fn lower_normal_map(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let space = node
        .properties
        .get("space")
        .and_then(SocketValue::as_str)
        .unwrap_or("TANGENT");
    let uv = node
        .properties
        .get("uv_map")
        .and_then(SocketValue::as_str)
        .unwrap_or("");
    let invert_green = node
        .properties
        .get("convention")
        .and_then(SocketValue::as_str)
        == Some("DIRECTX");

    if space == "TANGENT" && !uv.is_empty() && uv != "UVMap" {
        shader_warning(
            ctx,
            env.tree,
            node,
            "Normal Map secondary UV tangent frames use the primary UV0 tangent basis",
        );
    }

    let mut color = eval_socket_in(node, "Color", 1, env, ctx, depth + 1);
    let strength = eval_socket_in(node, "Strength", 0, env, ctx, depth + 1);

    if space == "TANGENT" {
        if invert_green {
            let mut m = Math(ctx.graph);
            let cx = m.component(color, 0);
            let cy = m.component(color, 1);
            let cz = m.component(color, 2);
            let one = m.0.const_f32(1.0);
            let inv_y = m.0.binary(ScalarBinaryOp::Subtract, one, cy, false);
            color = m.0.push(ExprNode::CombineVec3 {
                x: cx,
                y: inv_y,
                z: cz,
            });
        }
        return ctx
            .graph
            .push(ExprNode::TangentNormalMap { color, strength });
    }

    lower_non_tangent_normal_map(ctx.graph, color, strength, space, invert_green)
}

fn lower_non_tangent_normal_map(
    graph: &mut ExprGraph,
    color: ExprId,
    strength: ExprId,
    space: &str,
    invert_green: bool,
) -> ExprId {
    let two = graph.const_f32(2.0);
    let one_v = graph.const_vec3([1.0, 1.0, 1.0]);
    let scaled = graph.push(ExprNode::VecScale {
        vec: color,
        scale: two,
    });
    let mut c = graph.push(ExprNode::VecBinary {
        op: VecBinaryOp::Subtract,
        lhs: scaled,
        rhs: one_v,
    });
    let blender_conv = matches!(space, "BLENDER_OBJECT" | "BLENDER_WORLD");
    let y_sign = (if invert_green { -1.0 } else { 1.0 }) * (if blender_conv { -1.0 } else { 1.0 });
    let z_sign = if blender_conv { -1.0 } else { 1.0 };
    if y_sign < 0.0 || z_sign < 0.0 {
        let signs = graph.const_vec3([1.0, y_sign, z_sign]);
        c = graph.push(ExprNode::VecBinary {
            op: VecBinaryOp::Multiply,
            lhs: c,
            rhs: signs,
        });
    }
    let mut n = if matches!(space, "OBJECT" | "BLENDER_OBJECT") {
        graph.push(ExprNode::SpaceTransform {
            vector: c,
            from: CoordinateSpace::Object,
            to: CoordinateSpace::World,
            kind: TransformKind::Normal,
        })
    } else {
        graph.push(ExprNode::VecUnary {
            op: VecUnaryOp::Normalize,
            input: c,
        })
    };
    let bf = graph.push(ExprNode::Geometry(GeometryInput::Backfacing));
    let neg_two = graph.const_f32(-2.0);
    let one = graph.const_f32(1.0);
    let flip = graph.ternary(ScalarTernaryOp::MultiplyAdd, bf, neg_two, one, false);
    n = graph.push(ExprNode::VecScale {
        vec: n,
        scale: flip,
    });
    let sd_n = graph.push(ExprNode::Geometry(GeometryInput::WorldNormal));
    let zero = graph.const_f32(0.0);
    let s_pos = graph.binary(ScalarBinaryOp::Maximum, strength, zero, false);
    let diff = graph.push(ExprNode::VecBinary {
        op: VecBinaryOp::Subtract,
        lhs: n,
        rhs: sd_n,
    });
    let delta = graph.push(ExprNode::VecScale {
        vec: diff,
        scale: s_pos,
    });
    let interp = graph.push(ExprNode::VecBinary {
        op: VecBinaryOp::Add,
        lhs: sd_n,
        rhs: delta,
    });
    let norm_n = graph.push(ExprNode::VecUnary {
        op: VecUnaryOp::Normalize,
        input: interp,
    });
    let len_sq = graph.push(ExprNode::VecToScalar {
        op: VecToScalarOp::Dot,
        lhs: norm_n,
        rhs: norm_n,
    });
    let eps = graph.const_f32(1e-12);
    let valid = graph.binary(ScalarBinaryOp::GreaterThan, len_sq, eps, false);
    let valid_v = graph.push(ExprNode::SplatVec3(valid));
    graph.push(ExprNode::VecTernary {
        op: VecTernaryOp::Mix {
            clamp_factor: false,
        },
        a: sd_n,
        b: norm_n,
        c: valid_v,
    })
}
