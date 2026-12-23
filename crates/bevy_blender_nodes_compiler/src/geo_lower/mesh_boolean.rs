//! Lowering, CPU evaluation and Rust SSA codegen for `GeometryNodeMeshBoolean`.

use super::{
    DiagnosticSeverity, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_node_out,
    eval_geo_socket, has_incoming_link, node_prop_str, unsupported_operation,
};
use crate::{
    codegen::rust_ssa::{RustValKind, call_scalar_as},
    interpreter::{InterpState, eval_geo_reg, eval_scalar},
    sockets,
};
use bevy_blender_nodes_core::domain::{
    GeoData,
    mesh_boolean::{MeshBooleanOperation, MeshBooleanParams, MeshBooleanSolver, mesh_boolean},
};
use bevy_blender_nodes_ir::{AttrDomainIr, CompilerDiagnostic};
use serde::{Deserialize, Serialize};

/// Blender `GeometryNodeMeshBoolean`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshBooleanInstr {
    /// `Mesh 1` (`Difference` only).
    pub mesh_1: Option<GeoReg>,
    /// `Mesh 2` multi-input links in link order.
    pub mesh_2: Vec<GeoReg>,
    /// Set operation.
    pub operation: MeshBooleanOperation,
    /// Solver.
    pub solver: MeshBooleanSolver,
    /// `Self Intersection` boolean register (`Exact` only).
    pub self_intersection: Option<GeoReg>,
    /// `Hole Tolerant` boolean register (`Exact` only).
    pub hole_tolerant: Option<GeoReg>,
    /// Internal edge attribute for `Intersecting Edges` (`Exact` and `Manifold`).
    pub edges_attr: Option<String>,
}

impl MeshBooleanInstr {
    /// Registers read by this instruction.
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs: Vec<GeoReg> = self.mesh_1.into_iter().collect();
        regs.extend(&self.mesh_2);
        regs.extend(self.self_intersection);
        regs.extend(self.hole_tolerant);
        regs
    }
}

/// Internal attribute name of the `Intersecting Edges` output of the node lowered to `reg`.
pub(super) fn edges_attr_name(reg: GeoReg) -> String {
    format!("\0isect_{}", reg.0)
}

fn optional_bool(
    node: &GraphNodeIr,
    name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    sockets::input(node, name).map(|sock| eval_geo_socket(node, sock, scope, ctx, depth))
}

fn warn(message: &str, node: &GraphNodeIr, scope: &TreeScope<'_>, ctx: &mut GeoLowerCtx<'_>) {
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Warning,
        tree: scope.tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message: message.to_owned(),
    });
}

