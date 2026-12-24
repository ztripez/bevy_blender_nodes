//! Mesh Bevel (`GeometryNodeMeshBevel`), ported from Blender 5.2 `geometry/intern/mesh_bevel.cc`.
//!
//! The port keeps Blender's construction order so that vertex, edge, face and corner order of
//! the result match: surviving source elements come first, then new elements in creation order.
//! Pointers of the C++ records are indices (see the `types` module). Supported today: vertex and edge
//! bevels with any segment count and the superellipse profile, including miters. Custom
//! profiles are not ported yet; [`mesh_bevel_unsupported`] names them so lowering can reject
//! them instead of producing an approximate mesh.
//!
//! UV maps are the corner `Vec3` attributes whose Z is zero everywhere (imported `FLOAT2`
//! attributes) plus the table's primary `corner_uvs`. A genuine 3D corner vector attribute
//! with zero Z is treated as a UV map too, which only changes how its new corner values merge.

mod adj;
mod boundary;
mod cube;
mod emesh;
mod faces;
mod geom;
mod interp;
mod math;
mod mix;
mod order;
mod output;
mod pipe;
mod profile;
mod rep_face;
mod rings;
mod state;
mod types;
mod uv;
mod vmesh;

#[cfg(test)]
mod tests;

use super::{AttrColumn, GeoData, PointTable};
use crate::domain::AttributeMap;
use crate::domain::FieldCtx;
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec2;
use emesh::{EMesh, NewFaceKind, SrcMesh};
use serde::{Deserialize, Serialize};
use state::State;
use std::collections::HashMap;
use uv::{UvInfo, UvLayer, UvSource};

/// Which elements `GeometryNodeMeshBevel` bevels (`Affect Kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BevelAffect {
    /// Bevel selected vertices (`Offset` on the point domain).
    Vertices,
    /// Bevel selected manifold edges (four offsets on the edge domain).
    Edges,
}

/// Attribute names receiving the node's anonymous outputs.
#[derive(Debug, Clone, Default)]
pub struct BevelOutputNames {
    /// Face attribute for `Vertex Face`.
    pub vertex_face: Option<String>,
    /// Face attribute for `Edge Face`.
    pub edge_face: Option<String>,
    /// Edge attribute for `Outer Edge`.
    pub outer_edge: Option<String>,
    /// Edge attribute for `Mid Edge`.
    pub mid_edge: Option<String>,
}

/// Constant inputs of [`mesh_bevel`].
#[derive(Debug, Clone)]
pub struct MeshBevelParams {
    /// `Affect Kind`.
    pub affect: BevelAffect,
    /// `Segments`; below 1 the mesh is passed through unchanged.
    pub segments: i32,
    /// `Shape`.
    pub shape: f32,
    /// Evaluated `(x, y)` points of the `Profile` curve's first spline (empty for none).
    pub profile: Vec<Vec2>,
    /// Anonymous output attribute names.
    pub outputs: BevelOutputNames,
}

/// A field evaluated on a mesh component at an element index.
pub type ElementField<'a, T> = &'a dyn Fn(&FieldCtx<'_>, usize) -> T;

/// Field inputs of [`mesh_bevel`], each evaluated on the mesh component at an element index.
pub struct MeshBevelFields<'a> {
    /// `Selection`, on points (vertex bevel) or edges (edge bevel).
    pub selection: ElementField<'a, bool>,
    /// Edge bevel: `Start Left`, `Start Right`, `End Left`, `End Right Offset` on edges.
    /// Vertex bevel: only the first is used, as `Offset` on points.
    pub offsets: [ElementField<'a, f32>; 4],
    /// `Miter` on corners.
    pub miter: ElementField<'a, bool>,
    /// `Spread` on corners.
    pub spread: ElementField<'a, f32>,
}

/// Why a parameter set cannot be evaluated yet, or `None` when it is supported.
pub fn mesh_bevel_unsupported(params: &MeshBevelParams) -> Option<&'static str> {
    if !params.profile.is_empty() {
        return Some("a custom Profile curve is not ported yet");
    }
    None
}

