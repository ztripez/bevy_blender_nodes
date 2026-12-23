//! `build_vmesh`: the new vertices and faces that replace each beveled vertex.

use super::emesh::EMesh;
use super::profile;
use super::rep_face::{self, CornerRule};
use super::state::Ctx;
use super::types::{BevVert, MeshKind, VMesh};
use super::{adj, pipe, rings};

/// Ring corners of the center polygon: (mesh vertex, rep face, snap edge).
fn center_ring(emesh: &EMesh, bv: &BevVert, rule: &CornerRule) -> Vec<(i32, i32, i32)> {
    let vm = &bv.vmesh;
    let ns = vm.seg;
    let mut out = Vec::new();
    for b in bv.ring() {
        let i = bv.bounds[b].index;
        let v0 = vm.at(i, 0, 0).v;
        let (rep, snap) = rule.bound_corner(emesh, bv, b, v0);
        out.push((v0, rep, snap));
        if bv.bounds[b].ebev.is_none() || ns <= 1 {
            continue;
        }
        for k in 1..ns {
            let pv = vm.at(i, 0, k).v;
            if !rule.seam {
                out.push((pv, rep_face::boundvert_rep_face(bv, b).0, -1));
            } else if rule.e1 >= 0 && rule.e2 >= 0 {
                let snap = if k < ns / 2 {
                    -1
                } else {
                    rep_face::find_closer_edge(emesh, emesh.vert_position(pv), rule.e1, rule.e2)
                };
                out.push((pv, rule.frep, snap));
            } else {
                out.push((pv, rule.frep, -1));
            }
        }
    }
    out
}

/// `bevel_build_poly`.
fn bevel_build_poly(ctx: &Ctx, emesh: &mut EMesh, bv: &BevVert) -> i32 {
    let frep = rep_face::frep_for_center_poly(ctx, emesh, bv);
    let rule = CornerRule::new(emesh, bv, frep);
    let ring = center_ring(emesh, bv, &rule);
    if ring.len() < 3 {
        return -1;
    }
    let verts: Vec<i32> = ring.iter().map(|c| c.0).collect();
    let reps: Vec<i32> = ring.iter().map(|c| c.1).collect();
    let snaps: Vec<i32> = ring.iter().map(|c| c.2).collect();
    let f = emesh.face_create(&verts, frep);
    emesh.face_set_corner_reps(f, &reps, &snaps);
    f
}

/// `bevel_build_trifan`: a fan of triangles from the last ring vertex.
fn bevel_build_trifan(ctx: &Ctx, emesh: &mut EMesh, bv: &BevVert) {
    let frep = if bv.any_seam {
        rep_face::frep_for_center_poly(ctx, emesh, bv)
    } else {
        -1
    };
    let rule = CornerRule::new(emesh, bv, frep);
    let vm = &bv.vmesh;
    let ns = vm.seg;
    let mut ring = Vec::new();
    for b in bv.ring() {
        let i = bv.bounds[b].index;
        let v0 = vm.at(i, 0, 0).v;
        let (rep, snap) = rule.bound_corner(emesh, bv, b, v0);
        ring.push((v0, rep, snap));
        if bv.bounds[b].ebev.is_some() && ns > 1 {
            for k in 1..ns {
                let rep = if rule.seam {
                    frep
                } else {
                    rep_face::boundvert_rep_face(bv, b).0
                };
                ring.push((vm.at(i, 0, k).v, rep, -1));
            }
        }
    }
    if ring.len() < 3 {
        return;
    }
    let fan = ring.len() - 1;
    for i in 0..fan - 1 {
        let tri = [ring[fan], ring[i], ring[i + 1]];
        let example = if frep >= 0 { frep } else { tri[1].1 };
        let f = emesh.face_create(&[tri[0].0, tri[1].0, tri[2].0], example);
        emesh.face_set_corner_reps(
            f,
            &[tri[0].1, tri[1].1, tri[2].1],
            &[tri[0].2, tri[1].2, tri[2].2],
        );
    }
}

