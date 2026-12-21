//! Lowering, CPU evaluation, and Rust SSA codegen for Wave 4 mesh operations:
//! `GeometryNodeScaleElements` (`FACE`/`EDGE`, `UNIFORM`/`SINGLE_AXIS`, arbitrary Center),
//! `GeometryNodeMeshBoolean`, and `GeometryNodeMeshBevel`.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_node_out,
    eval_geo_socket_in, eval_geo_socket_optional, has_incoming_link,
    mesh_ops::{
        MeshOpInstr, finish_prim_output, opt_attr_name, opt_owned_tokens, sock_bool, sock_float,
        sock_int, sock_vec3,
    },
    node_prop_str,
};
use crate::{
    codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as, domain_tokens},
    interpreter::{
        EvalContext, InterpState, eval_field, eval_geo_reg, eval_scalar, prewarm_geo_deps,
    },
    sockets,
};
use bevy_blender_nodes_core::domain::{
    GeoData,
    mesh_bevel::{BevelAffect, BevelAttrNames, BevelParams, mesh_bevel, sample_profile_curve},
    mesh_boolean::{BooleanOperation, BooleanParams, BooleanSolver, mesh_boolean},
    mesh_ops::{ScaleElementsDomain, ScaleElementsMode, scale_elements},
};
use bevy_blender_nodes_ir::{AttrDomainIr, SocketValue};
use serde::{Deserialize, Serialize};

/// Wave 4 mesh editing instructions delegated from [`MeshOpInstr`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshOpW4Instr {
    /// Blender `GeometryNodeScaleElements` (`FACE` / `EDGE`, `UNIFORM` / `SINGLE_AXIS`).
    ScaleElements {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Target element domain (`Face` or `Edge`).
        domain: ScaleElementsDomain,
        /// Scale mode (`Uniform` or `SingleAxis`).
        mode: ScaleElementsMode,
        /// Optional element selection boolean field.
        selection: Option<GeoReg>,
        /// Scale factor float field.
        scale: GeoReg,
        /// Center vector field (defaults to element `Position`).
        center: GeoReg,
        /// Axis vector field (used in `SingleAxis` mode).
        axis: GeoReg,
    },
    /// Blender `GeometryNodeMeshBoolean` (`INTERSECT`, `UNION`, `DIFFERENCE`).
    MeshBoolean {
        /// Base mesh (`Mesh 1`), only used in `Difference` mode.
        base: Option<GeoReg>,
        /// Multi-input operand meshes (`Mesh 2`).
        others: Vec<GeoReg>,
        /// Boolean set operation.
        operation: BooleanOperation,
        /// Solver mode (`Exact`, `Float`, `Manifold`).
        solver: BooleanSolver,
        /// `Self Intersection` boolean scalar register.
        self_intersection: GeoReg,
        /// `Hole Tolerant` boolean scalar register.
        hole_tolerant: GeoReg,
        /// Optional internal `Intersecting Edges` attribute name.
        intersecting_edges_attr: Option<String>,
    },
    /// Blender 5.2 `GeometryNodeMeshBevel`.
    MeshBevel {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// `Affect Kind` (`Edges` or `Vertices`).
        affect: BevelAffect,
        /// Optional element selection boolean field.
        selection: Option<GeoReg>,
        /// Vertex `Offset` field (when `affect == Vertices`).
        vert_offset: GeoReg,
        /// Four per-edge offset fields (`Start Left`, `Start Right`, `End Left`, `End Right`).
        edge_offsets: [GeoReg; 4],
        /// `Segments` integer scalar.
        segments: GeoReg,
        /// `Shape` float scalar.
        shape: GeoReg,
        /// Optional custom `Profile` curve geometry.
        profile: Option<GeoReg>,
        /// Optional `Vertex Face` attribute name.
        vertex_face_attr: Option<String>,
        /// Optional `Edge Face` attribute name.
        edge_face_attr: Option<String>,
        /// Optional `Outer Edge` attribute name.
        outer_edge_attr: Option<String>,
        /// Optional `Mid Edge` attribute name.
        mid_edge_attr: Option<String>,
    },
}

