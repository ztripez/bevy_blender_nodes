//! Edge strip faces along beveled edges, and rebuilt source faces around beveled vertices.

use super::emesh::{EMesh, NewEdgeKind, NewFaceKind};
use super::rep_face;
use super::state::{Ctx, State};
use super::types::BevVert;

/// `find_edge_half_for_edge`.
pub(super) fn find_edge_half(bv: &BevVert, e: i32) -> Option<usize> {
    bv.edges.iter().position(|eh| eh.e == e)
}

/// `bevvert_is_weld_cross`: four edges, two beveled opposite each other.
fn is_weld_cross(bv: &BevVert) -> bool {
    bv.edgecount == 4
        && bv.selcount == 2
        && ((bv.edges[0].is_bev && bv.edges[2].is_bev)
            || (bv.edges[1].is_bev && bv.edges[3].is_bev))
}

/// Face rep, corner reps and corner snaps of strip quad `k` (1-based) of `nseg`.
fn strip_quad_reps(
    k: i32,
    nseg: i32,
    f: (i32, i32),
    seam: Option<i32>,
    edge: i32,
) -> (i32, [i32; 4], [i32; 4]) {
    let (f1, f2) = f;
    let odd = nseg % 2 == 1;
    let mid = nseg / 2;
    let mut reps = [-1; 4];
    let mut snaps = [-1; 4];
    let center_adj_k = match seam {
        Some(choice) if nseg > 1 => {
            if choice == f1 {
                mid + 2
            } else {
                mid
            }
        }
        _ => -1,
    };
    let face_rep = if odd && k == mid + 1 {
        if let Some(choice) = seam {
            if choice == f1 {
                snaps[2] = edge;
                snaps[3] = edge;
            } else {
                snaps[0] = edge;
                snaps[1] = edge;
            }
            reps = [choice; 4];
            choice
        } else {
            reps = [f1, f1, f2, f2];
            f1
        }
    } else if odd && k == center_adj_k && seam.is_some() {
        if k == mid {
            snaps[2] = edge;
            snaps[3] = edge;
            f1
        } else {
            snaps[0] = edge;
            snaps[1] = edge;
            f2
        }
    } else if !odd && k == mid {
        snaps[2] = edge;
        snaps[3] = edge;
        f1
    } else if !odd && k == mid + 1 {
        snaps[0] = edge;
        snaps[1] = edge;
        f2
    } else if k <= mid {
        f1
    } else {
        f2
    };
    (face_rep, reps, snaps)
}

/// Arc edges of a weld-cross vertex take the edge before the beveled one as example.
fn weld_cross_attrs_copy(emesh: &mut EMesh, bv: &BevVert, vmindex: i32, e: usize, nseg: i32) {
    let e_prev = bv.edges[(e + 3) % 4].e;
    for i in 0..nseg {
        let va = bv.vmesh.at(vmindex, 0, i).v;
        let vb = bv.vmesh.at(vmindex, 0, i + 1).v;
        let arc = emesh.find_edge(va, vb);
        if arc >= 0 {
            emesh.edge_set_example(arc, e_prev);
        }
    }
}

