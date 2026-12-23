//! Boundary vertices of each beveled vertex (`build_boundary` and the miter adjustments).

use super::emesh::EMesh;
use super::geom::{self, Meet};
use super::math;
use super::profile;
use super::state::Ctx;
use super::types::{BevVert, MeshKind};
use bevy_math::Vec3;

/// `set_bound_vert_seams` (seam and sharp marking are off in the node).
fn set_bound_vert_seams(bv: &mut BevVert) {
    bv.any_seam = false;
    for b in bv.ring() {
        let mut any = false;
        let mut e = bv.bounds[b].efirst;
        while let Some(ei) = e {
            any |= bv.edges[ei].is_seam;
            if Some(ei) == bv.bounds[b].elast {
                break;
            }
            e = Some(bv.edges[ei].next);
        }
        bv.bounds[b].any_seam = any;
        bv.any_seam |= any;
    }
}

/// `offset_in_plane`: offset of edge half `e` perpendicular to it in the plane `plane_no`.
fn offset_in_plane(
    emesh: &EMesh,
    bv: &BevVert,
    e: usize,
    plane_no: Option<Vec3>,
    left: bool,
) -> Vec3 {
    let eh = &bv.edges[e];
    let ev = emesh.src.edges[eh.e as usize];
    let v = if eh.is_rev { ev[1] } else { ev[0] };
    let v_co = emesh.vert_position(v);
    let other_co = emesh.vert_position(geom::edge_other_vert(emesh, eh.e, v));
    let dir = math::normalize(other_co - v_co);
    let no = plane_no.unwrap_or_else(|| {
        if dir.x.abs() < dir.y.abs() {
            Vec3::X
        } else {
            Vec3::Y
        }
    });
    let fdir = if left {
        math::normalize(dir.cross(no))
    } else {
        math::normalize(no.cross(dir))
    };
    v_co + fdir * if left { eh.offset_l } else { eh.offset_r }
}

/// `build_boundary_vertex_only`.
fn build_boundary_vertex_only(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert) {
    for e in 0..bv.edges.len() {
        let co = geom::slide_dist(emesh, bv.edges[e].e, bv.v, bv.edges[e].offset_l);
        let b = bv.add_bound_vert(co);
        bv.bounds[b].efirst = Some(e);
        bv.bounds[b].elast = Some(e);
        bv.edges[e].leftv = Some(b);
        bv.edges[e].rightv = Some(b);
    }
    set_bound_vert_seams(bv);
    if ctx.segments % 2 == 1 && !bv.any_seam && !ctx.uv.contig_around_vert(&emesh.src, bv.v) {
        bv.any_seam = true;
    }
    bv.vmesh.mesh_kind = if bv.vmesh.count == 2 {
        MeshKind::None
    } else if ctx.segments == 1 {
        MeshKind::Poly
    } else {
        MeshKind::Adj
    };
}

fn face_normal_opt(emesh: &EMesh, f: i32) -> Option<Vec3> {
    (f != -1).then(|| emesh.src.face_normals[f as usize])
}

/// Terminal edge at a vertex with only two edges: an artificial triangle.
fn terminal_two_edges(emesh: &EMesh, bv: &mut BevVert, e: usize) {
    let (fprev, fnext) = (bv.edges[e].fprev, bv.edges[e].fnext);
    let no = face_normal_opt(emesh, fprev).or_else(|| face_normal_opt(emesh, fnext));
    let co1 = offset_in_plane(emesh, bv, e, no, true);
    let b = bv.add_bound_vert(co1);
    bv.bounds[b].efirst = Some(e);
    bv.bounds[b].elast = Some(e);
    bv.bounds[b].ebev = Some(e);
    bv.edges[e].leftv = Some(b);
    let no = face_normal_opt(emesh, fnext).or_else(|| face_normal_opt(emesh, fprev));
    let co2 = offset_in_plane(emesh, bv, e, no, false);
    let b = bv.add_bound_vert(co2);
    bv.bounds[b].efirst = Some(e);
    bv.bounds[b].elast = Some(e);
    bv.edges[e].rightv = Some(b);
    let next = bv.edges[e].next;
    let co_slide = geom::slide_dist(emesh, bv.edges[next].e, bv.v, bv.edges[e].offset_l);
    let b = bv.add_bound_vert(co_slide);
    bv.bounds[b].efirst = Some(next);
    bv.bounds[b].elast = Some(next);
    bv.edges[next].leftv = Some(b);
    bv.edges[next].rightv = Some(b);
    set_bound_vert_seams(bv);
}

