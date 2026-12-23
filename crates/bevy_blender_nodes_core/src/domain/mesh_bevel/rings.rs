//! Faces of an ADJ vmesh: ring quads per sector, the center polygon for an odd segment count
//! and the mid-edge tags (`bevel_build_rings`).

use super::emesh::{EMesh, NewEdgeKind};
use super::rep_face;
use super::state::Ctx;
use super::types::BevVert;

/// Face choices of `bevel_build_rings` shared by every quad.
struct RingReps {
    /// Representative face of each sector.
    bndv: Vec<i32>,
    /// Odd edge bevels: does a sector's face win against the next sector's?
    beats_next: Vec<bool>,
    /// Odd edge bevels: representative of the center polygon.
    center: i32,
}

/// A bevel edge around a sector: source edge index and seam flag.
#[derive(Clone, Copy)]
struct SectorEdge {
    e: i32,
    seam: bool,
}

/// The bevel edges of the previous, current and next sector (`None` where absent).
#[derive(Clone, Copy)]
struct SectorEdges {
    prev: Option<SectorEdge>,
    cur: Option<SectorEdge>,
    next: Option<SectorEdge>,
}

/// Edge index, or -1.
fn edge(x: Option<SectorEdge>) -> i32 {
    x.map_or(-1, |s| s.e)
}

/// Edge index of a seam edge, or -1.
fn seam_edge(x: Option<SectorEdge>) -> i32 {
    x.filter(|s| s.seam).map_or(-1, |s| s.e)
}

/// `snap_edge_for_center_vmesh_vert`.
fn center_snap(i: usize, eprev: i32, enext: i32, reps: &RingReps) -> i32 {
    let n = reps.bndv.len();
    let (previ, nexti) = ((i + n - 1) % n, (i + 1) % n);
    if reps.beats_next[previ] && reps.bndv[previ] == reps.center {
        return eprev;
    }
    if !reps.beats_next[i] && reps.bndv[nexti] == reps.center {
        return enext;
    }
    -1
}

/// `snap_edges_for_vmesh_vert` for an odd segment count.
fn odd_snaps(i: usize, j: i32, k: i32, ns2: i32, e: [i32; 3], reps: &RingReps) -> [i32; 4] {
    let n = reps.bndv.len();
    let previ = (i + n - 1) % n;
    let mut se = [-1; 4];
    for (corner, s) in se.iter_mut().enumerate() {
        let jj = if corner < 2 { j } else { j + 1 };
        let kk = if corner == 0 || corner == 3 { k } else { k + 1 };
        *s = if jj < ns2 && kk == ns2 {
            if reps.beats_next[i] { -1 } else { e[1] }
        } else if jj < ns2 && kk == ns2 + 1 {
            if reps.beats_next[i] { e[1] } else { -1 }
        } else if jj == ns2 && kk < ns2 {
            if reps.beats_next[previ] { e[0] } else { -1 }
        } else if jj == ns2 && kk == ns2 {
            center_snap(i, e[0], e[1], reps)
        } else if jj == ns2 && kk == ns2 + 1 {
            center_snap((i + 1) % n, e[1], e[2], reps)
        } else {
            -1
        };
    }
    se
}

/// Face rep, per-corner reps and snap edges of the ring quad at `(i, j, k)`.
fn quad_reps(
    ctx: &Ctx,
    (i, j, k): (usize, i32, i32),
    ns2: i32,
    odd: bool,
    e: &SectorEdges,
    reps: &RingReps,
) -> (i32, [i32; 4], [i32; 4]) {
    let n = reps.bndv.len();
    let (f, f2) = (reps.bndv[i], reps.bndv[(i + 1) % n]);
    let mut se = [-1; 4];
    let mut cr = [-1; 4];
    if ctx.is_vertex_bevel() {
        if j < k {
            if k == ns2 && j == ns2 - 1 {
                se[2] = edge(e.next);
                se[3] = edge(e.cur);
            }
        } else if j == k {
            se[0] = edge(e.cur);
            se[2] = edge(e.cur);
            if !e.cur.is_some_and(|c| c.seam) {
                cr[3] = f;
            }
        }
        return (f2, cr, se);
    }
    let mut face_rep = f;
    if odd {
        let b = [seam_edge(e.prev), seam_edge(e.cur), seam_edge(e.next)];
        se = odd_snaps(i, j, k, ns2, b, reps);
        if k == ns2 {
            if e.cur.is_none_or(|c| c.seam) {
                face_rep = if reps.beats_next[i] { f } else { f2 };
            } else {
                cr[1] = f2;
                cr[2] = f2;
            }
        }
    } else {
        if k == ns2 - 1 {
            se[1] = edge(e.cur);
        }
        if j == ns2 - 1 && e.prev.is_some() {
            se[3] = edge(e.prev);
        }
        se[2] = if se[1] >= 0 { se[1] } else { se[3] };
    }
    (face_rep, cr, se)
}

