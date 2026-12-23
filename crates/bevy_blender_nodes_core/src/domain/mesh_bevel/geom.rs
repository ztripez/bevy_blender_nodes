//! Bevel geometry helpers (`namespace geom`).

use super::emesh::EMesh;
use super::math;
use super::types::{BevVert, EdgeHalf};
use bevy_math::{Mat4, Vec3, Vec4};
use std::f32::consts::PI;

pub(super) const BEVEL_EPSILON_D: f32 = 1e-6;
pub(super) const BEVEL_EPSILON_BIG: f32 = 1e-4;
/// `DEG2RADF(2.0f)`.
pub(super) const BEVEL_EPSILON_ANG: f32 = 2.0 * (std::f64::consts::PI / 180.0) as f32;
/// `DEG2RADF(10.0f)`.
pub(super) const BEVEL_SMALL_ANG: f32 = 10.0 * (std::f64::consts::PI / 180.0) as f32;

/// `1 - cos(BEVEL_EPSILON_ANG)`.
pub(super) fn bevel_epsilon_ang_dot() -> f32 {
    1.0 - BEVEL_EPSILON_ANG.cos()
}

/// `edge_other_vert`.
pub(super) fn edge_other_vert(emesh: &EMesh, e: i32, v: i32) -> i32 {
    let [a, b] = emesh.edge_verts(e);
    if a == v { b } else { a }
}

/// `slide_dist`: the point at distance `d` from `v` along edge `e`.
pub(super) fn slide_dist(emesh: &EMesh, e: i32, v: i32, d: f32) -> Vec3 {
    let v_co = emesh.vert_position(v);
    let other_co = emesh.vert_position(edge_other_vert(emesh, e, v));
    let (dir, len) = math::normalize_len(other_co - v_co);
    let d = if d > len {
        len - 50.0 * BEVEL_EPSILON_D
    } else {
        d
    };
    v_co + dir * d
}

/// `is_outside_edge`: the closer end of `eh`'s edge when `co` is off it.
fn is_outside_edge(emesh: &EMesh, eh: &EdgeHalf, co: Vec3) -> Option<i32> {
    let [v1, v2] = emesh.src.edges[eh.e as usize];
    let l1 = emesh.vert_position(v1);
    let u = emesh.vert_position(v2) - l1;
    let h = co - l1;
    let lenu = u.length();
    let u = u / lenu;
    let lambda = u.dot(h);
    if lambda <= -BEVEL_EPSILON_BIG * lenu {
        Some(v1)
    } else if lambda >= (1.0 + BEVEL_EPSILON_BIG) * lenu {
        Some(v2)
    } else {
        None
    }
}

/// `point_between_edges`: is `co` between `e1` and `e2`, sweeping CCW in face `f`?
fn point_between_edges(emesh: &EMesh, co: Vec3, v: i32, f: i32, e1: i32, e2: i32) -> bool {
    let v1 = edge_other_vert(emesh, e1, v);
    let v2 = edge_other_vert(emesh, e2, v);
    let v_co = emesh.vert_position(v);
    let dir1 = math::normalize(v_co - emesh.vert_position(v1));
    let dir2 = math::normalize(v_co - emesh.vert_position(v2));
    let dirco = math::normalize(v_co - co);
    let mut ang11 = math::angle_between(dir1, dir2);
    let mut ang1co = math::angle_between(dir1, dirco);
    let fno = emesh.src.face_normals[f as usize];
    if dir1.cross(dir2).dot(fno) < 0.0 {
        ang11 = (std::f64::consts::PI * 2.0) as f32 - ang11;
    }
    if dir1.cross(dirco).dot(fno) < 0.0 {
        ang1co = (std::f64::consts::PI * 2.0) as f32 - ang1co;
    }
    ang11 - ang1co > -BEVEL_EPSILON_ANG
}

/// Normal of face `f`, or of vertex `v` when `f` is -1.
fn face_or_vert_normal(emesh: &EMesh, f: i32, v: i32) -> Vec3 {
    if f == -1 {
        emesh.src.vert_normals[v as usize]
    } else {
        emesh.src.face_normals[f as usize]
    }
}

/// Inputs of [`offset_meet`].
#[derive(Debug, Clone, Copy)]
pub(super) struct Meet {
    pub e1: usize,
    pub e2: usize,
    pub v: i32,
    pub f: i32,
    pub edges_between: bool,
    pub e_in_plane: Option<usize>,
}