impl MeshOpW4Instr {
    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::ScaleElements {
                mesh,
                selection,
                scale,
                center,
                axis,
                ..
            } => {
                let mut v = vec![*mesh, *scale, *center, *axis];
                v.extend(*selection);
                v
            }
            Self::MeshBoolean {
                base,
                others,
                self_intersection,
                hole_tolerant,
                ..
            } => {
                let mut v = Vec::with_capacity(others.len() + 3);
                v.extend(*base);
                v.extend(others.iter().copied());
                v.push(*self_intersection);
                v.push(*hole_tolerant);
                v
            }
            Self::MeshBevel {
                mesh,
                selection,
                vert_offset,
                edge_offsets,
                segments,
                shape,
                profile,
                ..
            } => {
                let mut v = vec![
                    *mesh,
                    *vert_offset,
                    edge_offsets[0],
                    edge_offsets[1],
                    edge_offsets[2],
                    edge_offsets[3],
                    *segments,
                    *shape,
                ];
                v.extend(*selection);
                v.extend(*profile);
                v
            }
        }
    }
}

/// Returns `true` if `bl_idname` is lowered by this module.
#[must_use]
pub(super) fn handles(bl_idname: &str) -> bool {
    matches!(
        bl_idname,
        "GeometryNodeScaleElements" | "GeometryNodeMeshBoolean" | "GeometryNodeMeshBevel"
    )
}

fn finish_w4_output(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    primary_reg: GeoReg,
) -> GeoReg {
    scope
        .node_primary_geo
        .insert(node.name.clone(), primary_reg);
    let (prefix, domain) = match out_name {
        "Intersecting Edges" => ("ie", AttrDomainIr::Edge),
        "Vertex Face" => ("vface", AttrDomainIr::Face),
        "Edge Face" => ("eface", AttrDomainIr::Face),
        "Outer Edge" => ("oedge", AttrDomainIr::Edge),
        "Mid Edge" => ("medge", AttrDomainIr::Edge),
        _ => return finish_prim_output(node, out_name, scope, ctx, primary_reg),
    };
    ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name: format!("\0{prefix}_{}", primary_reg.0),
        domain: Some(domain),
        ty: AttrStorageType::Bool,
    })
}

/// Lowers a Wave 4 mesh node, returning `None` if unhandled.
pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    if !handles(node.bl_idname.as_str()) {
        return None;
    }
    if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        return Some(finish_w4_output(node, out_name, scope, ctx, existing));
    }
    let primary_reg = match node.bl_idname.as_str() {
        "GeometryNodeScaleElements" => lower_scale_elements(node, scope, ctx, depth),
        "GeometryNodeMeshBoolean" => lower_mesh_boolean(node, out_name, scope, ctx, depth),
        "GeometryNodeMeshBevel" => lower_mesh_bevel(node, out_name, scope, ctx, depth),
        _ => return None,
    };
    Some(finish_w4_output(node, out_name, scope, ctx, primary_reg))
}

