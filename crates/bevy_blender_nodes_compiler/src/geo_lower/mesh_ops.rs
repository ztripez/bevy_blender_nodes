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
        GeoData, convex_hull,
        mesh_normals::{
            set_mesh_normal_free, set_mesh_normal_sharpness, set_mesh_normal_tangent_space,
        },
        mesh_ops::{
            ConeAttrNames, ExtrudeAttrNames, ExtrudeMode, MeshToCurveMode, SubdivBoundarySmooth,
            SubdivUvSmooth, TriangulateNgonMode, TriangulateQuadMode, dual_mesh,
            edge_paths_to_curves, extrude_mesh, mesh_circle_exact, mesh_cone_with_attrs,
            mesh_cube_with_attrs, mesh_grid_with_attrs, mesh_ico_sphere_with_attrs, mesh_to_curve,
            mesh_uv_sphere_with_attrs, split_edges, subdivide_mesh, subdivision_surface,
            triangulate_mesh,
        },
        mesh_topology::{
            cluster_by_connected, corners_of_edge, corners_of_face, corners_of_vertex,
            domain_normal, edge_paths_to_selection, edges_of_corner, edges_of_vertex,
            edges_to_face_groups, face_group_boundaries, face_of_corner_query, mesh_island,
            offset_corner_in_face, shortest_edge_paths, vertex_of_corner,
        },
        uv_ops::{UvTangentMethod, UvUnwrapMethod, uv_pack_islands, uv_tangent, uv_unwrap},
    },
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

/// Storage mode for `GeometryNodeSetMeshNormal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetMeshNormalMode {
    /// Set `sharp_edge` and `sharp_face` (`SHARPNESS`).
    Sharpness,
    /// Store free vector `custom_normal` on Point/Face/Corner (`FREE`).
    Free,
    /// Store tangent-space corner `custom_normal` (`TANGENT_SPACE`).
    TangentSpace,
}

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
        /// Limit-surface `Quality` integer scalar (`OpenSubdiv` adaptive isolation level).
        quality: GeoReg,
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
    /// Blender `GeometryNodeMeshBoolean`.
    MeshBoolean(super::mesh_boolean::MeshBooleanInstr),
    /// Blender `GeometryNodeMeshBevel`.
    MeshBevel(super::mesh_bevel::MeshBevelInstr),
    /// Blender `GeometryNodeConvexHull`.
    ConvexHull {
        /// Upstream geometry.
        geo: GeoReg,
    },
    /// Blender `GeometryNodeSetMeshNormal`.
    SetMeshNormal {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// Storage mode (`SHARPNESS`, `FREE`, `TANGENT_SPACE`).
        mode: SetMeshNormalMode,
        /// Target domain for `FREE` mode.
        domain: AttrDomainIr,
        /// `Remove Custom` boolean register (`SHARPNESS`).
        remove_custom: Option<GeoReg>,
        /// `Edge Sharpness` boolean field (`SHARPNESS`).
        edge_sharpness: Option<GeoReg>,
        /// `Face Sharpness` boolean field (`SHARPNESS`).
        face_sharpness: Option<GeoReg>,
        /// `Custom Normal` vector field (`FREE` / `TANGENT_SPACE`).
        custom_normal: Option<GeoReg>,
    },
    /// Blender `GeometryNodeEdgePathsToCurves`.
    EdgePathsToCurves {
        /// Upstream mesh geometry.
        mesh: GeoReg,
        /// `Start Vertices` boolean field on `Point`.
        start_vertices: GeoReg,
        /// `Next Vertex Index` integer field on `Point`.
        next_vertex: GeoReg,
    },
}