/// `offset_meet` for parallel edges: offset perpendicular to both.
fn meet_parallel(emesh: &EMesh, bv: &BevVert, m: &Meet, dir1: Vec3, dir2: Vec3, ang: f32) -> Vec3 {
    let (e1, e2) = (&bv.edges[m.e1], &bv.edges[m.e2]);
    let mut norm_v = Vec3::ZERO;
    if m.f == -1 {
        let mut fcount = 0;
        let mut eloop = m.e1;
        while eloop != m.e2 {
            let fnext = bv.edges[eloop].fnext;
            if fnext != -1 {
                norm_v += emesh.src.face_normals[fnext as usize];
                fcount += 1;
            }
            eloop = bv.edges[eloop].next;
        }
        if fcount == 0 {
            norm_v = emesh.src.vert_normals[m.v as usize];
        } else {
            norm_v /= fcount as f32;
        }
    } else {
        norm_v = emesh.src.face_normals[m.f as usize];
    }
    let norm_perp1 = math::normalize((dir1 + dir2).cross(norm_v));
    let d = e1.offset_r.max(e2.offset_l) / (ang / 2.0).cos();
    emesh.vert_position(m.v) + norm_perp1 * d
}

/// Plane normals at each edge for the general [`offset_meet`] case.
fn meet_normals(emesh: &EMesh, bv: &BevVert, m: &Meet, d: [Vec3; 4], ang: f32) -> (Vec3, Vec3) {
    let [dir1, dir2, dir1n, dir2p] = d;
    if m.f != -1 && ang < BEVEL_SMALL_ANG {
        let n = emesh.src.face_normals[m.f as usize];
        return (n, n);
    }
    if !m.edges_between {
        let mut n = math::normalize(dir2.cross(dir1));
        if n.dot(face_or_vert_normal(emesh, m.f, m.v)) < 0.0 {
            n = -n;
        }
        return (n, n);
    }
    let mut n1 = math::normalize(dir1n.cross(dir1));
    if n1.dot(face_or_vert_normal(emesh, bv.edges[m.e1].fnext, m.v)) < 0.0 {
        n1 = -n1;
    }
    let mut n2 = math::normalize(dir2.cross(dir2p));
    if n2.dot(face_or_vert_normal(emesh, bv.edges[m.e2].fprev, m.v)) < 0.0 {
        n2 = -n2;
    }
    (n1, n2)
}

/// Drops `meetco` onto a face between `e1` and `e2` when it lies between their edges there.
fn drop_to_face(emesh: &EMesh, bv: &BevVert, m: &Meet, meetco: Vec3) -> Vec3 {
    let v_co = emesh.vert_position(m.v);
    let mut e_loop = m.e1;
    while e_loop != m.e2 {
        let eh = &bv.edges[e_loop];
        let next = eh.next;
        if eh.fnext == -1 {
            e_loop = next;
            continue;
        }
        let no = emesh.src.face_normals[eh.fnext as usize];
        let dropco =
            math::closest_to_plane_normalized(math::plane_from_point_normal(v_co, no), meetco);
        if let Some(ep) = m.e_in_plane {
            let pf = bv.edges[ep].fnext;
            let ang = math::angle_between(no, emesh.src.face_normals[pf as usize]);
            if ang.abs() < BEVEL_SMALL_ANG || (ang - PI).abs() < BEVEL_SMALL_ANG {
                e_loop = next;
                continue;
            }
        }
        if point_between_edges(emesh, dropco, m.v, eh.fnext, eh.e, bv.edges[next].e) {
            return dropco;
        }
        e_loop = next;
    }
    meetco
}

