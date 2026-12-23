//! ADJ vmesh grids for vertices beveled with more than one segment: the seed mesh, Levin's
//! cubic subdivision and resampling to the requested segment count (`adj_vmesh`).

use super::cube;
use super::emesh::EMesh;
use super::geom;
use super::profile::{self, PRO_SQUARE_IN_R};
use super::state::Ctx;
use super::types::{BevVert, BoundVert, VMesh};
use bevy_math::Vec3;

/// `BEVEL_EPSILON_SQ`.
const BEVEL_EPSILON_SQ: f32 = 1e-12;

/// `avg4`.
fn avg4(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Vec3 {
    (a + b + c + d) * 0.25
}

/// Divides cumulative lengths by `total`, or marks the end when there is no length.
fn normalize_fracs(frac: &mut [f32], total: f32) {
    let last = frac.len() - 1;
    if total > 0.0 {
        for f in &mut frac[1..] {
            *f /= total;
        }
    } else {
        frac[last] = 1.0;
    }
}

/// `fill_vmesh_fracs`: arc-length fractions along ring 0 of sector `i`.
fn vmesh_fracs(vm: &VMesh, i: i32) -> Vec<f32> {
    let ns = vm.seg;
    let mut frac = vec![0.0f32; ns as usize + 1];
    let mut total = 0.0f32;
    for k in 0..ns {
        total += vm.at(i, 0, k).co.distance(vm.at(i, 0, k + 1).co);
        frac[k as usize + 1] = total;
    }
    normalize_fracs(&mut frac, total);
    frac
}

/// `fill_profile_fracs`: arc-length fractions along the profile of `bndv`.
fn profile_fracs(ctx: &Ctx, bndv: &BoundVert, ns: i32) -> Vec<f32> {
    let mut frac = vec![0.0f32; ns as usize + 1];
    let mut total = 0.0f32;
    let mut co = bndv.nv.co;
    for k in 0..ns {
        let nextco = profile::get_profile_point(ctx, &bndv.profile, k + 1, ns);
        total += co.distance(nextco);
        frac[k as usize + 1] = total;
        co = nextco;
    }
    normalize_fracs(&mut frac, total);
    frac
}

/// `interp_range`: the segment of `frac` holding `f` and the remainder within it.
#[allow(clippy::float_cmp)]
fn interp_range(frac: &[f32], n: i32, f: f32) -> (i32, f32) {
    for i in 0..n {
        let iu = i as usize;
        if f <= frac[iu + 1] {
            let rest = f - frac[iu];
            let rest = if rest == 0.0 {
                0.0
            } else {
                rest / (frac[iu + 1] - frac[iu])
            };
            if i == n - 1 && rest == 1.0 {
                return (n, 0.0);
            }
            return (i, rest);
        }
    }
    (n, 0.0)
}

/// `interp_bilinear_quad_v3`.
fn bilinear(q: [Vec3; 4], u: f32, v: f32) -> Vec3 {
    q[0] * ((1.0 - u) * (1.0 - v))
        + q[1] * (u * (1.0 - v))
        + q[2] * (u * v)
        + q[3] * ((1.0 - u) * v)
}

/// One resampled grid point of `interp_vmesh`.
fn interp_point(
    vm_in: &VMesh,
    i: i32,
    (j_in, restj): (i32, f32),
    (k_in, restk): (i32, f32),
) -> Vec3 {
    let eps = geom::BEVEL_EPSILON_D;
    if restj < eps && restk < eps {
        return vm_in.canon(i, j_in, k_in).co;
    }
    let ns_in = vm_in.seg;
    let j0inc = i32::from(!(restj < eps || j_in == ns_in));
    let k0inc = i32::from(!(restk < eps || k_in == ns_in));
    let q = [
        vm_in.canon(i, j_in, k_in).co,
        vm_in.canon(i, j_in, k_in + k0inc).co,
        vm_in.canon(i, j_in + j0inc, k_in + k0inc).co,
        vm_in.canon(i, j_in + j0inc, k_in).co,
    ];
    bilinear(q, restk, restj)
}

/// `interp_vmesh`: resamples `vm_in` to `nseg` segments.
pub(super) fn interp_vmesh(ctx: &Ctx, vm_in: &VMesh, bounds: &[BoundVert], nseg: i32) -> VMesh {
    let n_bndv = vm_in.count;
    let ns_in = vm_in.seg;
    let nseg2 = nseg / 2;
    let odd = nseg % 2;
    let mut vm_out = VMesh::new_adj(n_bndv, nseg, vm_in.boundstart);
    let mut prev_frac = vmesh_fracs(vm_in, n_bndv - 1);
    let mut b = vm_in.boundstart;
    let mut prev_new_frac = profile_fracs(ctx, &bounds[bounds[b].prev], nseg);
    for i in 0..n_bndv {
        let frac = vmesh_fracs(vm_in, i);
        let new_frac = profile_fracs(ctx, &bounds[b], nseg);
        for j in 0..nseg2 + odd {
            for k in 0..=nseg2 {
                let (k_in, restk) = interp_range(&frac, ns_in, new_frac[k as usize]);
                let (k_in_prev, restkprev) =
                    interp_range(&prev_frac, ns_in, prev_new_frac[(nseg - j) as usize]);
                let mut j_in = ns_in - k_in_prev;
                let mut restj = -restkprev;
                if restj > -geom::BEVEL_EPSILON_D {
                    restj = 0.0;
                } else {
                    j_in -= 1;
                    restj += 1.0;
                }
                vm_out.at_mut(i, j, k).co = interp_point(vm_in, i, (j_in, restj), (k_in, restk));
            }
        }
        b = bounds[b].next;
        prev_frac = frac;
        prev_new_frac = new_frac;
    }
    if odd == 0 {
        vm_out.at_mut(0, nseg2, nseg2).co = vm_in.center();
    }
    vm_out.copy_equiv_verts();
    vm_out
}

/// The boundary smoothing of `cubic_subdiv` (skipped for custom profiles).
fn smooth_boundary(ctx: &Ctx, co: Vec3, prev: Vec3, next: Vec3) -> Vec3 {
    if !ctx.custom_profile.is_empty() {
        return co;
    }
    let mut acc = prev + next;
    acc += co * -2.0;
    co + acc * (-1.0f32 / 6.0)
}

/// The boundary steps of `cubic_subdiv`: smoothed even and odd boundary points.
fn subdiv_boundary(ctx: &Ctx, vm_in: &mut VMesh, vm_out: &mut VMesh, bounds: &[BoundVert]) {
    let n = vm_in.count;
    let ns_in = vm_in.seg;
    let ns_out = vm_out.seg;
    for i in 0..n {
        vm_out.at_mut(i, 0, 0).co = vm_in.at(i, 0, 0).co;
        for k in 1..ns_in {
            let co = vm_in.at(i, 0, k).co;
            let co = smooth_boundary(ctx, co, vm_in.at(i, 0, k - 1).co, vm_in.at(i, 0, k + 1).co);
            let c = vm_out.canon_idx(i, 0, 2 * k);
            vm_out.mesh[c].co = co;
        }
    }
    let mut b = vm_out.boundstart;
    for i in 0..n {
        for k in (1..ns_out).step_by(2) {
            let co = profile::get_profile_point(ctx, &bounds[b].profile, k, ns_out);
            let prev = vm_out.canon(i, 0, k - 1).co;
            let next = vm_out.canon(i, 0, k + 1).co;
            let c = vm_out.canon_idx(i, 0, k);
            vm_out.mesh[c].co = smooth_boundary(ctx, co, prev, next);
        }
        b = bounds[b].next;
    }
    vm_out.copy_equiv_verts();
    for i in 0..n {
        for k in 0..ns_in {
            vm_in.at_mut(i, 0, k).co = vm_out.at(i, 0, 2 * k).co;
        }
    }
    vm_in.copy_equiv_verts();
}

/// The face, vertical edge and horizontal edge points of `cubic_subdiv`.
fn subdiv_face_edge_points(vm_in: &VMesh, vm_out: &mut VMesh) {
    let n = vm_in.count;
    let ns_in2 = vm_in.seg / 2;
    let at = |vm: &VMesh, i, j, k| vm.at(i, j, k).co;
    for i in 0..n {
        for j in 0..ns_in2 {
            for k in 0..ns_in2 {
                vm_out.at_mut(i, 2 * j + 1, 2 * k + 1).co = avg4(
                    at(vm_in, i, j, k),
                    at(vm_in, i, j, k + 1),
                    at(vm_in, i, j + 1, k),
                    at(vm_in, i, j + 1, k + 1),
                );
            }
        }
    }
    for i in 0..n {
        for j in 0..ns_in2 {
            for k in 1..=ns_in2 {
                let co = avg4(
                    at(vm_in, i, j, k),
                    at(vm_in, i, j + 1, k),
                    vm_out.canon(i, 2 * j + 1, 2 * k - 1).co,
                    vm_out.canon(i, 2 * j + 1, 2 * k + 1).co,
                );
                vm_out.at_mut(i, 2 * j + 1, 2 * k).co = co;
            }
        }
    }
    for i in 0..n {
        for j in 1..ns_in2 {
            for k in 0..ns_in2 {
                let co = avg4(
                    at(vm_in, i, j, k),
                    at(vm_in, i, j, k + 1),
                    vm_out.canon(i, 2 * j - 1, 2 * k + 1).co,
                    vm_out.canon(i, 2 * j + 1, 2 * k + 1).co,
                );
                vm_out.at_mut(i, 2 * j, 2 * k + 1).co = co;
            }
        }
    }
}

/// The interior vertex points of `cubic_subdiv`.
fn subdiv_interior(vm_in: &VMesh, vm_out: &mut VMesh) {
    const GAMMA: f32 = 0.25;
    const BETA: f32 = -GAMMA;
    let ns_in2 = vm_in.seg / 2;
    for i in 0..vm_in.count {
        for j in 1..ns_in2 {
            for k in 1..=ns_in2 {
                let c = |jj, kk| vm_out.canon(i, jj, kk).co;
                let co1 = avg4(
                    c(2 * j, 2 * k - 1),
                    c(2 * j, 2 * k + 1),
                    c(2 * j - 1, 2 * k),
                    c(2 * j + 1, 2 * k),
                );
                let co2 = avg4(
                    c(2 * j - 1, 2 * k - 1),
                    c(2 * j + 1, 2 * k - 1),
                    c(2 * j - 1, 2 * k + 1),
                    c(2 * j + 1, 2 * k + 1),
                );
                let co = co1 + co2 * BETA + vm_in.at(i, j, k).co * GAMMA;
                vm_out.at_mut(i, 2 * j, 2 * k).co = co;
            }
        }
    }
}

/// The Sabin-modified center vertex of `cubic_subdiv`.
fn subdiv_center(vm_in: &VMesh, vm_out: &mut VMesh) {
    let n = vm_in.count;
    let ns_in = vm_in.seg;
    let gamma_c = geom::sabin_gamma(n);
    let beta_c = -gamma_c;
    let (mut co1, mut co2) = (Vec3::ZERO, Vec3::ZERO);
    for i in 0..n {
        co1 += vm_out.at(i, ns_in, ns_in - 1).co;
        co2 += vm_out.at(i, ns_in - 1, ns_in - 1).co;
        co2 += vm_out.at(i, ns_in - 1, ns_in + 1).co;
    }
    let co = co1 * (1.0 / n as f32)
        + co2 * (beta_c / (2.0 * n as f32))
        + vm_in.at(0, ns_in / 2, ns_in / 2).co * gamma_c;
    for i in 0..n {
        vm_out.at_mut(i, ns_in, ns_in).co = co;
    }
}

/// `cubic_subdiv`: one step of Levin's cubic subdivision; doubles the segment count.
pub(super) fn cubic_subdiv(ctx: &Ctx, vm_in: &mut VMesh, bounds: &[BoundVert]) -> VMesh {
    let n = vm_in.count;
    let ns_in = vm_in.seg;
    let ns_out = 2 * ns_in;
    let mut vm_out = VMesh::new_adj(n, ns_out, vm_in.boundstart);
    subdiv_boundary(ctx, vm_in, &mut vm_out, bounds);
    subdiv_face_edge_points(vm_in, &mut vm_out);
    subdiv_interior(vm_in, &mut vm_out);
    vm_out.copy_equiv_verts();
    subdiv_center(vm_in, &mut vm_out);
    let mut b = vm_out.boundstart;
    for i in 0..n {
        let inext = (i + 1) % n;
        for k in 0..=ns_out {
            let pco = profile::get_profile_point(ctx, &bounds[b].profile, k, ns_out);
            vm_out.at_mut(i, 0, k).co = pco;
            if k >= ns_in && k < ns_out {
                vm_out.at_mut(inext, ns_out - k, 0).co = pco;
            }
        }
        b = bounds[b].next;
    }
    vm_out
}

/// The seg = 2 seed grid of `adj_vmesh`: boundary, profile midpoints and a center at
/// `fullness` towards the original vertex.
fn seed_vmesh(ctx: &Ctx, emesh: &EMesh, bv: &BevVert) -> VMesh {
    let n = bv.vmesh.count;
    let mut vm0 = VMesh::new_adj(n, 2, bv.vmesh.boundstart);
    let mut center = Vec3::ZERO;
    let mut b = vm0.boundstart;
    for i in 0..n {
        let bnd = &bv.bounds[b];
        vm0.at_mut(i, 0, 0).co = bnd.nv.co;
        vm0.at_mut(i, 0, 1).co = profile::get_profile_point(ctx, &bnd.profile, 1, 2);
        center += bnd.nv.co;
        b = bnd.next;
    }
    center /= n as f32;
    let center_dir = emesh.src.positions[bv.v as usize] - center;
    vm0.at_mut(0, 1, 1).co = if center_dir.length_squared() > BEVEL_EPSILON_SQ {
        center + center_dir * ctx.pro_spacing.fullness
    } else {
        center
    };
    vm0.copy_equiv_verts();
    vm0
}

/// `adj_vmesh`: the general ADJ grid of `bv`.
pub(super) fn adj_vmesh(ctx: &Ctx, emesh: &EMesh, bv: &BevVert) -> VMesh {
    let n_bndv = bv.vmesh.count;
    let nseg = bv.vmesh.seg;
    #[allow(clippy::float_cmp)]
    let square_in = ctx.pro_super_r == PRO_SQUARE_IN_R;
    if n_bndv == 3 && cube::tri_corner_test(ctx, emesh, bv) != -1 && !square_in {
        return cube::tri_corner_adj_vmesh(ctx, emesh, bv);
    }
    let mut vm1 = seed_vmesh(ctx, emesh, bv);
    loop {
        vm1 = cubic_subdiv(ctx, &mut vm1, &bv.bounds);
        if vm1.seg >= nseg {
            break;
        }
    }
    if vm1.seg != nseg {
        vm1 = interp_vmesh(ctx, &vm1, &bv.bounds, nseg);
    }
    vm1
}