/// `bevel_vert_two_edges`: vertex bevel of a vertex with two edges.
fn bevel_vert_two_edges(ctx: &Ctx, emesh: &mut EMesh, bv: &mut BevVert) {
    let ns = bv.vmesh.seg;
    let v2 = bv.vmesh.at(1, 0, 0).v;
    if ns > 1 {
        let b0 = bv.vmesh.boundstart;
        let mut pro = std::mem::take(&mut bv.bounds[b0].profile);
        pro.super_r = ctx.pro_super_r;
        pro.start = bv.vmesh.at(0, 0, 0).co;
        pro.end = bv.vmesh.at(1, 0, 0).co;
        pro.middle = emesh.src.positions[bv.v as usize];
        pro.plane_co = bevy_math::Vec3::ZERO;
        pro.plane_no = bevy_math::Vec3::ZERO;
        pro.proj_dir = bevy_math::Vec3::ZERO;
        profile::calculate_profile(ctx, &mut pro, false);
        for k in 1..ns {
            let co = profile::get_profile_point(ctx, &pro, k, ns);
            let nv = emesh.vert_create(co, bv.v);
            *bv.vmesh.at_mut(0, 0, k) = super::types::NewVert { v: nv, co };
        }
        bv.bounds[b0].profile = pro;
        let end = *bv.vmesh.at(1, 0, 0);
        bv.vmesh.at_mut(0, 0, ns).co = end.co;
        bv.vmesh.at_mut(0, 0, ns).v = v2;
        for k in 1..ns {
            let src = *bv.vmesh.at(0, 0, k);
            *bv.vmesh.at_mut(1, 0, ns - k) = src;
        }
    }
    for k in 0..ns {
        let va = bv.vmesh.at(0, 0, k).v;
        let vb = bv.vmesh.at(0, 0, k + 1).v;
        if va >= 0 && vb >= 0 {
            emesh.edge_create(va, vb, -1);
        }
    }
}

/// Creates the boundary corner vertices and returns the two weld boundary vertices, if any.
fn create_bound_verts(
    emesh: &mut EMesh,
    bv: &mut BevVert,
    weld: bool,
) -> (Option<usize>, Option<usize>) {
    let (mut weld1, mut weld2) = (None, None);
    for b in bv.ring() {
        let i = bv.bounds[b].index;
        let co = bv.bounds[b].nv.co;
        let v = emesh.vert_create(co, bv.v);
        *bv.vmesh.at_mut(i, 0, 0) = super::types::NewVert { v, co };
        bv.bounds[b].nv.v = v;
        if weld && bv.bounds[b].ebev.is_some() {
            if weld1.is_none() {
                weld1 = Some(b);
            } else {
                weld2 = Some(b);
            }
        }
    }
    (weld1, weld2)
}

/// Fills the boundary arc vertices `(i, 0, 1..ns)` of non-ADJ vmeshes.
fn fill_bound_arcs(ctx: &Ctx, emesh: &mut EMesh, bv: &mut BevVert, weld: bool) {
    let n = bv.vmesh.count;
    let ns = bv.vmesh.seg;
    for b in bv.ring() {
        let i = bv.bounds[b].index;
        let next = bv.bnext(b);
        bv.vmesh.at_mut(i, 0, ns).co = bv.bounds[next].nv.co;
        bv.vmesh.at_mut(i, 0, ns).v = bv.bounds[next].nv.v;
        if bv.vmesh.mesh_kind == MeshKind::Adj {
            continue;
        }
        for k in 1..ns {
            if bv.bounds[b].ebev.is_some() {
                let co = profile::get_profile_point(ctx, &bv.bounds[b].profile, k, ns);
                bv.vmesh.at_mut(i, 0, k).co = co;
                if !weld {
                    bv.vmesh.at_mut(i, 0, k).v = emesh.vert_create(co, bv.v);
                }
            } else if n == 2 {
                let src = *bv.vmesh.at(1 - i, 0, ns - k);
                *bv.vmesh.at_mut(i, 0, k) = src;
            }
        }
    }
}

