//! ADJ grid variants: pipes (a straight run of beveled edges through the vertex) snap the
//! grid to the pipe profile, and `PRO_SQUARE_R` with three or more beveled edges uses
//! parallel offset lines (`square_out_adj_vmesh`).

use super::adj;
use super::boundary::{AngleKind, edges_angle_kind};
use super::cube;
use super::emesh::EMesh;
use super::geom;
use super::math;
use super::state::Ctx;
use super::types::{BevVert, VMesh};
use bevy_math::Vec3;

/// The other end of the beveled edge of boundary vertex `b`.
fn ebev_other_co(emesh: &EMesh, bv: &BevVert, b: usize) -> Option<Vec3> {
    let e = bv.bounds[b].ebev?;
    let other = geom::edge_other_vert(emesh, bv.edges[e].e, bv.v);
    Some(emesh.src.positions[other as usize])
}

/// `pipe_test`: the boundary vertex starting a pipe through `bv`, if any.
pub(super) fn pipe_test(emesh: &EMesh, bv: &BevVert) -> Option<usize> {
    let vm = &bv.vmesh;
    if !(3..=4).contains(&vm.count) || !(3..=4).contains(&bv.selcount) {
        return None;
    }
    let bv_co = emesh.src.positions[bv.v as usize];
    let mut v1 = vm.boundstart;
    loop {
        let v2 = bv.bounds[v1].next;
        let v3 = bv.bounds[v2].next;
        if let (Some(co_v1), Some(_), Some(co_v3)) = (
            ebev_other_co(emesh, bv, v1),
            bv.bounds[v2].ebev,
            ebev_other_co(emesh, bv, v3),
        ) {
            let dir1 = math::normalize(bv_co - co_v1);
            let dir3 = math::normalize(co_v3 - bv_co);
            if math::angle_between(dir1, dir3) < geom::BEVEL_EPSILON_ANG {
                let flat = bv.edges.iter().all(|e| {
                    e.fnext < 0
                        || dir1.dot(emesh.src.face_normals[e.fnext as usize]).abs()
                            <= geom::BEVEL_EPSILON_BIG
                });
                return flat.then_some(v1);
            }
        }
        v1 = bv.bounds[v1].next;
        if v1 == vm.boundstart {
            return None;
        }
    }
}

/// `math::is_equal` with a per-component threshold.
fn is_equal(a: Vec3, b: Vec3, eps: f32) -> bool {
    (a - b).abs().cmple(Vec3::splat(eps)).all()
}

/// `snap_to_pipe_profile`.
fn snap_to_pipe_profile(
    emesh: &EMesh,
    bv: &BevVert,
    vpipe: usize,
    midline: bool,
    co: Vec3,
) -> Vec3 {
    let pro = &bv.bounds[vpipe].profile;
    if is_equal(pro.start, pro.end, geom::BEVEL_EPSILON_D) {
        return pro.start;
    }
    let other_co = ebev_other_co(emesh, bv, vpipe).unwrap_or(Vec3::ZERO);
    let edir = emesh.src.positions[bv.v as usize] - other_co;
    let plane = math::plane_from_point_normal(co, edir);
    let start_plane = math::closest_to_plane(plane, pro.start);
    let end_plane = math::closest_to_plane(plane, pro.end);
    let middle_plane = math::closest_to_plane(plane, pro.middle);
    if let Some(m) = geom::make_unit_square_map(start_plane, middle_plane, end_plane)
        && m.determinant() != 0.0
    {
        let p = math::transform_point(&m.inverse(), co);
        let p = cube::snap_to_superellipsoid(p, pro.super_r, midline);
        return math::transform_point(&m, p);
    }
    math::closest_to_line_segment(co, start_plane, end_plane)
}

/// The custom-profile placement of `pipe_adj_vmesh`: interpolate between profile points.
fn pipe_custom_point(vm: &VMesh, (i, j, k): (i32, i32, i32), ipipe: (i32, i32)) -> Vec3 {
    let (ipipe1, ipipe2) = ipipe;
    let n = vm.count;
    let ns = vm.seg;
    let (p1, p2, f) = if i == ipipe1 || i == ipipe2 {
        if n == 3 && i == ipipe1 {
            let ring = j.max(k);
            let num = if k < j {
                j.min(k) as f32
            } else {
                2.0 * ring as f32 - j as f32
            };
            (
                vm.at(i, ring, 0).co,
                vm.at(i, 0, ring).co,
                num / (2.0 * ring as f32),
            )
        } else {
            let other = if i == ipipe1 { ipipe2 } else { ipipe1 };
            (
                vm.at(i, 0, k).co,
                vm.at(other, 0, ns - k).co,
                j as f32 / ns as f32,
            )
        }
    } else {
        (vm.at(i, j, 0).co, vm.at(i, j, ns).co, k as f32 / ns as f32)
    };
    math::interpolate(p1, p2, f)
}

