//! The cube-corner special case of ADJ grids: three beveled edges meeting at about right
//! angles get a grid snapped to the superellipsoid `x^r + y^r + z^r = 1`, mapped onto the
//! corner (`tri_corner_adj_vmesh`).

use super::adj;
use super::emesh::EMesh;
use super::geom;
use super::math;
use super::profile::{self, PRO_CIRCLE_R, PRO_LINE_R, PRO_SQUARE_IN_R, PRO_SQUARE_R};
use super::state::Ctx;
use super::types::{BevVert, BoundVert, Profile, VMesh};
use bevy_math::{Mat4, Vec3};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

/// The signed dihedral angle at edge half `e`: negative where the corner is concave.
fn edge_dihedral(ctx: &Ctx, emesh: &EMesh, bv: &BevVert, e: usize) -> f32 {
    let eh = &bv.edges[e];
    if eh.fprev < 0 || eh.fnext < 0 {
        return 0.0;
    }
    let no_prev = emesh.src.face_normals[eh.fprev as usize];
    let no_next = emesh.src.face_normals[eh.fnext as usize];
    let ang = math::angle_between(no_prev, no_next);
    let to_v = emesh.src.positions[bv.v as usize] - ctx.face_centers[eh.fprev as usize];
    if no_prev.cross(no_next).dot(to_v) < 0.0 {
        -ang
    } else {
        ang
    }
}

/// `tri_corner_test`: 1 for a cube corner, 0 for a near miss with three boundary verts, -1
/// otherwise.
#[allow(clippy::float_cmp)]
pub(super) fn tri_corner_test(ctx: &Ctx, emesh: &EMesh, bv: &BevVert) -> i32 {
    if ctx.is_vertex_bevel() || !ctx.custom_profile.is_empty() {
        return -1;
    }
    if bv.vmesh.count != 3 {
        return 0;
    }
    let offset = bv.edges[0].offset_l;
    let mut in_plane_e = 0;
    let mut totang = 0.0f32;
    for (e, eh) in bv.edges.iter().enumerate() {
        let ang = edge_dihedral(ctx, emesh, bv, e);
        let absang = ang.abs();
        if absang <= FRAC_PI_4 {
            in_plane_e += 1;
        } else if absang >= 3.0 * FRAC_PI_4 {
            return -1;
        }
        if eh.is_bev && (eh.offset_l - offset).abs() > geom::BEVEL_EPSILON_D {
            return -1;
        }
        totang += ang;
    }
    if in_plane_e != bv.edgecount - 3 {
        return -1;
    }
    let angdiff = (totang.abs() - 3.0 * FRAC_PI_2).abs();
    if (ctx.pro_super_r == PRO_SQUARE_R && angdiff > PI / 16.0) || angdiff > FRAC_PI_4 {
        return -1;
    }
    if bv.edgecount != 3 || bv.selcount != 3 {
        return 0;
    }
    1
}

/// The square cases of `snap_to_superellipsoid` (`z` is zero there).
fn snap_square(r: f32, x: f32, y: f32, midline: bool) -> (f32, f32) {
    let (x, y) = (x.min(1.0), y.min(1.0));
    if r == PRO_SQUARE_R {
        if 1.0 - x < 1.0 - y {
            (1.0, if midline { 1.0 } else { y })
        } else {
            (if midline { 1.0 } else { x }, 1.0)
        }
    } else if x < y {
        (0.0, if midline { 0.0 } else { y })
    } else {
        (if midline { 0.0 } else { x }, 0.0)
    }
}

/// `snap_to_superellipsoid`.
#[allow(clippy::float_cmp)]
pub(super) fn snap_to_superellipsoid(co: Vec3, r: f32, midline: bool) -> Vec3 {
    if r == PRO_CIRCLE_R {
        return math::normalize(co);
    }
    let (a, b, c) = (co.x.max(0.0), co.y.max(0.0), co.z.max(0.0));
    if r == PRO_SQUARE_R || r == PRO_SQUARE_IN_R {
        let (x, y) = snap_square(r, a, b, midline);
        return Vec3::new(x, y, 0.0);
    }
    let rinv = 1.0 / r;
    if a == 0.0 {
        if b == 0.0 {
            return Vec3::new(0.0, 0.0, c.powf(rinv));
        }
        let y = (1.0 / (1.0 + (c / b).powf(r))).powf(rinv);
        return Vec3::new(0.0, y, c * y / b);
    }
    let x = (1.0 / (1.0 + (b / a).powf(r) + (c / a).powf(r))).powf(rinv);
    Vec3::new(x, b * x / a, c * x / a)
}

/// `make_unit_cube_map`: maps the unit cube corner onto `va`, `vb`, `vc` around `vd`.
fn make_unit_cube_map(va: Vec3, vb: Vec3, vc: Vec3, vd: Vec3) -> Mat4 {
    Mat4::from_cols(
        ((va - vb - vc + vd) * 0.5).extend(0.0),
        ((vb - va - vc + vd) * 0.5).extend(0.0),
        ((vc - va - vb + vd) * 0.5).extend(0.0),
        ((va + vb + vc - vd) * 0.5).extend(1.0),
    )
}

