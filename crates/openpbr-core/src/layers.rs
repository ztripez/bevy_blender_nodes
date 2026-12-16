//! Multi-layer material compositor lowering `Substansiate`-compatible painted and procedural
//! layer stacks (`Mix`, `Multiply`, `Add`, `Screen`, `Subtract`, `Overlay`, `rnm`, signed `height_mm`)
//! directly into a single procedural [`crate::OpenPbrSurface`] + [`crate::expr::ExprGraph`].

use crate::{
    Input, OpenPbrSurface,
    expr::{ColorBlendMode, ExprGraph, ExprId, ExprNode, ScalarBinaryOp},
};
use serde::{Deserialize, Serialize};

/// One layer in a multi-layer OpenPBR `1.1.2` material stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceLayer {
    /// Display name of the layer.
    pub name: String,
    /// Whether this layer contributes to the composite output.
    pub visible: bool,
    /// OpenPBR fill material properties supplied by this layer.
    pub fill: OpenPbrSurface,
    /// Coverage mask `[0, 1]` (constant, painted texture, mesh attribute, or procedural expression).
    pub mask: Input<f32>,
    /// Channel blend operator applied against underlying layers.
    pub blend: ColorBlendMode,
    /// Overall layer opacity multiplier `[0, 1]`.
    pub weight: f32,
    /// Signed height contribution in millimeters (`[base_mm, coat_mm]`).
    pub height_mm: [f32; 2],
    /// Per-channel enable flags (`[base_color, metalness, roughness, coat, coat_rough, normal]`).
    pub enabled_channels: [bool; 6],
}

impl SurfaceLayer {
    /// Creates a visible, unmasked [`ColorBlendMode::Mix`] layer with all channels enabled.
    pub fn new(name: impl Into<String>, fill: OpenPbrSurface) -> Self {
        Self {
            name: name.into(),
            visible: true,
            fill,
            mask: Input::Constant(1.0),
            blend: ColorBlendMode::Mix,
            weight: 1.0,
            height_mm: [0.0, 0.0],
            enabled_channels: [true; 6],
        }
    }
}

fn input_f32_to_expr(input: &Input<f32>, graph: &mut ExprGraph) -> ExprId {
    match input {
        Input::Constant(v) => graph.const_f32(*v),
        Input::Texture(tex) => graph.push(ExprNode::Texture(tex.clone())),
        Input::Attribute(attr) => graph.push(ExprNode::Attribute(attr.clone())),
        Input::Expression(id) => *id,
    }
}

fn input_vec3_to_expr(input: &Input<[f32; 3]>, graph: &mut ExprGraph) -> ExprId {
    match input {
        Input::Constant(v) => graph.const_vec3(*v),
        Input::Texture(tex) => graph.push(ExprNode::Texture(tex.clone())),
        Input::Attribute(attr) => graph.push(ExprNode::Attribute(attr.clone())),
        Input::Expression(id) => *id,
    }
}

fn mix_scalar_channel(
    base: &Input<f32>,
    fill: &Input<f32>,
    alpha: ExprId,
    mode: ColorBlendMode,
    graph: &mut ExprGraph,
) -> Input<f32> {
    let a = input_f32_to_expr(base, graph);
    let b = input_f32_to_expr(fill, graph);
    Input::Expression(graph.push(ExprNode::MixScalar {
        factor: alpha,
        a,
        b,
        mode,
        clamp_01: true,
    }))
}

fn add_height_mm(
    cur: &Input<f32>,
    mm: f32,
    alpha: Option<ExprId>,
    graph: &mut ExprGraph,
) -> Input<f32> {
    let cur_h = input_f32_to_expr(cur, graph);
    let dh = graph.const_f32(mm * 0.001);
    let delta = match alpha {
        Some(a) => graph.binary(ScalarBinaryOp::Multiply, dh, a, false),
        None => dh,
    };
    Input::Expression(graph.binary(ScalarBinaryOp::Add, cur_h, delta, false))
}

/// Lowers an ordered bottom-to-top slice of [`SurfaceLayer`]s into a single [`OpenPbrSurface`]
/// whose procedural nodes are appended to `graph`.
pub fn compose_layer_stack(
    name: impl Into<String>,
    layers: &[SurfaceLayer],
    graph: &mut ExprGraph,
) -> OpenPbrSurface {
    let name_str = name.into();
    let mut out = OpenPbrSurface::new(name_str.clone());
    let mut first_visible = true;

    for layer in layers {
        if !layer.visible || layer.weight <= 0.0 {
            continue;
        }
        if first_visible
            && layer.mask == Input::Constant(1.0)
            && (layer.weight - 1.0).abs() < 1e-6
            && layer.blend == ColorBlendMode::Mix
        {
            out = layer.fill.clone();
            out.name.clone_from(&name_str);
            if layer.height_mm[0].abs() > 0.0 {
                out.base_height = add_height_mm(&out.base_height, layer.height_mm[0], None, graph);
            }
            if layer.height_mm[1].abs() > 0.0 {
                out.coat_height = add_height_mm(&out.coat_height, layer.height_mm[1], None, graph);
            }
            first_visible = false;
            continue;
        }
        first_visible = false;

        let mask_expr = input_f32_to_expr(&layer.mask, graph);
        let w_expr = graph.const_f32(layer.weight.clamp(0.0, 1.0));
        let alpha = graph.binary(ScalarBinaryOp::Multiply, mask_expr, w_expr, true);

        if layer.enabled_channels[0] {
            let a = input_vec3_to_expr(&out.base_color, graph);
            let b = input_vec3_to_expr(&layer.fill.base_color, graph);
            out.base_color = Input::Expression(graph.mix_vec3(alpha, a, b, layer.blend, true));
        }
        if layer.enabled_channels[1] {
            out.base_metalness = mix_scalar_channel(
                &out.base_metalness,
                &layer.fill.base_metalness,
                alpha,
                layer.blend,
                graph,
            );
        }
        if layer.enabled_channels[2] {
            out.specular_roughness = mix_scalar_channel(
                &out.specular_roughness,
                &layer.fill.specular_roughness,
                alpha,
                layer.blend,
                graph,
            );
        }
        if layer.enabled_channels[3] {
            out.coat_weight = mix_scalar_channel(
                &out.coat_weight,
                &layer.fill.coat_weight,
                alpha,
                layer.blend,
                graph,
            );
        }
        if layer.enabled_channels[4] {
            out.coat_roughness = mix_scalar_channel(
                &out.coat_roughness,
                &layer.fill.coat_roughness,
                alpha,
                layer.blend,
                graph,
            );
        }
        if layer.enabled_channels[5] {
            let base_n = input_vec3_to_expr(&out.geometry_normal, graph);
            let det_n = input_vec3_to_expr(&layer.fill.geometry_normal, graph);
            let flat = graph.const_vec3([0.0, 0.0, 1.0]);
            let weighted_det = graph.mix_vec3(alpha, flat, det_n, ColorBlendMode::Mix, false);
            out.geometry_normal = Input::Expression(graph.push(ExprNode::ReorientedNormal {
                base: base_n,
                detail: weighted_det,
            }));
        }
        if layer.height_mm[0].abs() > 0.0 {
            out.base_height =
                add_height_mm(&out.base_height, layer.height_mm[0], Some(alpha), graph);
        }
        if layer.height_mm[1].abs() > 0.0 {
            out.coat_height =
                add_height_mm(&out.coat_height, layer.height_mm[1], Some(alpha), graph);
        }
    }

    out
}