/// `pipe_adj_vmesh`: the ADJ grid snapped to the pipe profile.
pub(super) fn pipe_adj_vmesh(ctx: &Ctx, emesh: &EMesh, bv: &BevVert, vpipe: usize) -> VMesh {
    let mut vm = adj::adj_vmesh(ctx, emesh, bv);
    let n_bndv = bv.vmesh.count;
    let ns = bv.vmesh.seg;
    let half_ns = ns / 2;
    let ipipe1 = bv.bounds[vpipe].index;
    let ipipe2 = bv.bounds[bv.bounds[bv.bounds[vpipe].next].next].index;
    for i in 0..n_bndv {
        for j in 1..=half_ns {
            for k in 0..=half_ns {
                if !vm.is_canon(i, j, k) {
                    continue;
                }
                let co = if ctx.custom_profile.is_empty() {
                    let midline = ns % 2 == 0
                        && k == half_ns
                        && ((i == 0 && j == half_ns) || i == ipipe1 || i == ipipe2);
                    snap_to_pipe_profile(emesh, bv, vpipe, midline, vm.at(i, j, k).co)
                } else {
                    pipe_custom_point(&vm, (i, j, k), (ipipe1, ipipe2))
                };
                vm.at_mut(i, j, k).co = co;
            }
        }
    }
    vm
}

/// `closer_v3_v3v3v3`.
fn closer(a: Vec3, b: Vec3, v: Vec3) -> Vec3 {
    if a.distance_squared(v) <= b.distance_squared(v) {
        a
    } else {
        b
    }
}

/// Center-line start points of `square_out_adj_vmesh`, one per sector.
struct CenterLines {
    points: Vec<Vec3>,
    set: Vec<bool>,
    stride: usize,
}

impl CenterLines {
    fn put(&mut self, i: i32, co: Vec3) {
        self.points[self.stride * i as usize] = co;
        self.set[i as usize] = true;
    }

    /// Keeps the candidate closer to `bv_co` when `i` is already set.
    fn put_closer(&mut self, i: i32, co: Vec3, bv_co: Vec3) {
        let cur = self.points[self.stride * i as usize];
        let co = if self.set[i as usize] {
            closer(cur, co, bv_co)
        } else {
            co
        };
        self.put(i, co);
    }

    fn at(&self, i: i32, j: i32) -> Vec3 {
        self.points[self.stride * i as usize + j as usize]
    }
}

/// The `ANGLE_SMALLER` step of the first center-line pass: offset line meets.
fn square_out_smaller(emesh: &EMesh, bv: &BevVert, b: usize, i: i32, cl: &mut CenterLines) {
    let bnd = &bv.bounds[b];
    let (Some(e1), Some(e2)) = (bnd.efirst, bnd.elast) else {
        return;
    };
    let n = bv.vmesh.count;
    let bv_co = emesh.src.positions[bv.v as usize];
    let other =
        |e: usize| emesh.src.positions[geom::edge_other_vert(emesh, bv.edges[e].e, bv.v) as usize];
    let (e1_other, e2_other) = (other(e1), other(e2));
    let bndco = bnd.nv.co;
    let co1 = bndco + (bv_co - e1_other);
    let co2 = bndco + (bv_co - e2_other);
    let (k1, m1, _) = math::isect_line_line(bv_co, e1_other, bndco, co2);
    let (k2, m2, _) = math::isect_line_line(bv_co, e2_other, bndco, co1);
    if k2 != 0 {
        cl.put_closer(i, m2, bv_co);
    }
    if k1 != 0 {
        cl.put_closer(if i == 0 { n - 1 } else { i - 1 }, m1, bv_co);
    }
}

/// The first center-line pass of `square_out_adj_vmesh`.
fn square_out_first_pass(emesh: &EMesh, bv: &BevVert, cl: &mut CenterLines) {
    let n = bv.vmesh.count;
    let mut b = bv.vmesh.boundstart;
    let mut i = 0;
    while i < n {
        let bnd = &bv.bounds[b];
        let next = bnd.next;
        if bnd.is_patch_start {
            cl.put(i, math::midpoint(bnd.nv.co, bv.bounds[next].nv.co));
            b = next;
            i += 1;
            if i >= n {
                break;
            }
            cl.put(
                i,
                math::midpoint(bv.bounds[b].nv.co, bv.bounds[bv.bounds[b].next].nv.co),
            );
            b = bv.bounds[b].next;
            i += 1;
        } else if bnd.is_arc_start {
            cl.put(i, bnd.profile.middle);
            b = next;
            i += 1;
        } else {
            let kind = match (bnd.efirst, bnd.elast) {
                (Some(e1), Some(e2)) => edges_angle_kind(emesh, bv, e1, e2),
                _ => AngleKind::Straight,
            };
            if kind == AngleKind::Smaller {
                square_out_smaller(emesh, bv, b, i, cl);
            }
        }
        b = bv.bounds[b].next;
        i += 1;
    }
}