/// `bevel_build_edge_polygons` for source edge `edge`.
pub(super) fn bevel_build_edge_polygons(state: &mut State, edge: i32) {
    let State {
        ctx,
        emesh,
        bev_verts,
        vert_hash,
        outer_edge_src_indices,
        ..
    } = state;
    if edge >= emesh.src.edges_num() || emesh.src.edge_to_face.get(edge).len() != 2 {
        return;
    }
    let [v1, v2] = emesh.edge_verts(edge);
    let (Some(&b1), Some(&b2)) = (vert_hash.get(&v1), vert_hash.get(&v2)) else {
        return;
    };
    let (bv1, bv2) = (&bev_verts[b1], &bev_verts[b2]);
    let (Some(e1), Some(e2)) = (find_edge_half(bv1, edge), find_edge_half(bv2, edge)) else {
        return;
    };
    let nseg = bv1.edges[e1].seg;
    let i1 = bv1.bounds[bv1.leftv(e1)].index;
    let i2 = bv2.bounds[bv2.leftv(e2)].index;
    let f = (bv1.edges[e1].fprev, bv1.edges[e1].fnext);
    let seam = (nseg % 2 == 1 && bv1.edges[e1].is_seam)
        .then(|| rep_face::choose_rep_face(ctx, emesh.src.faces_num(), &[f.0, f.1]));
    let v_bme1 = bv1.vmesh.at(i1, 0, 0).v;
    let v_bme2 = bv2.vmesh.at(i2, 0, nseg).v;
    let (mut prev1, mut prev2) = (v_bme1, v_bme2);
    for k in 1..=nseg {
        let next1 = bv1.vmesh.at(i1, 0, k).v;
        let next2 = bv2.vmesh.at(i2, 0, nseg - k).v;
        let (face_rep, reps, snaps) = strip_quad_reps(k, nseg, f, seam, edge);
        let face = emesh.face_create(&[prev1, prev2, next2, next1], face_rep);
        emesh.tag_last_face(NewFaceKind::EdgeFace);
        if nseg >= 2 && k == nseg / 2 {
            let mid_edge = emesh.find_edge(next1, next2);
            if mid_edge >= 0 {
                emesh.tag_edge_kind(mid_edge, NewEdgeKind::MidEdge);
            }
        }
        let any_reps = reps.iter().any(|&r| r >= 0);
        let any_snaps = snaps.iter().any(|&s| s >= 0);
        if any_reps || any_snaps {
            emesh.face_set_corner_reps(
                face,
                if any_reps { &reps } else { &[] },
                if any_snaps { &snaps } else { &[] },
            );
        }
        prev1 = next1;
        prev2 = next2;
    }
    let outer1 = emesh.find_edge(v_bme1, v_bme2);
    let outer2 = emesh.find_edge(prev2, prev1);
    if outer1 >= 0 {
        emesh.edge_set_example(outer1, edge);
        emesh.tag_edge_kind(outer1, NewEdgeKind::OuterEdge);
        outer_edge_src_indices.push(edge);
    }
    if outer2 >= 0 {
        emesh.edge_set_example(outer2, edge);
        emesh.tag_edge_kind(outer2, NewEdgeKind::OuterEdge);
        if outer2 != outer1 {
            outer_edge_src_indices.push(edge);
        }
    }
    if is_weld_cross(bv1) {
        weld_cross_attrs_copy(emesh, bv1, i1, e1, nseg);
    }
    if is_weld_cross(bv2) {
        weld_cross_attrs_copy(emesh, bv2, i2, e2, nseg);
    }
}

/// `count_ccw_edges_between`.
fn count_ccw_edges_between(bv: &BevVert, e1: usize, e2: usize) -> i32 {
    let mut count = 0;
    let mut e = e1;
    loop {
        if e == e2 {
            break;
        }
        e = bv.edges[e].next;
        count += 1;
        if e == e1 {
            break;
        }
    }
    count
}

/// Rebuilt face vertices with their source vertex and source edge (`vv`, `orig_v`, `orig_e`).
#[derive(Default)]
struct Ring {
    vv: Vec<i32>,
    orig_v: Vec<i32>,
    orig_e: Vec<i32>,
}

impl Ring {
    fn push(&mut self, v: i32, ov: i32, oe: i32) {
        self.vv.push(v);
        self.orig_v.push(ov);
        self.orig_e.push(oe);
    }
}

/// Appends the boundary arc of `bv` that replaces corner `(e_idx, e_prev_idx)` of face `f`.
fn push_vertex_arc(ring: &mut Ring, bv: &BevVert, f: i32, e_idx: i32, e_prev_idx: i32) {
    let (Some(e), Some(eprev)) = (find_edge_half(bv, e_idx), find_edge_half(bv, e_prev_idx)) else {
        return;
    };
    let bme = bv.edges[e].e;
    let go_ccw = if bv.edges[e].prev == eprev {
        if bv.edges[eprev].prev == e {
            bv.edges[e].fnext != f
        } else {
            true
        }
    } else if bv.edges[eprev].prev == e {
        false
    } else {
        count_ccw_edges_between(bv, eprev, e) < count_ccw_edges_between(bv, e, eprev)
    };
    let vm = &bv.vmesh;
    let (vstart, vend) = if go_ccw {
        (bv.rightv(eprev), bv.leftv(e))
    } else {
        (bv.leftv(eprev), bv.rightv(e))
    };
    ring.push(vm.at(bv.bounds[vstart].index, 0, 0).v, bv.v, bme);
    let mut v = vstart;
    while v != vend {
        if go_ccw {
            let i = bv.bounds[v].index;
            for k in 1..=vm.seg {
                let nv = vm.at(i, 0, k).v;
                if nv >= 0 {
                    ring.push(nv, bv.v, bme);
                }
            }
            v = bv.bounds[v].next;
        } else {
            let i = bv.bounds[bv.bounds[v].prev].index;
            for k in (0..vm.seg).rev() {
                let nv = vm.at(i, 0, k).v;
                if nv >= 0 {
                    ring.push(nv, bv.v, bme);
                }
            }
            v = bv.bounds[v].prev;
        }
    }
}

