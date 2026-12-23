//! Lowering, CPU evaluation and Rust SSA codegen for `GeometryNodeMeshBevel`.

use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket, eval_geo_socket_in,
    eval_geo_socket_optional, has_incoming_link, node_error, node_prop_str,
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
    mesh_bevel::{
        BevelAffect, BevelOutputNames, MeshBevelFields, MeshBevelParams, mesh_bevel,
        mesh_bevel_unsupported,
    },
};
use bevy_blender_nodes_ir::AttrDomainIr;
use serde::{Deserialize, Serialize};

/// Blender `GeometryNodeMeshBevel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshBevelInstr {
    /// Input mesh.
    pub mesh: GeoReg,
    /// `Affect Kind`.
    pub affect: BevelAffect,
    /// `Selection` field (`None` selects everything).
    pub selection: Option<GeoReg>,
    /// Offset fields: `Offset` then three unused slots (vertices), or
    /// `Start Left`, `Start Right`, `End Left`, `End Right Offset` (edges).
    pub offsets: [GeoReg; 4],
    /// `Miter` corner field.
    pub miter: GeoReg,
    /// `Spread` corner field.
    pub spread: GeoReg,
    /// `Segments` scalar.
    pub segments: GeoReg,
    /// `Shape` scalar.
    pub shape: GeoReg,
    /// Internal face attribute for `Vertex Face`.
    pub vertex_face: Option<String>,
    /// Internal face attribute for `Edge Face`.
    pub edge_face: Option<String>,
    /// Internal edge attribute for `Outer Edge`.
    pub outer_edge: Option<String>,
    /// Internal edge attribute for `Mid Edge`.
    pub mid_edge: Option<String>,
}

impl MeshBevelInstr {
    /// Registers read by this instruction.
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs = vec![self.mesh];
        regs.extend(self.selection);
        regs.extend(self.offsets);
        regs.extend([self.miter, self.spread, self.segments, self.shape]);
        regs
    }

    fn element_domain(&self) -> AttrDomainIr {
        match self.affect {
            BevelAffect::Vertices => AttrDomainIr::Point,
            BevelAffect::Edges => AttrDomainIr::Edge,
        }
    }

    fn output_names(&self) -> BevelOutputNames {
        BevelOutputNames {
            vertex_face: self.vertex_face.clone(),
            edge_face: self.edge_face.clone(),
            outer_edge: self.outer_edge.clone(),
            mid_edge: self.mid_edge.clone(),
        }
    }
}

/// Anonymous `Bool` outputs of the node: socket name and attribute tag.
const OUTPUTS: [(&str, &str); 4] = [
    ("Vertex Face", "bvf"),
    ("Edge Face", "bef"),
    ("Outer Edge", "boe"),
    ("Mid Edge", "bme"),
];

/// Internal attribute name of the anonymous output `socket` of the node lowered to `reg`.
pub(super) fn output_attr_name(socket: &str, reg: GeoReg) -> Option<String> {
    OUTPUTS
        .iter()
        .find(|(name, _)| *name == socket)
        .map(|(_, tag)| format!("\0{tag}_{}", reg.0))
}

fn output_used(scope: &TreeScope<'_>, node: &GraphNodeIr, socket: &str, out_name: &str) -> bool {
    out_name == socket
        || scope.tree.links.iter().any(|l| {
            l.from_node == node.name && (l.from_socket == socket || l.from_socket_name == socket)
        })
}

fn socket_or(
    node: &GraphNodeIr,
    name: &str,
    default: GeoInstr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    match sockets::input(node, name) {
        Some(sock) => eval_geo_socket(node, sock, scope, ctx, depth),
        None => ctx.prog.push(default),
    }
}