fn lower_mesh_bevel(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
    let affect = if let Some(sock) = sockets::input(node, "Affect Kind")
        && let Some(SocketValue::Str(s)) = &sock.default_value
        && matches!(s.as_str(), "Vertices" | "VERTICES")
    {
        BevelAffect::Vertices
    } else {
        BevelAffect::Edges
    };
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let vert_offset = sock_float(node, "Offset", 0.1, scope, ctx, depth + 1);
    let edge_offsets = [
        sock_float(node, "Start Left Offset", 0.1, scope, ctx, depth + 1),
        sock_float(node, "Start Right Offset", 0.1, scope, ctx, depth + 1),
        sock_float(node, "End Left Offset", 0.1, scope, ctx, depth + 1),
        sock_float(node, "End Right Offset", 0.1, scope, ctx, depth + 1),
    ];
    let segments = sock_int(node, "Segments", 1, scope, ctx, depth + 1);
    let shape = sock_float(node, "Shape", 0.5, scope, ctx, depth + 1);
    let profile = eval_geo_socket_optional(node, "Profile", scope, ctx, depth + 1);
    let uid = ctx.prog.instructions.len();
    let vertex_face_attr = opt_attr_name(scope, node, "Vertex Face", "vface", uid, out_name);
    let edge_face_attr = opt_attr_name(scope, node, "Edge Face", "eface", uid, out_name);
    let outer_edge_attr = opt_attr_name(scope, node, "Outer Edge", "oedge", uid, out_name);
    let mid_edge_attr = opt_attr_name(scope, node, "Mid Edge", "medge", uid, out_name);
    ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::W4(
        MeshOpW4Instr::MeshBevel {
            mesh,
            affect,
            selection,
            vert_offset,
            edge_offsets,
            segments,
            shape,
            profile,
            vertex_face_attr,
            edge_face_attr,
            outer_edge_attr,
            mid_edge_attr,
        },
    )))
}

fn lower_mesh_boolean(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let operation = match node_prop_str(node, "operation", "DIFFERENCE") {
        "INTERSECT" => BooleanOperation::Intersect,
        "UNION" => BooleanOperation::Union,
        _ => BooleanOperation::Difference,
    };
    let solver = match node_prop_str(node, "solver", "FLOAT") {
        "EXACT" => BooleanSolver::Exact,
        "MANIFOLD" => BooleanSolver::Manifold,
        _ => BooleanSolver::Float,
    };
    let base = if operation == BooleanOperation::Difference {
        Some(eval_geo_socket_in(node, "Mesh 1", 0, scope, ctx, depth + 1))
    } else {
        None
    };
    let mesh2_ident = sockets::input(node, "Mesh 2")
        .map_or_else(|| "Mesh 2".to_string(), |s| s.identifier.clone());
    let mut incoming: Vec<_> = scope
        .tree
        .links
        .iter()
        .filter(|l| l.to_node == node.name && l.to_socket == mesh2_ident)
        .collect();
    incoming.sort_by_key(|l| l.multi_input_sort_id);
    let mut others = Vec::with_capacity(incoming.len());
    for link in incoming {
        others.push(eval_geo_node_out(
            &link.from_node,
            &link.from_socket,
            scope,
            ctx,
            depth + 1,
        ));
    }
    let self_intersection = sock_bool(node, "Self Intersection", false, scope, ctx, depth + 1);
    let hole_tolerant = sock_bool(node, "Hole Tolerant", false, scope, ctx, depth + 1);
    let uid = ctx.prog.instructions.len();
    let intersecting_edges_attr =
        if matches!(solver, BooleanSolver::Exact | BooleanSolver::Manifold) {
            opt_attr_name(scope, node, "Intersecting Edges", "ie", uid, out_name)
        } else {
            None
        };
    ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::W4(
        MeshOpW4Instr::MeshBoolean {
            base,
            others,
            operation,
            solver,
            self_intersection,
            hole_tolerant,
            intersecting_edges_attr,
        },
    )))
}

fn parse_scale_mode(node: &GraphNodeIr) -> ScaleElementsMode {
    if let Some(sock) = sockets::input(node, "Scale Mode")
        && let Some(SocketValue::Str(s)) = &sock.default_value
    {
        return if matches!(s.as_str(), "Single Axis" | "SINGLE_AXIS") {
            ScaleElementsMode::SingleAxis
        } else {
            ScaleElementsMode::Uniform
        };
    }
    if matches!(
        node_prop_str(node, "scale_mode", "UNIFORM"),
        "SINGLE_AXIS" | "Single Axis"
    ) {
        ScaleElementsMode::SingleAxis
    } else {
        ScaleElementsMode::Uniform
    }
}