/// Mesh topology query and path field instructions lowered outside the monolithic `GeoInstr` enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshTopoInstr {
    /// `GeometryNodeCornersOfEdge` (`Corner Index` or `Total`).
    CornersOfEdge {
        /// Evaluated edge index (defaults to element `Index`).
        edge_index: GeoReg,
        /// Optional `CORNER` domain sort weight field.
        weights: Option<GeoReg>,
        /// Index within sorted corner list.
        sort_index: GeoReg,
        /// When `true`, returns `Total` count instead of `Corner Index`.
        is_total: bool,
    },
    /// `GeometryNodeCornersOfFace` (`Corner Index` or `Total`).
    CornersOfFace {
        /// Evaluated face index (defaults to element `Index`).
        face_index: GeoReg,
        /// Optional `CORNER` domain sort weight field.
        weights: Option<GeoReg>,
        /// Index within sorted corner list.
        sort_index: GeoReg,
        /// When `true`, returns `Total` count instead of `Corner Index`.
        is_total: bool,
    },
    /// `GeometryNodeCornersOfVertex` (`Corner Index` or `Total`).
    CornersOfVertex {
        /// Evaluated vertex index (defaults to element `Index`).
        vert_index: GeoReg,
        /// Optional `CORNER` domain sort weight field.
        weights: Option<GeoReg>,
        /// Index within sorted corner list.
        sort_index: GeoReg,
        /// When `true`, returns `Total` count instead of `Corner Index`.
        is_total: bool,
    },
    /// `GeometryNodeEdgesOfCorner` (`Next Edge Index` or `Previous Edge Index`).
    EdgesOfCorner {
        /// Evaluated corner index (defaults to element `Index`).
        corner_index: GeoReg,
        /// When `true`, returns `Previous Edge Index`; otherwise `Next Edge Index`.
        is_previous: bool,
    },
    /// `GeometryNodeEdgesOfVertex` (`Edge Index` or `Total`).
    EdgesOfVertex {
        /// Evaluated vertex index (defaults to element `Index`).
        vert_index: GeoReg,
        /// Optional `EDGE` domain sort weight field.
        weights: Option<GeoReg>,
        /// Index within sorted edge list.
        sort_index: GeoReg,
        /// When `true`, returns `Total` count instead of `Edge Index`.
        is_total: bool,
    },
    /// `GeometryNodeFaceOfCorner` (`Face Index` or `Index in Face`).
    FaceOfCorner {
        /// Evaluated corner index (defaults to element `Index`).
        corner_index: GeoReg,
        /// When `true`, returns `Index in Face`; otherwise `Face Index`.
        is_index_in_face: bool,
    },
    /// `GeometryNodeOffsetCornerInFace` (`Corner Index`).
    OffsetCornerInFace {
        /// Evaluated corner index (defaults to element `Index`).
        corner_index: GeoReg,
        /// Offset added modulo polygon corner count.
        offset: GeoReg,
    },
    /// `GeometryNodeVertexOfCorner` (`Vertex Index`).
    VertexOfCorner {
        /// Evaluated corner index (defaults to element `Index`).
        corner_index: GeoReg,
    },
    /// `GeometryNodeInputMeshIsland` (`Island Index` or `Island Count`).
    MeshIsland {
        /// When `true`, returns total `Island Count`; otherwise `Island Index`.
        is_count: bool,
    },
    /// `GeometryNodeEdgesToFaceGroups` (`Face Group ID`).
    EdgesToFaceGroups {
        /// Edge boundary boolean field (`None` implies `true` everywhere).
        boundary_edges: Option<GeoReg>,
        /// Unique instruction cache key per lowered node instance.
        cache_key: u64,
    },
    /// `GeometryNodeMeshFaceSetBoundaries` (`Boundary Edges`).
    FaceGroupBoundaries {
        /// Face group integer field (`None` implies `0` everywhere).
        face_set: Option<GeoReg>,
        /// Unique instruction cache key per lowered node instance.
        cache_key: u64,
    },
    /// `GeometryNodeInputShortestEdgePaths` (`Next Vertex Index` or `Total Cost`).
    ShortestEdgePaths {
        /// `End Vertex` boolean field on `Point`.
        end_vertex: GeoReg,
        /// `Edge Cost` float field on `Edge`.
        edge_cost: GeoReg,
        /// When `true`, returns `Total Cost`; otherwise `Next Vertex Index`.
        is_cost: bool,
        /// Shared node cache key.
        cache_key: u64,
    },
    /// `GeometryNodeEdgePathsToSelection` (`Selection`).
    EdgePathsToSelection {
        /// `Start Vertices` boolean field on `Point`.
        start_vertices: GeoReg,
        /// `Next Vertex Index` integer field on `Point`.
        next_vertex: GeoReg,
        /// Shared node cache key.
        cache_key: u64,
    },
    /// `GeometryNodeClusterByConnected` (`Cluster ID`).
    ClusterByConnected {
        /// `Selection` boolean field on `Edge`.
        selection: GeoReg,
        /// `Position` vector field on `Point`.
        position: GeoReg,
        /// `Distance` float scalar.
        distance: GeoReg,
        /// Shared node cache key.
        cache_key: u64,
    },
    /// `GeometryNodeClusterByDistance` (`Cluster ID`).
    ClusterByDistance {
        /// `Selection` boolean field.
        selection: GeoReg,
        /// `Group ID` integer field.
        group_id: GeoReg,
        /// `Position` vector field.
        position: GeoReg,
        /// `Distance` float scalar.
        distance: GeoReg,
        /// Shared node cache key.
        cache_key: u64,
    },
    /// `GeometryNodeUVTangent` (`Tangent`).
    UvTangent {
        /// `UV` vector field on `Corner`.
        uv: GeoReg,
        /// Tangent calculation method (`EXACT` or `FAST`).
        method: UvTangentMethod,
        /// Shared node cache key.
        cache_key: u64,
    },
    /// `GeometryNodeUVUnwrap` (`UV`).
    UvUnwrap {
        /// `Selection` boolean field on `Face`.
        selection: GeoReg,
        /// `Seam` boolean field on `Edge`.
        seam: GeoReg,
        /// `Margin` float scalar.
        margin: GeoReg,
        /// Unwrap algorithm.
        method: UvUnwrapMethod,
        /// Shared node cache key.
        cache_key: u64,
    },
    /// `GeometryNodeUVPackIslands` (`UV`).
    UvPackIslands {
        /// `UV` vector field on `Corner`.
        uv: GeoReg,
        /// `Selection` boolean field on `Face`.
        selection: GeoReg,
        /// `Margin` float scalar.
        margin: GeoReg,
        /// `Rotate` boolean scalar.
        rotate: GeoReg,
        /// `Bottom Left` UV bounds vector scalar.
        bottom: GeoReg,
        /// `Top Right` UV bounds vector scalar.
        top: GeoReg,
        /// Shared node cache key.
        cache_key: u64,
    },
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
                | Self::ConvexHull { .. }
                | Self::MeshBoolean(_)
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
        if let Some(regs) = self.primitive_operand_regs() {
            return regs;
        }
        match self {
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
                quality,
                ..
            } => {
                let mut v = vec![*mesh, *level, *limit_surface, *quality];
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
            Self::ConvexHull { geo } => vec![*geo],
            Self::MeshBoolean(op) => op.operand_regs(),
            Self::MeshBevel(op) => op.operand_regs(),
            Self::SetMeshNormal {
                mesh,
                remove_custom,
                edge_sharpness,
                face_sharpness,
                custom_normal,
                ..
            } => {
                let mut v = vec![*mesh];
                v.extend(*remove_custom);
                v.extend(*edge_sharpness);
                v.extend(*face_sharpness);
                v.extend(*custom_normal);
                v
            }
            Self::EdgePathsToCurves {
                mesh,
                start_vertices,
                next_vertex,
            } => vec![*mesh, *start_vertices, *next_vertex],
            _ => Vec::new(),
        }
    }

    fn primitive_operand_regs(&self) -> Option<Vec<GeoReg>> {
        let regs = match self {
            Self::MeshCube {
                size, vx, vy, vz, ..
            } => vec![*size, *vx, *vy, *vz],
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
            _ => return None,
        };
        Some(regs)
    }
}

impl MeshTopoInstr {
    /// Returns the Rust SSA scalar/vector value kind produced by this field query.
    #[must_use]
    pub(crate) const fn val_kind(&self) -> RustValKind {
        match self {
            Self::FaceGroupBoundaries { .. } | Self::EdgePathsToSelection { .. } => {
                RustValKind::Bool
            }
            Self::ShortestEdgePaths { is_cost: true, .. } => RustValKind::Float,
            Self::UvTangent { .. } | Self::UvUnwrap { .. } | Self::UvPackIslands { .. } => {
                RustValKind::Vec3
            }
            _ => RustValKind::Int,
        }
    }

    /// Returns all SSA registers referenced as operands by this instruction.
    #[must_use]
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::CornersOfEdge {
                edge_index: idx,
                weights,
                sort_index,
                ..
            }
            | Self::CornersOfFace {
                face_index: idx,
                weights,
                sort_index,
                ..
            }
            | Self::CornersOfVertex {
                vert_index: idx,
                weights,
                sort_index,
                ..
            }
            | Self::EdgesOfVertex {
                vert_index: idx,
                weights,
                sort_index,
                ..
            } => {
                let mut v = vec![*idx, *sort_index];
                v.extend(*weights);
                v
            }
            Self::EdgesOfCorner { corner_index, .. }
            | Self::FaceOfCorner { corner_index, .. }
            | Self::VertexOfCorner { corner_index } => vec![*corner_index],
            Self::OffsetCornerInFace {
                corner_index,
                offset,
            } => vec![*corner_index, *offset],
            Self::MeshIsland { .. } => Vec::new(),
            Self::EdgesToFaceGroups { boundary_edges, .. } => {
                boundary_edges.iter().copied().collect()
            }
            Self::FaceGroupBoundaries { face_set, .. } => face_set.iter().copied().collect(),
            Self::ShortestEdgePaths {
                end_vertex,
                edge_cost,
                ..
            } => vec![*end_vertex, *edge_cost],
            Self::EdgePathsToSelection {
                start_vertices,
                next_vertex,
                ..
            } => vec![*start_vertices, *next_vertex],
            Self::ClusterByConnected {
                selection,
                position,
                distance,
                ..
            } => vec![*selection, *position, *distance],
            Self::ClusterByDistance {
                selection,
                group_id,
                position,
                distance,
                ..
            } => vec![*selection, *group_id, *position, *distance],
            Self::UvTangent { uv, .. } => vec![*uv],
            Self::UvUnwrap {
                selection,
                seam,
                margin,
                ..
            } => vec![*selection, *seam, *margin],
            Self::UvPackIslands {
                uv,
                selection,
                margin,
                rotate,
                bottom,
                top,
                ..
            } => vec![*uv, *selection, *margin, *rotate, *bottom, *top],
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
    match s
        .trim()
        .to_ascii_uppercase()
        .replace([' ', '-'], "_")
        .as_str()
    {
        "BEAUTY" => Some(TriangulateQuadMode::Beauty),
        "FIXED" => Some(TriangulateQuadMode::Fixed),
        "FIXED_ALTERNATE" => Some(TriangulateQuadMode::FixedAlternate),
        "SHORTEST_DIAGONAL" | "SHORTEST" => Some(TriangulateQuadMode::ShortestDiagonal),
        "LONGEST_DIAGONAL" | "LONGEST" => Some(TriangulateQuadMode::LongestDiagonal),
        _ => None,
    }
}

