//! Lowering, CPU evaluation, and Rust SSA codegen for Blender 5.2 mesh primitives,
//! mesh topology queries, and mesh operations.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket,
    eval_geo_socket_in, eval_geo_socket_optional, has_incoming_link, node_prop_str,
    unsupported_operation,
};
use crate::{
    codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as, domain_tokens},
    interpreter::{
        EvalContext, FieldVal, InterpState, eval_field, eval_geo_reg, eval_scalar, prewarm_geo_deps,
    },
    sockets,
};
use bevy_blender_nodes_core::{
    CircleFillType,
    domain::{
        GeoData,
        mesh_ops::{
            ConeAttrNames, ExtrudeAttrNames, ExtrudeMode, MeshToCurveMode, SubdivBoundarySmooth,
            SubdivUvSmooth, TriangulateNgonMode, TriangulateQuadMode, dual_mesh, extrude_mesh,
            mesh_circle_exact, mesh_cone_with_attrs, mesh_cube_with_attrs, mesh_grid_with_attrs,
            mesh_ico_sphere_with_attrs, mesh_to_curve, mesh_uv_sphere_with_attrs, split_edges,
            subdivide_mesh, subdivision_surface, triangulate_mesh,
        },
        mesh_topology::domain_normal,
    },
};
use bevy_blender_nodes_ir::AttrDomainIr;
use serde::{Deserialize, Serialize};

/// Mesh primitive and mesh editing instructions lowered outside the monolithic `GeoInstr` enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshOpInstr {
    /// Blender `GeometryNodeMeshCube` with Blender 5.2.0 layout and optional `UV Map`.
    MeshCube {
        /// Box dimensions `(Size)`.
        size: GeoReg,
        /// Vertex count along X (`Vertices X`).
        vx: GeoReg,
        /// Vertex count along Y (`Vertices Y`).
        vy: GeoReg,
        /// Vertex count along Z (`Vertices Z`).
        vz: GeoReg,
        /// Optional internal `CORNER` UV attribute name.
        uv_attr: Option<String>,
    },
    /// Blender `GeometryNodeMeshGrid` with optional `UV Map`.
    MeshGrid {
        /// Width along X (`Size X`).
        size_x: GeoReg,
        /// Depth along Y (`Size Y`).
        size_y: GeoReg,
        /// Vertex count along X (`Vertices X`).
        vx: GeoReg,
        /// Vertex count along Y (`Vertices Y`).
        vy: GeoReg,
        /// Optional internal `CORNER` UV attribute name.
        uv_attr: Option<String>,
    },
    /// Blender `GeometryNodeMeshCylinder` with `Fill Segments`, `fill_type`, and optional attrs.
    MeshCylinder {
        /// Radial vertex count (`Vertices`).
        vertices: GeoReg,
        /// Vertical segment count (`Side Segments`).
        side_segments: GeoReg,
        /// Concentric cap ring count (`Fill Segments`).
        fill_segments: GeoReg,
        /// Cylinder radius (`Radius`).
        radius: GeoReg,
        /// Cylinder height (`Depth`).
        depth: GeoReg,
        /// Cap fill mode (`NONE`, `NGON`, `TRIANGLE_FAN`).
        fill_type: CircleFillType,
        /// Optional internal `UV Map` attribute name.
        uv_attr: Option<String>,
        /// Optional internal `Top` selection attribute name.
        top_attr: Option<String>,
        /// Optional internal `Side` selection attribute name.
        side_attr: Option<String>,
        /// Optional internal `Bottom` selection attribute name.
        bottom_attr: Option<String>,
    },
    /// Blender `GeometryNodeMeshCone` with `Fill Segments`, `fill_type`, and optional attrs.
    MeshCone {
        /// Radial vertex count (`Vertices`).
        vertices: GeoReg,
        /// Vertical segment count (`Side Segments`).
        side_segments: GeoReg,
        /// Concentric cap ring count (`Fill Segments`).
        fill_segments: GeoReg,
        /// Top radius (`Radius Top`).
        radius_top: GeoReg,
        /// Bottom radius (`Radius Bottom`).
        radius_bottom: GeoReg,
        /// Cone height (`Depth`).
        depth: GeoReg,
        /// Cap fill mode (`NONE`, `NGON`, `TRIANGLE_FAN`).
        fill_type: CircleFillType,
        /// Optional internal `UV Map` attribute name.
        uv_attr: Option<String>,
        /// Optional internal `Top` selection attribute name.
        top_attr: Option<String>,
        /// Optional internal `Side` selection attribute name.
        side_attr: Option<String>,
        /// Optional internal `Bottom` selection attribute name.
        bottom_attr: Option<String>,
    },
    /// Blender `GeometryNodeMeshUVSphere` with Blender 5.2.0 layout and optional `UV Map`.
    MeshUvSphere {
        /// Longitude segment count (`Segments`).
        segments: GeoReg,
        /// Latitude ring count (`Rings`).
        rings: GeoReg,
        /// Sphere radius (`Radius`).
        radius: GeoReg,
        /// Optional internal `UV Map` attribute name.
        uv_attr: Option<String>,
    },
    /// Blender `GeometryNodeMeshIcoSphere` with Blender 5.2.0 layout and optional `UV Map`.
    MeshIcoSphere {
        /// Sphere radius (`Radius`).
        radius: GeoReg,
        /// Subdivision iterations (`Subdivisions`).
        subdivisions: GeoReg,
        /// Optional internal `UV Map` attribute name.
        uv_attr: Option<String>,
    },
    /// Blender `GeometryNodeMeshCircle` with Blender 5.2.0 `TRIANGLE_FAN` spoke/face order.
    MeshCircle {
        /// Radial vertex count (`Vertices`).
        vertices: GeoReg,
        /// Circle radius (`Radius`).
        radius: GeoReg,
        /// Fill mode (`NONE`, `NGON`, `TRIANGLE_FAN`).
        fill_type: CircleFillType,
    },
    /// Blender `GeometryNodeSplitEdges`.
    SplitEdges {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Optional `EDGE` domain boolean selection field.
        selection: Option<GeoReg>,
    },
    /// Blender `GeometryNodeDualMesh`.
    DualMesh {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Scalar `Keep Boundaries` boolean register.
        keep_boundaries: GeoReg,
    },
    /// Blender `GeometryNodeExtrudeMesh` (`VERTICES`, `EDGES`, `FACES`).
    ExtrudeMesh {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Extrusion domain mode.
        mode: ExtrudeMode,
        /// `Individual` boolean scalar register (used when `mode == Faces`).
        individual: GeoReg,
        /// Optional element selection field on extrusion domain.
        selection: Option<GeoReg>,
        /// Optional displacement vector field (defaults to element normal when `None`).
        offset: Option<GeoReg>,
        /// Offset scalar/field multiplier.
        offset_scale: GeoReg,
        /// Optional internal `Top` boolean attribute name.
        top_attr: Option<String>,
        /// Optional internal `Side` boolean attribute name.
        side_attr: Option<String>,
    },
    /// Blender `GeometryNodeTriangulate`.
    Triangulate {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Optional `FACE` domain boolean selection field.
        selection: Option<GeoReg>,
        /// Quad split mode.
        quad_mode: TriangulateQuadMode,
        /// N-gon split mode.
        ngon_mode: TriangulateNgonMode,
    },
    /// Blender `GeometryNodeSubdivideMesh`.
    SubdivideMesh {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Subdivision level integer scalar.
        level: GeoReg,
    },
    /// Blender `GeometryNodeSubdivisionSurface`.
    SubdivisionSurface {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Subdivision level integer scalar.
        level: GeoReg,
        /// Optional `EDGE` domain crease weight `[0, 1]`.
        edge_crease: Option<GeoReg>,
        /// Optional `POINT` domain crease weight `[0, 1]`.
        vert_crease: Option<GeoReg>,
        /// Whether to apply final Catmull-Clark limit surface positions.
        limit_surface: GeoReg,
        /// UV boundary smoothing mode.
        uv_smooth: SubdivUvSmooth,
        /// Open mesh boundary smoothing mode.
        boundary_smooth: SubdivBoundarySmooth,
    },
    /// Blender `GeometryNodeMeshToCurve`.
    MeshToCurve {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Element conversion mode (`EDGES` or `FACES`).
        mode: MeshToCurveMode,
        /// Optional element selection field on `Edge` or `Face`.
        selection: Option<GeoReg>,
    },
}

