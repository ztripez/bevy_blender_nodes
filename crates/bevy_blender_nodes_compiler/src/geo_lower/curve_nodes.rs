//! Bezier handle, normal mode and NURBS setters with the curve field inputs.
//! Lowering, interpretation and Rust emission stay together here.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket_in,
    eval_geo_socket_optional, has_incoming_link, node_prop_str,
};
use crate::codegen::rust_ssa::{RustValKind, call_field_as};
use crate::interpreter::{
    EvalContext, FieldVal, InterpState, eval_field, eval_geo_reg, prewarm_geo_deps,
};
use crate::sockets;
use bevy_blender_nodes_core::GeoData;
use bevy_blender_nodes_core::curves::ops::{CurveNormalMode, HandleType};
use bevy_blender_nodes_core::domain::HandleSides;
use bevy_blender_nodes_ir::{AttrDomainIr, CompilerDiagnostic, DiagnosticSeverity};
use serde::{Deserialize, Serialize};

/// Curve setters and curve-only field inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurveNodeInstr {
    /// `GeometryNodeCurveSetHandles`.
    SetHandleType {
        /// Curve geometry.
        curves: GeoReg,
        /// Point selection.
        selection: Option<GeoReg>,
        /// Handle sides to change.
        sides: HandleSides,
        /// New handle type.
        kind: HandleType,
    },
    /// `GeometryNodeSetCurveHandlePositions`.
    SetHandlePositions {
        /// Curve geometry.
        curves: GeoReg,
        /// Point selection.
        selection: Option<GeoReg>,
        /// Edit the outgoing handle instead of the incoming one.
        right: bool,
        /// New position. `None` keeps the current handle.
        position: Option<GeoReg>,
        /// Offset added to the position.
        offset: GeoReg,
    },
    /// `GeometryNodeSetCurveNormal`.
    SetNormal {
        /// Curve geometry.
        curves: GeoReg,
        /// Curve selection.
        selection: Option<GeoReg>,
        /// New normal mode.
        mode: CurveNormalMode,
        /// Per-point normal of the `Free` mode.
        normal: Option<GeoReg>,
    },
    /// `GeometryNodeSetNURBSOrder`.
    SetNurbsOrder {
        /// Curve geometry.
        curves: GeoReg,
        /// Curve selection.
        selection: Option<GeoReg>,
        /// Per-curve order.
        order: GeoReg,
    },
    /// `GeometryNodeSetNURBSWeight`.
    SetNurbsWeight {
        /// Curve geometry.
        curves: GeoReg,
        /// Point selection.
        selection: Option<GeoReg>,
        /// Per-point weight.
        weight: GeoReg,
    },
    /// `GeometryNodeCurveHandleTypeSelection`.
    HandleTypeSelection {
        /// Handle sides to test.
        sides: HandleSides,
        /// Handle type to match.
        kind: HandleType,
    },
    /// One output of `GeometryNodeInputCurveHandlePositions`.
    HandlePosition {
        /// Read the outgoing handle.
        right: bool,
        /// Per-point flag subtracting the control position.
        relative: GeoReg,
    },
    /// `GeometryNodeInputTangent`.
    Tangent,
    /// `Total` of `GeometryNodePointsOfCurve`.
    PointTotal {
        /// Curve index field.
        curve: GeoReg,
    },
    /// `Point Index` of `GeometryNodePointsOfCurve`.
    PointOfCurve {
        /// Curve index field.
        curve: GeoReg,
        /// Position within the sorted points.
        sort: GeoReg,
        /// Per-point sort weight, absent when unlinked.
        weight: Option<GeoReg>,
    },
}

impl CurveNodeInstr {
    const fn geometry_input(&self) -> Option<GeoReg> {
        match self {
            Self::SetHandleType { curves, .. }
            | Self::SetHandlePositions { curves, .. }
            | Self::SetNormal { curves, .. }
            | Self::SetNurbsOrder { curves, .. }
            | Self::SetNurbsWeight { curves, .. } => Some(*curves),
            _ => None,
        }
    }

    pub(super) const fn produces_geometry(&self) -> bool {
        self.geometry_input().is_some()
    }