/// The bevel edges of the sector of boundary vertex `b`.
fn sector_edges(ctx: &Ctx, bv: &BevVert, b: usize) -> SectorEdges {
    let pick = |b: usize| {
        let bnd = &bv.bounds[b];
        let eh = if ctx.is_vertex_bevel() {
            bnd.efirst
        } else {
            bnd.ebev
        };
        eh.map(|e| SectorEdge {
            e: bv.edges[e].e,
            seam: bv.edges[e].is_seam,
        })
    };
    SectorEdges {
        prev: pick(bv.bounds[b].prev),
        cur: pick(b),
        next: pick(bv.bounds[b].next),
    }
}

/// Sector representatives and, for odd edge bevels, the center tie-breaks.
fn ring_reps(ctx: &Ctx, emesh: &EMesh, bv: &BevVert, odd: bool) -> RingReps {
    let n = bv.vmesh.count as usize;
    let mut bndv = vec![-1; n];
    for b in bv.ring() {
        bndv[bv.bounds[b].index as usize] = rep_face::boundvert_rep_face(bv, b).0;
    }
    let mut beats_next = vec![false; n];
    let mut center = -1;
    if odd && !ctx.is_vertex_bevel() {
        center = rep_face::frep_for_center_poly(ctx, emesh, bv);
        let faces_num = emesh.src.faces_num();
        for i in 0..n {
            let pair = [bndv[i], bndv[(i + 1) % n]];
            beats_next[i] = rep_face::choose_rep_face(ctx, faces_num, &pair) == bndv[i];
        }
    }
    RingReps {
        bndv,
        beats_next,
        center,
    }
}

/// The ring quads of one sector; returns the center-vertex snap edge recorded for it.
fn sector_quads(ctx: &Ctx, emesh: &mut EMesh, bv: &BevVert, b: usize, reps: &RingReps) -> i32 {
    let vm = &bv.vmesh;
    let (ns2, odd) = (vm.seg / 2, vm.seg % 2 == 1);
    let i = bv.bounds[b].index;
    let edges = sector_edges(ctx, bv, b);
    let mut center_snap = -1;
    for j in 0..ns2 {
        for k in 0..ns2 + i32::from(odd) {
            let quad = [
                vm.at(i, j, k).v,
                vm.at(i, j, k + 1).v,
                vm.at(i, j + 1, k + 1).v,
                vm.at(i, j + 1, k).v,
            ];
            if quad.iter().any(|&v| v < 0) {
                continue;
            }
            let (face_rep, cr, se) = quad_reps(ctx, (i as usize, j, k), ns2, odd, &edges, reps);
            if odd && !ctx.is_vertex_bevel() && k == ns2 && j == ns2 - 1 {
                center_snap = se[3];
            }
            let face = emesh.face_create(&quad, face_rep);
            let any_snaps = se.iter().any(|&s| s >= 0);
            let any_reps = cr.iter().any(|&r| r >= 0);
            if any_snaps || any_reps {
                let reps_arg: &[i32] = if any_reps { &cr } else { &[] };
                let snaps_arg: &[i32] = if any_snaps { &se } else { &[] };
                emesh.face_set_corner_reps(face, reps_arg, snaps_arg);
            }
        }
    }
    center_snap
}

/// `bevel_build_rings`.
pub(super) fn bevel_build_rings(ctx: &Ctx, emesh: &mut EMesh, bv: &BevVert) {
    let vm = &bv.vmesh;
    let ns2 = vm.seg / 2;
    let odd = vm.seg % 2 == 1;
    let reps = ring_reps(ctx, emesh, bv, odd);
    let mut center_snaps = vec![-1; vm.count as usize];
    for b in bv.ring() {
        center_snaps[bv.bounds[b].index as usize] = sector_quads(ctx, emesh, bv, b, &reps);
    }
    if odd {
        let mut verts = Vec::new();
        let mut face_reps = Vec::new();
        let mut snaps = Vec::new();
        for b in bv.ring() {
            let ci = bv.bounds[b].index;
            verts.push(vm.at(ci, ns2, ns2).v);
            if ctx.is_vertex_bevel() {
                face_reps.push(-1);
                snaps.push(-1);
            } else {
                face_reps.push(if bv.any_seam {
                    reps.center
                } else {
                    reps.bndv[ci as usize]
                });
                snaps.push(center_snaps[ci as usize]);
            }
        }
        if verts.len() >= 3 {
            let face = emesh.face_create(&verts, reps.center);
            emesh.face_set_corner_reps(face, &face_reps, &snaps);
        }
    }
    for b in bv.ring() {
        let i = bv.bounds[b].index;
        for j in 0..ns2 {
            let (va, vb) = (vm.at(i, j, ns2).v, vm.at(i, j + 1, ns2).v);
            if va >= 0 && vb >= 0 {
                let e = emesh.find_edge(va, vb);
                if e >= 0 {
                    emesh.tag_edge_kind(e, NewEdgeKind::MidEdge);
                }
            }
        }
    }
}
