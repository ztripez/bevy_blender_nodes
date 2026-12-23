//! Edge ordering around a beveled vertex and `bevel_vert_construct`.

use super::emesh::EMesh;
use super::state::Ctx;
use super::types::{BevVert, EdgeHalf, VMesh};

/// `edges_face_connected_at_vert`.
fn edges_face_connected_at_vert(emesh: &EMesh, e1: i32, e2: i32) -> bool {
    let f2 = emesh.src.edge_to_face.get(e2);
    emesh
        .src
        .edge_to_face
        .get(e1)
        .iter()
        .any(|f| f2.contains(f))
}

/// `bev_ccw_test`: 1 when `a` then `b` run CCW in `f`, -1 when reversed, 0 without a face.
fn bev_ccw_test(emesh: &EMesh, a: i32, b: i32, f: i32) -> i32 {
    if f == -1 {
        return 0;
    }
    let corners = emesh.face_corners(f);
    let size = corners.len() as i32;
    let (mut ca, mut cb) = (-1, -1);
    for c in corners.clone() {
        if emesh.corner_edge(c) == a {
            ca = c - corners.start;
        }
        if emesh.corner_edge(c) == b {
            cb = c - corners.start;
        }
    }
    if ca == -1 || cb == -1 {
        return 0;
    }
    if (cb + 1) % size == ca { 1 } else { -1 }
}

fn is_used(bv: &BevVert, upto: usize, e: i32) -> bool {
    bv.edges[..upto].iter().any(|eh| eh.e == e)
}

fn excluded(bv: &BevVert, is_edge_bevel: bool, e: i32) -> bool {
    is_edge_bevel && bv.wire_edges.contains(&e)
}

/// `fast_bevel_edge_order`: the usual manifold-cap ordering, when it exists.
fn fast_bevel_edge_order(emesh: &EMesh, bv: &mut BevVert, is_edge_bevel: bool) -> bool {
    let ntot = bv.edgecount as usize;
    let mut e = bv.edges[0].e;
    if emesh.src.edge_to_face.get(e).is_empty() {
        return false;
    }
    for i in 1..ntot {
        let mut num_shared_face = 0;
        let mut first_suc = -1;
        for &e2 in emesh.src.vert_to_edge.get(bv.v) {
            if is_used(bv, i, e2) || excluded(bv, is_edge_bevel, e2) {
                continue;
            }
            let e_faces = emesh.src.edge_to_face.get(e);
            for f in emesh.src.edge_to_face.get(e2) {
                if e_faces.contains(f) {
                    num_shared_face += 1;
                    if first_suc == -1 {
                        first_suc = e2;
                    }
                }
            }
            if num_shared_face >= 3 {
                break;
            }
        }
        if num_shared_face == 1 || (i == 1 && num_shared_face == 2) {
            e = first_suc;
            bv.edges[i].e = e;
        } else {
            for eh in &mut bv.edges[1..i] {
                eh.e = -1;
            }
            return false;
        }
    }
    true
}

/// `bevel_edge_order_extend`: depth-first search for the longest face-connected path.
fn bevel_edge_order_extend(
    emesh: &EMesh,
    bv: &mut BevVert,
    i: usize,
    is_edge_bevel: bool,
) -> usize {
    let e = bv.edges[i].e;
    let mut sucs = Vec::new();
    for &e2 in emesh.src.vert_to_edge.get(bv.v) {
        if !is_used(bv, i + 1, e2)
            && !excluded(bv, is_edge_bevel, e2)
            && edges_face_connected_at_vert(emesh, e, e2)
        {
            sucs.push(e2);
        }
    }
    let mut bestj = i;
    let j = i;
    let mut save_path: Vec<i32> = Vec::new();
    for nexte in sucs {
        bv.edges[j + 1].e = nexte;
        let tryj = bevel_edge_order_extend(emesh, bv, j + 1, is_edge_bevel);
        if tryj > bestj
            || (tryj == bestj
                && edges_face_connected_at_vert(emesh, bv.edges[tryj].e, bv.edges[0].e))
        {
            bestj = tryj;
            save_path = bv.edges[j + 1..=bestj].iter().map(|eh| eh.e).collect();
        }
        for eh in &mut bv.edges[j + 1..=tryj] {
            eh.e = -1;
        }
    }
    if bestj > j {
        for (k, &e) in save_path.iter().enumerate() {
            bv.edges[j + 1 + k].e = e;
        }
    }
    bestj
}

/// Faces between consecutive edges where the fast ordering left none.
fn fill_missing_faces(emesh: &EMesh, bv: &mut BevVert) {
    let ntot = bv.edgecount as usize;
    for i in 0..ntot {
        let i2 = if i == ntot - 1 { 0 } else { i + 1 };
        let (e, e2) = (bv.edges[i].e, bv.edges[i2].e);
        if bv.edges[i].fnext != -1 || bv.edges[i2].fprev != -1 {
            continue;
        }
        let mut bestf = -1;
        let mut directional = false;
        let e2_faces = emesh.src.edge_to_face.get(e2);
        for &f in emesh.src.edge_to_face.get(e) {
            if !e2_faces.contains(&f) {
                continue;
            }
            for c in emesh.face_corners(f) {
                if emesh.corner_vert(c) != bv.v {
                    continue;
                }
                if emesh.corner_edge(c) == e {
                    bestf = f;
                    directional = true;
                    break;
                }
                if bestf == -1 {
                    bestf = f;
                }
            }
            if directional {
                break;
            }
        }
        if bestf != -1 {
            bv.edges[i].fnext = bestf;
            bv.edges[i2].fprev = bestf;
        }
    }
}