fn parse_ngon_mode(s: &str) -> Option<TriangulateNgonMode> {
    match s
        .trim()
        .to_ascii_uppercase()
        .replace([' ', '-'], "_")
        .as_str()
    {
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
    match s
        .trim()
        .to_ascii_uppercase()
        .replace([' ', '-'], "_")
        .as_str()
    {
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
        "Intersecting Edges" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: super::mesh_boolean::edges_attr_name(primary_reg),
            domain: None,
            ty: AttrStorageType::Bool,
        }),
        "Vertex Face" | "Edge Face" | "Outer Edge" | "Mid Edge" => {
            match super::mesh_bevel::output_attr_name(out_name, primary_reg) {
                Some(name) => ctx.prog.push(GeoInstr::FieldNamedAttribute {
                    name,
                    domain: None,
                    ty: AttrStorageType::Bool,
                }),
                None => primary_reg,
            }
        }
        "Bottom" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: format!("\0bottom_{}", primary_reg.0),
            domain: None,
            ty: AttrStorageType::Bool,
        }),
        _ => primary_reg,
    }
}

fn sock_index_default(
    node: &GraphNodeIr,
    name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = sockets::input(node, name)
        && has_incoming_link(scope.tree, &node.name, &sock.identifier)
    {
        eval_geo_socket(node, sock, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::FieldIndex)
    }
}

fn topo_node_cache_key(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &GeoLowerCtx<'_>,
) -> u64 {
    if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
        return u64::from(existing.0) + 1;
    }
    let key = (ctx.prog.instructions.len() as u64) + 1;
    scope
        .node_primary_geo
        .insert(node.name.clone(), GeoReg(key as u32));
    key
}

fn lower_mesh_topo(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let instr = match node.bl_idname.as_str() {
        "GeometryNodeCornersOfEdge" => MeshTopoInstr::CornersOfEdge {
            edge_index: sock_index_default(node, "Edge Index", scope, ctx, depth + 1),
            weights: eval_geo_socket_optional(node, "Weights", scope, ctx, depth + 1),
            sort_index: sock_int(node, "Sort Index", 0, scope, ctx, depth + 1),
            is_total: out_name == "Total",
        },
        "GeometryNodeCornersOfFace" => MeshTopoInstr::CornersOfFace {
            face_index: sock_index_default(node, "Face Index", scope, ctx, depth + 1),
            weights: eval_geo_socket_optional(node, "Weights", scope, ctx, depth + 1),
            sort_index: sock_int(node, "Sort Index", 0, scope, ctx, depth + 1),
            is_total: out_name == "Total",
        },
        "GeometryNodeCornersOfVertex" => MeshTopoInstr::CornersOfVertex {
            vert_index: sock_index_default(node, "Vertex Index", scope, ctx, depth + 1),
            weights: eval_geo_socket_optional(node, "Weights", scope, ctx, depth + 1),
            sort_index: sock_int(node, "Sort Index", 0, scope, ctx, depth + 1),
            is_total: out_name == "Total",
        },
        "GeometryNodeEdgesOfCorner" => MeshTopoInstr::EdgesOfCorner {
            corner_index: sock_index_default(node, "Corner Index", scope, ctx, depth + 1),
            is_previous: out_name == "Previous Edge Index",
        },
        "GeometryNodeEdgesOfVertex" => MeshTopoInstr::EdgesOfVertex {
            vert_index: sock_index_default(node, "Vertex Index", scope, ctx, depth + 1),
            weights: eval_geo_socket_optional(node, "Weights", scope, ctx, depth + 1),
            sort_index: sock_int(node, "Sort Index", 0, scope, ctx, depth + 1),
            is_total: out_name == "Total",
        },
        "GeometryNodeFaceOfCorner" => MeshTopoInstr::FaceOfCorner {
            corner_index: sock_index_default(node, "Corner Index", scope, ctx, depth + 1),
            is_index_in_face: out_name == "Index in Face",
        },
        "GeometryNodeOffsetCornerInFace" => MeshTopoInstr::OffsetCornerInFace {
            corner_index: sock_index_default(node, "Corner Index", scope, ctx, depth + 1),
            offset: sock_int(node, "Offset", 0, scope, ctx, depth + 1),
        },
        "GeometryNodeVertexOfCorner" => MeshTopoInstr::VertexOfCorner {
            corner_index: sock_index_default(node, "Corner Index", scope, ctx, depth + 1),
        },
        "GeometryNodeInputMeshIsland" => MeshTopoInstr::MeshIsland {
            is_count: out_name == "Island Count",
        },
        "GeometryNodeEdgesToFaceGroups" => MeshTopoInstr::EdgesToFaceGroups {
            boundary_edges: eval_geo_socket_optional(node, "Boundary Edges", scope, ctx, depth + 1),
            cache_key: ctx.prog.instructions.len() as u64 + 1,
        },
        "GeometryNodeMeshFaceSetBoundaries" => {
            let face_set = if sockets::input(node, "Face Set").is_some() {
                eval_geo_socket_optional(node, "Face Set", scope, ctx, depth + 1)
            } else {
                eval_geo_socket_optional(node, "Face Group ID", scope, ctx, depth + 1)
            };
            MeshTopoInstr::FaceGroupBoundaries {
                face_set,
                cache_key: ctx.prog.instructions.len() as u64 + 1,
            }
        }
        _ => {
            let instr = lower_extra_topo(node, out_name, scope, ctx, depth)?;
            return Some(ctx.prog.push(GeoInstr::MeshTopo(instr)));
        }
    };
    Some(ctx.prog.push(GeoInstr::MeshTopo(instr)))
}