/// Mesh kind of a terminal-edge vmesh with more than two edges.
fn terminal_mesh_kind(ctx: &Ctx, bv: &BevVert, efirst: usize) -> MeshKind {
    let vm = &bv.vmesh;
    if vm.count == 2 && bv.edgecount == 3 {
        return MeshKind::None;
    }
    if vm.count != 3 {
        return MeshKind::Poly;
    }
    let mut use_tri_fan = true;
    if !ctx.custom_profile.is_empty() {
        let pro = &bv.bounds[bv.leftv(efirst)].profile;
        let plane = math::plane_from_point_normal(pro.plane_co, pro.plane_no);
        let extra = bv.bnext(bv.rightv(efirst));
        if math::dist_squared_to_plane(bv.bounds[extra].nv.co, plane) < geom::BEVEL_EPSILON_BIG {
            use_tri_fan = false;
        }
    }
    if use_tri_fan {
        MeshKind::TriFan
    } else {
        MeshKind::Poly
    }
}

/// `build_boundary_terminal_edge`: only one beveled edge at the vertex.
fn build_boundary_terminal_edge(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert, efirst: usize) {
    if bv.edgecount == 2 {
        terminal_two_edges(emesh, bv, efirst);
        return;
    }
    let v = bv.v;
    let mut e = efirst;
    let meet = |bv: &BevVert, e: usize| Meet {
        e1: bv.edges[e].prev,
        e2: e,
        v,
        f: bv.edges[e].fprev,
        edges_between: false,
        e_in_plane: None,
    };
    let co1 = geom::offset_meet(emesh, bv, &meet(bv, e));
    let b = bv.add_bound_vert(co1);
    let prev = bv.edges[e].prev;
    bv.bounds[b].efirst = Some(prev);
    bv.bounds[b].elast = Some(e);
    bv.bounds[b].ebev = Some(e);
    bv.edges[e].leftv = Some(b);
    bv.edges[prev].leftv = Some(b);
    bv.edges[prev].rightv = Some(b);
    e = bv.edges[e].next;
    let co2 = geom::offset_meet(emesh, bv, &meet(bv, e));
    let b = bv.add_bound_vert(co2);
    let prev = bv.edges[e].prev;
    bv.bounds[b].efirst = Some(prev);
    bv.bounds[b].elast = Some(e);
    bv.edges[e].leftv = Some(b);
    bv.edges[e].rightv = Some(b);
    bv.edges[prev].rightv = Some(b);
    let mut d = bv.edges[efirst].offset_l_spec;
    if !ctx.custom_profile.is_empty() || ctx.shape < 0.25 {
        d *= 2.0f32.sqrt();
    }
    e = bv.edges[e].next;
    while bv.edges[e].next != efirst {
        let co = geom::slide_dist(emesh, bv.edges[e].e, v, d);
        let b = bv.add_bound_vert(co);
        bv.bounds[b].efirst = Some(e);
        bv.bounds[b].elast = Some(e);
        bv.edges[e].leftv = Some(b);
        bv.edges[e].rightv = Some(b);
        e = bv.edges[e].next;
    }
    let start = bv.vmesh.boundstart;
    profile::set_profile_params(ctx, emesh, bv, start);
    profile::move_profile_plane(
        &mut bv.bounds[start].profile,
        emesh.src.positions[v as usize],
    );
    set_bound_vert_seams(bv);
    bv.vmesh.mesh_kind = terminal_mesh_kind(ctx, bv, efirst);
}