/// `find_bevel_edge_order`.
fn find_bevel_edge_order(emesh: &EMesh, bv: &mut BevVert, mut first_e: i32, is_edge_bevel: bool) {
    let mut i = 0usize;
    loop {
        bv.edges[i].e = first_e;
        if i == 0 && fast_bevel_edge_order(emesh, bv, is_edge_bevel) {
            break;
        }
        i = bevel_edge_order_extend(emesh, bv, i, is_edge_bevel) + 1;
        if i >= bv.edgecount as usize {
            break;
        }
        first_e = -1;
        for &e in emesh.src.vert_to_edge.get(bv.v) {
            if is_used(bv, i, e) || excluded(bv, is_edge_bevel, e) {
                continue;
            }
            if first_e == -1 {
                first_e = e;
            }
            if emesh.src.edge_to_face.get(e).len() == 1 {
                first_e = e;
                break;
            }
        }
    }
    fill_missing_faces(emesh, bv);
}

/// Counts of the edges around `v`: (selected, total, wire, first edge).
fn gather_edges(ctx: &Ctx, emesh: &EMesh, v: i32) -> (i32, i32, i32, i32) {
    let (mut nsel, mut tot_edges, mut tot_wire, mut first_e) = (0, 0, 0, -1);
    for &e in emesh.src.vert_to_edge.get(v) {
        let face_count = emesh.src.edge_to_face.get(e).len();
        if !ctx.is_vertex_bevel() && ctx.edge_selected[e as usize] {
            nsel += 1;
            if first_e == -1 {
                first_e = e;
            }
        }
        if face_count == 1 {
            first_e = e;
        }
        if face_count > 0 || ctx.is_vertex_bevel() {
            tot_edges += 1;
        }
        if face_count == 0 {
            tot_wire += 1;
        }
    }
    if first_e == -1
        && let Some(&e) = emesh.src.vert_to_edge.get(v).first()
    {
        first_e = e;
    }
    (nsel, tot_edges, tot_wire, first_e)
}

/// Reverses the ring when it winds clockwise as seen from the vertex normal side.
fn make_ccw(emesh: &EMesh, bv: &mut BevVert) {
    let tot = bv.edges.len();
    let mut sum = 0;
    for i in 0..tot {
        let (a, b) = (bv.edges[i].e, bv.edges[(i + 1) % tot].e);
        sum += bev_ccw_test(emesh, a, b, bv.edges[i].fnext);
    }
    if sum >= 0 {
        return;
    }
    bv.edges.reverse();
    for eh in &mut bv.edges {
        std::mem::swap(&mut eh.fprev, &mut eh.fnext);
    }
}

/// Links the ring and sets each edge half's offsets and seam flag.
fn link_edge_halves(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert) {
    let tot = bv.edges.len();
    let v = bv.v;
    for i in 0..tot {
        let eh = &mut bv.edges[i];
        eh.next = (i + 1) % tot;
        eh.prev = (i + tot - 1) % tot;
        let e = eh.e as usize;
        if eh.is_bev {
            if emesh.src.edges[e][0] == v {
                eh.offset_l = ctx.offsets[1][e];
                eh.offset_r = ctx.offsets[0][e];
            } else {
                eh.offset_l = ctx.offsets[2][e];
                eh.offset_r = ctx.offsets[3][e];
            }
        } else if ctx.is_vertex_bevel() {
            eh.offset_l = ctx.offsets[0][v as usize];
            eh.offset_r = 0.0;
        } else {
            eh.offset_l = 0.0;
            eh.offset_r = 0.0;
        }
        eh.offset_l_spec = eh.offset_l;
        eh.offset_r_spec = eh.offset_r;
        eh.is_seam = if eh.fprev != -1 && eh.fnext != -1 {
            !ctx.uv
                .contig_across_edge(&emesh.src, eh.e, eh.fprev, eh.fnext)
        } else {
            true
        };
    }
}

/// `bevel_vert_construct`: the `BevVert` of `v`, or `None` when `v` is not beveled.
pub(super) fn bevel_vert_construct(ctx: &Ctx, emesh: &EMesh, v: i32) -> Option<BevVert> {
    let (nsel, tot_edges, _, first_e) = gather_edges(ctx, emesh, v);
    if (nsel == 0 && !ctx.is_vertex_bevel()) || (tot_edges < 2 && ctx.is_vertex_bevel()) {
        return None;
    }
    let wire_edges = emesh
        .src
        .vert_to_edge
        .get(v)
        .iter()
        .copied()
        .filter(|&e| emesh.src.edge_to_face.get(e).is_empty())
        .collect();
    let mut bv = BevVert {
        v,
        edgecount: tot_edges,
        selcount: nsel,
        edges: vec![EdgeHalf::default(); tot_edges as usize],
        wire_edges,
        vmesh: VMesh {
            seg: ctx.segments,
            ..VMesh::default()
        },
        ..BevVert::default()
    };
    find_bevel_edge_order(emesh, &mut bv, first_e, !ctx.is_vertex_bevel());
    for eh in &mut bv.edges {
        if !ctx.is_vertex_bevel() && ctx.edge_selected[eh.e as usize] {
            eh.is_bev = true;
            eh.seg = ctx.segments;
        }
        eh.is_rev = emesh.edge_verts(eh.e)[1] == v;
    }
    if tot_edges > 1 {
        make_ccw(emesh, &mut bv);
    }
    link_edge_halves(ctx, emesh, &mut bv);
    Some(bv)
}