fn lower_extra_topo(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<MeshTopoInstr> {
    let instr = match node.bl_idname.as_str() {
        "GeometryNodeInputShortestEdgePaths" => {
            let end_vertex = eval_geo_socket_optional(node, "End Vertex", scope, ctx, depth + 1)
                .unwrap_or_else(|| {
                    let def = sockets::input(node, "End Vertex")
                        .and_then(|s| s.default_value.as_ref())
                        .is_some_and(super::SocketValue::as_bool);
                    ctx.prog.push(GeoInstr::ConstBool(def))
                });
            let edge_cost = eval_geo_socket_in(node, "Edge Cost", 1, scope, ctx, depth + 1);
            let cache_key = topo_node_cache_key(node, scope, ctx);
            MeshTopoInstr::ShortestEdgePaths {
                end_vertex,
                edge_cost,
                is_cost: out_name == "Total Cost",
                cache_key,
            }
        }
        "GeometryNodeEdgePathsToSelection" => {
            let start_vertices =
                eval_geo_socket_in(node, "Start Vertices", 0, scope, ctx, depth + 1);
            let next_vertex =
                eval_geo_socket_in(node, "Next Vertex Index", 1, scope, ctx, depth + 1);
            let cache_key = topo_node_cache_key(node, scope, ctx);
            MeshTopoInstr::EdgePathsToSelection {
                start_vertices,
                next_vertex,
                cache_key,
            }
        }
        "GeometryNodeClusterByConnected" => {
            let selection = eval_geo_socket_in(node, "Selection", 0, scope, ctx, depth + 1);
            let position = eval_geo_socket_optional(node, "Position", scope, ctx, depth + 1)
                .unwrap_or_else(|| ctx.prog.push(GeoInstr::FieldPosition));
            let distance = sock_float(node, "Distance", 0.001, scope, ctx, depth + 1);
            let cache_key = topo_node_cache_key(node, scope, ctx);
            MeshTopoInstr::ClusterByConnected {
                selection,
                position,
                distance,
                cache_key,
            }
        }
        "GeometryNodeClusterByDistance" => {
            let selection = eval_geo_socket_in(node, "Selection", 0, scope, ctx, depth + 1);
            let group_id = eval_geo_socket_in(node, "Group ID", 1, scope, ctx, depth + 1);
            let position = eval_geo_socket_optional(node, "Position", scope, ctx, depth + 1)
                .unwrap_or_else(|| ctx.prog.push(GeoInstr::FieldPosition));
            let distance = sock_float(node, "Distance", 0.001, scope, ctx, depth + 1);
            let cache_key = topo_node_cache_key(node, scope, ctx);
            MeshTopoInstr::ClusterByDistance {
                selection,
                group_id,
                position,
                distance,
                cache_key,
            }
        }
        _ => return lower_uv_topo(node, scope, ctx, depth),
    };
    Some(instr)
}

fn lower_uv_topo(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<MeshTopoInstr> {
    let instr = match node.bl_idname.as_str() {
        "GeometryNodeUVTangent" => {
            let m = resolve_menu_str(node, "Method", "method", "EXACT", scope).ok()?;
            let method = match m
                .trim()
                .to_ascii_uppercase()
                .replace([' ', '-'], "_")
                .as_str()
            {
                "FAST" => UvTangentMethod::Fast,
                _ => UvTangentMethod::Exact,
            };
            MeshTopoInstr::UvTangent {
                uv: sock_vec3(node, "UV", [0.0, 0.0, 0.0], scope, ctx, depth + 1),
                method,
                cache_key: topo_node_cache_key(node, scope, ctx),
            }
        }
        "GeometryNodeUVUnwrap" => {
            let m = resolve_menu_str(node, "Method", "method", "ANGLE_BASED", scope).ok()?;
            let method = match m
                .trim()
                .to_ascii_uppercase()
                .replace([' ', '-'], "_")
                .as_str()
            {
                "CONFORMAL" => UvUnwrapMethod::Conformal,
                "MINIMUM_STRETCH" => UvUnwrapMethod::MinimumStretch,
                _ => UvUnwrapMethod::AngleBased,
            };
            MeshTopoInstr::UvUnwrap {
                selection: sock_bool(node, "Selection", true, scope, ctx, depth + 1),
                seam: sock_bool(node, "Seam", false, scope, ctx, depth + 1),
                margin: sock_float(node, "Margin", 0.001, scope, ctx, depth + 1),
                method,
                cache_key: topo_node_cache_key(node, scope, ctx),
            }
        }
        "GeometryNodeUVPackIslands" => MeshTopoInstr::UvPackIslands {
            uv: sock_vec3(node, "UV", [0.0, 0.0, 0.0], scope, ctx, depth + 1),
            selection: sock_bool(node, "Selection", true, scope, ctx, depth + 1),
            margin: sock_float(node, "Margin", 0.001, scope, ctx, depth + 1),
            rotate: sock_bool(node, "Rotate", true, scope, ctx, depth + 1),
            bottom: sock_vec3(node, "Bottom Left", [0.0, 0.0, 0.0], scope, ctx, depth + 1),
            top: sock_vec3(node, "Top Right", [1.0, 1.0, 0.0], scope, ctx, depth + 1),
            cache_key: topo_node_cache_key(node, scope, ctx),
        },
        _ => return None,
    };
    Some(instr)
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
    if let Some(topo_reg) = lower_mesh_topo(node, out_name, scope, ctx, depth) {
        return Some(topo_reg);
    }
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
            | "GeometryNodeConvexHull"
            | "GeometryNodeMeshBoolean"
            | "GeometryNodeMeshBevel"
            | "GeometryNodeSetMeshNormal"
            | "GeometryNodeEdgePathsToCurves"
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
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::SplitEdges {
                mesh,
                selection,
            }))
        }
        "GeometryNodeDualMesh" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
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
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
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
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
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
            let ngon_str =
                match resolve_menu_str(node, "N-gon Method", "ngon_method", "Beauty", scope) {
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
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
            let level = sock_int(node, "Level", 1, scope, ctx, depth + 1);
            ctx.prog
                .push(GeoInstr::MeshOp(MeshOpInstr::SubdivideMesh { mesh, level }))
        }
        "GeometryNodeSubdivisionSurface" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
            let level = sock_int(node, "Level", 1, scope, ctx, depth + 1);
            let edge_crease = eval_float_if_nonzero(node, "Edge Crease", scope, ctx, depth + 1);
            let vert_crease = eval_float_if_nonzero(node, "Vertex Crease", scope, ctx, depth + 1);
            let limit_surface = sock_bool(node, "Limit Surface", true, scope, ctx, depth + 1);
            let quality = sock_int(node, "Quality", 3, scope, ctx, depth + 1);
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
            let bnd_str =
                match resolve_menu_str(node, "Boundary Smooth", "boundary_smooth", "ALL", scope) {
                    Ok(s) => s,
                    Err(msg) => return unsupported_operation(&msg, node, scope, ctx),
                };
            let Some(boundary_smooth) = parse_boundary_smooth(bnd_str) else {
                return unsupported_operation(bnd_str, node, scope, ctx);
            };
            ctx.prog
                .push(GeoInstr::MeshOp(MeshOpInstr::SubdivisionSurface {
                    mesh,
                    level,
                    edge_crease,
                    vert_crease,
                    limit_surface,
                    quality,
                    uv_smooth,
                    boundary_smooth,
                }))
        }
        "GeometryNodeMeshToCurve" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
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
        "GeometryNodeConvexHull" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let geo =
                super::collections::editable_input(geo, AttrDomainIr::Point, node, scope, ctx);
            ctx.prog
                .push(GeoInstr::MeshOp(MeshOpInstr::ConvexHull { geo }))
        }
        "GeometryNodeSetMeshNormal" => lower_set_mesh_normal(node, scope, ctx, depth),
        "GeometryNodeMeshBoolean" => super::mesh_boolean::lower(node, out_name, scope, ctx, depth)?,
        "GeometryNodeMeshBevel" => super::mesh_bevel::lower(node, out_name, scope, ctx, depth)?,
        "GeometryNodeEdgePathsToCurves" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let mesh =
                super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
            let start_vertices =
                eval_geo_socket_in(node, "Start Vertices", 1, scope, ctx, depth + 1);
            let next_vertex =
                eval_geo_socket_in(node, "Next Vertex Index", 2, scope, ctx, depth + 1);
            ctx.prog
                .push(GeoInstr::MeshOp(MeshOpInstr::EdgePathsToCurves {
                    mesh,
                    start_vertices,
                    next_vertex,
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
            quality,
            uv_smooth,
            boundary_smooth,
        } => {
            let base = eval_geo_reg(state, *mesh);
            let lv = eval_scalar(state, *level).as_i32();
            let lim = eval_scalar(state, *limit_surface).as_bool();
            let quality = eval_scalar(state, *quality).as_i32();
            if let Some(ec) = edge_crease {
                prewarm_geo_deps(state, *ec);
            }
            if let Some(vc) = vert_crease {
                prewarm_geo_deps(state, *vc);
            }
            subdivision_surface(
                (*base).clone(),
                lv,
                lim.then_some(quality),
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
                selection
                    .is_none_or(|r| eval_field(state, r, EvalContext::on(g, dom, idx)).as_bool())
            })
        }
        MeshOpInstr::ConvexHull { geo } => convex_hull((*eval_geo_reg(state, *geo)).clone()),
        MeshOpInstr::MeshBoolean(op) => super::mesh_boolean::eval(state, op),
        MeshOpInstr::MeshBevel(op) => super::mesh_bevel::eval(state, op),
        MeshOpInstr::SetMeshNormal { .. } => eval_set_mesh_normal(state, op),
        MeshOpInstr::EdgePathsToCurves {
            mesh,
            start_vertices,
            next_vertex,
        } => {
            let base = eval_geo_reg(state, *mesh);
            prewarm_geo_deps(state, *start_vertices);
            prewarm_geo_deps(state, *next_vertex);
            edge_paths_to_curves(
                (*base).clone(),
                |g, vi| {
                    eval_field(
                        state,
                        *start_vertices,
                        EvalContext::on(g, AttrDomainIr::Point, vi),
                    )
                    .as_bool()
                },
                |g, vi| {
                    eval_field(
                        state,
                        *next_vertex,
                        EvalContext::on(g, AttrDomainIr::Point, vi),
                    )
                    .as_i32()
                },
            )
        }
    }
}