/// Blends the two profiles of a weld into one arc.
#[allow(clippy::float_cmp)]
fn build_weld(emesh: &mut EMesh, bv: &mut BevVert, w1: usize, w2: usize) {
    let ns = bv.vmesh.seg;
    let (i1, i2) = (bv.bounds[w1].index, bv.bounds[w2].index);
    let (r1, r2) = (bv.bounds[w1].profile.super_r, bv.bounds[w2].profile.super_r);
    for k in 1..ns {
        let v_w1 = bv.vmesh.at(i1, 0, k).co;
        let v_w2 = bv.vmesh.at(i2, 0, ns - k).co;
        let co = if r1 == profile::PRO_LINE_R && r2 != profile::PRO_LINE_R {
            v_w2
        } else if r2 == profile::PRO_LINE_R && r1 != profile::PRO_LINE_R {
            v_w1
        } else {
            (v_w1 + v_w2) * 0.5
        };
        let nv = emesh.vert_create(co, bv.v);
        *bv.vmesh.at_mut(i1, 0, k) = super::types::NewVert { v: nv, co };
    }
    for k in 1..ns {
        let src = *bv.vmesh.at(i1, 0, k);
        *bv.vmesh.at_mut(i2, 0, ns - k) = src;
    }
}

/// The `MeshKind::Adj` arm of `build_vmesh`: grid vertices, then the ring faces.
fn build_adj(ctx: &Ctx, emesh: &mut EMesh, bv: &mut BevVert) {
    let n = bv.vmesh.count;
    let ns = bv.vmesh.seg;
    #[allow(clippy::float_cmp)]
    let square_out = ctx.pro_super_r == profile::PRO_SQUARE_R
        && bv.selcount >= 3
        && ns % 2 == 0
        && ctx.custom_profile.is_empty();
    let vpipe = pipe::pipe_test(emesh, bv);
    let vm_adj = match vpipe {
        _ if square_out => pipe::square_out_adj_vmesh(emesh, bv),
        Some(vp) => pipe::pipe_adj_vmesh(ctx, emesh, bv, vp),
        None => adj::adj_vmesh(ctx, emesh, bv),
    };
    for i in 0..n {
        for j in 0..=ns / 2 {
            for k in 0..=ns {
                if (j == 0 && (k == 0 || k == ns)) || !bv.vmesh.is_canon(i, j, k) {
                    continue;
                }
                let co = vm_adj.at(i, j, k).co;
                let v = emesh.vert_create(co, bv.v);
                *bv.vmesh.at_mut(i, j, k) = super::types::NewVert { v, co };
            }
        }
    }
    bv.vmesh.copy_equiv_verts();
    rings::bevel_build_rings(ctx, emesh, bv);
}

/// `build_vmesh`.
pub(super) fn build_vmesh(ctx: &Ctx, emesh: &mut EMesh, bv: &mut BevVert) {
    let n = bv.vmesh.count;
    let ns = bv.vmesh.seg;
    let fresh = VMesh::new_adj(n, ns, bv.vmesh.boundstart);
    bv.vmesh.mesh = fresh.mesh;
    let weld = bv.selcount == 2 && n == 2;
    let (weld1, weld2) = create_bound_verts(emesh, bv, weld);
    if let (true, Some(w1), Some(w2)) = (weld, weld1, weld2) {
        profile::set_profile_params(ctx, emesh, bv, w1);
        profile::set_profile_params(ctx, emesh, bv, w2);
        let v_co = emesh.src.positions[bv.v as usize];
        profile::move_weld_profile_planes(bv, w1, w2, v_co);
    }
    profile::calculate_vm_profiles(ctx, emesh, bv);
    fill_bound_arcs(ctx, emesh, bv, weld);
    if weld {
        bv.vmesh.mesh_kind = MeshKind::None;
        if let (Some(w1), Some(w2)) = (weld1, weld2) {
            build_weld(emesh, bv, w1, w2);
        }
    }
    match bv.vmesh.mesh_kind {
        MeshKind::None => {
            if n == 2 && ctx.is_vertex_bevel() {
                bevel_vert_two_edges(ctx, emesh, bv);
            }
        }
        MeshKind::Poly => {
            bevel_build_poly(ctx, emesh, bv);
        }
        MeshKind::TriFan => bevel_build_trifan(ctx, emesh, bv),
        MeshKind::Adj => build_adj(ctx, emesh, bv),
    }
}