/// The source edge between the source vertices of consecutive ring entries.
fn cross_edge_example(emesh: &EMesh, ring: &Ring, i: usize) -> i32 {
    let n = ring.vv.len();
    let (a, b) = (ring.orig_v[i], ring.orig_v[(i + 1) % n]);
    if a == b {
        return ring.orig_e[i];
    }
    let e = emesh.find_edge(a, b);
    if e >= 0 && e < emesh.src.edges_num() {
        e
    } else {
        -1
    }
}

/// Seam and sharp fix-up of corner segments (consecutive edges from one source edge).
fn fix_corner_segments(ctx: &Ctx, emesh: &mut EMesh, ring: &Ring) {
    let n = ring.vv.len();
    let edges_num = emesh.src.edges_num();
    let flag = |col: &Option<Vec<bool>>, e: i32| {
        e >= 0
            && e < edges_num
            && col
                .as_ref()
                .is_some_and(|c| c.get(e as usize).copied().unwrap_or(false))
    };
    let mut bme_prev = ring.orig_e[n - 1];
    for k in 0..n {
        let oe = ring.orig_e[k];
        let new_edge = emesh.find_edge(ring.vv[k], ring.vv[(k + 1) % n]);
        if new_edge < 0 || oe < 0 {
            bme_prev = oe;
            continue;
        }
        if k < n - 1 && oe == ring.orig_e[k + 1] {
            if flag(&ctx.uv_seam, oe) && !flag(&ctx.uv_seam, bme_prev) {
                emesh.edge_set_seam_override(new_edge, 0);
            }
            if flag(&ctx.sharp_edge, oe) && !flag(&ctx.sharp_edge, bme_prev) {
                emesh.edge_set_sharp_override(new_edge, 0);
            }
        } else {
            bme_prev = oe;
        }
    }
}

/// `bev_rebuild_polygon`: the rebuilt face of source face `f`, or -1.
fn bev_rebuild_polygon(state: &mut State, f: i32) -> i32 {
    let State {
        ctx,
        emesh,
        bev_verts,
        vert_hash,
        ..
    } = state;
    let corners = emesh.src.face(f);
    let sz = corners.len();
    if sz < 3 {
        return -1;
    }
    let mut ring = Ring::default();
    let mut do_rebuild = false;
    for ci in 0..sz {
        let c = corners.start as usize + ci;
        let v = emesh.src.corner_verts[c];
        let e = emesh.src.corner_edges[c];
        let e_prev = emesh.src.corner_edges[corners.start as usize + (ci + sz - 1) % sz];
        if let Some(&b) = vert_hash.get(&v) {
            push_vertex_arc(&mut ring, &bev_verts[b], f, e, e_prev);
            do_rebuild = true;
        } else {
            ring.push(v, v, e);
        }
    }
    if !do_rebuild || ring.vv.len() < 3 {
        return -1;
    }
    let n = ring.vv.len();
    for i in 0..n {
        if ring.orig_v[i] != ring.orig_v[(i + 1) % n] {
            let example = emesh.find_edge(ring.orig_v[i], ring.orig_v[(i + 1) % n]);
            if example >= 0 && example < emesh.src.edges_num() {
                emesh.edge_create(ring.vv[i], ring.vv[(i + 1) % n], example);
            }
        }
    }
    let new_face = emesh.face_create(&ring.vv, f);
    for i in 0..n {
        let example = cross_edge_example(emesh, &ring, i);
        if example >= 0 {
            let new_edge = emesh.find_edge(ring.vv[i], ring.vv[(i + 1) % n]);
            if new_edge >= 0 {
                emesh.edge_set_example(new_edge, example);
            }
        }
    }
    fix_corner_segments(ctx, emesh, &ring);
    new_face
}

/// `bevel_rebuild_existing_polygons`: returns the rebuilt source faces.
pub(super) fn bevel_rebuild_existing_polygons(state: &mut State) -> Vec<i32> {
    let faces_num = state.emesh.src.faces_num();
    let mut rebuilt = vec![false; faces_num as usize];
    let mut out = Vec::new();
    let verts = state.ctx.affected_verts.clone();
    for v in verts {
        let corners = state.emesh.src.vert_to_corner.get(v).to_vec();
        for c in corners {
            let f = state.emesh.src.corner_to_face[c as usize];
            if f < faces_num && !rebuilt[f as usize] && bev_rebuild_polygon(state, f) >= 0 {
                rebuilt[f as usize] = true;
                out.push(f);
            }
        }
    }
    out
}