/// Mesh topology query and path field instructions lowered outside the monolithic `GeoInstr` enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshTopoInstr {
    /// Placeholder variant until Tier 2 topology query nodes are wired in Phase 4.
    Placeholder,
}

impl MeshOpInstr {
    /// Returns `true` because every `MeshOpInstr` yields geometry.
    #[must_use]
    pub const fn produces_geometry(&self) -> bool {
        let _ = self;
        true
    }

    /// Returns `true` for standalone primitive generators that require no upstream geometry.
    #[must_use]
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(
            self,
            Self::MeshCube { .. }
                | Self::MeshGrid { .. }
                | Self::MeshCylinder { .. }
                | Self::MeshCone { .. }
                | Self::MeshUvSphere { .. }
                | Self::MeshIcoSphere { .. }
                | Self::MeshCircle { .. }
        )
    }

    /// Returns `true` if this operation guarantees only triangles or quads in its output.
    #[must_use]
    pub const fn is_tri_quad_only(&self) -> bool {
        matches!(
            self,
            Self::MeshCube { .. }
                | Self::MeshGrid { .. }
                | Self::MeshUvSphere { .. }
                | Self::MeshIcoSphere { .. }
                | Self::Triangulate { .. }
                | Self::SubdivideMesh { .. }
                | Self::SubdivisionSurface { .. }
        )
    }

    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::MeshCube { size, vx, vy, vz, .. } => vec![*size, *vx, *vy, *vz],
            Self::MeshGrid {
                size_x,
                size_y,
                vx,
                vy,
                ..
            } => vec![*size_x, *size_y, *vx, *vy],
            Self::MeshCylinder {
                vertices,
                side_segments,
                fill_segments,
                radius,
                depth,
                ..
            } => vec![*vertices, *side_segments, *fill_segments, *radius, *depth],
            Self::MeshCone {
                vertices,
                side_segments,
                fill_segments,
                radius_top,
                radius_bottom,
                depth,
                ..
            } => vec![
                *vertices,
                *side_segments,
                *fill_segments,
                *radius_top,
                *radius_bottom,
                *depth,
            ],
            Self::MeshUvSphere {
                segments,
                rings,
                radius,
                ..
            } => vec![*segments, *rings, *radius],
            Self::MeshIcoSphere {
                radius,
                subdivisions,
                ..
            } => vec![*radius, *subdivisions],
            Self::MeshCircle {
                vertices, radius, ..
            } => vec![*vertices, *radius],
            Self::SplitEdges { mesh, selection }
            | Self::Triangulate {
                mesh, selection, ..
            }
            | Self::MeshToCurve {
                mesh, selection, ..
            } => {
                let mut v = vec![*mesh];
                v.extend(*selection);
                v
            }
            Self::DualMesh {
                mesh,
                keep_boundaries,
            } => vec![*mesh, *keep_boundaries],
            Self::SubdivideMesh { mesh, level } => vec![*mesh, *level],
            Self::SubdivisionSurface {
                mesh,
                level,
                edge_crease,
                vert_crease,
                limit_surface,
                ..
            } => {
                let mut v = vec![*mesh, *level, *limit_surface];
                v.extend(*edge_crease);
                v.extend(*vert_crease);
                v
            }
            Self::ExtrudeMesh {
                mesh,
                individual,
                selection,
                offset,
                offset_scale,
                ..
            } => {
                let mut v = vec![*mesh, *individual, *offset_scale];
                v.extend(*selection);
                v.extend(*offset);
                v
            }
        }
    }
}

impl MeshTopoInstr {
    /// Returns the Rust SSA scalar/vector value kind produced by this field query.
    #[must_use]
    pub(crate) const fn val_kind(&self) -> RustValKind {
        match self {
            Self::Placeholder => RustValKind::Int,
        }
    }

    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::Placeholder => Vec::new(),
        }
    }
}