fn lower_set_mesh_normal(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
    let mesh = super::collections::editable_input(mesh, AttrDomainIr::Point, node, scope, ctx);
    let mode = match node_prop_str(node, "mode", "SHARPNESS") {
        "FREE" => SetMeshNormalMode::Free,
        "TANGENT_SPACE" => SetMeshNormalMode::TangentSpace,
        _ => SetMeshNormalMode::Sharpness,
    };
    let domain = super::parse_domain(node_prop_str(node, "domain", "POINT"));
    let (remove_custom, edge_sharpness, face_sharpness, custom_normal) = match mode {
        SetMeshNormalMode::Sharpness => (
            Some(eval_geo_socket_in(
                node,
                "Remove Custom",
                1,
                scope,
                ctx,
                depth + 1,
            )),
            Some(eval_geo_socket_in(
                node,
                "Edge Sharpness",
                2,
                scope,
                ctx,
                depth + 1,
            )),
            Some(eval_geo_socket_in(
                node,
                "Face Sharpness",
                3,
                scope,
                ctx,
                depth + 1,
            )),
            None,
        ),
        SetMeshNormalMode::Free | SetMeshNormalMode::TangentSpace => (
            None,
            None,
            None,
            Some(
                eval_geo_socket_optional(node, "Custom Normal", scope, ctx, depth + 1)
                    .unwrap_or_else(|| ctx.prog.push(GeoInstr::FieldNormal)),
            ),
        ),
    };
    ctx.prog.push(GeoInstr::MeshOp(MeshOpInstr::SetMeshNormal {
        mesh,
        mode,
        domain,
        remove_custom,
        edge_sharpness,
        face_sharpness,
        custom_normal,
    }))
}

fn eval_set_mesh_normal(state: &mut InterpState<'_>, op: &MeshOpInstr) -> GeoData {
    let MeshOpInstr::SetMeshNormal {
        mesh,
        mode,
        domain,
        remove_custom,
        edge_sharpness,
        face_sharpness,
        custom_normal,
    } = op
    else {
        return GeoData::default();
    };
    let base = eval_geo_reg(state, *mesh);
    for dep in op.operand_regs().into_iter().skip(1) {
        prewarm_geo_deps(state, dep);
    }
    let rm = remove_custom.is_none_or(|r| eval_scalar(state, r).as_bool());
    let ro: &InterpState<'_> = state;
    match mode {
        SetMeshNormalMode::Sharpness => set_mesh_normal_sharpness(
            (*base).clone(),
            rm,
            |g, ei| {
                edge_sharpness.is_some_and(|r| {
                    eval_field(ro, r, EvalContext::on(g, AttrDomainIr::Edge, ei)).as_bool()
                })
            },
            |g, fi| {
                face_sharpness.is_some_and(|r| {
                    eval_field(ro, r, EvalContext::on(g, AttrDomainIr::Face, fi)).as_bool()
                })
            },
        ),
        SetMeshNormalMode::Free => set_mesh_normal_free((*base).clone(), *domain, |g, dom, i| {
            custom_normal.map_or(Vec3::Z, |r| {
                eval_field(ro, r, EvalContext::on(g, dom, i)).as_vec3()
            })
        }),
        SetMeshNormalMode::TangentSpace => {
            set_mesh_normal_tangent_space((*base).clone(), |g, dom, i| {
                custom_normal.map_or(Vec3::Z, |r| {
                    eval_field(ro, r, EvalContext::on(g, dom, i)).as_vec3()
                })
            })
        }
    }
}