fn lower_scale_elements(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let domain = if node_prop_str(node, "domain", "FACE") == "EDGE" {
        ScaleElementsDomain::Edge
    } else {
        ScaleElementsDomain::Face
    };
    let mode = parse_scale_mode(node);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let scale = sock_float(node, "Scale", 1.0, scope, ctx, depth + 1);
    let center = if let Some(sock) = sockets::input(node, "Center")
        && has_incoming_link(scope.tree, &node.name, &sock.identifier)
    {
        super::eval_geo_socket(node, sock, scope, ctx, depth + 1)
    } else {
        ctx.prog.push(GeoInstr::FieldPosition)
    };
    let axis = sock_vec3(node, "Axis", [1.0, 0.0, 0.0], scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::W4(
        MeshOpW4Instr::ScaleElements {
            mesh,
            domain,
            mode,
            selection,
            scale,
            center,
            axis,
        },
    )))
}

/// Evaluates a [`MeshOpW4Instr`] inside the CPU interpreter.
pub(crate) fn eval_w4(state: &mut InterpState<'_>, op: &MeshOpW4Instr) -> GeoData {
    match op {
        MeshOpW4Instr::ScaleElements {
            mesh,
            domain,
            mode,
            selection,
            scale,
            center,
            axis,
        } => {
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            prewarm_geo_deps(state, *scale);
            prewarm_geo_deps(state, *center);
            prewarm_geo_deps(state, *axis);
            let base = eval_geo_reg(state, *mesh);
            let dom = match domain {
                ScaleElementsDomain::Face => AttrDomainIr::Face,
                ScaleElementsDomain::Edge => AttrDomainIr::Edge,
            };
            scale_elements(
                (*base).clone(),
                *domain,
                *mode,
                |g, i| {
                    selection.is_none_or(|sr| {
                        eval_field(state, sr, EvalContext::on(g, dom, i)).as_bool()
                    })
                },
                |g, i| eval_field(state, *scale, EvalContext::on(g, dom, i)).as_f32(),
                |g, i| eval_field(state, *center, EvalContext::on(g, dom, i)).as_vec3(),
                |g, i| eval_field(state, *axis, EvalContext::on(g, dom, i)).as_vec3(),
            )
        }
        MeshOpW4Instr::MeshBoolean {
            base,
            others,
            operation,
            solver,
            self_intersection,
            hole_tolerant,
            intersecting_edges_attr,
        } => {
            let base_geo = base.map(|r| (*eval_geo_reg(state, r)).clone());
            let other_geos: Vec<GeoData> = others
                .iter()
                .map(|&r| (*eval_geo_reg(state, r)).clone())
                .collect();
            let params = BooleanParams {
                operation: *operation,
                solver: *solver,
                self_intersection: eval_scalar(state, *self_intersection).as_bool(),
                hole_tolerant: eval_scalar(state, *hole_tolerant).as_bool(),
                intersecting_edges_attr: intersecting_edges_attr.clone(),
            };
            mesh_boolean(base_geo, other_geos, &params)
        }
        MeshOpW4Instr::MeshBevel { .. } => eval_mesh_bevel(state, op),
    }
}