/// `offset_meet`: where the offset lines of `e1` (right side) and `e2` (left side) meet.
pub(super) fn offset_meet(emesh: &EMesh, bv: &BevVert, m: &Meet) -> Vec3 {
    let (e1, e2) = (&bv.edges[m.e1], &bv.edges[m.e2]);
    let v_co = emesh.vert_position(m.v);
    let dir1 = v_co - emesh.vert_position(edge_other_vert(emesh, e1.e, m.v));
    let dir2 = emesh.vert_position(edge_other_vert(emesh, e2.e, m.v)) - v_co;
    let (mut dir1n, mut dir2p) = (Vec3::ZERO, Vec3::ZERO);
    if m.edges_between {
        let e1next = bv.edges[e1.next].e;
        let e2prev = bv.edges[e2.prev].e;
        dir1n = emesh.vert_position(edge_other_vert(emesh, e1next, m.v)) - v_co;
        dir2p = v_co - emesh.vert_position(edge_other_vert(emesh, e2prev, m.v));
    }
    let ang = math::angle_between(math::normalize(dir1), math::normalize(dir2));
    if ang < BEVEL_EPSILON_ANG {
        return meet_parallel(emesh, bv, m, dir1, dir2, ang);
    }
    if (ang - PI).abs() < BEVEL_EPSILON_ANG {
        return slide_dist(emesh, e2.e, m.v, e1.offset_r.max(e2.offset_l));
    }
    let (norm_v1, norm_v2) = meet_normals(emesh, bv, m, [dir1, dir2, dir1n, dir2p], ang);
    let norm_perp1 = math::normalize(dir1.cross(norm_v1));
    let norm_perp2 = math::normalize(dir2.cross(norm_v2));
    let off1a = v_co + norm_perp1 * e1.offset_r;
    let off1b = off1a + dir1;
    let off2a = v_co + norm_perp2 * e2.offset_l;
    let off2b = off2a + dir2;
    let (isect_kind, mut meetco, isect2) = math::isect_line_line(off1a, off1b, off2a, off2b);
    if isect_kind == 0 {
        return off1a;
    }
    if e1.offset_r == 0.0
        && let Some(cv) = is_outside_edge(emesh, e1, meetco)
    {
        meetco = emesh.vert_position(cv);
    }
    if e2.offset_l == 0.0
        && let Some(cv) = is_outside_edge(emesh, e2, meetco)
    {
        meetco = emesh.vert_position(cv);
    }
    if m.edges_between && e1.offset_r > 0.0 && e2.offset_l > 0.0 {
        if isect_kind == 2 {
            meetco = math::midpoint(meetco, isect2);
        }
        meetco = drop_to_face(emesh, bv, m, meetco);
    }
    meetco
}

/// `nearly_parallel`: parallel or anti-parallel within `BEVEL_EPSILON_ANG`.
pub(super) fn nearly_parallel(d1: Vec3, d2: Vec3) -> bool {
    let ang = math::angle_between(math::normalize(d1), math::normalize(d2));
    ang.abs() < BEVEL_EPSILON_ANG || (ang - PI).abs() < BEVEL_EPSILON_ANG
}

/// `make_unit_square_map`: maps the unit square onto the triangle `(va, vmid, vb)`.
pub(super) fn make_unit_square_map(va: Vec3, vmid: Vec3, vb: Vec3) -> Option<Mat4> {
    let va_vmid = vmid - va;
    let vb_vmid = vmid - vb;
    if math::is_zero(va_vmid) || math::is_zero(vb_vmid) {
        return None;
    }
    let ang = math::angle_between(math::normalize(va_vmid), math::normalize(vb_vmid));
    if (ang - PI).abs() <= BEVEL_EPSILON_ANG {
        return None;
    }
    let vo = va - vb_vmid;
    let vddir = math::normalize(vb_vmid.cross(va_vmid));
    let vd = vo + vddir;
    Some(Mat4::from_cols(
        (vmid - va).extend(0.0),
        (vmid - vb).extend(0.0),
        (vmid + vd - va - vb).extend(0.0),
        Vec4::from((va + vb - vmid, 1.0)),
    ))
}

/// `sabin_gamma`.
#[allow(dead_code, reason = "used by the multi-segment (ADJ) port")]
pub(super) fn sabin_gamma(n: i32) -> f32 {
    match n {
        ..=2 => 0.0,
        3 => 0.065_247_584_f64 as f32,
        4 => 0.25,
        5 => 0.401_983_447_f64 as f32,
        6 => 0.523_423_277_f64 as f32,
        _ => {
            let k = (std::f64::consts::PI / f64::from(n)).cos();
            let k2 = k * k;
            let k4 = k2 * k2;
            let k6 = k4 * k2;
            let sqrt3 = 3.0f64.sqrt();
            let y = (sqrt3 * (64.0 * k6 - 144.0 * k4 + 135.0 * k2 - 27.0).sqrt() + 9.0 * k)
                .powf(1.0 / 3.0);
            let x = 0.480_749_856_769_136 * y - (0.231_120_424_783_545 * (12.0 * k2 - 9.0)) / y;
            ((k * x + 2.0 * k2 - 1.0) / (x * x * (k * x + 1.0))) as f32
        }
    }
}