fn reject(
    message: &str,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<GeoReg> {
    node_error(format!("Mesh Bevel: {message}"), node, scope, ctx);
    None
}

fn parse_affect(node: &GraphNodeIr, scope: &TreeScope<'_>) -> Result<BevelAffect, String> {
    let raw = match sockets::input(node, "Affect Kind") {
        Some(sock) if has_incoming_link(scope.tree, &node.name, &sock.identifier) => {
            return Err("a linked `Affect Kind` menu input is unsupported".to_owned());
        }
        Some(sock) => sock
            .default_value
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or("EDGES"),
        None => node_prop_str(node, "affect", "EDGES"),
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "VERTICES" => Ok(BevelAffect::Vertices),
        "EDGES" => Ok(BevelAffect::Edges),
        other => Err(format!("unknown `Affect Kind` {other:?}")),
    }
}

/// Rejects inputs whose port is not finished, so no approximate mesh is produced.
fn check_supported(node: &GraphNodeIr, scope: &TreeScope<'_>) -> Result<(), String> {
    if sockets::input(node, "Profile")
        .is_some_and(|s| has_incoming_link(scope.tree, &node.name, &s.identifier))
    {
        return Err("a custom Profile curve is not ported yet".to_owned());
    }
    let Some(sock) = sockets::input(node, "Segments") else {
        return Ok(());
    };
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        return Err("a linked Segments input is not ported yet".to_owned());
    }
    let segments = sock
        .default_value
        .as_ref()
        .map_or(1, bevy_blender_nodes_ir::SocketValue::as_i32);
    let probe = MeshBevelParams {
        affect: BevelAffect::Edges,
        segments,
        shape: 0.5,
        profile: Vec::new(),
        outputs: BevelOutputNames::default(),
    };
    mesh_bevel_unsupported(&probe).map_or(Ok(()), |m| Err(m.to_owned()))
}

/// Lowers the node to its primary geometry register.
pub(super) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let affect = match parse_affect(node, scope) {
        Ok(a) => a,
        Err(m) => return reject(&m, node, scope, ctx),
    };
    if let Err(m) = check_supported(node, scope) {
        return reject(&m, node, scope, ctx);
    }
    let d = depth + 1;
    let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, d);
    let mesh = super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, d);
    let names = match affect {
        BevelAffect::Vertices => ["Offset", "", "", ""],
        BevelAffect::Edges => [
            "Start Left Offset",
            "Start Right Offset",
            "End Left Offset",
            "End Right Offset",
        ],
    };
    let offsets = names.map(|n| socket_or(node, n, GeoInstr::ConstFloat(0.1), scope, ctx, d));
    let miter = socket_or(node, "Miter", GeoInstr::ConstBool(false), scope, ctx, d);
    let spread = socket_or(node, "Spread", GeoInstr::ConstFloat(0.1), scope, ctx, d);
    let segments = socket_or(node, "Segments", GeoInstr::ConstInt(1), scope, ctx, d);
    let shape = socket_or(node, "Shape", GeoInstr::ConstFloat(0.5), scope, ctx, d);
    let reg = GeoReg(ctx.prog.instructions.len() as u32);
    let attr = |socket: &str| {
        output_used(scope, node, socket, out_name)
            .then(|| output_attr_name(socket, reg))
            .flatten()
    };
    let instr = MeshBevelInstr {
        mesh,
        affect,
        selection,
        offsets,
        miter,
        spread,
        segments,
        shape,
        vertex_face: attr("Vertex Face"),
        edge_face: attr("Edge Face"),
        outer_edge: attr("Outer Edge"),
        mid_edge: attr("Mid Edge"),
    };
    Some(
        ctx.prog
            .push(GeoInstr::MeshOp(super::mesh_ops::MeshOpInstr::MeshBevel(
                instr,
            ))),
    )
}

fn params(op: &MeshBevelInstr, segments: i32, shape: f32) -> MeshBevelParams {
    MeshBevelParams {
        affect: op.affect,
        segments,
        shape,
        profile: Vec::new(),
        outputs: op.output_names(),
    }
}