/// Evaluates a [`MeshTopoInstr`] inside the CPU interpreter.
#[allow(clippy::too_many_lines)]
pub(crate) fn eval_mesh_topo(
    state: &InterpState<'_>,
    op: &MeshTopoInstr,
    ectx: EvalContext<'_>,
) -> FieldVal {
    let pt = &ectx.geo.points;
    match op {
        MeshTopoInstr::CornersOfEdge {
            edge_index,
            weights,
            sort_index,
            is_total,
        } => {
            let ei = eval_field(state, *edge_index, ectx).as_i32();
            let si = eval_field(state, *sort_index, ectx).as_i32();
            let wf = weights.map(|r| {
                move |c: usize| {
                    eval_field(state, r, EvalContext::on(ectx.geo, AttrDomainIr::Corner, c))
                        .as_f32()
                }
            });
            let (corner, total) =
                corners_of_edge(pt, ei, si, wf.as_ref().map(|f| f as &dyn Fn(usize) -> f32));
            FieldVal::Int(if *is_total { total } else { corner })
        }
        MeshTopoInstr::CornersOfFace {
            face_index,
            weights,
            sort_index,
            is_total,
        } => {
            let fi = eval_field(state, *face_index, ectx).as_i32();
            let si = eval_field(state, *sort_index, ectx).as_i32();
            let wf = weights.map(|r| {
                move |c: usize| {
                    eval_field(state, r, EvalContext::on(ectx.geo, AttrDomainIr::Corner, c))
                        .as_f32()
                }
            });
            let (corner, total) =
                corners_of_face(pt, fi, si, wf.as_ref().map(|f| f as &dyn Fn(usize) -> f32));
            FieldVal::Int(if *is_total { total } else { corner })
        }
        MeshTopoInstr::CornersOfVertex {
            vert_index,
            weights,
            sort_index,
            is_total,
        } => {
            let vi = eval_field(state, *vert_index, ectx).as_i32();
            let si = eval_field(state, *sort_index, ectx).as_i32();
            let wf = weights.map(|r| {
                move |c: usize| {
                    eval_field(state, r, EvalContext::on(ectx.geo, AttrDomainIr::Corner, c))
                        .as_f32()
                }
            });
            let (corner, total) =
                corners_of_vertex(pt, vi, si, wf.as_ref().map(|f| f as &dyn Fn(usize) -> f32));
            FieldVal::Int(if *is_total { total } else { corner })
        }
        MeshTopoInstr::EdgesOfCorner {
            corner_index,
            is_previous,
        } => {
            let ci = eval_field(state, *corner_index, ectx).as_i32();
            let (next_e, prev_e) = edges_of_corner(pt, ci);
            FieldVal::Int(if *is_previous { prev_e } else { next_e })
        }
        MeshTopoInstr::EdgesOfVertex {
            vert_index,
            weights,
            sort_index,
            is_total,
        } => {
            let vi = eval_field(state, *vert_index, ectx).as_i32();
            let si = eval_field(state, *sort_index, ectx).as_i32();
            let wf = weights.map(|r| {
                move |ei: usize| {
                    eval_field(state, r, EvalContext::on(ectx.geo, AttrDomainIr::Edge, ei)).as_f32()
                }
            });
            let (edge, total) =
                edges_of_vertex(pt, vi, si, wf.as_ref().map(|f| f as &dyn Fn(usize) -> f32));
            FieldVal::Int(if *is_total { total } else { edge })
        }
        MeshTopoInstr::FaceOfCorner {
            corner_index,
            is_index_in_face,
        } => {
            let ci = eval_field(state, *corner_index, ectx).as_i32();
            let (face, local) = face_of_corner_query(pt, ci);
            FieldVal::Int(if *is_index_in_face { local } else { face })
        }
        MeshTopoInstr::OffsetCornerInFace {
            corner_index,
            offset,
        } => {
            let ci = eval_field(state, *corner_index, ectx).as_i32();
            let off = eval_field(state, *offset, ectx).as_i32();
            FieldVal::Int(offset_corner_in_face(pt, ci, off))
        }
        MeshTopoInstr::VertexOfCorner { corner_index } => {
            let ci = eval_field(state, *corner_index, ectx).as_i32();
            FieldVal::Int(vertex_of_corner(pt, ci))
        }
        MeshTopoInstr::MeshIsland { is_count } => {
            let (idx, cnt) = mesh_island(pt, ectx.domain, ectx.idx);
            FieldVal::Int(if *is_count { cnt } else { idx })
        }
        MeshTopoInstr::EdgesToFaceGroups {
            boundary_edges,
            cache_key,
        } => {
            let id = edges_to_face_groups(pt, ectx.domain, ectx.idx, *cache_key, |ei| {
                boundary_edges.is_none_or(|r| {
                    eval_field(state, r, EvalContext::on(ectx.geo, AttrDomainIr::Edge, ei))
                        .as_bool()
                })
            });
            FieldVal::Int(id)
        }
        MeshTopoInstr::FaceGroupBoundaries {
            face_set,
            cache_key,
        } => {
            let b = face_group_boundaries(pt, ectx.domain, ectx.idx, *cache_key, |fi| {
                face_set.map_or(0, |r| {
                    eval_field(state, r, EvalContext::on(ectx.geo, AttrDomainIr::Face, fi)).as_i32()
                })
            });
            FieldVal::Bool(b)
        }
        MeshTopoInstr::ShortestEdgePaths {
            end_vertex,
            edge_cost,
            is_cost,
            cache_key,
        } => {
            let (next_v, cost) = shortest_edge_paths(
                pt,
                ectx.domain,
                ectx.idx,
                *cache_key,
                |vi| {
                    eval_field(
                        state,
                        *end_vertex,
                        EvalContext::on(ectx.geo, AttrDomainIr::Point, vi),
                    )
                    .as_bool()
                },
                |ei| {
                    eval_field(
                        state,
                        *edge_cost,
                        EvalContext::on(ectx.geo, AttrDomainIr::Edge, ei),
                    )
                    .as_f32()
                },
            );
            if *is_cost {
                FieldVal::Float(cost)
            } else {
                FieldVal::Int(next_v)
            }
        }
        MeshTopoInstr::EdgePathsToSelection {
            start_vertices,
            next_vertex,
            cache_key,
        } => {
            let sel = edge_paths_to_selection(
                pt,
                ectx.domain,
                ectx.idx,
                *cache_key,
                |vi| {
                    eval_field(
                        state,
                        *start_vertices,
                        EvalContext::on(ectx.geo, AttrDomainIr::Point, vi),
                    )
                    .as_bool()
                },
                |vi| {
                    eval_field(
                        state,
                        *next_vertex,
                        EvalContext::on(ectx.geo, AttrDomainIr::Point, vi),
                    )
                    .as_i32()
                },
            );
            FieldVal::Bool(sel)
        }
        MeshTopoInstr::ClusterByConnected {
            selection,
            position,
            distance,
            cache_key,
        } => {
            let dist = eval_field(state, *distance, ectx).as_f32();
            let id = cluster_by_connected(
                pt,
                ectx.domain,
                ectx.idx,
                *cache_key,
                dist,
                |ei| {
                    eval_field(
                        state,
                        *selection,
                        EvalContext::on(ectx.geo, AttrDomainIr::Edge, ei),
                    )
                    .as_bool()
                },
                |vi| {
                    eval_field(
                        state,
                        *position,
                        EvalContext::on(ectx.geo, AttrDomainIr::Point, vi),
                    )
                    .as_vec3()
                },
            );
            FieldVal::Int(id)
        }
        MeshTopoInstr::ClusterByDistance {
            selection,
            group_id,
            position,
            distance,
            cache_key,
        } => {
            let dist = eval_field(state, *distance, ectx).as_f32();
            let dom = ectx.domain;
            let id = ectx.geo.cluster_by_distance(
                dom,
                ectx.idx,
                *cache_key,
                dist,
                |k| eval_field(state, *selection, EvalContext::on(ectx.geo, dom, k)).as_bool(),
                |k| eval_field(state, *group_id, EvalContext::on(ectx.geo, dom, k)).as_i32(),
                |k| eval_field(state, *position, EvalContext::on(ectx.geo, dom, k)).as_vec3(),
            );
            FieldVal::Int(id)
        }
        other => eval_uv_topo(state, other, ectx),
    }
}