    /// Geometry operands come first.
    pub(super) fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs: Vec<GeoReg> = self.geometry_input().into_iter().collect();
        match self {
            Self::SetHandleType { selection, .. } => regs.extend(*selection),
            Self::SetHandlePositions {
                selection,
                position,
                offset,
                ..
            } => {
                regs.extend(*selection);
                regs.extend(*position);
                regs.push(*offset);
            }
            Self::SetNormal {
                selection, normal, ..
            } => {
                regs.extend(*selection);
                regs.extend(*normal);
            }
            Self::SetNurbsOrder {
                selection, order, ..
            } => {
                regs.extend(*selection);
                regs.push(*order);
            }
            Self::SetNurbsWeight {
                selection, weight, ..
            } => {
                regs.extend(*selection);
                regs.push(*weight);
            }
            Self::HandlePosition { relative, .. } => regs.push(*relative),
            Self::PointTotal { curve } => regs.push(*curve),
            Self::PointOfCurve {
                curve,
                sort,
                weight,
            } => {
                regs.extend([*curve, *sort]);
                regs.extend(*weight);
            }
            Self::HandleTypeSelection { .. } | Self::Tangent => {}
        }
        regs
    }

    /// Value type of the field instructions.
    pub(crate) fn val_kind(&self) -> RustValKind {
        match self {
            Self::HandleTypeSelection { .. } => RustValKind::Bool,
            Self::HandlePosition { .. } | Self::Tangent => RustValKind::Vec3,
            Self::PointTotal { .. } | Self::PointOfCurve { .. } => RustValKind::Int,
            _ => RustValKind::Geo,
        }
    }
}

struct Lowering<'a, 'b, 'c> {
    node: &'a GraphNodeIr,
    scope: &'a mut TreeScope<'b>,
    ctx: &'a mut GeoLowerCtx<'c>,
    depth: usize,
}

impl Lowering<'_, '_, '_> {
    fn input(&mut self, name: &str, index: usize) -> GeoReg {
        eval_geo_socket_in(
            self.node,
            name,
            index,
            self.scope,
            self.ctx,
            self.depth + 1,
        )
    }

    fn optional(&mut self, name: &str) -> Option<GeoReg> {
        eval_geo_socket_optional(self.node, name, self.scope, self.ctx, self.depth + 1)
    }

    fn report(&mut self, message: String) {
        self.ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: self.scope.tree.name.clone(),
            node: self.node.name.clone(),
            bl_idname: self.node.bl_idname.clone(),
            message,
        });
    }

    fn handle_sides(&self) -> HandleSides {
        let mode = node_prop_str(self.node, "mode", "LEFT,RIGHT");
        HandleSides {
            left: mode.split(',').any(|side| side == "LEFT"),
            right: mode.split(',').any(|side| side == "RIGHT"),
        }
    }

    fn handle_type(&mut self) -> HandleType {
        match node_prop_str(self.node, "handle_type", "AUTO") {
            "AUTO" => HandleType::Auto,
            "VECTOR" => HandleType::Vector,
            "ALIGN" => HandleType::Align,
            "FREE" => HandleType::Free,
            other => {
                self.report(format!("unsupported handle type `{other}`"));
                HandleType::Auto
            }
        }
    }

    fn normal_mode(&mut self) -> CurveNormalMode {
        let Some(socket) = sockets::input(self.node, "Mode") else {
            return CurveNormalMode::MinimumTwist;
        };
        if has_incoming_link(self.scope.tree, &self.node.name, &socket.identifier) {
            self.report("linked `Mode` input is unsupported".into());
        }
        match socket.default_value.as_ref().and_then(|v| v.as_str()) {
            None | Some("MINIMUM_TWIST" | "Minimum Twist") => CurveNormalMode::MinimumTwist,
            Some("Z_UP" | "Z-Up" | "Z Up") => CurveNormalMode::ZUp,
            Some("FREE" | "Free") => CurveNormalMode::Free,
            Some(other) => {
                self.report(format!("unsupported curve normal mode `{other}`"));
                CurveNormalMode::MinimumTwist
            }
        }
    }

    fn setter(&mut self) -> Option<CurveNodeInstr> {
        Some(match self.node.bl_idname.as_str() {
            "GeometryNodeCurveSetHandles" => CurveNodeInstr::SetHandleType {
                curves: self.input("Curve", 0),
                selection: self.optional("Selection"),
                sides: self.handle_sides(),
                kind: self.handle_type(),
            },
            "GeometryNodeSetCurveHandlePositions" => CurveNodeInstr::SetHandlePositions {
                curves: self.input("Curve", 0),
                selection: self.optional("Selection"),
                right: node_prop_str(self.node, "mode", "LEFT") == "RIGHT",
                position: self.optional("Position"),
                offset: self.input("Offset", 3),
            },
            "GeometryNodeSetCurveNormal" => {
                let mode = self.normal_mode();
                CurveNodeInstr::SetNormal {
                    curves: self.input("Curve", 0),
                    selection: self.optional("Selection"),
                    mode,
                    normal: (mode == CurveNormalMode::Free).then(|| self.input("Normal", 3)),
                }
            }
            "GeometryNodeSetNURBSOrder" => CurveNodeInstr::SetNurbsOrder {
                curves: self.input("Curves", 0),
                selection: self.optional("Selection"),
                order: self.input("Order", 2),
            },
            "GeometryNodeSetNURBSWeight" => CurveNodeInstr::SetNurbsWeight {
                curves: self.input("Curves", 0),
                selection: self.optional("Selection"),
                weight: self.input("Weight", 2),
            },
            _ => return None,
        })
    }

    fn field(&mut self, output: &str) -> Option<CurveNodeInstr> {
        Some(match self.node.bl_idname.as_str() {
            "GeometryNodeCurveHandleTypeSelection" => CurveNodeInstr::HandleTypeSelection {
                sides: self.handle_sides(),
                kind: self.handle_type(),
            },
            "GeometryNodeInputCurveHandlePositions" => CurveNodeInstr::HandlePosition {
                right: output == "Right",
                relative: self.input("Relative", 0),
            },
            "GeometryNodeInputTangent" => CurveNodeInstr::Tangent,
            "GeometryNodePointsOfCurve" => {
                // The socket's implicit field is the element index.
                let curve = self
                    .optional("Curve Index")
                    .unwrap_or_else(|| self.ctx.prog.push(GeoInstr::FieldIndex));
                if output == "Total" {
                    CurveNodeInstr::PointTotal { curve }
                } else {
                    CurveNodeInstr::PointOfCurve {
                        curve,
                        sort: self.input("Sort Index", 2),
                        weight: self.optional("Weights"),
                    }
                }
            }
            _ => return None,
        })
    }
}

pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let mut lowering = Lowering {
        node,
        scope,
        ctx,
        depth,
    };
    let instr = lowering.setter().or_else(|| lowering.field(output))?;
    Some(ctx.prog.push(GeoInstr::CurveNode(instr)))
}

/// Evaluates a setter. Field instructions return `None`.
pub(crate) fn eval_geo(state: &mut InterpState<'_>, instr: &CurveNodeInstr) -> Option<GeoData> {
    let input = instr.geometry_input()?;
    for dep in instr.operand_regs().into_iter().skip(1) {
        prewarm_geo_deps(state, dep);
    }
    let base = (*eval_geo_reg(state, input)).clone();
    let state = &*state;
    let at = |reg: GeoReg, g: &GeoData, domain: AttrDomainIr, i: usize| {
        eval_field(state, reg, EvalContext::on(g, domain, i))
    };
    let selected = |selection: Option<GeoReg>, g: &GeoData, domain, i| {
        selection.is_none_or(|r| at(r, g, domain, i).as_bool())
    };
    let point = AttrDomainIr::Point;
    let curve = AttrDomainIr::Curve;
    Some(match *instr {
        CurveNodeInstr::SetHandleType {
            selection,
            sides,
            kind,
            ..
        } => base.set_handle_types(sides, kind, |g, i| selected(selection, g, point, i)),
        CurveNodeInstr::SetHandlePositions {
            selection,
            right,
            position,
            offset,
            ..
        } => base.set_handle_positions(
            right,
            |g, i| selected(selection, g, point, i),
            |g, i| position.map(|r| at(r, g, point, i).as_vec3()),
            |g, i| at(offset, g, point, i).as_vec3(),
        ),
        CurveNodeInstr::SetNormal {
            selection,
            mode,
            normal,
            ..
        } => base.set_curve_normals(
            mode,
            |g, i| selected(selection, g, curve, i),
            |g, i| normal.map_or(bevy_math::Vec3::Z, |r| at(r, g, point, i).as_vec3()),
        ),
        CurveNodeInstr::SetNurbsOrder {
            selection, order, ..
        } => base.set_nurbs_order(
            |g, i| selected(selection, g, curve, i),
            |g, i| at(order, g, curve, i).as_i32(),
        ),
        CurveNodeInstr::SetNurbsWeight {
            selection, weight, ..
        } => base.set_nurbs_weights(
            |g, i| selected(selection, g, point, i),
            |g, i| at(weight, g, point, i).as_f32(),
        ),
        _ => return None,
    })
}

/// Evaluates a curve field. Setters return `None`.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    instr: &CurveNodeInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    let (geo, domain, i) = (ectx.geo, ectx.domain, ectx.idx);
    let int = |reg| eval_field(state, reg, ectx).as_i32();
    let on_point = |reg, p| eval_field(state, reg, EvalContext::on(geo, AttrDomainIr::Point, p));
    Some(match *instr {
        CurveNodeInstr::HandleTypeSelection { sides, kind } => {
            FieldVal::Bool(geo.handle_type_selection(domain, i, sides, kind))
        }
        CurveNodeInstr::HandlePosition { right, relative } => {
            FieldVal::Vec3(geo.curve_handle_position(domain, i, right, |p| {
                on_point(relative, p).as_bool()
            }))
        }
        CurveNodeInstr::Tangent => FieldVal::Vec3(geo.curve_tangent(domain, i)),
        CurveNodeInstr::PointTotal { curve } => FieldVal::Int(geo.curve_point_total(int(curve))),
        CurveNodeInstr::PointOfCurve {
            curve,
            sort,
            weight,
        } => {
            let by_weight = weight.map(|r| move |p: usize| on_point(r, p).as_f32());
            let by_weight = by_weight.as_ref().map(|f| f as &dyn Fn(usize) -> f32);
            FieldVal::Int(geo.point_of_curve(int(curve), int(sort), by_weight))
        }
        _ => return None,
    })
}