/// Evaluated inputs of one bevel.
#[derive(Debug, Clone)]
pub(crate) struct BevelInput {
    pub affect: BevelAffect,
    pub segments: i32,
    pub shape: f32,
    pub custom_profile: Vec<Vec2>,
    pub selection: Vec<bool>,
    pub offsets: [Vec<f32>; 4],
    pub miter: Vec<bool>,
    pub spread: Vec<f32>,
    pub material_index: Option<Vec<i32>>,
    pub uv_seam: Option<Vec<bool>>,
    pub sharp_edge: Option<Vec<bool>>,
}

/// Bevels every mesh in `geo` (instances included), matching Blender 5.2.
#[must_use]
pub fn mesh_bevel(geo: GeoData, params: &MeshBevelParams, fields: &MeshBevelFields<'_>) -> GeoData {
    if params.segments < 1 || mesh_bevel_unsupported(params).is_some() {
        return geo;
    }
    geo.map_inline_geometry(|mut g| {
        if g.points.is_point_cloud || g.points.positions.is_empty() {
            return g;
        }
        let input = evaluate_input(&g, params, fields);
        if let Some(pt) = bevel_table(&g.points, &input, &params.outputs) {
            g.points = pt;
        }
        g
    })
}

fn evaluate_input(
    g: &GeoData,
    params: &MeshBevelParams,
    fields: &MeshBevelFields<'_>,
) -> BevelInput {
    let pt = &g.points;
    let (sel_len, nv, ne) = match params.affect {
        BevelAffect::Vertices => (pt.positions.len(), pt.positions.len(), 0),
        BevelAffect::Edges => (pt.edges.len(), pt.edges.len(), pt.edges.len()),
    };
    let g_fields = g.fields();
    let selection: Vec<bool> = (0..sel_len)
        .map(|i| (fields.selection)(&g_fields, i))
        .collect();
    let g_fields = g.fields();
    let eval = |f: &dyn Fn(&FieldCtx<'_>, usize) -> f32, n: usize| {
        (0..n).map(|i| f(&g_fields, i)).collect::<Vec<f32>>()
    };
    let offsets = [
        eval(fields.offsets[0], nv),
        eval(fields.offsets[1], ne),
        eval(fields.offsets[2], ne),
        eval(fields.offsets[3], ne),
    ];
    let corners = pt.face_corners.len();
    let col_int = |d, n: &str| match pt.attributes.column(d, n) {
        Some(AttrColumn::Int(v)) => Some(v.clone()),
        _ => None,
    };
    let col_bool = |d, n: &str| match pt.attributes.column(d, n) {
        Some(AttrColumn::Bool(v)) => Some(v.clone()),
        _ => None,
    };
    let g_fields = g.fields();
    BevelInput {
        affect: params.affect,
        segments: params.segments,
        shape: params.shape,
        custom_profile: params.profile.clone(),
        selection,
        offsets,
        miter: (0..corners).map(|i| (fields.miter)(&g_fields, i)).collect(),
        spread: (0..corners)
            .map(|i| (fields.spread)(&g_fields, i))
            .collect(),
        material_index: col_int(AttrDomainIr::Face, "material_index"),
        uv_seam: col_bool(AttrDomainIr::Edge, "uv_seam"),
        sharp_edge: col_bool(AttrDomainIr::Edge, "sharp_edge"),
    }
}

/// The source mesh of `pt` with Blender's corner edges.
fn src_mesh(pt: &PointTable) -> SrcMesh {
    let edges: Vec<[i32; 2]> = pt
        .edges
        .iter()
        .map(|&[a, b]| [a as i32, b as i32])
        .collect();
    let mut lookup = HashMap::with_capacity(edges.len());
    for (i, &[a, b]) in edges.iter().enumerate() {
        lookup.entry((a.min(b), a.max(b))).or_insert(i as i32);
    }
    let face_offsets: Vec<i32> = pt.face_offsets.iter().map(|&o| o as i32).collect();
    let corner_verts: Vec<i32> = pt.face_corners.iter().map(|&v| v as i32).collect();
    let mut corner_edges = vec![0i32; corner_verts.len()];
    for f in 0..face_offsets.len().saturating_sub(1) {
        let (s, e) = (face_offsets[f] as usize, face_offsets[f + 1] as usize);
        for c in s..e {
            let (a, b) = (
                corner_verts[c],
                corner_verts[if c + 1 == e { s } else { c + 1 }],
            );
            corner_edges[c] = lookup.get(&(a.min(b), a.max(b))).copied().unwrap_or(0);
        }
    }
    SrcMesh::new(
        pt.positions.clone(),
        edges,
        face_offsets,
        corner_verts,
        corner_edges,
    )
}

