//! Grease Pencil Geometry Nodes lowering, interpreter execution, and Rust SSA codegen.
//! Also tracks the host/physics boundary for `DeformCurvesOnSurface` and `XPBDSolver`.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue, TreeScope, eval_geo_socket_in,
    eval_geo_socket_optional, has_incoming_link, node_prop_str, sockets,
};
use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as};
use crate::interpreter::{
    EvalContext, FieldVal, InterpState, eval_field, eval_geo_reg, eval_scalar, prewarm_geo_deps,
};
use bevy_blender_nodes_core::{
    GeoData, GreasePencilColorMode, GreasePencilDepthOrder, MergeLayersMode,
};
use bevy_blender_nodes_ir::AttrDomainIr;
use serde::{Deserialize, Serialize};

/// Grease Pencil Geometry Nodes instructions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GpSimInstr {
    /// `GeometryNodeCurvesToGreasePencil`.
    CurvesToGreasePencil {
        /// Input curves or curve instances.
        curves: GeoReg,
        /// Curve or instance selection.
        selection: Option<GeoReg>,
        /// Create one layer per top-level instance instead of one combined layer.
        instances_as_layers: GeoReg,
    },
    /// `GeometryNodeGreasePencilToCurves`.
    GreasePencilToCurves {
        /// Input Grease Pencil geometry.
        grease_pencil: GeoReg,
        /// Layer selection.
        selection: Option<GeoReg>,
        /// Emit one instance per layer instead of realizing into plain curves.
        layers_as_instances: GeoReg,
    },
    /// `GeometryNodeMergeLayers`.
    MergeLayers {
        /// Input Grease Pencil geometry.
        grease_pencil: GeoReg,
        /// Merge grouping mode (`ByName` or `ById`).
        mode: MergeLayersMode,
        /// Layer selection.
        selection: Option<GeoReg>,
        /// Per-layer group ID (`ById` mode).
        group_id: Option<GeoReg>,
    },
    /// `GeometryNodeSetGreasePencilColor`.
    SetColor {
        /// Input Grease Pencil geometry.
        grease_pencil: GeoReg,
        /// Target mode (`Stroke` or `Fill`).
        mode: GreasePencilColorMode,
        /// Element selection (`Point` in `Stroke` mode, `Curve` in `Fill` mode).
        selection: Option<GeoReg>,
        /// RGB color field.
        color: GeoReg,
        /// Literal socket alpha when `Color` is unlinked.
        literal_alpha: Option<f32>,
        /// Opacity field.
        opacity: GeoReg,
    },
    /// `GeometryNodeSetGreasePencilDepth`.
    SetDepth {
        /// Input Grease Pencil geometry.
        grease_pencil: GeoReg,
        /// Depth sorting mode (`2D` or `3D`).
        order: GreasePencilDepthOrder,
    },
    /// `GeometryNodeSetGreasePencilSoftness`.
    SetSoftness {
        /// Input Grease Pencil geometry.
        grease_pencil: GeoReg,
        /// Stroke (`Curve`) selection.
        selection: Option<GeoReg>,
        /// Softness field in `[0, 1]`.
        softness: GeoReg,
    },
    /// `GeometryNodeInputNamedLayerSelection`.
    NamedLayerSelection {
        /// Layer name string expression.
        name: GeoReg,
    },
}

impl GpSimInstr {
    const fn geometry_input(&self) -> Option<GeoReg> {
        match self {
            Self::CurvesToGreasePencil { curves, .. } => Some(*curves),
            Self::GreasePencilToCurves { grease_pencil, .. }
            | Self::MergeLayers { grease_pencil, .. }
            | Self::SetColor { grease_pencil, .. }
            | Self::SetDepth { grease_pencil, .. }
            | Self::SetSoftness { grease_pencil, .. } => Some(*grease_pencil),
            Self::NamedLayerSelection { .. } => None,
        }
    }

    pub(super) const fn produces_geometry(&self) -> bool {
        self.geometry_input().is_some()
    }