fn eval_mesh_bevel(state: &mut InterpState<'_>, op: &MeshOpW4Instr) -> GeoData {
    let MeshOpW4Instr::MeshBevel {
        mesh,
        affect,
        selection,
        vert_offset,
        edge_offsets,
        segments,
        shape,
        profile,
        vertex_face_attr,
        edge_face_attr,
        outer_edge_attr,
        mid_edge_attr,
    } = op
    else {
        return GeoData::default();
    };
    if let Some(s) = selection {
        prewarm_geo_deps(state, *s);
    }
    prewarm_geo_deps(state, *vert_offset);
    for &er in edge_offsets {
        prewarm_geo_deps(state, er);
    }
    let segs = eval_scalar(state, *segments).as_i32().max(1) as usize;
    let sh = eval_scalar(state, *shape).as_f32();
    let custom_profile = profile
        .map(|pr| sample_profile_curve(&eval_geo_reg(state, pr)))
        .unwrap_or_default();
    let base = eval_geo_reg(state, *mesh);
    let dom = match affect {
        BevelAffect::Vertices => AttrDomainIr::Point,
        BevelAffect::Edges => AttrDomainIr::Edge,
    };
    let params = BevelParams {
        affect: *affect,
        segments: segs,
        shape: sh,
        custom_profile,
        attrs: BevelAttrNames {
            vertex_face: vertex_face_attr.clone(),
            edge_face: edge_face_attr.clone(),
            outer_edge: outer_edge_attr.clone(),
            mid_edge: mid_edge_attr.clone(),
        },
    };
    mesh_bevel(
        (*base).clone(),
        &params,
        |g, i| {
            selection.is_none_or(|sr| eval_field(state, sr, EvalContext::on(g, dom, i)).as_bool())
        },
        |g, i| {
            eval_field(
                state,
                *vert_offset,
                EvalContext::on(g, AttrDomainIr::Point, i),
            )
            .as_f32()
        },
        |g, i| {
            [
                eval_field(
                    state,
                    edge_offsets[0],
                    EvalContext::on(g, AttrDomainIr::Edge, i),
                )
                .as_f32(),
                eval_field(
                    state,
                    edge_offsets[1],
                    EvalContext::on(g, AttrDomainIr::Edge, i),
                )
                .as_f32(),
                eval_field(
                    state,
                    edge_offsets[2],
                    EvalContext::on(g, AttrDomainIr::Edge, i),
                )
                .as_f32(),
                eval_field(
                    state,
                    edge_offsets[3],
                    EvalContext::on(g, AttrDomainIr::Edge, i),
                )
                .as_f32(),
            ]
        },
    )
}

/// Emits the Rust SSA expression for a [`MeshOpW4Instr`].
pub(crate) fn emit_w4_expr(kinds: &[RustValKind], op: &MeshOpW4Instr) -> String {
    match op {
        MeshOpW4Instr::ScaleElements {
            mesh,
            domain,
            mode,
            selection,
            scale,
            center,
            axis,
        } => {
            let dom = match domain {
                ScaleElementsDomain::Face => AttrDomainIr::Face,
                ScaleElementsDomain::Edge => AttrDomainIr::Edge,
            };
            let dom_tok = domain_tokens(dom);
            let sel = selection.map_or_else(
                || "|_g: &GeoData, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", dom_tok, "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            let sc = call_field_as(*scale, kinds, RustValKind::Float, "g", dom_tok, "i");
            let ct = call_field_as(*center, kinds, RustValKind::Vec3, "g", dom_tok, "i");
            let ax = call_field_as(*axis, kinds, RustValKind::Vec3, "g", dom_tok, "i");
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::scale_elements((*reg_{0}).clone(), bevy_blender_nodes::core::domain::mesh_ops::ScaleElementsDomain::{domain:?}, bevy_blender_nodes::core::domain::mesh_ops::ScaleElementsMode::{mode:?}, {sel}, |g: &GeoData, i: usize| {sc}, |g: &GeoData, i: usize| {ct}, |g: &GeoData, i: usize| {ax}))",
                mesh.0
            )
        }
        MeshOpW4Instr::MeshBoolean {
            base,
            others,
            operation,
            solver,
            self_intersection,
            hole_tolerant,
            intersecting_edges_attr,
        } => {
            let base_tok = base.map_or_else(
                || "None".to_string(),
                |r| format!("Some((*reg_{}).clone())", r.0),
            );
            let others_tok = others
                .iter()
                .map(|r| format!("(*reg_{}).clone()", r.0))
                .collect::<Vec<_>>()
                .join(", ");
            let si = call_scalar_as(*self_intersection, kinds, RustValKind::Bool);
            let ht = call_scalar_as(*hole_tolerant, kinds, RustValKind::Bool);
            let ie = opt_owned_tokens(intersecting_edges_attr.as_deref());
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_boolean::mesh_boolean({base_tok}, vec![{others_tok}], &bevy_blender_nodes::core::domain::mesh_boolean::BooleanParams {{ operation: bevy_blender_nodes::core::domain::mesh_boolean::BooleanOperation::{operation:?}, solver: bevy_blender_nodes::core::domain::mesh_boolean::BooleanSolver::{solver:?}, self_intersection: {si}, hole_tolerant: {ht}, intersecting_edges_attr: {ie} }}))"
            )
        }
        MeshOpW4Instr::MeshBevel { .. } => emit_mesh_bevel_expr(kinds, op),
    }
}