fn eval_uv_topo(state: &InterpState<'_>, op: &MeshTopoInstr, ectx: EvalContext<'_>) -> FieldVal {
    match op {
        MeshTopoInstr::UvTangent {
            uv,
            method,
            cache_key,
        } => FieldVal::Vec3(uv_tangent(
            &ectx.geo.points,
            ectx.domain,
            ectx.idx,
            *cache_key,
            *method,
            |ci| {
                eval_field(
                    state,
                    *uv,
                    EvalContext::on(ectx.geo, AttrDomainIr::Corner, ci),
                )
                .as_vec3()
                .truncate()
            },
        )),
        MeshTopoInstr::UvUnwrap {
            selection,
            seam,
            margin,
            method,
            cache_key,
        } => {
            let m = eval_field(state, *margin, ectx).as_f32();
            FieldVal::Vec3(uv_unwrap(
                &ectx.geo.points,
                ectx.domain,
                ectx.idx,
                *cache_key,
                m,
                *method,
                |fi| {
                    eval_field(
                        state,
                        *selection,
                        EvalContext::on(ectx.geo, AttrDomainIr::Face, fi),
                    )
                    .as_bool()
                },
                |ei| {
                    eval_field(
                        state,
                        *seam,
                        EvalContext::on(ectx.geo, AttrDomainIr::Edge, ei),
                    )
                    .as_bool()
                },
            ))
        }
        MeshTopoInstr::UvPackIslands {
            uv,
            selection,
            margin,
            rotate,
            bottom,
            top,
            cache_key,
        } => {
            let m = eval_field(state, *margin, ectx).as_f32();
            let rot = eval_field(state, *rotate, ectx).as_bool();
            let bot = eval_field(state, *bottom, ectx).as_vec3().truncate();
            let tp = eval_field(state, *top, ectx).as_vec3().truncate();
            FieldVal::Vec3(uv_pack_islands(
                &ectx.geo.points,
                ectx.domain,
                ectx.idx,
                *cache_key,
                m,
                rot,
                bot,
                tp,
                |fi| {
                    eval_field(
                        state,
                        *selection,
                        EvalContext::on(ectx.geo, AttrDomainIr::Face, fi),
                    )
                    .as_bool()
                },
                |ci| {
                    eval_field(
                        state,
                        *uv,
                        EvalContext::on(ectx.geo, AttrDomainIr::Corner, ci),
                    )
                    .as_vec3()
                    .truncate()
                },
            ))
        }
        _ => FieldVal::Int(0),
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
                || "|_g: &FieldCtx<'_>, _i: usize| true".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Edge", "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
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
                || "|_g: &FieldCtx<'_>, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", dom_tok, "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
                },
            );
            let base_off = offset.map_or_else(
                || format!("bevy_blender_nodes::core::domain::mesh_topology::domain_normal(&g.points, {dom_tok}, i)"),
                |r| call_field_as(r, kinds, RustValKind::Vec3, "g", dom_tok, "i"),
            );
            let scale = call_field_as(*offset_scale, kinds, RustValKind::Float, "g", dom_tok, "i");
            let off_fn = format!("|g: &FieldCtx<'_>, i: usize| ({base_off}) * ({scale})");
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
                || "|_g: &FieldCtx<'_>, _i: usize| true".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Face", "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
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
            quality,
            uv_smooth,
            boundary_smooth,
        } => {
            let ec = edge_crease.map_or_else(
                || "|_g: &FieldCtx<'_>, _i: usize| 0.0_f32".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Float, "g", "AttrDomainIr::Edge", "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
                },
            );
            let vc = vert_crease.map_or_else(
                || "|_g: &FieldCtx<'_>, _i: usize| 0.0_f32".to_string(),
                |r| {
                    let c = call_field_as(
                        r,
                        kinds,
                        RustValKind::Float,
                        "g",
                        "AttrDomainIr::Point",
                        "i",
                    );
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
                },
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::subdivision_surface((*reg_{0}).clone(), {1}, ({2}).then_some({3}), bevy_blender_nodes::core::domain::mesh_ops::SubdivUvSmooth::{uv_smooth:?}, bevy_blender_nodes::core::domain::mesh_ops::SubdivBoundarySmooth::{boundary_smooth:?}, {ec}, {vc}))",
                mesh.0,
                scalar(*level, RustValKind::Int),
                scalar(*limit_surface, RustValKind::Bool),
                scalar(*quality, RustValKind::Int),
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
                || "|_g: &FieldCtx<'_>, _i: usize| true".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Bool, "g", dom_tok, "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
                },
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::mesh_to_curve((*reg_{0}).clone(), bevy_blender_nodes::core::domain::mesh_ops::MeshToCurveMode::{mode:?}, {sel}))",
                mesh.0
            )
        }
        MeshOpInstr::MeshBoolean(op) => super::mesh_boolean::emit(kinds, op),
        MeshOpInstr::MeshBevel(op) => super::mesh_bevel::emit(kinds, op),
        MeshOpInstr::ConvexHull { geo } => {
            format!("Arc::new(convex_hull((*reg_{}).clone()))", geo.0)
        }
        MeshOpInstr::SetMeshNormal { .. } => emit_set_mesh_normal_expr(kinds, op),
        MeshOpInstr::EdgePathsToCurves {
            mesh,
            start_vertices,
            next_vertex,
        } => {
            let sv = call_field_as(
                *start_vertices,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Point",
                "vi",
            );
            let nv = call_field_as(
                *next_vertex,
                kinds,
                RustValKind::Int,
                "g",
                "AttrDomainIr::Point",
                "vi",
            );
            format!(
                "Arc::new(bevy_blender_nodes::core::domain::mesh_ops::edge_paths_to_curves((*reg_{0}).clone(), |g: &FieldCtx<'_>, vi: usize| {sv}, |g: &FieldCtx<'_>, vi: usize| {nv}))",
                mesh.0
            )
        }
    }
}

fn emit_set_mesh_normal_expr(kinds: &[RustValKind], op: &MeshOpInstr) -> String {
    let MeshOpInstr::SetMeshNormal {
        mesh,
        mode,
        domain,
        remove_custom,
        edge_sharpness,
        face_sharpness,
        custom_normal,
    } = op
    else {
        return String::new();
    };
    let m = mesh.0;
    match mode {
        SetMeshNormalMode::Sharpness => {
            let rm = remove_custom.map_or_else(
                || "true".to_string(),
                |r| call_scalar_as(r, kinds, RustValKind::Bool),
            );
            let es = edge_sharpness.map_or_else(
                || "|_g: &FieldCtx<'_>, _i: usize| false".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Edge", "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
                },
            );
            let fs = face_sharpness.map_or_else(
                || "|_g: &FieldCtx<'_>, _i: usize| false".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Face", "i");
                    format!("|g: &FieldCtx<'_>, i: usize| {c}")
                },
            );
            format!("Arc::new(set_mesh_normal_sharpness((*reg_{m}).clone(), {rm}, {es}, {fs}))")
        }
        SetMeshNormalMode::Free => {
            let dom = domain_tokens(*domain);
            let cn = custom_normal.map_or_else(
                || "|_g: &FieldCtx<'_>, _d: AttrDomainIr, _i: usize| Vec3::Z".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Vec3, "g", "d", "i");
                    format!("|g: &FieldCtx<'_>, d: AttrDomainIr, i: usize| {c}")
                },
            );
            format!("Arc::new(set_mesh_normal_free((*reg_{m}).clone(), {dom}, {cn}))")
        }
        SetMeshNormalMode::TangentSpace => {
            let cn = custom_normal.map_or_else(
                || "|_g: &FieldCtx<'_>, _d: AttrDomainIr, _i: usize| Vec3::Z".to_string(),
                |r| {
                    let c = call_field_as(r, kinds, RustValKind::Vec3, "g", "d", "i");
                    format!("|g: &FieldCtx<'_>, d: AttrDomainIr, i: usize| {c}")
                },
            );
            format!("Arc::new(set_mesh_normal_tangent_space((*reg_{m}).clone(), {cn}))")
        }
    }
}

fn emit_weighted_topo_call(
    kinds: &[RustValKind],
    fn_name: &str,
    index: GeoReg,
    weights: Option<GeoReg>,
    sort_index: GeoReg,
    is_total: bool,
    weight_dom_tok: &str,
) -> String {
    let idx = call_field_as(index, kinds, RustValKind::Int, "g", "dom", "i");
    let si = call_field_as(sort_index, kinds, RustValKind::Int, "g", "dom", "i");
    let sel = usize::from(is_total);
    let wf_bind = weights.map_or_else(
        || "()".to_string(),
        |r| {
            let c = call_field_as(r, kinds, RustValKind::Float, "g", weight_dom_tok, "k");
            format!("let _wf = |k: usize| {c}")
        },
    );
    let wf_arg = if weights.is_some() {
        "Some(&_wf as &dyn Fn(usize) -> f32)"
    } else {
        "None"
    };
    format!(
        "{{ {wf_bind}; bevy_blender_nodes::core::domain::mesh_topology::{fn_name}(&g.points, {idx}, {si}, {wf_arg}).{sel} }}"
    )
}