    pub(super) fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs: Vec<GeoReg> = self.geometry_input().into_iter().collect();
        match self {
            Self::CurvesToGreasePencil {
                selection,
                instances_as_layers,
                ..
            } => {
                regs.extend(*selection);
                regs.push(*instances_as_layers);
            }
            Self::GreasePencilToCurves {
                selection,
                layers_as_instances,
                ..
            } => {
                regs.extend(*selection);
                regs.push(*layers_as_instances);
            }
            Self::MergeLayers {
                selection,
                group_id,
                ..
            } => {
                regs.extend(*selection);
                regs.extend(*group_id);
            }
            Self::SetColor {
                selection,
                color,
                opacity,
                ..
            } => {
                regs.extend(*selection);
                regs.push(*color);
                regs.push(*opacity);
            }
            Self::SetDepth { .. } => {}
            Self::SetSoftness {
                selection,
                softness,
                ..
            } => {
                regs.extend(*selection);
                regs.push(*softness);
            }
            Self::NamedLayerSelection { name } => regs.push(*name),
        }
        regs
    }

    pub(crate) const fn val_kind(&self) -> RustValKind {
        match self {
            Self::NamedLayerSelection { .. } => RustValKind::Bool,
            _ => RustValKind::Geo,
        }
    }
}

fn literal_color_alpha(node: &GraphNodeIr, scope: &TreeScope<'_>) -> Option<f32> {
    let sock = sockets::input(node, "Color")?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        return None;
    }
    match sock.default_value.as_ref()? {
        SocketValue::Vec4([_, _, _, a]) => Some(*a),
        _ => None,
    }
}