/// `next_bev`: the first beveled edge half at or after `from` (default: the last one).
fn next_bev(bv: &BevVert, from: Option<usize>) -> Option<usize> {
    let from = from.unwrap_or(bv.edges.len() - 1);
    let mut e = from;
    loop {
        if bv.edges[e].is_bev {
            return Some(e);
        }
        e = bv.edges[e].next;
        if e == from {
            return None;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AngleKind {
    Smaller,
    Straight,
    Larger,
}

/// `edges_angle_kind`: is the angle swept from `e1` to `e2` below, at or above 180 degrees?
pub(super) fn edges_angle_kind(emesh: &EMesh, bv: &BevVert, e1: usize, e2: usize) -> AngleKind {
    let v = bv.v;
    let (h1, h2) = (&bv.edges[e1], &bv.edges[e2]);
    let v_co = emesh.vert_position(v);
    let dir1 = math::normalize(v_co - emesh.vert_position(geom::edge_other_vert(emesh, h1.e, v)));
    let dir2 = math::normalize(v_co - emesh.vert_position(geom::edge_other_vert(emesh, h2.e, v)));
    if (dir1.dot(dir2).abs() - 1.0).abs() <= geom::bevel_epsilon_ang_dot() {
        return AngleKind::Straight;
    }
    let cross = math::normalize(dir1.cross(dir2));
    let no = if h1.fnext != -1 {
        emesh.src.face_normals[h1.fnext as usize]
    } else if h2.fprev != -1 {
        emesh.src.face_normals[h2.fprev as usize]
    } else {
        emesh.src.vert_normals[v as usize]
    };
    if cross.dot(no) < 0.0 {
        AngleKind::Larger
    } else {
        AngleKind::Smaller
    }
}

/// Corner of face `f` at vertex `v`, or -1.
fn corner_at(emesh: &EMesh, f: i32, v: i32) -> i32 {
    if f == -1 {
        return -1;
    }
    emesh.src.face_corner_of_vert(f, v)
}

/// `edge_has_miter`: the per-corner Miter value at `e`'s outgoing corner.
fn edge_has_miter(ctx: &Ctx, emesh: &EMesh, bv: &BevVert, e: usize) -> bool {
    if ctx.all_miters_off {
        return false;
    }
    if ctx.all_miters_on {
        return true;
    }
    let corner = corner_at(emesh, bv.edges[e].fnext, bv.v);
    corner >= 0 && ctx.miter.get(corner as usize).copied().unwrap_or(false)
}

/// Adds the extra boundary vertices of a miter at the corner between `e` and `e2`.
fn construct_miter(
    ctx: &Ctx,
    bv: &mut BevVert,
    v1: usize,
    e: usize,
    e2: usize,
    outer: bool,
    co: Vec3,
) {
    bv.bounds[v1].ebev = None;
    let v2 = outer.then(|| bv.add_bound_vert(co));
    let v3 = bv.add_bound_vert(co);
    bv.bounds[v3].ebev = Some(e2);
    bv.bounds[v3].efirst = Some(e2);
    bv.bounds[v3].elast = Some(e2);
    bv.edges[e2].leftv = Some(v3);
    let enext = bv.edges[e].next;
    if let Some(v2) = v2 {
        bv.bounds[v1].is_patch_start = true;
        bv.bounds[v2].ebev = None;
        bv.bounds[v1].elast = Some(e);
        if enext == e2 {
            bv.bounds[v2].efirst = None;
            bv.bounds[v2].elast = None;
        } else {
            bv.bounds[v2].efirst = Some(enext);
            let mut e3 = enext;
            while e3 != e2 {
                bv.edges[e3].leftv = Some(v2);
                bv.edges[e3].rightv = Some(v2);
                bv.bounds[v2].elast = Some(e3);
                e3 = bv.edges[e3].next;
            }
        }
        return;
    }
    bv.bounds[v1].is_arc_start = true;
    bv.bounds[v1].profile.middle = co;
    if enext == e2 {
        bv.bounds[v1].elast = bv.bounds[v1].efirst;
        return;
    }
    let mut between = 0;
    let mut e3 = enext;
    while e3 != e2 {
        between += 1;
        e3 = bv.edges[e3].next;
    }
    let (bet2, betodd) = (between / 2, between % 2 == 1);
    let mut e3 = enext;
    let mut i = 0;
    while e3 != e2 {
        bv.bounds[v1].elast = Some(e3);
        bv.edges[e3].profile_index = if i < bet2 {
            0
        } else if betodd && i == bet2 {
            ctx.segments / 2
        } else {
            ctx.segments
        };
        i += 1;
        e3 = bv.edges[e3].next;
    }
}

/// Boundary vertex at the right of beveled edge `e`, joining it to the next beveled `e2`.
fn boundary_corner(
    ctx: &Ctx,
    emesh: &EMesh,
    bv: &mut BevVert,
    e: usize,
    emiter: &mut Option<usize>,
) -> usize {
    let mut e2 = bv.edges[e].next;
    let mut between = 0;
    while !bv.edges[e2].is_bev {
        between += 1;
        e2 = bv.edges[e2].next;
    }
    let m = Meet {
        e1: e,
        e2,
        v: bv.v,
        f: if between == 0 { bv.edges[e].fnext } else { -1 },
        edges_between: between != 0,
        e_in_plane: None,
    };
    let co = geom::offset_meet(emesh, bv, &m);
    let v = bv.add_bound_vert(co);
    bv.bounds[v].efirst = Some(e);
    bv.bounds[v].elast = Some(e2);
    bv.bounds[v].ebev = Some(e2);
    bv.edges[e].rightv = Some(v);
    bv.edges[e2].leftv = Some(v);
    let mut e3 = bv.edges[e].next;
    while e3 != e2 {
        bv.edges[e3].leftv = Some(v);
        bv.edges[e3].rightv = Some(v);
        e3 = bv.edges[e3].next;
    }
    let ang_kind = edges_angle_kind(emesh, bv, e, e2);
    let want_miter = edge_has_miter(ctx, emesh, bv, e);
    let do_outer = want_miter && emiter.is_none() && ang_kind == AngleKind::Larger;
    let do_inner = want_miter && ang_kind == AngleKind::Smaller;
    if do_outer || do_inner {
        if ang_kind == AngleKind::Larger {
            *emiter = Some(e);
        }
        construct_miter(ctx, bv, v, e, e2, do_outer, co);
    }
    e2
}

/// `build_boundary` (construction pass).
pub(super) fn build_boundary(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert) {
    if bv.edgecount <= 1 {
        return;
    }
    if ctx.is_vertex_bevel() {
        build_boundary_vertex_only(ctx, emesh, bv);
        return;
    }
    let Some(efirst) = next_bev(bv, None) else {
        return;
    };
    if bv.selcount == 1 {
        build_boundary_terminal_edge(ctx, emesh, bv, efirst);
        return;
    }
    let mut emiter = None;
    let mut e = efirst;
    loop {
        e = boundary_corner(ctx, emesh, bv, e, &mut emiter);
        if e == efirst {
            break;
        }
    }
    if !ctx.all_miters_off {
        adjust_miter_inner_coords(ctx, emesh, bv, emiter);
    }
    if let Some(em) = emiter {
        adjust_miter_coords(ctx, emesh, bv, em);
    }
    set_bound_vert_seams(bv);
    bv.vmesh.mesh_kind = if bv.vmesh.count == 2 {
        MeshKind::None
    } else if bv.edges[efirst].seg == 1 {
        MeshKind::Poly
    } else {
        MeshKind::Adj
    };
}

/// Unit direction of edge half `e` pointing into `bv.v`.
fn dir_into_vert(emesh: &EMesh, bv: &BevVert, e: usize) -> Vec3 {
    let vother = geom::edge_other_vert(emesh, bv.edges[e].e, bv.v);
    math::normalize(emesh.src.positions[bv.v as usize] - emesh.src.positions[vother as usize])
}

/// `adjust_miter_coords`: moves the outer miter vertices onto planes through their neighbours.
fn adjust_miter_coords(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert, emiter: usize) {
    let v1 = bv.rightv(emiter);
    let v3 = if bv.bounds[v1].is_patch_start {
        bv.bnext(bv.bnext(v1))
    } else {
        bv.bnext(v1)
    };
    let v1prev = bv.bounds[v1].prev;
    let v3next = bv.bnext(v3);
    let co2 = bv.bounds[v1].nv.co;
    if bv.bounds[v1].is_arc_start {
        bv.bounds[v1].profile.middle = co2;
    }
    let d = bv.edges[emiter].offset_l / (ctx.segments as f32 / 2.0);
    let edge_dir = dir_into_vert(emesh, bv, emiter);
    let line_p = co2 + d * edge_dir;
    let co1 =
        math::isect_line_plane(co2, line_p, bv.bounds[v1prev].nv.co, edge_dir).unwrap_or(line_p);
    bv.bounds[v1].nv.co = co1;
    let other = bv.bounds[v3].elast.unwrap_or(emiter);
    let edge_dir = dir_into_vert(emesh, bv, other);
    let line_p = co2 + d * edge_dir;
    let co3 =
        math::isect_line_plane(co2, line_p, bv.bounds[v3next].nv.co, edge_dir).unwrap_or(line_p);
    bv.bounds[v3].nv.co = co3;
}

/// `adjust_miter_inner_coords`: spreads arc miter vertices along their edges.
fn adjust_miter_inner_coords(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert, emiter: Option<usize>) {
    let vstart = bv.vmesh.boundstart;
    let mut v = vstart;
    loop {
        if bv.bounds[v].is_arc_start {
            let v3 = bv.bnext(v);
            let e = bv.bounds[v].efirst.unwrap_or(0);
            if Some(e) != emiter {
                let co = bv.bounds[v].nv.co;
                let corner = corner_at(emesh, bv.edges[e].fnext, bv.v);
                let spread = if corner >= 0 {
                    ctx.spread.get(corner as usize).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                bv.bounds[v].nv.co = co - dir_into_vert(emesh, bv, e) * spread;
                let e = bv.bounds[v3].elast.unwrap_or(0);
                bv.bounds[v3].nv.co = co - dir_into_vert(emesh, bv, e) * spread;
            }
            v = bv.bnext(v3);
        } else {
            v = bv.bnext(v);
        }
        if v == vstart {
            break;
        }
    }
}