/// Emits a Rust SSA expression body evaluating `op` on `(g: &GeoData, dom: AttrDomainIr, i: usize)`.
#[allow(clippy::too_many_lines)]
pub(crate) fn emit_mesh_topo_body(kinds: &[RustValKind], op: &MeshTopoInstr) -> String {
    let field = |r: GeoReg, kind: RustValKind| call_field_as(r, kinds, kind, "g", "dom", "i");
    match op {
        MeshTopoInstr::CornersOfEdge {
            edge_index,
            weights,
            sort_index,
            is_total,
        } => emit_weighted_topo_call(
            kinds,
            "corners_of_edge",
            *edge_index,
            *weights,
            *sort_index,
            *is_total,
            "AttrDomainIr::Corner",
        ),
        MeshTopoInstr::CornersOfFace {
            face_index,
            weights,
            sort_index,
            is_total,
        } => emit_weighted_topo_call(
            kinds,
            "corners_of_face",
            *face_index,
            *weights,
            *sort_index,
            *is_total,
            "AttrDomainIr::Corner",
        ),
        MeshTopoInstr::CornersOfVertex {
            vert_index,
            weights,
            sort_index,
            is_total,
        } => emit_weighted_topo_call(
            kinds,
            "corners_of_vertex",
            *vert_index,
            *weights,
            *sort_index,
            *is_total,
            "AttrDomainIr::Corner",
        ),
        MeshTopoInstr::EdgesOfCorner {
            corner_index,
            is_previous,
        } => {
            let ci = field(*corner_index, RustValKind::Int);
            let sel = usize::from(*is_previous);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::edges_of_corner(&g.points, {ci}).{sel}"
            )
        }
        MeshTopoInstr::EdgesOfVertex {
            vert_index,
            weights,
            sort_index,
            is_total,
        } => emit_weighted_topo_call(
            kinds,
            "edges_of_vertex",
            *vert_index,
            *weights,
            *sort_index,
            *is_total,
            "AttrDomainIr::Edge",
        ),
        MeshTopoInstr::FaceOfCorner {
            corner_index,
            is_index_in_face,
        } => {
            let ci = field(*corner_index, RustValKind::Int);
            let sel = usize::from(*is_index_in_face);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::face_of_corner_query(&g.points, {ci}).{sel}"
            )
        }
        MeshTopoInstr::OffsetCornerInFace {
            corner_index,
            offset,
        } => {
            let ci = field(*corner_index, RustValKind::Int);
            let off = field(*offset, RustValKind::Int);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::offset_corner_in_face(&g.points, {ci}, {off})"
            )
        }
        MeshTopoInstr::VertexOfCorner { corner_index } => {
            let ci = field(*corner_index, RustValKind::Int);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::vertex_of_corner(&g.points, {ci})"
            )
        }
        MeshTopoInstr::MeshIsland { is_count } => {
            let sel = usize::from(*is_count);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::mesh_island(&g.points, dom, i).{sel}"
            )
        }
        MeshTopoInstr::EdgesToFaceGroups {
            boundary_edges,
            cache_key,
        } => {
            let b_fn = boundary_edges.map_or_else(
                || "|_ei: usize| true".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Edge", "ei");
                    format!("|ei: usize| {c}")
                },
            );
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::edges_to_face_groups(&g.points, dom, i, {cache_key}_u64, {b_fn})"
            )
        }
        MeshTopoInstr::FaceGroupBoundaries {
            face_set,
            cache_key,
        } => {
            let fs_fn = face_set.map_or_else(
                || "|_fi: usize| 0_i32".to_string(),
                |r| {
                    let c =
                        call_field_as(r, kinds, RustValKind::Int, "g", "AttrDomainIr::Face", "fi");
                    format!("|fi: usize| {c}")
                },
            );
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::face_group_boundaries(&g.points, dom, i, {cache_key}_u64, {fs_fn})"
            )
        }
        MeshTopoInstr::ShortestEdgePaths {
            end_vertex,
            edge_cost,
            is_cost,
            cache_key,
        } => {
            let ev = call_field_as(
                *end_vertex,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Point",
                "vi",
            );
            let ec = call_field_as(
                *edge_cost,
                kinds,
                RustValKind::Float,
                "g",
                "AttrDomainIr::Edge",
                "ei",
            );
            let sel = usize::from(*is_cost);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::shortest_edge_paths(&g.points, dom, i, {cache_key}_u64, |vi: usize| {ev}, |ei: usize| {ec}).{sel}"
            )
        }
        MeshTopoInstr::EdgePathsToSelection {
            start_vertices,
            next_vertex,
            cache_key,
        } => {
            let sv = call_field_as(
                *start_vertices,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Point",
                "vi",
            );
            let nv = call_field_as(
                *next_vertex,
                kinds,
                RustValKind::Int,
                "g",
                "AttrDomainIr::Point",
                "vi",
            );
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::edge_paths_to_selection(&g.points, dom, i, {cache_key}_u64, |vi: usize| {sv}, |vi: usize| {nv})"
            )
        }
        MeshTopoInstr::ClusterByConnected {
            selection,
            position,
            distance,
            cache_key,
        } => {
            let sel = call_field_as(
                *selection,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Edge",
                "ei",
            );
            let pos = call_field_as(
                *position,
                kinds,
                RustValKind::Vec3,
                "g",
                "AttrDomainIr::Point",
                "vi",
            );
            let dist = call_scalar_as(*distance, kinds, RustValKind::Float);
            format!(
                "bevy_blender_nodes::core::domain::mesh_topology::cluster_by_connected(&g.points, dom, i, {cache_key}_u64, {dist}, |ei: usize| {sel}, |vi: usize| {pos})"
            )
        }
        MeshTopoInstr::ClusterByDistance {
            selection,
            group_id,
            position,
            distance,
            cache_key,
        } => {
            let sel = call_field_as(*selection, kinds, RustValKind::Bool, "g", "dom", "k");
            let grp = call_field_as(*group_id, kinds, RustValKind::Int, "g", "dom", "k");
            let pos = call_field_as(*position, kinds, RustValKind::Vec3, "g", "dom", "k");
            let dist = call_scalar_as(*distance, kinds, RustValKind::Float);
            format!(
                "g.cluster_by_distance(dom, i, {cache_key}_u64, {dist}, |k: usize| {sel}, |k: usize| {grp}, |k: usize| {pos})"
            )
        }
        other => emit_uv_topo_body(kinds, other),
    }
}

fn emit_uv_topo_body(kinds: &[RustValKind], op: &MeshTopoInstr) -> String {
    match op {
        MeshTopoInstr::UvTangent {
            uv,
            method,
            cache_key,
        } => {
            let uv_c = call_field_as(
                *uv,
                kinds,
                RustValKind::Vec3,
                "g",
                "AttrDomainIr::Corner",
                "ci",
            );
            format!(
                "bevy_blender_nodes::core::domain::uv_ops::uv_tangent(&g.points, dom, i, {cache_key}_u64, UvTangentMethod::{method:?}, |ci: usize| {{ let v = {uv_c}; Vec2::new(v.x, v.y) }})"
            )
        }
        MeshTopoInstr::UvUnwrap {
            selection,
            seam,
            margin,
            method,
            cache_key,
        } => {
            let sel = call_field_as(
                *selection,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Face",
                "fi",
            );
            let seam_e = call_field_as(
                *seam,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Edge",
                "ei",
            );
            let m = call_scalar_as(*margin, kinds, RustValKind::Float);
            format!(
                "bevy_blender_nodes::core::domain::uv_ops::uv_unwrap(&g.points, dom, i, {cache_key}_u64, {m}, UvUnwrapMethod::{method:?}, |fi: usize| {sel}, |ei: usize| {seam_e})"
            )
        }
        MeshTopoInstr::UvPackIslands {
            uv,
            selection,
            margin,
            rotate,
            bottom,
            top,
            cache_key,
        } => {
            let sel = call_field_as(
                *selection,
                kinds,
                RustValKind::Bool,
                "g",
                "AttrDomainIr::Face",
                "fi",
            );
            let uv_c = call_field_as(
                *uv,
                kinds,
                RustValKind::Vec3,
                "g",
                "AttrDomainIr::Corner",
                "ci",
            );
            let m = call_scalar_as(*margin, kinds, RustValKind::Float);
            let rot = call_scalar_as(*rotate, kinds, RustValKind::Bool);
            let bot = call_scalar_as(*bottom, kinds, RustValKind::Vec3);
            let tp = call_scalar_as(*top, kinds, RustValKind::Vec3);
            format!(
                "bevy_blender_nodes::core::domain::uv_ops::uv_pack_islands(&g.points, dom, i, {cache_key}_u64, {m}, {rot}, Vec2::new({bot}.x, {bot}.y), Vec2::new({tp}.x, {tp}.y), |fi: usize| {sel}, |ci: usize| {{ let v = {uv_c}; Vec2::new(v.x, v.y) }})"
            )
        }
        _ => "0_i32".to_string(),
    }
}