fn lower_gp_setter(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GpSimInstr> {
    match node.bl_idname.as_str() {
        "GeometryNodeMergeLayers" => {
            let grease_pencil = eval_geo_socket_in(node, "Grease Pencil", 0, scope, ctx, depth + 1);
            let mode =
                MergeLayersMode::from_blender_str(node_prop_str(node, "mode", "MERGE_BY_NAME"));
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let group_id = (mode == MergeLayersMode::ById)
                .then(|| eval_geo_socket_in(node, "Group ID", 2, scope, ctx, depth + 1));
            Some(GpSimInstr::MergeLayers {
                grease_pencil,
                mode,
                selection,
                group_id,
            })
        }
        "GeometryNodeSetGreasePencilColor" => {
            let grease_pencil = eval_geo_socket_in(node, "Grease Pencil", 0, scope, ctx, depth + 1);
            let mode =
                GreasePencilColorMode::from_blender_str(node_prop_str(node, "mode", "STROKE"));
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let literal_alpha = literal_color_alpha(node, scope);
            let color = eval_geo_socket_in(node, "Color", 2, scope, ctx, depth + 1);
            let opacity = eval_geo_socket_in(node, "Opacity", 3, scope, ctx, depth + 1);
            Some(GpSimInstr::SetColor {
                grease_pencil,
                mode,
                selection,
                color,
                literal_alpha,
                opacity,
            })
        }
        "GeometryNodeSetGreasePencilDepth" => {
            let grease_pencil = eval_geo_socket_in(node, "Grease Pencil", 0, scope, ctx, depth + 1);
            let order =
                GreasePencilDepthOrder::from_blender_str(node_prop_str(node, "depth_order", "2D"));
            Some(GpSimInstr::SetDepth {
                grease_pencil,
                order,
            })
        }
        "GeometryNodeSetGreasePencilSoftness" => {
            let grease_pencil = eval_geo_socket_in(node, "Grease Pencil", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let softness = eval_geo_socket_in(node, "Softness", 2, scope, ctx, depth + 1);
            Some(GpSimInstr::SetSoftness {
                grease_pencil,
                selection,
                softness,
            })
        }
        _ => None,
    }
}

pub(super) fn lower(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let instr = match node.bl_idname.as_str() {
        "GeometryNodeCurvesToGreasePencil" => {
            let curves = eval_geo_socket_in(node, "Curves", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let instances_as_layers =
                eval_geo_socket_in(node, "Instances as Layers", 2, scope, ctx, depth + 1);
            GpSimInstr::CurvesToGreasePencil {
                curves,
                selection,
                instances_as_layers,
            }
        }
        "GeometryNodeGreasePencilToCurves" => {
            let grease_pencil = eval_geo_socket_in(node, "Grease Pencil", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let layers_as_instances =
                eval_geo_socket_in(node, "Layers as Instances", 2, scope, ctx, depth + 1);
            GpSimInstr::GreasePencilToCurves {
                grease_pencil,
                selection,
                layers_as_instances,
            }
        }
        "GeometryNodeInputNamedLayerSelection" => {
            let name = eval_geo_socket_in(node, "Name", 0, scope, ctx, depth + 1);
            GpSimInstr::NamedLayerSelection { name }
        }
        _ => lower_gp_setter(node, scope, ctx, depth)?,
    };
    Some(ctx.prog.push(GeoInstr::GpSim(instr)))
}

/// Evaluates Grease Pencil geometry instructions for the interpreter.
pub(crate) fn eval_geo(state: &mut InterpState<'_>, instr: &GpSimInstr) -> Option<GeoData> {
    let input = instr.geometry_input()?;
    for dep in instr.operand_regs().into_iter().skip(1) {
        prewarm_geo_deps(state, dep);
    }
    let bool_scalar = match *instr {
        GpSimInstr::CurvesToGreasePencil {
            instances_as_layers,
            ..
        } => Some(eval_scalar(state, instances_as_layers).as_bool()),
        GpSimInstr::GreasePencilToCurves {
            layers_as_instances,
            ..
        } => Some(eval_scalar(state, layers_as_instances).as_bool()),
        _ => None,
    };
    let base = eval_geo_reg(state, input);
    let state = &*state;
    let at = |reg: GeoReg, g: &GeoData, domain: AttrDomainIr, i: usize| {
        eval_field(state, reg, EvalContext::on(g, domain, i))
    };
    let selected = |selection: Option<GeoReg>, g: &GeoData, domain, i| {
        selection.is_none_or(|r| at(r, g, domain, i).as_bool())
    };
    Some(match *instr {
        GpSimInstr::CurvesToGreasePencil { selection, .. } => {
            let as_layers = bool_scalar.unwrap_or(true);
            let sel_domain = if as_layers {
                AttrDomainIr::Instance
            } else {
                AttrDomainIr::Curve
            };
            base.curves_to_grease_pencil(as_layers, |g, i| selected(selection, g, sel_domain, i))
        }
        GpSimInstr::GreasePencilToCurves { selection, .. } => {
            let as_instances = bool_scalar.unwrap_or(true);
            base.grease_pencil_to_curves(as_instances, |g, i| {
                selected(selection, g, AttrDomainIr::Layer, i)
            })
        }
        GpSimInstr::MergeLayers {
            mode,
            selection,
            group_id,
            ..
        } => base.merge_grease_pencil_layers(
            mode,
            |g, i| selected(selection, g, AttrDomainIr::Layer, i),
            |g, i| group_id.map_or(0, |r| at(r, g, AttrDomainIr::Layer, i).as_i32()),
        ),
        GpSimInstr::SetColor {
            mode,
            selection,
            color,
            literal_alpha,
            opacity,
            ..
        } => {
            let dom = match mode {
                GreasePencilColorMode::Stroke => AttrDomainIr::Point,
                GreasePencilColorMode::Fill => AttrDomainIr::Curve,
            };
            let alpha = literal_alpha.unwrap_or(1.0);
            base.set_grease_pencil_color(
                mode,
                |g, i| selected(selection, g, dom, i),
                |g, i| {
                    let c = at(color, g, dom, i).as_vec3();
                    [c.x, c.y, c.z, alpha]
                },
                |g, i| at(opacity, g, dom, i).as_f32(),
            )
        }
        GpSimInstr::SetDepth { order, .. } => base.set_grease_pencil_depth(order),
        GpSimInstr::SetSoftness {
            selection,
            softness,
            ..
        } => base.set_grease_pencil_softness(
            |g, i| selected(selection, g, AttrDomainIr::Curve, i),
            |g, i| at(softness, g, AttrDomainIr::Curve, i).as_f32(),
        ),
        GpSimInstr::NamedLayerSelection { .. } => return None,
    })
}

/// Evaluates `GeometryNodeInputNamedLayerSelection` for the interpreter.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    instr: &GpSimInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    let GpSimInstr::NamedLayerSelection { name } = instr else {
        return None;
    };
    let layer_name = super::zones_vol::eval_dyn_reg_readonly(state, *name, ectx).as_string();
    Some(FieldVal::Bool(ectx.geo.named_layer_selected_on(
        &layer_name,
        ectx.domain,
        ectx.idx,
    )))
}

const CORE: &str = "bevy_blender_nodes::core";

/// Rust expression building a Grease Pencil geometry operation.
pub(crate) fn emit_geo_expr(kinds: &[RustValKind], instr: &GpSimInstr) -> Option<String> {
    let input = instr.geometry_input()?.0;
    let sel_expr = |selection: Option<GeoReg>, dom: &str| {
        selection.map_or_else(
            || "true".to_owned(),
            |r| call_field_as(r, kinds, RustValKind::Bool, "g", dom, "k"),
        )
    };
    Some(match *instr {
        GpSimInstr::CurvesToGreasePencil {
            selection,
            instances_as_layers,
            ..
        } => {
            let as_layers = call_scalar_as(instances_as_layers, kinds, RustValKind::Bool);
            let inst_sel = sel_expr(selection, "AttrDomainIr::Instance");
            let curve_sel = sel_expr(selection, "AttrDomainIr::Curve");
            format!(
                "Arc::new({{ let as_layers = {as_layers}; reg_{input}.curves_to_grease_pencil(as_layers, |g, k| if as_layers {{ {inst_sel} }} else {{ {curve_sel} }}) }})"
            )
        }
        GpSimInstr::GreasePencilToCurves {
            selection,
            layers_as_instances,
            ..
        } => {
            let as_inst = call_scalar_as(layers_as_instances, kinds, RustValKind::Bool);
            let sel = sel_expr(selection, "AttrDomainIr::Layer");
            format!("Arc::new(reg_{input}.grease_pencil_to_curves({as_inst}, |g, k| {sel}))")
        }
        GpSimInstr::MergeLayers {
            mode,
            selection,
            group_id,
            ..
        } => {
            let sel = sel_expr(selection, "AttrDomainIr::Layer");
            let gid = group_id.map_or_else(
                || "0".to_owned(),
                |r| call_field_as(r, kinds, RustValKind::Int, "g", "AttrDomainIr::Layer", "k"),
            );
            format!(
                "Arc::new(reg_{input}.merge_grease_pencil_layers({CORE}::MergeLayersMode::{mode:?}, |g, k| {sel}, |g, k| {gid}))"
            )
        }
        GpSimInstr::SetColor {
            mode,
            selection,
            color,
            literal_alpha,
            opacity,
            ..
        } => {
            let dom = match mode {
                GreasePencilColorMode::Stroke => "AttrDomainIr::Point",
                GreasePencilColorMode::Fill => "AttrDomainIr::Curve",
            };
            let sel = sel_expr(selection, dom);
            let col = call_field_as(color, kinds, RustValKind::Vec3, "g", dom, "k");
            let opac = call_field_as(opacity, kinds, RustValKind::Float, "g", dom, "k");
            let alpha = literal_alpha.unwrap_or(1.0);
            format!(
                "Arc::new(reg_{input}.set_grease_pencil_color({CORE}::GreasePencilColorMode::{mode:?}, |g, k| {sel}, |g, k| {{ let c = {col}; [c.x, c.y, c.z, {alpha:?}] }}, |g, k| {opac}))"
            )
        }
        GpSimInstr::SetDepth { order, .. } => format!(
            "Arc::new(reg_{input}.set_grease_pencil_depth({CORE}::GreasePencilDepthOrder::{order:?}))"
        ),
        GpSimInstr::SetSoftness {
            selection,
            softness,
            ..
        } => {
            let sel = sel_expr(selection, "AttrDomainIr::Curve");
            let soft = call_field_as(
                softness,
                kinds,
                RustValKind::Float,
                "g",
                "AttrDomainIr::Curve",
                "k",
            );
            format!("Arc::new(reg_{input}.set_grease_pencil_softness(|g, k| {sel}, |g, k| {soft}))")
        }
        GpSimInstr::NamedLayerSelection { .. } => return None,
    })
}

/// Body of a field closure over `g`, `dom`, and `i` for `NamedLayerSelection`.
pub(crate) fn emit_field_body(kinds: &[RustValKind], instr: &GpSimInstr) -> Option<String> {
    let GpSimInstr::NamedLayerSelection { name } = instr else {
        return None;
    };
    let s = call_field_as(*name, kinds, RustValKind::Dyn, "g", "dom", "i");
    Some(format!(
        "g.named_layer_selected_on(&({s}).as_string(), dom, i)"
    ))
}