fn outgoing_link_exists(scope: &TreeScope<'_>, node: &GraphNodeIr, sock_name: &str) -> bool {
    scope.tree.links.iter().any(|link| {
        link.from_node == node.name
            && (link.from_socket == sock_name || link.from_socket_name == sock_name)
    })
}

fn opt_attr_name(
    scope: &TreeScope<'_>,
    node: &GraphNodeIr,
    sock_name: &str,
    tag: &str,
    uid: usize,
    out_name: &str,
) -> Option<String> {
    (outgoing_link_exists(scope, node, sock_name) || out_name == sock_name)
        .then(|| format!("\0{tag}_{uid}"))
}

fn sock_int(
    node: &GraphNodeIr,
    name: &str,
    default: i32,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = sockets::input(node, name) {
        eval_geo_socket(node, sock, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstInt(default))
    }
}

fn sock_float(
    node: &GraphNodeIr,
    name: &str,
    default: f32,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = sockets::input(node, name) {
        eval_geo_socket(node, sock, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(default))
    }
}

fn sock_vec3(
    node: &GraphNodeIr,
    name: &str,
    default: [f32; 3],
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = sockets::input(node, name) {
        eval_geo_socket(node, sock, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstVec3(default))
    }
}

fn sock_bool(
    node: &GraphNodeIr,
    name: &str,
    default: bool,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = sockets::input(node, name) {
        eval_geo_socket(node, sock, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstBool(default))
    }
}

fn resolve_menu_str<'a>(
    node: &'a GraphNodeIr,
    sock_name: &str,
    prop_key: &str,
    default: &'a str,
    scope: &TreeScope<'_>,
) -> Result<&'a str, String> {
    if let Some(sock) = sockets::input(node, sock_name) {
        if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
            return Err(format!("linked `{sock_name}` menu input is unsupported"));
        }
        if let Some(s) = sock.default_value.as_ref().and_then(|v| v.as_str()) {
            return Ok(s);
        }
    }
    Ok(node_prop_str(node, prop_key, default))
}

fn parse_quad_mode(s: &str) -> Option<TriangulateQuadMode> {
    match s.trim().to_ascii_uppercase().replace([' ', '-'], "_").as_str() {
        "BEAUTY" => Some(TriangulateQuadMode::Beauty),
        "FIXED" => Some(TriangulateQuadMode::Fixed),
        "FIXED_ALTERNATE" => Some(TriangulateQuadMode::FixedAlternate),
        "SHORTEST_DIAGONAL" | "SHORTEST" => Some(TriangulateQuadMode::ShortestDiagonal),
        "LONGEST_DIAGONAL" | "LONGEST" => Some(TriangulateQuadMode::LongestDiagonal),
        _ => None,
    }
}

fn parse_ngon_mode(s: &str) -> Option<TriangulateNgonMode> {
    match s.trim().to_ascii_uppercase().replace([' ', '-'], "_").as_str() {
        "BEAUTY" => Some(TriangulateNgonMode::Beauty),
        "CLIP" => Some(TriangulateNgonMode::Clip),
        _ => None,
    }
}

fn parse_uv_smooth(s: &str) -> Option<SubdivUvSmooth> {
    match s
        .trim()
        .to_ascii_uppercase()
        .replace([',', ' ', '-'], "_")
        .replace("__", "_")
        .as_str()
    {
        "NONE" => Some(SubdivUvSmooth::None),
        "PRESERVE_CORNERS" | "KEEP_CORNERS" => Some(SubdivUvSmooth::KeepCorners),
        "PRESERVE_CORNERS_AND_JUNCTIONS" | "KEEP_CORNERS_JUNCTIONS" => {
            Some(SubdivUvSmooth::KeepCornersAndJunctions)
        }
        "PRESERVE_CORNERS_JUNCTIONS_AND_CONCAVE" | "KEEP_CORNERS_JUNCTIONS_CONCAVE" => {
            Some(SubdivUvSmooth::KeepCornersJunctionsAndConcave)
        }
        "PRESERVE_BOUNDARIES" | "KEEP_BOUNDARIES" => Some(SubdivUvSmooth::KeepBoundaries),
        "ALL" => Some(SubdivUvSmooth::All),
        _ => None,
    }
}

fn parse_boundary_smooth(s: &str) -> Option<SubdivBoundarySmooth> {
    match s.trim().to_ascii_uppercase().replace([' ', '-'], "_").as_str() {
        "PRESERVE_CORNERS" | "KEEP_CORNERS" => Some(SubdivBoundarySmooth::KeepCorners),
        "ALL" => Some(SubdivBoundarySmooth::All),
        _ => None,
    }
}

fn eval_float_if_nonzero(
    node: &GraphNodeIr,
    sock_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = sockets::input(node, sock_name)?;
    let nonzero_def = sock
        .default_value
        .as_ref()
        .is_some_and(|v| v.as_f32().abs() > 1e-7);
    if nonzero_def || has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        Some(eval_geo_socket(node, sock, scope, ctx, depth))
    } else {
        None
    }
}

fn finish_prim_output(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    primary_reg: GeoReg,
) -> GeoReg {
    scope
        .node_primary_geo
        .insert(node.name.clone(), primary_reg);
    match out_name {
        "UV Map" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0uv_{}", primary_reg.0),
            domain: None,
            ty: AttrStorageType::Vec3,
        }),
        "Top" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0top_{}", primary_reg.0),
            domain: None,
            ty: AttrStorageType::Bool,
        }),
        "Side" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0side_{}", primary_reg.0),
            domain: None,
            ty: AttrStorageType::Bool,
        }),
        "Bottom" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0bottom_{}", primary_reg.0),
            domain: None,
            ty: AttrStorageType::Bool,
        }),
        _ => primary_reg,
    }
}