/// Interpreter evaluation.
pub(crate) fn eval(state: &mut InterpState<'_>, op: &MeshBevelInstr) -> GeoData {
    let base = eval_geo_reg(state, op.mesh);
    for r in op
        .selection
        .into_iter()
        .chain(op.offsets)
        .chain([op.miter, op.spread])
    {
        prewarm_geo_deps(state, r);
    }
    let segments = eval_scalar(state, op.segments).as_i32();
    let shape = eval_scalar(state, op.shape).as_f32();
    let state = &*state;
    let dom = op.element_domain();
    let selection = |g: &GeoData, i: usize| {
        op.selection
            .is_none_or(|r| eval_field(state, r, EvalContext::on(g, dom, i)).as_bool())
    };
    let float = |r: GeoReg, dom: AttrDomainIr| {
        move |g: &GeoData, i: usize| eval_field(state, r, EvalContext::on(g, dom, i)).as_f32()
    };
    let [o0, o1, o2, o3] = op.offsets.map(|r| float(r, dom));
    let miter = |g: &GeoData, i: usize| {
        eval_field(state, op.miter, EvalContext::on(g, AttrDomainIr::Corner, i)).as_bool()
    };
    let spread = float(op.spread, AttrDomainIr::Corner);
    let fields = MeshBevelFields {
        selection: &selection,
        offsets: [&o0, &o1, &o2, &o3],
        miter: &miter,
        spread: &spread,
    };
    mesh_bevel((*base).clone(), &params(op, segments, shape), &fields)
}

fn opt_name_tokens(name: Option<&String>) -> String {
    name.map_or_else(|| "None".to_owned(), |n| format!("Some({n:?}.to_string())"))
}

/// Rust SSA expression producing the output `Arc<GeoData>`.
pub(crate) fn emit(kinds: &[RustValKind], op: &MeshBevelInstr) -> String {
    let path = "bevy_blender_nodes::core::domain::mesh_bevel";
    let dom = domain_tokens(op.element_domain());
    let corner = domain_tokens(AttrDomainIr::Corner);
    let field = |r: GeoReg, kind: RustValKind, dom: &str| {
        format!(
            "|g: &GeoData, i: usize| {}",
            call_field_as(r, kinds, kind, "g", dom, "i")
        )
    };
    let selection = op.selection.map_or_else(
        || "|_g: &GeoData, _i: usize| true".to_owned(),
        |r| field(r, RustValKind::Bool, dom),
    );
    let offsets = op.offsets.map(|r| field(r, RustValKind::Float, dom));
    let outputs = format!(
        "{path}::BevelOutputNames {{ vertex_face: {}, edge_face: {}, outer_edge: {}, mid_edge: {} }}",
        opt_name_tokens(op.vertex_face.as_ref()),
        opt_name_tokens(op.edge_face.as_ref()),
        opt_name_tokens(op.outer_edge.as_ref()),
        opt_name_tokens(op.mid_edge.as_ref()),
    );
    format!(
        "{{ let sel = {selection}; let o0 = {}; let o1 = {}; let o2 = {}; let o3 = {}; \
         let miter = {}; let spread = {}; \
         Arc::new({path}::mesh_bevel((*reg_{}).clone(), &{path}::MeshBevelParams {{ \
         affect: {path}::BevelAffect::{:?}, segments: {}, shape: {}, profile: Vec::new(), \
         outputs: {outputs} }}, &{path}::MeshBevelFields {{ selection: &sel, \
         offsets: [&o0, &o1, &o2, &o3], miter: &miter, spread: &spread }})) }}",
        offsets[0],
        offsets[1],
        offsets[2],
        offsets[3],
        field(op.miter, RustValKind::Bool, corner),
        field(op.spread, RustValKind::Float, corner),
        op.mesh.0,
        op.affect,
        call_scalar_as(op.segments, kinds, RustValKind::Int),
        call_scalar_as(op.shape, kinds, RustValKind::Float),
    )
}
