//! Representative source faces and UV snap edges for new faces.

use super::emesh::EMesh;
use super::math::{self, AxisProj};
use super::state::Ctx;
use super::types::BevVert;
use bevy_math::{Vec2, Vec3};

/// `face_point_inside_test`.
fn face_point_inside_test(emesh: &EMesh, f: i32, co: Vec3) -> bool {
    let proj = AxisProj::new(emesh.src.face_normals[f as usize]);
    let verts: Vec<Vec2> = emesh
        .src
        .face_verts(f)
        .iter()
        .map(|&v| proj.project(emesh.src.positions[v as usize]))
        .collect();
    math::isect_point_poly(proj.project(co), &verts)
}

/// `get_incident_edges`: the two edges of face `f` at vertex `v`.
pub(super) fn get_incident_edges(emesh: &EMesh, f: i32, v: i32) -> (i32, i32) {
    let (mut e1, mut e2) = (-1, -1);
    if f < 0 {
        return (e1, e2);
    }
    for c in emesh.src.face(f) {
        let e = emesh.src.corner_edges[c as usize];
        let [a, b] = emesh.src.edges[e as usize];
        if a == v || b == v {
            if e1 < 0 {
                e1 = e;
            } else if e2 < 0 {
                e2 = e;
            }
        }
    }
    (e1, e2)
}

/// `find_face_internal_boundverts`: up to three boundary vertices inside face `f`.
pub(super) fn find_face_internal_boundverts(emesh: &EMesh, bv: &BevVert, f: i32) -> Vec<usize> {
    let mut out = Vec::new();
    if f < 0 {
        return out;
    }
    for b in bv.ring() {
        if face_point_inside_test(emesh, f, bv.bounds[b].nv.co) {
            out.push(b);
            if out.len() == 3 {
                break;
            }
        }
    }
    out
}

/// `projected_boundary_area`.
fn projected_boundary_area(emesh: &EMesh, bv: &BevVert, f: i32) -> f32 {
    let proj = AxisProj::new(emesh.src.face_normals[f as usize]);
    let (e1, e2) = get_incident_edges(emesh, f, bv.v);
    let unsnapped = find_face_internal_boundverts(emesh, bv, f);
    let p = &emesh.src.positions;
    let ev1 = emesh.src.edges[e1.max(0) as usize];
    let ev2 = emesh.src.edges[e2.max(0) as usize];
    let (e1v1, e1v2) = (p[ev1[0] as usize], p[ev1[1] as usize]);
    let (e2v1, e2v2) = (p[ev2[0] as usize], p[ev2[1] as usize]);
    let proj_co: Vec<Vec2> = bv
        .ring()
        .into_iter()
        .map(|b| {
            let co = bv.bounds[b].nv.co;
            if unsnapped.contains(&b) {
                return proj.project(co);
            }
            let snap1 = math::closest_to_line_segment(co, e1v1, e1v2);
            let snap2 = math::closest_to_line_segment(co, e2v1, e2v2);
            let d1 = math::dist_squared_to_line_segment(co, e1v1, e1v2);
            let d2 = math::dist_squared_to_line_segment(co, e2v1, e2v2);
            proj.project(if d1 <= d2 { snap1 } else { snap2 })
        })
        .collect();
    math::area_poly(&proj_co)
}

/// `choose_rep_face`: lexicographic choice by UV component, material, then face center.
pub(super) fn choose_rep_face(ctx: &Ctx, faces_num: i32, faces: &[i32]) -> i32 {
    let n = faces.len();
    if n == 0 {
        return -1;
    }
    let mut values = vec![[0.0f32; 6]; n];
    let mut viable = vec![false; n];
    let mut num_viable = 0;
    for (fi, &f) in faces.iter().enumerate() {
        if f < 0 || f >= faces_num {
            continue;
        }
        viable[fi] = true;
        num_viable += 1;
        let comp = ctx
            .uv
            .face_component
            .get(f as usize)
            .map_or(0.0, |&c| c as f32);
        let mat = ctx
            .material_index
            .as_ref()
            .map_or(0.0, |m| m.get(f as usize).copied().unwrap_or(0) as f32);
        let cent = ctx.face_centers[f as usize];
        values[fi] = [comp, 0.0, mat, cent.z, cent.x, cent.y];
    }
    if num_viable == 0 {
        return -1;
    }
    let mut best: Option<usize> = None;
    let mut vi = 0;
    while num_viable > 1 && vi < 6 {
        for fi in 0..n {
            if !viable[fi] || Some(fi) == best {
                continue;
            }
            let Some(b) = best else {
                best = Some(fi);
                continue;
            };
            if values[fi][vi] < values[b][vi] {
                best = Some(fi);
                for j in (0..fi).rev() {
                    if viable[j] {
                        viable[j] = false;
                        num_viable -= 1;
                    }
                }
            } else if values[fi][vi] > values[b][vi] {
                viable[fi] = false;
                num_viable -= 1;
            }
        }
        vi += 1;
    }
    faces[best.unwrap_or(0)]
}