/// The second center-line pass: sectors the first pass left unset.
fn square_out_second_pass(emesh: &EMesh, bv: &BevVert, cl: &mut CenterLines) {
    let bv_co = emesh.src.positions[bv.v as usize];
    let mut b = bv.vmesh.boundstart;
    for i in 0..bv.vmesh.count {
        if !cl.set[i as usize] {
            let bnd = &bv.bounds[b];
            let (prev, next) = (&bv.bounds[bnd.prev], &bv.bounds[bnd.next]);
            let (co1, co2) = (bnd.nv.co, next.nv.co);
            if let Some(e1) = next.efirst {
                let other = geom::edge_other_vert(emesh, bv.edges[e1].e, bv.v);
                let e1_other = emesh.src.positions[other as usize];
                if prev.is_arc_start && next.is_arc_start {
                    let (kind, meet1, _) = math::isect_line_line(bv_co, e1_other, co1, co2);
                    if kind != 0 {
                        cl.put(i, meet1);
                    }
                } else {
                    let p = if prev.is_arc_start { co1 } else { co2 };
                    cl.put(i, math::closest_to_line_segment(p, bv_co, e1_other));
                }
            }
            if !cl.set[i as usize] {
                cl.put(i, math::midpoint(co1, co2));
            }
        }
        b = bv.bounds[b].next;
    }
}

/// Fills the center lines towards `bv_co`; returns the last `ns2inv` (used by later steps).
fn square_out_fill_lines(bv: &BevVert, bv_co: Vec3, cl: &mut CenterLines) -> f32 {
    let ns2 = bv.vmesh.seg / 2;
    let odd = bv.vmesh.seg % 2 == 1;
    let mut ns2inv = 1.0 / ns2 as f32;
    let mut b = bv.vmesh.boundstart;
    for i in 0..bv.vmesh.count {
        if odd {
            let nv = bv.bounds[b].nv.co;
            let next = bv.bounds[bv.bounds[b].next].nv.co;
            let ang = 0.5
                * math::angle_between(math::normalize(nv - bv_co), math::normalize(next - bv_co));
            let finalfrac = if ang > geom::BEVEL_SMALL_ANG {
                (0.5 / ang.sin()).min(0.8)
            } else {
                0.8
            };
            ns2inv = 1.0 / (ns2 as f32 + finalfrac);
        }
        let co1 = cl.at(i, 0);
        for j in 1..=ns2 {
            cl.points[cl.stride * i as usize + j as usize] =
                math::interpolate(co1, bv_co, j as f32 * ns2inv);
        }
        b = bv.bounds[b].next;
    }
    ns2inv
}

/// Interior points of `square_out_adj_vmesh`: meets of the edge-to-center-line rulings.
fn square_out_interior(vm: &mut VMesh, cl: &CenterLines, ns2inv: f32) {
    let n = vm.count;
    let ns2 = vm.seg / 2;
    let odd = vm.seg % 2;
    for i in 0..n {
        let im1 = if i == 0 { n - 1 } else { i - 1 };
        for j in 1..ns2 + odd {
            for k in 1..=ns2 {
                let (a, b) = (vm.at(i, 0, k).co, cl.at(im1, k));
                let (c, d) = (vm.at(i, j, 0).co, cl.at(i, j));
                let co = match math::isect_line_line(a, b, c, d) {
                    (0, _, _) => math::interpolate(a, b, j as f32 * ns2inv),
                    (1, m1, _) => m1,
                    (_, m1, m2) => math::midpoint(m1, m2),
                };
                vm.at_mut(i, j, k).co = co;
            }
        }
    }
    vm.copy_equiv_verts();
}

/// `square_out_adj_vmesh`.
pub(super) fn square_out_adj_vmesh(emesh: &EMesh, bv: &BevVert) -> VMesh {
    let n = bv.vmesh.count;
    let ns = bv.vmesh.seg;
    let ns2 = ns / 2;
    let odd = ns % 2;
    let mut vm = VMesh::new_adj(n, ns, bv.vmesh.boundstart);
    let stride = ns2 as usize + 1;
    let mut cl = CenterLines {
        points: vec![Vec3::ZERO; stride * n as usize],
        set: vec![false; n as usize],
        stride,
    };
    let bv_co = emesh.src.positions[bv.v as usize];
    square_out_first_pass(emesh, bv, &mut cl);
    square_out_second_pass(emesh, bv, &mut cl);
    let ns2inv = square_out_fill_lines(bv, bv_co, &mut cl);
    let mut b = bv.vmesh.boundstart;
    for i in 0..n {
        let co1 = bv.bounds[b].nv.co;
        let prev_cl = cl.at(if i == 0 { n - 1 } else { i - 1 }, 0);
        for j in 0..ns2 + odd {
            vm.at_mut(i, j, 0).co = math::interpolate(co1, prev_cl, j as f32 * ns2inv);
        }
        let cur_cl = cl.at(i, 0);
        for k in 1..=ns2 {
            vm.at_mut(i, 0, k).co = math::interpolate(co1, cur_cl, k as f32 * ns2inv);
        }
        b = bv.bounds[b].next;
    }
    if odd == 0 {
        vm.at_mut(0, ns2, ns2).co = bv_co;
    }
    vm.copy_equiv_verts();
    square_out_interior(&mut vm, &cl, ns2inv);
    vm
}