/// Lowers the node to its primary geometry register.
pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let operation = match node_prop_str(node, "operation", "DIFFERENCE") {
        "INTERSECT" => MeshBooleanOperation::Intersect,
        "UNION" => MeshBooleanOperation::Union,
        "DIFFERENCE" => MeshBooleanOperation::Difference,
        other => return unsupported_operation(other, node, scope, ctx),
    };
    let solver = match node_prop_str(node, "solver", "FLOAT") {
        "EXACT" => MeshBooleanSolver::Exact,
        "FLOAT" => MeshBooleanSolver::Float,
        "MANIFOLD" => MeshBooleanSolver::Manifold,
        other => return unsupported_operation(other, node, scope, ctx),
    };
    let mesh_1 = (operation == MeshBooleanOperation::Difference
        && has_incoming_link(scope.tree, &node.name, "Mesh 1"))
    .then(|| super::eval_geo_socket_in(node, "Mesh 1", 0, scope, ctx, depth + 1));
    let mut links: Vec<_> = scope
        .tree
        .links
        .iter()
        .filter(|l| l.to_node == node.name && l.to_socket == "Mesh 2")
        .map(|l| {
            (
                l.multi_input_sort_id,
                l.from_node.clone(),
                l.from_socket.clone(),
            )
        })
        .collect();
    links.sort_by_key(|l| l.0);
    let mut mesh_2 = Vec::with_capacity(links.len());
    for (_, from_node, from_socket) in links {
        let geo = eval_geo_node_out(&from_node, &from_socket, scope, ctx, depth + 1);
        mesh_2.push(super::collections::editable_input(
            geo,
            AttrDomainIr::Point,
            node,
            scope,
            ctx,
        ));
    }
    let exact = solver == MeshBooleanSolver::Exact;
    let (self_intersection, hole_tolerant) = if exact {
        (
            optional_bool(node, "Self Intersection", scope, ctx, depth + 1),
            optional_bool(node, "Hole Tolerant", scope, ctx, depth + 1),
        )
    } else {
        (None, None)
    };
    let hole_sock = sockets::input(node, "Hole Tolerant");
    if exact
        && hole_sock.is_some_and(|s| {
            has_incoming_link(scope.tree, &node.name, &s.identifier)
                || s.default_value
                    .as_ref()
                    .is_some_and(bevy_blender_nodes_ir::SocketValue::as_bool)
        })
    {
        warn(
            "Hole Tolerant: operands that are not closed produce an empty mesh",
            node,
            scope,
            ctx,
        );
    }
    let uid = ctx.prog.instructions.len();
    let wants_edges = solver != MeshBooleanSolver::Float
        && (out_name == "Intersecting Edges"
            || scope.tree.links.iter().any(|l| {
                l.from_node == node.name
                    && (l.from_socket == "Intersecting Edges"
                        || l.from_socket_name == "Intersecting Edges")
            }));
    let instr = MeshBooleanInstr {
        mesh_1,
        mesh_2,
        operation,
        solver,
        self_intersection,
        hole_tolerant,
        edges_attr: wants_edges.then(|| edges_attr_name(GeoReg(uid as u32))),
    };
    Some(
        ctx.prog
            .push(GeoInstr::MeshOp(super::mesh_ops::MeshOpInstr::MeshBoolean(
                instr,
            ))),
    )
}

/// Interpreter evaluation.
pub(crate) fn eval(state: &mut InterpState<'_>, op: &MeshBooleanInstr) -> GeoData {
    let mesh_1 = op.mesh_1.map(|r| eval_geo_reg(state, r));
    let mesh_2: Vec<_> = op.mesh_2.iter().map(|&r| eval_geo_reg(state, r)).collect();
    let flag = |state: &mut InterpState<'_>, r: Option<GeoReg>| {
        r.is_some_and(|r| eval_scalar(state, r).as_bool())
    };
    let self_intersection = flag(state, op.self_intersection);
    let hole_tolerant = flag(state, op.hole_tolerant);
    let refs: Vec<&GeoData> = mesh_2.iter().map(AsRef::as_ref).collect();
    mesh_boolean(
        mesh_1.as_deref(),
        &refs,
        &MeshBooleanParams {
            operation: op.operation,
            solver: op.solver,
            self_intersection,
            hole_tolerant,
            intersecting_edges: op.edges_attr.as_deref(),
        },
    )
}

/// Rust SSA expression producing the output `Arc<GeoData>`.
pub(crate) fn emit(kinds: &[RustValKind], op: &MeshBooleanInstr) -> String {
    let path = "bevy_blender_nodes::core::domain::mesh_boolean";
    let flag = |r: Option<GeoReg>| {
        r.map_or_else(
            || "false".to_owned(),
            |r| call_scalar_as(r, kinds, RustValKind::Bool),
        )
    };
    let mesh_1 = op
        .mesh_1
        .map_or_else(|| "None".to_owned(), |r| format!("Some(&*reg_{})", r.0));
    let mesh_2: Vec<String> = op.mesh_2.iter().map(|r| format!("&*reg_{}", r.0)).collect();
    let edges = op
        .edges_attr
        .as_ref()
        .map_or_else(|| "None".to_owned(), |name| format!("Some({name:?})"));
    format!(
        "Arc::new({path}::mesh_boolean({mesh_1}, &[{}], &{path}::MeshBooleanParams {{ \
         operation: {path}::MeshBooleanOperation::{:?}, solver: {path}::MeshBooleanSolver::{:?}, \
         self_intersection: {}, hole_tolerant: {}, intersecting_edges: {edges} }}))",
        mesh_2.join(", "),
        op.operation,
        op.solver,
        flag(op.self_intersection),
        flag(op.hole_tolerant),
    )
}