/// `make_cube_corner_square`: the analytic grid for `PRO_SQUARE_R`.
fn make_cube_corner_square(nseg: i32) -> VMesh {
    let ns2 = nseg / 2;
    let mut vm = VMesh::new_adj(3, nseg, 0);
    for i in 0..3 {
        for j in 0..=ns2 {
            for k in 0..=ns2 {
                if !vm.is_canon(i, j, k) {
                    continue;
                }
                let mut co = [0.0f32; 3];
                co[i as usize] = 1.0;
                co[((i + 1) % 3) as usize] = k as f32 * 2.0 / nseg as f32;
                co[((i + 2) % 3) as usize] = j as f32 * 2.0 / nseg as f32;
                vm.at_mut(i, j, k).co = Vec3::from_array(co);
            }
        }
    }
    vm.copy_equiv_verts();
    vm
}

/// The three boundary vertices of the unit simplex with their profiles.
fn unit_bounds(ctx: &Ctx, r: f32, nseg: i32) -> Vec<BoundVert> {
    let ps = &ctx.pro_spacing;
    (0..3)
        .map(|i| {
            let axis =
                |a: usize| Vec3::from_array(std::array::from_fn(|c| f32::from(u8::from(c == a))));
            let start = axis(i);
            let end = axis((i + 1) % 3);
            let plane_no = math::normalize(start.cross(end));
            let mut pro = Profile {
                super_r: r,
                start,
                middle: start + end,
                end,
                plane_no,
                plane_co: start,
                proj_dir: plane_no,
                ..Profile::default()
            };
            let map = if r == PRO_LINE_R {
                None
            } else {
                geom::make_unit_square_map(pro.start, pro.middle, pro.end)
            };
            pro.prof_co = profile::calculate_profile_segments(
                &pro,
                map.as_ref(),
                false,
                nseg,
                &ps.xvals,
                &ps.yvals,
            );
            pro.prof_co_2 = if nseg == ps.seg_2 {
                pro.prof_co.clone()
            } else {
                profile::calculate_profile_segments(
                    &pro,
                    map.as_ref(),
                    false,
                    ps.seg_2,
                    &ps.xvals_2,
                    &ps.yvals_2,
                )
            };
            let mut b = BoundVert {
                next: (i + 1) % 3,
                prev: (i + 2) % 3,
                index: i as i32,
                profile: pro,
                ..BoundVert::default()
            };
            b.nv.co = start;
            b
        })
        .collect()
}

/// `make_cube_corner_adj_vmesh`: the unit cube-corner grid for the current profile.
#[allow(clippy::float_cmp)]
fn make_cube_corner_adj_vmesh(ctx: &Ctx) -> VMesh {
    let r = ctx.pro_super_r;
    let nseg = ctx.segments;
    // `PRO_SQUARE_IN_R` never reaches here: `adj_vmesh` excludes it from the cube corner case.
    if ctx.custom_profile.is_empty() && r == PRO_SQUARE_R {
        return make_cube_corner_square(nseg);
    }
    let bounds = unit_bounds(ctx, r, nseg);
    let mut vm0 = VMesh::new_adj(3, 2, 0);
    for (i, b) in bounds.iter().enumerate() {
        vm0.at_mut(i as i32, 0, 0).co = b.nv.co;
        vm0.at_mut(i as i32, 0, 1).co = profile::get_profile_point(ctx, &b.profile, 1, 2);
    }
    let mut cen = Vec3::splat(0.577_350_269_189_625_8_f64 as f32);
    if nseg > 2 {
        if r > 1.5 {
            cen *= 1.4;
        } else if r < 0.75 {
            cen *= 0.6;
        }
    }
    vm0.at_mut(0, 1, 1).co = cen;
    vm0.copy_equiv_verts();
    let mut vm1 = vm0;
    while vm1.seg < nseg {
        vm1 = adj::cubic_subdiv(ctx, &mut vm1, &bounds);
    }
    if vm1.seg != nseg {
        vm1 = adj::interp_vmesh(ctx, &vm1, &bounds, nseg);
    }
    for nv in &mut vm1.mesh {
        nv.co = snap_to_superellipsoid(nv.co, r, false);
    }
    vm1
}

/// `tri_corner_adj_vmesh`: the cube-corner grid mapped onto the three boundary vertices.
pub(super) fn tri_corner_adj_vmesh(ctx: &Ctx, emesh: &EMesh, bv: &BevVert) -> VMesh {
    let b0 = bv.vmesh.boundstart;
    let b1 = bv.bounds[b0].next;
    let b2 = bv.bounds[b1].next;
    let mat = make_unit_cube_map(
        bv.bounds[b0].nv.co,
        bv.bounds[b1].nv.co,
        bv.bounds[b2].nv.co,
        emesh.src.positions[bv.v as usize],
    );
    let mut vm = make_cube_corner_adj_vmesh(ctx);
    vm.boundstart = bv.vmesh.boundstart;
    for nv in &mut vm.mesh {
        nv.co = math::transform_point(&mat, nv.co);
    }
    vm
}