/// `boundvert_rep_face`: (representative face, secondary face) around boundary vertex `b`.
pub(super) fn boundvert_rep_face(bv: &BevVert, b: usize) -> (i32, i32) {
    let v = &bv.bounds[b];
    let eh = |e: usize| &bv.edges[e];
    let mut frep2 = -1;
    let frep;
    if let (Some(ebev), Some(efirst)) = (v.ebev, v.efirst) {
        frep = eh(ebev).fprev;
        if eh(efirst).fprev != frep {
            frep2 = eh(efirst).fprev;
        }
    } else if let Some(efirst) = v.efirst {
        let elast = v.elast.unwrap_or(efirst);
        let (ef, el) = (eh(efirst), eh(elast));
        if ef.fprev >= 0 {
            frep = ef.fprev;
            if el.fnext != frep {
                frep2 = el.fnext;
            } else if ef.fnext != frep {
                frep2 = ef.fnext;
            } else if el.fprev != frep {
                frep2 = el.fprev;
            }
        } else if ef.fnext >= 0 {
            frep = ef.fnext;
            if el.fnext != frep {
                frep2 = el.fnext;
            }
        } else if el.fprev >= 0 {
            frep = el.fprev;
        } else {
            frep = ef.fprev;
        }
    } else if let Some(prev_last) = bv.bounds[v.prev].elast {
        let mut f = eh(prev_last).fnext;
        if let Some(next_first) = bv.bounds[v.next].efirst {
            if f >= 0 {
                frep2 = eh(next_first).fprev;
            } else {
                f = eh(next_first).fprev;
            }
        }
        frep = f;
    } else {
        frep = -1;
    }
    (frep, frep2)
}

/// `find_closer_edge`.
pub(super) fn find_closer_edge(emesh: &EMesh, co: Vec3, e1: i32, e2: i32) -> i32 {
    let d = |e: i32| {
        let [a, b] = emesh.edge_verts(e);
        math::dist_squared_to_line_segment(co, emesh.vert_position(a), emesh.vert_position(b))
    };
    if d(e1) <= d(e2) { e1 } else { e2 }
}

/// `frep_for_center_poly`.
pub(super) fn frep_for_center_poly(ctx: &Ctx, emesh: &EMesh, bv: &BevVert) -> i32 {
    let consider_all_faces = bv.selcount == 1;
    let faces_num = emesh.src.faces_num();
    let mut fchoices: Vec<i32> = Vec::new();
    let mut any_f = -1;
    for e in &bv.edges {
        if !e.is_bev && !consider_all_faces {
            continue;
        }
        let bmf = choose_rep_face(ctx, faces_num, &[e.fprev, e.fnext]);
        if bmf < 0 {
            continue;
        }
        if any_f < 0 {
            any_f = bmf;
        }
        if fchoices.contains(&bmf) {
            continue;
        }
        if ctx.uv.has_uv_maps && projected_boundary_area(emesh, bv, bmf) < 1e-4 {
            continue;
        }
        fchoices.push(bmf);
    }
    if fchoices.is_empty() {
        return any_f;
    }
    choose_rep_face(ctx, faces_num, &fchoices)
}

/// Per-corner face reps and snap edges of a vmesh center polygon (`bevel_build_poly`).
pub(super) struct CornerRule {
    pub frep: i32,
    pub seam: bool,
    pub e1: i32,
    pub e2: i32,
    pub unsnapped: Vec<usize>,
}

impl CornerRule {
    pub(super) fn new(emesh: &EMesh, bv: &BevVert, frep: i32) -> Self {
        let seam = bv.any_seam && frep >= 0;
        let (e1, e2) = if seam {
            get_incident_edges(emesh, frep, bv.v)
        } else {
            (-1, -1)
        };
        let unsnapped = if seam {
            find_face_internal_boundverts(emesh, bv, frep)
        } else {
            Vec::new()
        };
        Self {
            frep,
            seam,
            e1,
            e2,
            unsnapped,
        }
    }

    /// Rep and snap of a boundary corner at mesh vertex `vert` of boundary vertex `b`.
    pub(super) fn bound_corner(
        &self,
        emesh: &EMesh,
        bv: &BevVert,
        b: usize,
        vert: i32,
    ) -> (i32, i32) {
        if !self.seam {
            return (boundvert_rep_face(bv, b).0, -1);
        }
        if self.unsnapped.contains(&b) || self.e1 < 0 || self.e2 < 0 {
            return (self.frep, -1);
        }
        (
            self.frep,
            find_closer_edge(emesh, emesh.vert_position(vert), self.e1, self.e2),
        )
    }
}