const DOMAIN: &str = "bevy_blender_nodes::core::domain";
const CURVE_OPS: &str = "bevy_blender_nodes::core::curves::ops";

fn sides_tokens(sides: HandleSides) -> String {
    format!(
        "{DOMAIN}::HandleSides {{ left: {}, right: {} }}",
        sides.left, sides.right
    )
}

/// Rust expression building the geometry of a setter.
pub(crate) fn emit_geo_expr(kinds: &[RustValKind], instr: &CurveNodeInstr) -> Option<String> {
    let input = instr.geometry_input()?.0;
    let point = |r, kind| call_field_as(r, kinds, kind, "g", "AttrDomainIr::Point", "k");
    let curve = |r, kind| call_field_as(r, kinds, kind, "g", "AttrDomainIr::Curve", "k");
    let point_selection = |selection: Option<GeoReg>| {
        selection.map_or_else(|| "true".to_owned(), |r| point(r, RustValKind::Bool))
    };
    let curve_selection = |selection: Option<GeoReg>| {
        selection.map_or_else(|| "true".to_owned(), |r| curve(r, RustValKind::Bool))
    };
    let call = match *instr {
        CurveNodeInstr::SetHandleType {
            selection,
            sides,
            kind,
            ..
        } => format!(
            "set_handle_types({}, {CURVE_OPS}::HandleType::{kind:?}, |g, k| {})",
            sides_tokens(sides),
            point_selection(selection)
        ),
        CurveNodeInstr::SetHandlePositions {
            selection,
            right,
            position,
            offset,
            ..
        } => format!(
            "set_handle_positions({right}, |g, k| {}, |g, k| {}, |g, k| {})",
            point_selection(selection),
            position.map_or_else(
                || "None".to_owned(),
                |r| format!("Some({})", point(r, RustValKind::Vec3))
            ),
            point(offset, RustValKind::Vec3)
        ),
        CurveNodeInstr::SetNormal {
            selection,
            mode,
            normal,
            ..
        } => format!(
            "set_curve_normals({CURVE_OPS}::CurveNormalMode::{mode:?}, |g, k| {}, |g, k| {})",
            curve_selection(selection),
            normal.map_or_else(|| "Vec3::Z".to_owned(), |r| point(r, RustValKind::Vec3))
        ),
        CurveNodeInstr::SetNurbsOrder {
            selection, order, ..
        } => format!(
            "set_nurbs_order(|g, k| {}, |g, k| {})",
            curve_selection(selection),
            curve(order, RustValKind::Int)
        ),
        CurveNodeInstr::SetNurbsWeight {
            selection, weight, ..
        } => format!(
            "set_nurbs_weights(|g, k| {}, |g, k| {})",
            point_selection(selection),
            point(weight, RustValKind::Float)
        ),
        _ => return None,
    };
    Some(format!("Arc::new((*reg_{input}).clone().{call})"))
}

/// Body of a field closure over `g`, `dom` and `i`.
pub(crate) fn emit_field_body(kinds: &[RustValKind], instr: &CurveNodeInstr) -> Option<String> {
    let here = |r| call_field_as(r, kinds, RustValKind::Int, "g", "dom", "i");
    let on_point = |r, kind| call_field_as(r, kinds, kind, "g", "AttrDomainIr::Point", "p");
    Some(match *instr {
        CurveNodeInstr::HandleTypeSelection { sides, kind } => format!(
            "g.handle_type_selection(dom, i, {}, {CURVE_OPS}::HandleType::{kind:?})",
            sides_tokens(sides)
        ),
        CurveNodeInstr::HandlePosition { right, relative } => format!(
            "g.curve_handle_position(dom, i, {right}, |p| {})",
            on_point(relative, RustValKind::Bool)
        ),
        CurveNodeInstr::Tangent => "g.curve_tangent(dom, i)".to_owned(),
        CurveNodeInstr::PointTotal { curve } => {
            format!("g.curve_point_total({})", here(curve))
        }
        CurveNodeInstr::PointOfCurve {
            curve,
            sort,
            weight,
        } => format!(
            "g.point_of_curve({}, {}, {})",
            here(curve),
            here(sort),
            weight.map_or_else(
                || "None".to_owned(),
                |r| format!("Some(&|p| {})", on_point(r, RustValKind::Float))
            )
        ),
        _ => return None,
    })
}
