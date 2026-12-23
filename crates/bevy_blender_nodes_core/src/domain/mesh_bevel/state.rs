//! `BevelState`: parameters, selection, profile spacing and the construction records.

use super::emesh::EMesh;
use super::profile;
use super::types::{BevVert, ProfileSpacing};
use super::uv::UvInfo;
use super::{BevelAffect, BevelInput};
use bevy_math::{Vec2, Vec3};
use std::collections::{BTreeSet, HashMap};

/// Read-only bevel context: parameters and data fixed before construction starts.
#[derive(Debug)]
pub(super) struct Ctx {
    pub affect: BevelAffect,
    pub segments: i32,
    pub shape: f32,
    pub custom_profile: Vec<Vec2>,
    pub offsets: [Vec<f32>; 4],
    pub miter: Vec<bool>,
    pub spread: Vec<f32>,
    /// Beveled edges (edge mode, manifold only) by edge index.
    pub edge_selected: Vec<bool>,
    /// Beveled edges in ascending order.
    pub selected_edges: Vec<i32>,
    /// Affected vertices in ascending order.
    pub affected_verts: Vec<i32>,
    pub face_centers: Vec<Vec3>,
    pub pro_super_r: f32,
    pub pro_spacing: ProfileSpacing,
    pub uv: UvInfo,
    pub all_miters_on: bool,
    pub all_miters_off: bool,
    /// Face `material_index` values, when the attribute exists.
    pub material_index: Option<Vec<i32>>,
    /// Edge `uv_seam` values, when the attribute exists.
    pub uv_seam: Option<Vec<bool>>,
    /// Edge `sharp_edge` values, when the attribute exists.
    pub sharp_edge: Option<Vec<bool>>,
}

impl Ctx {
    pub(super) fn is_vertex_bevel(&self) -> bool {
        self.affect == BevelAffect::Vertices
    }
}

/// Per UV layer, per vertex: corners grouped by coincident UV.
pub(super) type UvVertMap = HashMap<i32, Vec<BTreeSet<i32>>>;

/// Mutable construction state.
#[derive(Debug)]
pub(super) struct State {
    pub ctx: Ctx,
    pub emesh: EMesh,
    pub bev_verts: Vec<BevVert>,
    pub vert_hash: HashMap<i32, usize>,
    pub uv_vert_maps: Vec<UvVertMap>,
    pub outer_edge_src_indices: Vec<i32>,
}

/// Affected vertices, beveled edges and affected faces' centers (`BevelState` constructor).
pub(super) fn init_ctx(emesh: &EMesh, input: &BevelInput, uv: UvInfo) -> Ctx {
    let src = &emesh.src;
    let verts_num = src.positions.len();
    let mut edge_selected = vec![false; src.edges.len()];
    let mut selected_edges = Vec::new();
    let mut vert_affected = vec![false; verts_num];
    match input.affect {
        BevelAffect::Vertices => {
            for (v, a) in vert_affected.iter_mut().enumerate() {
                *a = input.selection.get(v).copied().unwrap_or(false);
            }
        }
        BevelAffect::Edges => {
            for (e, (&[a, b], is_sel)) in src.edges.iter().zip(&mut edge_selected).enumerate() {
                let sel = input.selection.get(e).copied().unwrap_or(false);
                if sel && src.edge_to_face.get(e as i32).len() == 2 {
                    *is_sel = true;
                    selected_edges.push(e as i32);
                    vert_affected[a as usize] = true;
                    vert_affected[b as usize] = true;
                }
            }
        }
    }
    let affected_verts: Vec<i32> = (0..verts_num as i32)
        .filter(|&v| vert_affected[v as usize])
        .collect();
    let mut face_centers = vec![Vec3::ZERO; src.faces_num() as usize];
    for (f, center) in face_centers.iter_mut().enumerate() {
        let verts = src.face_verts(f as i32);
        if verts.iter().any(|&v| vert_affected[v as usize]) {
            *center = super::math::face_center(&src.positions, verts);
        }
    }
    let any_true = input.miter.iter().any(|&m| m);
    let any_false = input.miter.iter().any(|&m| !m);
    let mut ctx = Ctx {
        affect: input.affect,
        segments: input.segments,
        shape: input.shape,
        custom_profile: input.custom_profile.clone(),
        offsets: input.offsets.clone(),
        miter: input.miter.clone(),
        spread: input.spread.clone(),
        edge_selected,
        selected_edges,
        affected_verts,
        face_centers,
        pro_super_r: 0.0,
        pro_spacing: ProfileSpacing::default(),
        uv,
        all_miters_on: !input.miter.is_empty() && !any_false,
        all_miters_off: input.miter.is_empty() || !any_true,
        material_index: input.material_index.clone(),
        uv_seam: input.uv_seam.clone(),
        sharp_edge: input.sharp_edge.clone(),
    };
    initialize_profile_data(&mut ctx);
    if ctx.segments % 2 != 0 {
        ctx.uv.find_components(src);
    }
    ctx
}

/// `BevelState::initialize_profile_data`.
fn initialize_profile_data(ctx: &mut Ctx) {
    let shape = if ctx.shape > 0.0 { ctx.shape } else { 1e-20 };
    let psr = -std::f32::consts::LN_2 / shape.sqrt().ln();
    ctx.pro_super_r = psr;
    if ctx.shape >= 0.950 {
        ctx.pro_super_r = profile::PRO_SQUARE_R;
    } else if (psr - profile::PRO_CIRCLE_R).abs() < 1e-4 {
        ctx.pro_super_r = profile::PRO_CIRCLE_R;
    } else if (psr - profile::PRO_LINE_R).abs() < 1e-4 {
        ctx.pro_super_r = profile::PRO_LINE_R;
    } else if psr.abs() < 1e-4 {
        ctx.pro_super_r = profile::PRO_SQUARE_IN_R;
    }
    let custom = !ctx.custom_profile.is_empty();
    let mut spacing = ProfileSpacing::default();
    profile::set_profile_spacing(ctx, &mut spacing, custom);
    ctx.pro_spacing = spacing;
    if ctx.segments > 1 {
        ctx.pro_spacing.fullness = profile::find_profile_fullness(ctx);
    }
}