/// Lowers Track-2 mesh primitives, mesh topology queries, and mesh operations.
///
/// Returns `None` if `node.bl_idname` is not handled here so callers fall through to other lowerers.
#[allow(clippy::too_many_lines)]
pub(super) fn lower(
    node: &GraphNodeIr,
    _out_ident: &str,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let handled = matches!(
        node.bl_idname.as_str(),
        "GeometryNodeMeshCube"
            | "GeometryNodeMeshGrid"
            | "GeometryNodeMeshCylinder"
            | "GeometryNodeMeshCone"
            | "GeometryNodeMeshUVSphere"
            | "GeometryNodeMeshIcoSphere"
            | "GeometryNodeMeshCircle"
            | "GeometryNodeSplitEdges"
            | "GeometryNodeDualMesh"
            | "GeometryNodeExtrudeMesh"
            | "GeometryNodeTriangulate"
            | "GeometryNodeSubdivideMesh"
            | "GeometryNodeSubdivisionSurface"
            | "GeometryNodeMeshToCurve"
    );
    if !handled {
        return None;
    }

    if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        return Some(finish_prim_output(node, out_name, scope, ctx, existing));
    }

    let primary_reg = match node.bl_idname.as_str() {
        "GeometryNodeMeshCube" => {
            let size = sock_vec3(node, "Size", [1.0, 1.0, 1.0], scope, ctx, depth + 1);
            let vx = sock_int(node, "Vertices X", 2, scope, ctx, depth + 1);
            let vy = sock_int(node, "Vertices Y", 2, scope, ctx, depth + 1);
            let vz = sock_int(node, "Vertices Z", 2, scope, ctx, depth + 1);
            let uid = ctx.prog.instructions.len();
            let uv_attr = opt_attr_name(scope, node, "UV Map", "uv", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshCube {
                size,
                vx,
                vy,
                vz,
                uv_attr,
            }))
        }
        "GeometryNodeMeshGrid" => {
            let size_x = sock_float(node, "Size X", 1.0, scope, ctx, depth + 1);
            let size_y = sock_float(node, "Size Y", 1.0, scope, ctx, depth + 1);
            let vx = sock_int(node, "Vertices X", 3, scope, ctx, depth + 1);
            let vy = sock_int(node, "Vertices Y", 3, scope, ctx, depth + 1);
            let uid = ctx.prog.instructions.len();
            let uv_attr = opt_attr_name(scope, node, "UV Map", "uv", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshGrid {
                size_x,
                size_y,
                vx,
                vy,
                uv_attr,
            }))
        }
        "GeometryNodeMeshCylinder" => {
            let vertices = sock_int(node, "Vertices", 32, scope, ctx, depth + 1);
            let side_segments = sock_int(node, "Side Segments", 1, scope, ctx, depth + 1);
            let fill_segments = sock_int(node, "Fill Segments", 1, scope, ctx, depth + 1);
            let radius = sock_float(node, "Radius", 1.0, scope, ctx, depth + 1);
            let depth = sock_float(node, "Depth", 2.0, scope, ctx, depth + 1);
            let fill_type =
                CircleFillType::from_blender_str(node_prop_str(node, "fill_type", "NGON"));
            let uid = ctx.prog.instructions.len();
            let uv_attr = opt_attr_name(scope, node, "UV Map", "uv", uid, out_name);
            let top_attr = opt_attr_name(scope, node, "Top", "top", uid, out_name);
            let side_attr = opt_attr_name(scope, node, "Side", "side", uid, out_name);
            let bottom_attr = opt_attr_name(scope, node, "Bottom", "bottom", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshCylinder {
                vertices,
                side_segments,
                fill_segments,
                radius,
                depth,
                fill_type,
                uv_attr,
                top_attr,
                side_attr,
                bottom_attr,
            }))
        }
        "GeometryNodeMeshCone" => {
            let vertices = sock_int(node, "Vertices", 32, scope, ctx, depth + 1);
            let side_segments = sock_int(node, "Side Segments", 1, scope, ctx, depth + 1);
            let fill_segments = sock_int(node, "Fill Segments", 1, scope, ctx, depth + 1);
            let radius_top = sock_float(node, "Radius Top", 0.0, scope, ctx, depth + 1);
            let radius_bottom = sock_float(node, "Radius Bottom", 1.0, scope, ctx, depth + 1);
            let depth = sock_float(node, "Depth", 2.0, scope, ctx, depth + 1);
            let fill_type =
                CircleFillType::from_blender_str(node_prop_str(node, "fill_type", "NGON"));
            let uid = ctx.prog.instructions.len();
            let uv_attr = opt_attr_name(scope, node, "UV Map", "uv", uid, out_name);
            let top_attr = opt_attr_name(scope, node, "Top", "top", uid, out_name);
            let side_attr = opt_attr_name(scope, node, "Side", "side", uid, out_name);
            let bottom_attr = opt_attr_name(scope, node, "Bottom", "bottom", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshCone {
                vertices,
                side_segments,
                fill_segments,
                radius_top,
                radius_bottom,
                depth,
                fill_type,
                uv_attr,
                top_attr,
                side_attr,
                bottom_attr,
            }))
        }
        "GeometryNodeMeshUVSphere" => {
            let segments = sock_int(node, "Segments", 32, scope, ctx, depth + 1);
            let rings = sock_int(node, "Rings", 16, scope, ctx, depth + 1);
            let radius = sock_float(node, "Radius", 1.0, scope, ctx, depth + 1);
            let uid = ctx.prog.instructions.len();
            let uv_attr = opt_attr_name(scope, node, "UV Map", "uv", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshUvSphere {
                segments,
                rings,
                radius,
                uv_attr,
            }))
        }
        "GeometryNodeMeshIcoSphere" => {
            let radius = sock_float(node, "Radius", 1.0, scope, ctx, depth + 1);
            let subdivisions = sock_int(node, "Subdivisions", 1, scope, ctx, depth + 1);
            let uid = ctx.prog.instructions.len();
            let uv_attr = opt_attr_name(scope, node, "UV Map", "uv", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshIcoSphere {
                radius,
                subdivisions,
                uv_attr,
            }))
        }
        "GeometryNodeMeshCircle" => {
            let vertices = sock_int(node, "Vertices", 32, scope, ctx, depth + 1);
            let radius = sock_float(node, "Radius", 1.0, scope, ctx, depth + 1);
            let fill_type =
                CircleFillType::from_blender_str(node_prop_str(node, "fill_type", "NONE"));
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshCircle {
                vertices,
                radius,
                fill_type,
            }))
        }
        "GeometryNodeSplitEdges" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            ctx.prog
                .push(GeoInstr::MeshOp(MeshOpInstr::SplitEdges { mesh, selection }))
        }
        "GeometryNodeDualMesh" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let keep_boundaries = sock_bool(node, "Keep Boundaries", false, scope, ctx, depth + 1);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::DualMesh {
                mesh,
                keep_boundaries,
            }))
        }
        "GeometryNodeExtrudeMesh" => {
            let mode = match node_prop_str(node, "mode", "FACES") {
                "VERTICES" => ExtrudeMode::Vertices,
                "EDGES" => ExtrudeMode::Edges,
                "FACES" => ExtrudeMode::Faces,
                other => return unsupported_operation(other, node, scope, ctx),
            };
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let offset = eval_geo_socket_optional(node, "Offset", scope, ctx, depth + 1);
            let offset_scale = sock_float(node, "Offset Scale", 1.0, scope, ctx, depth + 1);
            let individual = sock_bool(node, "Individual", true, scope, ctx, depth + 1);
            let uid = ctx.prog.instructions.len();
            let top_attr = opt_attr_name(scope, node, "Top", "top", uid, out_name);
            let side_attr = opt_attr_name(scope, node, "Side", "side", uid, out_name);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::ExtrudeMesh {
                mesh,
                mode,
                individual,
                selection,
                offset,
                offset_scale,
                top_attr,
                side_attr,
            }))
        }
        "GeometryNodeTriangulate" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let quad_str = match resolve_menu_str(
                node,
                "Quad Method",
                "quad_method",
                "Shortest Diagonal",
                scope,
            ) {
                Ok(s) => s,
                Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
            };
            let Some(quad_mode) = parse_quad_mode(quad_str) else {
                return unsupported_operation(quad_str, node, scope, ctx);
            };
            let ngon_str = match resolve_menu_str(
                node,
                "N-gon Method",
                "ngon_method",
                "Beauty",
                scope,
            ) {
                Ok(s) => s,
                Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
            };
            let Some(ngon_mode) = parse_ngon_mode(ngon_str) else {
                return unsupported_operation(ngon_str, node, scope, ctx);
            };
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::Triangulate {
                mesh,
                selection,
                quad_mode,
                ngon_mode,
            }))
        }
        "GeometryNodeSubdivideMesh" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let level = sock_int(node, "Level", 1, scope, ctx, depth + 1);
            ctx.prog
                .push(GeoInstr::MeshOp(MeshOpInstr::SubdivideMesh { mesh, level }))
        }
        "GeometryNodeSubdivisionSurface" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let level = sock_int(node, "Level", 1, scope, ctx, depth + 1);
            let edge_crease = eval_float_if_nonzero(node, "Edge Crease", scope, ctx, depth + 1);
            let vert_crease = eval_float_if_nonzero(node, "Vertex Crease", scope, ctx, depth + 1);
            let limit_surface = sock_bool(node, "Limit Surface", true, scope, ctx, depth + 1);
            let uv_str = match resolve_menu_str(
                node,
                "UV Smooth",
                "uv_smooth",
                "PRESERVE_BOUNDARIES",
                scope,
            ) {
                Ok(s) => s,
                Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
            };
            let Some(uv_smooth) = parse_uv_smooth(uv_str) else {
                return unsupported_operation(uv_str, node, scope, ctx);
            };
            let bnd_str = match resolve_menu_str(
                node,
                "Boundary Smooth",
                "boundary_smooth",
                "ALL",
                scope,
            ) {
                Ok(s) => s,
                Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
            };
            let Some(boundary_smooth) = parse_boundary_smooth(bnd_str) else {
                return unsupported_operation(bnd_str, node, scope, ctx);
            };
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::SubdivisionSurface {
                mesh,
                level,
                edge_crease,
                vert_crease,
                limit_surface,
                uv_smooth,
                boundary_smooth,
            }))
        }
        "GeometryNodeMeshToCurve" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let mode = match resolve_menu_str(node, "Mode", "mode", "EDGES", scope) {
                Ok(s) => match s.trim().to_ascii_uppercase().as_str() {
                    "EDGES" => MeshToCurveMode::Edges,
                    "FACES" => MeshToCurveMode::Faces,
                    other => return unsupported_operation(other, node, scope, ctx),
                },
                Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
            };
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::MeshToCurve {
                mesh,
                mode,
                selection,
            }))
        }
        _ => return None,
    };

    Some(finish_prim_output(node, out_name, scope, ctx, primary_reg))
}