fn emit_mesh_bevel_expr(kinds: &[RustValKind], op: &MeshOpW4Instr) -> String {
    let MeshOpW4Instr::MeshBevel {
        mesh,
        affect,
        selection,
        vert_offset,
        edge_offsets,
        segments,
        shape,
        profile,
        vertex_face_attr,
        edge_face_attr,
        outer_edge_attr,
        mid_edge_attr,
    } = op
    else {
        return "Arc::new(GeoData::default())".to_string();
    };
    let dom = match affect {
        BevelAffect::Vertices => AttrDomainIr::Point,
        BevelAffect::Edges => AttrDomainIr::Edge,
    };
    let dom_tok = domain_tokens(dom);
    let sel = selection.map_or_else(
        || "|_g: &GeoData, _i: usize| true".to_string(),
        |r| {
            let c = call_field_as(r, kinds, RustValKind::Bool, "g", dom_tok, "i");
            format!("|g: &GeoData, i: usize| {c}")
        },
    );
    let voff = call_field_as(
        *vert_offset,
        kinds,
        RustValKind::Float,
        "g",
        "AttrDomainIr::Point",
        "i",
    );
    let e0 = call_field_as(
        edge_offsets[0],
        kinds,
        RustValKind::Float,
        "g",
        "AttrDomainIr::Edge",
        "i",
    );
    let e1 = call_field_as(
        edge_offsets[1],
        kinds,
        RustValKind::Float,
        "g",
        "AttrDomainIr::Edge",
        "i",
    );
    let e2 = call_field_as(
        edge_offsets[2],
        kinds,
        RustValKind::Float,
        "g",
        "AttrDomainIr::Edge",
        "i",
    );
    let e3 = call_field_as(
        edge_offsets[3],
        kinds,
        RustValKind::Float,
        "g",
        "AttrDomainIr::Edge",
        "i",
    );
    let segs = call_scalar_as(*segments, kinds, RustValKind::Int);
    let sh = call_scalar_as(*shape, kinds, RustValKind::Float);
    let prof = profile.map_or_else(
        || "Vec::new()".to_string(),
        |r| {
            format!(
                "bevy_blender_nodes::core::domain::mesh_bevel::sample_profile_curve(&reg_{})",
                r.0
            )
        },
    );
    let attrs = format!(
        "bevy_blender_nodes::core::domain::mesh_bevel::BevelAttrNames {{ vertex_face: {}, edge_face: {}, outer_edge: {}, mid_edge: {} }}",
        opt_owned_tokens(vertex_face_attr.as_deref()),
        opt_owned_tokens(edge_face_attr.as_deref()),
        opt_owned_tokens(outer_edge_attr.as_deref()),
        opt_owned_tokens(mid_edge_attr.as_deref()),
    );
    format!(
        "Arc::new(bevy_blender_nodes::core::domain::mesh_bevel::mesh_bevel((*reg_{0}).clone(), &bevy_blender_nodes::core::domain::mesh_bevel::BevelParams {{ affect: bevy_blender_nodes::core::domain::mesh_bevel::BevelAffect::{affect:?}, segments: ({segs}).max(1) as usize, shape: {sh}, custom_profile: {prof}, attrs: {attrs} }}, {sel}, |g: &GeoData, i: usize| {voff}, |g: &GeoData, i: usize| [{e0}, {e1}, {e2}, {e3}]))",
        mesh.0
    )
}