/// UV layers of `pt` (see the module notes).
fn uv_layers(pt: &PointTable) -> Vec<UvLayer> {
    let corners = pt.face_corners.len();
    let mut layers: Vec<UvLayer> = pt
        .attributes
        .iter()
        .filter_map(|((d, name), col)| match col {
            AttrColumn::Vec3(v)
                if *d == AttrDomainIr::Corner
                    && v.len() == corners
                    && v.iter().all(|p| p.z == 0.0) =>
            {
                Some(UvLayer {
                    source: UvSource::Attr(name.clone()),
                    values: v.iter().map(|p| p.truncate()).collect(),
                })
            }
            _ => None,
        })
        .collect();
    if corners > 0 && pt.corner_uvs.len() == corners {
        layers.push(UvLayer {
            source: UvSource::CornerUvs,
            values: pt
                .corner_uvs
                .iter()
                .map(|&uv| Vec2::from_array(uv))
                .collect(),
        });
    }
    layers
}

/// `mesh_bevel` on one mesh: the result, or `None` when the mesh is unchanged.
pub(crate) fn bevel_table(
    pt: &PointTable,
    input: &BevelInput,
    names: &BevelOutputNames,
) -> Option<PointTable> {
    if input.offsets.iter().all(|o| o.iter().all(|&x| x <= 0.0)) {
        return None;
    }
    if input.selection.iter().all(|&s| !s) {
        return None;
    }
    let mut emesh = EMesh::new(src_mesh(pt));
    let uv = UvInfo::new(uv_layers(pt));
    let ctx = state::init_ctx(&emesh, input, uv);
    if ctx.affected_verts.is_empty() {
        return None;
    }
    emesh.init_uv_storage(ctx.uv.layers.len());
    let mut state = State {
        uv_vert_maps: vec![HashMap::new(); ctx.uv.layers.len()],
        ctx,
        emesh,
        bev_verts: Vec::new(),
        vert_hash: HashMap::new(),
        outer_edge_src_indices: Vec::new(),
    };
    construct(&mut state);
    let weights = interp::compute_new_corner_weights(&state.emesh);
    if state.ctx.uv.has_uv_maps {
        interp::fill_new_corner_uvs(&mut state, &weights);
        interp::merge_uvs(&mut state);
    }
    Some(output::build_output(&state, &weights, pt, names))
}

/// Phases 1 to 3 of `mesh_bevel`: boundaries, vmeshes, edge strips and rebuilt faces.
fn construct(state: &mut State) {
    let verts = state.ctx.affected_verts.clone();
    for &v in &verts {
        if let Some(mut bv) = order::bevel_vert_construct(&state.ctx, &state.emesh, v) {
            boundary::build_boundary(&state.ctx, &state.emesh, &mut bv);
            state.vert_hash.insert(v, state.bev_verts.len());
            state.bev_verts.push(bv);
        }
    }
    for &v in &verts {
        let Some(&b) = state.vert_hash.get(&v) else {
            continue;
        };
        interp::determine_uv_vert_connectivity(state, v);
        let before = state.emesh.new_faces_num() as usize;
        vmesh::build_vmesh(&state.ctx, &mut state.emesh, &mut state.bev_verts[b]);
        for kind in &mut state.emesh.new_face_kinds[before..] {
            *kind = NewFaceKind::VertexFace;
        }
    }
    if !state.ctx.is_vertex_bevel() {
        for e in state.ctx.selected_edges.clone() {
            faces::bevel_build_edge_polygons(state, e);
        }
    }
    for f in faces::bevel_rebuild_existing_polygons(state) {
        state.emesh.face_kill(f);
    }
    for &v in &verts {
        state.emesh.vert_kill(v);
    }
}