fn cone_attrs(
    uv: Option<&str>,
    top: Option<&str>,
    side: Option<&str>,
    bottom: Option<&str>,
) -> ConeAttrNames {
    ConeAttrNames {
        uv_map: uv.map(str::to_owned),
        top: top.map(str::to_owned),
        side: side.map(str::to_owned),
        bottom: bottom.map(str::to_owned),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_cone_or_cyl(
    state: &mut InterpState<'_>,
    vertices: GeoReg,
    side_segments: GeoReg,
    fill_segments: GeoReg,
    rt: f32,
    rb: f32,
    depth: GeoReg,
    fill_type: CircleFillType,
    base_at_origin: bool,
    attrs: &ConeAttrNames,
) -> GeoData {
    let verts = eval_scalar(state, vertices).as_i32().max(0) as u32;
    let s_segs = eval_scalar(state, side_segments).as_i32().max(0) as u32;
    let f_segs = eval_scalar(state, fill_segments).as_i32().max(1) as u32;
    let d = eval_scalar(state, depth).as_f32();
    mesh_cone_with_attrs(
        verts,
        s_segs,
        f_segs,
        rt,
        rb,
        d,
        fill_type,
        base_at_origin,
        attrs,
    )
}

/// Evaluates a [`MeshOpInstr`] inside the CPU interpreter.
#[allow(clippy::too_many_lines)]
pub(crate) fn eval_mesh_op(state: &mut InterpState<'_>, op: &MeshOpInstr) -> GeoData {
    match op {
        MeshOpInstr::MeshCube {
            size,
            vx,
            vy,
            vz,
            uv_attr,
        } => {
            let s = eval_scalar(state, *size).as_vec3();
            let vx = eval_scalar(state, *vx).as_i32().max(0) as u32;
            let vy = eval_scalar(state, *vy).as_i32().max(0) as u32;
            let vz = eval_scalar(state, *vz).as_i32().max(0) as u32;
            mesh_cube_with_attrs(s, vx, vy, vz, uv_attr.as_deref())
        }
        MeshOpInstr::MeshGrid {
            size_x,
            size_y,
            vx,
            vy,
            uv_attr,
        } => {
            let sx = eval_scalar(state, *size_x).as_f32();
            let sy = eval_scalar(state, *size_y).as_f32();
            let vx = eval_scalar(state, *vx).as_i32().max(0) as u32;
            let vy = eval_scalar(state, *vy).as_i32().max(0) as u32;
            mesh_grid_with_attrs(sx, sy, vx, vy, uv_attr.as_deref())
        }
        MeshOpInstr::MeshCylinder {
            vertices,
            side_segments,
            fill_segments,
            radius,
            depth,
            fill_type,
            uv_attr,
            top_attr,
            side_attr,
            bottom_attr,
        } => {
            let r = eval_scalar(state, *radius).as_f32();
            let attrs = cone_attrs(
                uv_attr.as_deref(),
                top_attr.as_deref(),
                side_attr.as_deref(),
                bottom_attr.as_deref(),
            );
            eval_cone_or_cyl(
                state,
                *vertices,
                *side_segments,
                *fill_segments,
                r,
                r,
                *depth,
                *fill_type,
                false,
                &attrs,
            )
        }
        MeshOpInstr::MeshCone {
            vertices,
            side_segments,
            fill_segments,
            radius_top,
            radius_bottom,
            depth,
            fill_type,
            uv_attr,
            top_attr,
            side_attr,
            bottom_attr,
        } => {
            let rt = eval_scalar(state, *radius_top).as_f32();
            let rb = eval_scalar(state, *radius_bottom).as_f32();
            let attrs = cone_attrs(
                uv_attr.as_deref(),
                top_attr.as_deref(),
                side_attr.as_deref(),
                bottom_attr.as_deref(),
            );
            eval_cone_or_cyl(
                state,
                *vertices,
                *side_segments,
                *fill_segments,
                rt,
                rb,
                *depth,
                *fill_type,
                true,
                &attrs,
            )
        }
        MeshOpInstr::MeshUvSphere {
            segments,
            rings,
            radius,
            uv_attr,
        } => {
            let segs = eval_scalar(state, *segments).as_i32().max(0) as u32;
            let rngs = eval_scalar(state, *rings).as_i32().max(0) as u32;
            let r = eval_scalar(state, *radius).as_f32();
            mesh_uv_sphere_with_attrs(segs, rngs, r, uv_attr.as_deref())
        }
        MeshOpInstr::MeshIcoSphere {
            radius,
            subdivisions,
            uv_attr,
        } => {
            let r = eval_scalar(state, *radius).as_f32();
            let sub = eval_scalar(state, *subdivisions).as_i32().clamp(0, 6) as u32;
            mesh_ico_sphere_with_attrs(r, sub, uv_attr.as_deref())
        }
        MeshOpInstr::MeshCircle {
            vertices,
            radius,
            fill_type,
        } => {
            let verts = eval_scalar(state, *vertices).as_i32().max(0) as u32;
            let r = eval_scalar(state, *radius).as_f32();
            mesh_circle_exact(verts, r, *fill_type)
        }
        MeshOpInstr::SplitEdges { mesh, selection } => {
            let base = eval_geo_reg(state, *mesh);
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            split_edges((*base).clone(), |g, ei| {
                selection.is_none_or(|r| {
                    eval_field(state, r, EvalContext::on(g, AttrDomainIr::Edge, ei)).as_bool()
                })
            })
        }
        MeshOpInstr::DualMesh {
            mesh,
            keep_boundaries,
        } => {
            let base = eval_geo_reg(state, *mesh);
            let keep = eval_scalar(state, *keep_boundaries).as_bool();
            dual_mesh((*base).clone(), keep)
        }
        MeshOpInstr::ExtrudeMesh {
            mesh,
            mode,
            individual,
            selection,
            offset,
            offset_scale,
            top_attr,
            side_attr,
        } => {
            let base = eval_geo_reg(state, *mesh);
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            if let Some(o) = offset {
                prewarm_geo_deps(state, *o);
            }
            prewarm_geo_deps(state, *offset_scale);
            let indiv = eval_scalar(state, *individual).as_bool();
            let dom = match mode {
                ExtrudeMode::Vertices => AttrDomainIr::Point,
                ExtrudeMode::Edges => AttrDomainIr::Edge,
                ExtrudeMode::Faces => AttrDomainIr::Face,
            };
            let attrs = ExtrudeAttrNames {
                top: top_attr.clone(),
                side: side_attr.clone(),
            };
            extrude_mesh(
                (*base).clone(),
                *mode,
                indiv,
                |g, idx| {
                    selection.is_none_or(|r| {
                        eval_field(state, r, EvalContext::on(g, dom, idx)).as_bool()
                    })
                },
                |g, idx| {
                    let base_off = offset.map_or_else(
                        || domain_normal(&g.points, dom, idx),
                        |r| eval_field(state, r, EvalContext::on(g, dom, idx)).as_vec3(),
                    );
                    let scale =
                        eval_field(state, *offset_scale, EvalContext::on(g, dom, idx)).as_f32();
                    base_off * scale
                },
                &attrs,
            )
        }
        MeshOpInstr::Triangulate {
            mesh,
            selection,
            quad_mode,
            ngon_mode,
        } => {
            let base = eval_geo_reg(state, *mesh);
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            triangulate_mesh((*base).clone(), *quad_mode, *ngon_mode, |g, f| {
                selection.is_none_or(|r| {
                    eval_field(state, r, EvalContext::on(g, AttrDomainIr::Face, f)).as_bool()
                })
            })
        }
        MeshOpInstr::SubdivideMesh { mesh, level } => {
            let base = eval_geo_reg(state, *mesh);
            let lv = eval_scalar(state, *level).as_i32();
            subdivide_mesh((*base).clone(), lv)
        }
        MeshOpInstr::SubdivisionSurface {
            mesh,
            level,
            edge_crease,
            vert_crease,
            limit_surface,
            uv_smooth,
            boundary_smooth,
        } => {
            let base = eval_geo_reg(state, *mesh);
            let lv = eval_scalar(state, *level).as_i32();
            let lim = eval_scalar(state, *limit_surface).as_bool();
            if let Some(ec) = edge_crease {
                prewarm_geo_deps(state, *ec);
            }
            if let Some(vc) = vert_crease {
                prewarm_geo_deps(state, *vc);
            }
            subdivision_surface(
                (*base).clone(),
                lv,
                lim,
                *uv_smooth,
                *boundary_smooth,
                |g, ei| {
                    edge_crease.map_or(0.0, |r| {
                        eval_field(state, r, EvalContext::on(g, AttrDomainIr::Edge, ei)).as_f32()
                    })
                },
                |g, vi| {
                    vert_crease.map_or(0.0, |r| {
                        eval_field(state, r, EvalContext::on(g, AttrDomainIr::Point, vi)).as_f32()
                    })
                },
            )
        }
        MeshOpInstr::MeshToCurve {
            mesh,
            mode,
            selection,
        } => {
            let base = eval_geo_reg(state, *mesh);
            if let Some(s) = selection {
                prewarm_geo_deps(state, *s);
            }
            let dom = match mode {
                MeshToCurveMode::Edges => AttrDomainIr::Edge,
                MeshToCurveMode::Faces => AttrDomainIr::Face,
            };
            mesh_to_curve((*base).clone(), *mode, |g, idx| {
                selection.is_none_or(|r| eval_field(state, r, EvalContext::on(g, dom, idx)).as_bool())
            })
        }
    }
}

/// Evaluates a [`MeshTopoInstr`] inside the CPU interpreter.
pub(crate) fn eval_mesh_topo(
    _state: &InterpState<'_>,
    op: &MeshTopoInstr,
    _ectx: EvalContext<'_>,
) -> FieldVal {
    match op {
        MeshTopoInstr::Placeholder => FieldVal::Int(0),
    }
}

fn opt_str_tokens(opt: Option<&str>) -> String {
    match opt {
        Some(s) => format!("Some({s:?})"),
        None => "None".to_string(),
    }
}

fn opt_owned_tokens(opt: Option<&str>) -> String {
    match opt {
        Some(s) => format!("Some({s:?}.to_string())"),
        None => "None".to_string(),
    }
}

fn cone_attrs_tokens(
    uv: Option<&str>,
    top: Option<&str>,
    side: Option<&str>,
    bottom: Option<&str>,
) -> String {
    format!(
        "bevy_blender_nodes::core::domain::mesh_ops::ConeAttrNames {{ uv_map: {}, top: {}, side: {}, bottom: {} }}",
        opt_owned_tokens(uv),
        opt_owned_tokens(top),
        opt_owned_tokens(side),
        opt_owned_tokens(bottom),
    )
}

fn fill_type_tokens(fill_type: CircleFillType) -> &'static str {
    match fill_type {
        CircleFillType::None => "CircleFillType::None",
        CircleFillType::Ngon => "CircleFillType::Ngon",
        CircleFillType::TriangleFan => "CircleFillType::TriangleFan",
    }
}

/// Emits a Rust SSA expression producing `Arc<GeoData>` for `op`.
#[allow(clippy::too_many_lines)]
pub(crate) fn emit_mesh_op_expr(kinds: &[RustValKind], op: &MeshOpInstr) -> String {
    let scalar = |r: GeoReg, k: RustValKind| call_scalar_as(r, kinds, k);
    match op {
        MeshOpInstr::MeshCube {
            size,
            vx,
            vy,
            vz,
            uv_attr,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_cube_with_attrs({}, ({}).max(0) as u32, ({}).max(0) as u32, ({}).max(0) as u32, {}))",
            scalar(*size, RustValKind::Vec3),
            scalar(*vx, RustValKind::Int),
            scalar(*vy, RustValKind::Int),
            scalar(*vz, RustValKind::Int),
            opt_str_tokens(uv_attr.as_deref()),
        ),
        MeshOpInstr::MeshGrid {
            size_x,
            size_y,
            vx,
            vy,
            uv_attr,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_grid_with_attrs({}, {}, ({}).max(0) as u32, ({}).max(0) as u32, {}))",
            scalar(*size_x, RustValKind::Float),
            scalar(*size_y, RustValKind::Float),
            scalar(*vx, RustValKind::Int),
            scalar(*vy, RustValKind::Int),
            opt_str_tokens(uv_attr.as_deref()),
        ),
        MeshOpInstr::MeshCylinder {
            vertices,
            side_segments,
            fill_segments,
            radius,
            depth,
            fill_type,
            uv_attr,
            top_attr,
            side_attr,
            bottom_attr,
        } => format!(
            "{{ let r = {}; Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_cone_with_attrs(({}).max(0) as u32, ({}).max(0) as u32, ({}).max(1) as u32, r, r, {}, {}, false, &{})) }}",
            scalar(*radius, RustValKind::Float),
            scalar(*vertices, RustValKind::Int),
            scalar(*side_segments, RustValKind::Int),
            scalar(*fill_segments, RustValKind::Int),
            scalar(*depth, RustValKind::Float),
            fill_type_tokens(*fill_type),
            cone_attrs_tokens(
                uv_attr.as_deref(),
                top_attr.as_deref(),
                side_attr.as_deref(),
                bottom_attr.as_deref(),
            ),
        ),
        MeshOpInstr::MeshCone {
            vertices,
            side_segments,
            fill_segments,
            radius_top,
            radius_bottom,
            depth,
            fill_type,
            uv_attr,
            top_attr,
            side_attr,
            bottom_attr,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_cone_with_attrs(({}).max(0) as u32, ({}).max(0) as u32, ({}).max(1) as u32, {}, {}, {}, {}, true, &{}))",
            scalar(*vertices, RustValKind::Int),
            scalar(*side_segments, RustValKind::Int),
            scalar(*fill_segments, RustValKind::Int),
            scalar(*radius_top, RustValKind::Float),
            scalar(*radius_bottom, RustValKind::Float),
            scalar(*depth, RustValKind::Float),
            fill_type_tokens(*fill_type),
            cone_attrs_tokens(
                uv_attr.as_deref(),
                top_attr.as_deref(),
                side_attr.as_deref(),
                bottom_attr.as_deref(),
            ),
        ),
        MeshOpInstr::MeshUvSphere {
            segments,
            rings,
            radius,
            uv_attr,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_uv_sphere_with_attrs(({}).max(0) as u32, ({}).max(0) as u32, {}, {}))",
            scalar(*segments, RustValKind::Int),
            scalar(*rings, RustValKind::Int),
            scalar(*radius, RustValKind::Float),
            opt_str_tokens(uv_attr.as_deref()),
        ),
        MeshOpInstr::MeshIcoSphere {
            radius,
            subdivisions,
            uv_attr,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_ico_sphere_with_attrs({}, ({}).clamp(0, 6) as u32, {}))",
            scalar(*radius, RustValKind::Float),
            scalar(*subdivisions, RustValKind::Int),
            opt_str_tokens(uv_attr.as_deref()),
        ),
        MeshOpInstr::MeshCircle {
            vertices,
            radius,
            fill_type,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_circle_exact(({}).max(0) as u32, {}, {}))",
            scalar(*vertices, RustValKind::Int),
            scalar(*radius, RustValKind::Float),
            fill_type_tokens(*fill_type),
        ),
        MeshOpInstr::SplitEdges { mesh, selection } => {
            let sel = selection.map_or_else(
                || "|_g: &GeoData, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Edge", "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::split_edges((*reg_{0}).clone(), {sel}))",
                mesh.0
            )
        }
        MeshOpInstr::DualMesh {
            mesh,
            keep_boundaries,
        } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::dual_mesh((*reg_{0}).clone(), {1}))",
            mesh.0,
            scalar(*keep_boundaries, RustValKind::Bool),
        ),
        MeshOpInstr::ExtrudeMesh {
            mesh,
            mode,
            individual,
            selection,
            offset,
            offset_scale,
            top_attr,
            side_attr,
        } => {
            let dom = match mode {
                ExtrudeMode::Vertices => AttrDomainIr::Point,
                ExtrudeMode::Edges => AttrDomainIr::Edge,
                ExtrudeMode::Faces => AttrDomainIr::Face,
            };
            let dom_tok = domain_tokens(dom);
            let sel = selection.map_or_else(
                || "|_g: &GeoData, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", dom_tok, "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            let base_off = offset.map_or_else(
                || format!("bevy_blender_nodes::core::domain::mesh_topology::domain_normal(&g.points, {dom_tok}, i)"),
                |r| call_field_as(r, kinds, RustValKind::Vec3, "g", dom_tok, "i"),
            );
            let scale = call_field_as(*offset_scale, kinds, RustValKind::Float, "g", dom_tok, "i");
            let off_fn = format!("|g: &GeoData, i: usize| ({base_off}) * ({scale})");
            let indiv = scalar(*individual, RustValKind::Bool);
            let attrs = format!(
                "bevy_blender_nodes::core::domain::mesh_ops::ExtrudeAttrNames {{ top: {}, side: {} }}",
                opt_owned_tokens(top_attr.as_deref()),
                opt_owned_tokens(side_attr.as_deref()),
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::extrude_mesh((*reg_{0}).clone(), bevy_blender_nodes::core::domain::mesh_ops::ExtrudeMode::{mode:?}, {indiv}, {sel}, {off_fn}, &{attrs}))",
                mesh.0
            )
        }
        MeshOpInstr::Triangulate {
            mesh,
            selection,
            quad_mode,
            ngon_mode,
        } => {
            let sel = selection.map_or_else(
                || "|_g: &GeoData, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Face", "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::triangulate_mesh((*reg_{0}).clone(), bevy_blender_nodes::core::domain::mesh_ops::TriangulateQuadMode::{quad_mode:?}, bevy_blender_nodes::core::domain::mesh_ops::TriangulateNgonMode::{ngon_mode:?}, {sel}))",
                mesh.0
            )
        }
        MeshOpInstr::SubdivideMesh { mesh, level } => format!(
            "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::subdivide_mesh((*reg_{0}).clone(), {1}))",
            mesh.0,
            scalar(*level, RustValKind::Int),
        ),
        MeshOpInstr::SubdivisionSurface {
            mesh,
            level,
            edge_crease,
            vert_crease,
            limit_surface,
            uv_smooth,
            boundary_smooth,
        } => {
            let ec = edge_crease.map_or_else(
                || "|_g: &GeoData, _i: usize| 0.0_f32".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Float, "g", "AttrDomainIr::Edge", "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            let vc = vert_crease.map_or_else(
                || "|_g: &GeoData, _i: usize| 0.0_f32".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Float, "g", "AttrDomainIr::Point", "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::subdivision_surface((*reg_{0}).clone(), {1}, {2}, bevy_blender_nodes::core::domain::mesh_ops::SubdivUvSmooth::{uv_smooth:?}, bevy_blender_nodes::core::domain::mesh_ops::SubdivBoundarySmooth::{boundary_smooth:?}, {ec}, {vc}))",
                mesh.0,
                scalar(*level, RustValKind::Int),
                scalar(*limit_surface, RustValKind::Bool),
            )
        }
        MeshOpInstr::MeshToCurve {
            mesh,
            mode,
            selection,
        } => {
            let dom_tok = match mode {
                MeshToCurveMode::Edges => "AttrDomainIr::Edge",
                MeshToCurveMode::Faces => "AttrDomainIr::Face",
            };
            let sel = selection.map_or_else(
                || "|_g: &GeoData, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", dom_tok, "i");
                    format!("|g: &GeoData, i: usize| {c}")
                },
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_to_curve((*reg_{0}).clone(), bevy_blender_nodes::core::domain::mesh_ops::MeshToCurveMode::{mode:?}, {sel}))",
                mesh.0
            )
        }
    }
}

/// Emits a Rust SSA expression body evaluating `op` on `(g: &GeoData, dom: AttrDomainIr, i: usize)`.
pub(crate) fn emit_mesh_topo_body(_kinds: &[RustValKind], op: &MeshTopoInstr) -> String {
    match op {
        MeshTopoInstr::Placeholder => "0_i32".to_string(),
    }
}
