//! Superellipse profile spacing and per-boundary-vertex profile setup (`namespace profile`).

use super::emesh::EMesh;
use super::geom;
use super::math;
use super::state::Ctx;
use super::types::{BevVert, Profile, ProfileSpacing};
use bevy_math::{Mat4, Vec3};

pub(super) const PRO_SQUARE_R: f32 = 1e4;
pub(super) const PRO_CIRCLE_R: f32 = 2.0;
pub(super) const PRO_LINE_R: f32 = 1.0;
pub(super) const PRO_SQUARE_IN_R: f32 = 0.0;

/// `superellipse_co`.
fn superellipse_co(x: f64, r: f32, rbig: bool) -> f64 {
    let dr = f64::from(r);
    if rbig {
        (1.0 - x.powf(dr)).powf(1.0 / dr)
    } else {
        1.0 - (1.0 - (1.0 - x).powf(dr)).powf(1.0 / dr)
    }
}

fn chord(x0: f64, y0: f64, x: f64, y: f64) -> f64 {
    ((x - x0).powf(2.0) + (y - y0).powf(2.0)).sqrt()
}

/// `find_superellipse_chord_endpoint`: Illinois false position search.
fn find_superellipse_chord_endpoint(x0: f64, dtarget: f64, r: f32, rbig: bool) -> f64 {
    const TOL: f64 = 1e-13;
    const MAXITER: i32 = 10;
    let y0 = superellipse_co(x0, r, rbig);
    let mut xmin = (x0 + std::f64::consts::SQRT_2 / 2.0 * dtarget).min(1.0);
    let mut xmax = (x0 + dtarget).min(1.0);
    let ymin = superellipse_co(xmin, r, rbig);
    let ymax = superellipse_co(xmax, r, rbig);
    let mut dmaxerr = chord(x0, y0, xmax, ymax) - dtarget;
    let mut dminerr = chord(x0, y0, xmin, ymin) - dtarget;
    let mut xnew = xmax - dmaxerr * (xmax - xmin) / (dmaxerr - dminerr);
    let mut lastupdated_upper = true;
    for _ in 0..MAXITER {
        let ynew = superellipse_co(xnew, r, rbig);
        let dnewerr = chord(x0, y0, xnew, ynew) - dtarget;
        if dnewerr.abs() < TOL {
            break;
        }
        if dnewerr < 0.0 {
            xmin = xnew;
            dminerr = dnewerr;
            if lastupdated_upper {
                xnew = xmax - dmaxerr * (xmax - xmin) / (dmaxerr - dminerr);
            } else {
                xnew = (dmaxerr / 2.0 * xmin - dminerr * xmax) / (dmaxerr / 2.0 - dminerr);
            }
            lastupdated_upper = false;
        } else {
            xmax = xnew;
            dmaxerr = dnewerr;
            if lastupdated_upper {
                xnew = (dmaxerr * xmin - dminerr / 2.0 * xmax) / (dmaxerr - dminerr / 2.0);
            } else {
                xnew = xmax - dmaxerr * (xmax - xmin) / (dmaxerr - dminerr);
            }
            lastupdated_upper = true;
        }
    }
    xnew
}

/// `find_even_superellipse_chords_general`.
fn find_even_superellipse_chords_general(seg: i32, r: f32, xvals: &mut [f64], yvals: &mut [f64]) {
    const SMOOTHITERMAX: i32 = 10;
    const ERROR_TOL: f64 = 1e-7;
    let imax = ((seg + 1) / 2 - 1) as usize;
    let seg_odd = seg % 2 == 1;
    let (rbig, mx) = if r > 1.0 {
        (true, 0.5f64.powf(1.0 / f64::from(r)))
    } else {
        (false, 1.0 - 0.5f64.powf(1.0 / f64::from(r)))
    };
    for i in 0..=imax {
        xvals[i] = i as f64 * mx / f64::from(seg) * 2.0;
        yvals[i] = superellipse_co(xvals[i], r, rbig);
    }
    yvals[0] = 1.0;
    for _ in 0..SMOOTHITERMAX {
        let mut sum = 0.0;
        let mut dmin = 2.0f64;
        let mut dmax = 0.0f64;
        for i in 0..imax {
            let d = chord(xvals[i], yvals[i], xvals[i + 1], yvals[i + 1]);
            sum += d;
            dmax = d.max(dmax);
            dmin = d.min(dmin);
        }
        let davg = if seg_odd {
            sum += std::f64::consts::SQRT_2 / 2.0 * (yvals[imax] - xvals[imax]);
            sum / (imax as f64 + 0.5)
        } else {
            sum += chord(xvals[imax], yvals[imax], mx, mx);
            sum / (imax as f64 + 1.0)
        };
        let precision_reached = dmax - davg <= ERROR_TOL && dmin - davg >= ERROR_TOL;
        if precision_reached {
            break;
        }
        for i in 1..=imax {
            xvals[i] = find_superellipse_chord_endpoint(xvals[i - 1], davg, r, rbig);
            yvals[i] = superellipse_co(xvals[i], r, rbig);
        }
    }
    if !seg_odd {
        xvals[imax + 1] = mx;
        yvals[imax + 1] = mx;
    }
    let seg = seg as usize;
    for i in imax + 1..=seg {
        yvals[i] = xvals[seg - i];
        xvals[i] = yvals[seg - i];
    }
    if !rbig {
        for i in 0..=seg {
            let temp = xvals[i];
            xvals[i] = 1.0 - yvals[i];
            yvals[i] = 1.0 - temp;
        }
    }
}

/// `find_even_superellipse_chords`.
#[allow(clippy::float_cmp)]
fn find_even_superellipse_chords(n: i32, r: f32, xvals: &mut [f64], yvals: &mut [f64]) {
    let seg_odd = n % 2 == 1;
    let n2 = n / 2;
    let nu = n as usize;
    if r == PRO_LINE_R {
        for i in 0..=nu {
            xvals[i] = i as f64 / f64::from(n);
            yvals[i] = 1.0 - i as f64 / f64::from(n);
        }
        return;
    }
    if r == PRO_CIRCLE_R {
        let temp = std::f64::consts::FRAC_PI_2 / f64::from(n);
        for i in 0..=nu {
            xvals[i] = (i as f64 * temp).sin();
            yvals[i] = (i as f64 * temp).cos();
        }
        return;
    }
    if r == PRO_SQUARE_IN_R || r == PRO_SQUARE_R {
        let temp = 1.0 / (f64::from(n2) + std::f64::consts::SQRT_2 / 2.0);
        for i in 0..=n2 as usize {
            let step = if seg_odd {
                i as f64 * temp
            } else {
                i as f64 / f64::from(n2)
            };
            if r == PRO_SQUARE_IN_R {
                xvals[i] = 0.0;
                yvals[i] = 1.0 - step;
            } else {
                xvals[i] = step;
                yvals[i] = 1.0;
            }
            xvals[nu - i] = yvals[i];
            yvals[nu - i] = xvals[i];
        }
        return;
    }
    find_even_superellipse_chords_general(n, r, xvals, yvals);
}

/// `find_profile_fullness`.
#[allow(clippy::float_cmp)]
pub(super) fn find_profile_fullness(ctx: &Ctx) -> f32 {
    const CIRCLE_FULLNESS: [f32; 11] = [
        0.0, 0.559, 0.642, 0.551, 0.646, 0.624, 0.646, 0.619, 0.647, 0.639, 0.647,
    ];
    let nseg = ctx.segments;
    if !ctx.custom_profile.is_empty() {
        let mut fullness = 0.0f32;
        for i in 0..nseg as usize {
            fullness +=
                (ctx.pro_spacing.xvals[i] + ctx.pro_spacing.yvals[i]) as f32 / (2.0 * nseg as f32);
        }
        return fullness;
    }
    if ctx.pro_super_r == PRO_LINE_R {
        0.0
    } else if ctx.pro_super_r == PRO_CIRCLE_R && nseg > 0 && nseg <= 11 {
        CIRCLE_FULLNESS[(nseg - 1) as usize]
    } else if nseg % 2 == 0 {
        2.4506 * ctx.shape - 0.000_003_00 * nseg as f32 - 0.6266
    } else {
        2.3635 * ctx.shape + 0.000_152 * nseg as f32 - 0.6060
    }
}

/// Resamples the custom profile at `n` even intervals (`fill_from_custom`).
fn fill_from_custom(ctx: &Ctx, n: i32) -> (Vec<f64>, Vec<f64>) {
    let src = &ctx.custom_profile;
    let src_n = src.len() as i32 - 1;
    let mut xs = Vec::with_capacity(n as usize + 1);
    let mut ys = Vec::with_capacity(n as usize + 1);
    for i in 0..=n {
        let t = i as f32 * src_n as f32 / n as f32;
        let lo = (t as i32).min(src_n - 1);
        let hi = lo + 1;
        let f = t - lo as f32;
        let (a, b) = (src[lo as usize], src[hi as usize]);
        xs.push(f64::from((1.0 - f) * a.x + f * b.x));
        ys.push(f64::from((1.0 - f) * a.y + f * b.y));
    }
    (xs, ys)
}

fn superellipse_spacing(n: i32, r: f32) -> (Vec<f64>, Vec<f64>) {
    let mut xs = vec![0.0; n as usize + 1];
    let mut ys = vec![0.0; n as usize + 1];
    find_even_superellipse_chords(n, r, &mut xs, &mut ys);
    (xs, ys)
}

/// `set_profile_spacing`.
pub(super) fn set_profile_spacing(ctx: &Ctx, pro_spacing: &mut ProfileSpacing, custom: bool) {
    let segments = ctx.segments;
    if segments <= 1 {
        pro_spacing.seg_2 = 0;
        return;
    }
    let seg_2 = (segments as u32).next_power_of_two().max(4) as i32;
    pro_spacing.seg_2 = seg_2;
    if seg_2 != segments {
        let (xs, ys) = if custom {
            fill_from_custom(ctx, seg_2)
        } else {
            superellipse_spacing(seg_2, ctx.pro_super_r)
        };
        pro_spacing.xvals_2 = xs;
        pro_spacing.yvals_2 = ys;
    }
    let (xs, ys) = if custom {
        fill_from_custom(ctx, segments)
    } else {
        superellipse_spacing(segments, ctx.pro_super_r)
    };
    pro_spacing.xvals = xs;
    pro_spacing.yvals = ys;
    if seg_2 == segments {
        pro_spacing.xvals_2.clone_from(&pro_spacing.xvals);
        pro_spacing.yvals_2.clone_from(&pro_spacing.yvals);
    }
}

/// `project_to_edge`.
fn project_to_edge(emesh: &EMesh, e: i32, co_a: Vec3, co_b: Vec3) -> Vec3 {
    let [a, b] = emesh.edge_verts(e);
    let (kind, projco, _) =
        math::isect_line_line(emesh.vert_position(a), emesh.vert_position(b), co_a, co_b);
    if kind == 0 {
        emesh.vert_position(a)
    } else {
        projco
    }
}

/// Middle of a collinear profile at a vertex with beveled neighbours on both sides.
fn collinear_middle(
    emesh: &EMesh,
    bv: &BevVert,
    e: usize,
    start: Vec3,
    end: Vec3,
    pro: &mut Profile,
) -> bool {
    let eh = &bv.edges[e];
    let (eprev, enext) = (&bv.edges[eh.prev], &bv.edges[eh.next]);
    if !(eprev.is_bev && enext.is_bev && bv.selcount >= 3) {
        return false;
    }
    let ep = emesh.src.edges[eprev.e as usize];
    let en = emesh.src.edges[enext.e as usize];
    let d3 = math::normalize(emesh.vert_position(ep[0]) - emesh.vert_position(ep[1]));
    let d4 = math::normalize(emesh.vert_position(en[0]) - emesh.vert_position(en[1]));
    if geom::nearly_parallel(d3, d4) {
        pro.middle = math::midpoint(start, end);
        return true;
    }
    let (kind, meetco, _) = math::isect_line_line(start, start + d3, end, end + d4);
    if kind != 0 {
        pro.middle = meetco;
        false
    } else {
        pro.middle = math::midpoint(start, end);
        true
    }
}

/// Profile of a beveled edge half; returns whether it must fall back to a line.
fn bev_edge_profile(
    ctx: &Ctx,
    emesh: &EMesh,
    bv: &BevVert,
    e: usize,
    start: Vec3,
    end: Vec3,
    pro: &mut Profile,
) -> bool {
    let eh = &bv.edges[e];
    let mut linear = false;
    pro.super_r = ctx.pro_super_r;
    let ev = emesh.src.edges[eh.e as usize];
    pro.proj_dir = emesh.vert_position(ev[0]) - emesh.vert_position(ev[1]);
    if eh.is_rev {
        pro.proj_dir = -pro.proj_dir;
    }
    pro.proj_dir = math::normalize(pro.proj_dir);
    pro.middle = project_to_edge(emesh, eh.e, start, end);
    pro.start = start;
    pro.end = end;
    let d1 = math::normalize(pro.middle - start);
    let d2 = math::normalize(pro.middle - end);
    pro.plane_no = math::normalize(d1.cross(d2));
    if geom::nearly_parallel(d1, d2) {
        let v_co = emesh.src.positions[bv.v as usize];
        pro.middle = v_co;
        linear = collinear_middle(emesh, bv, e, start, end, pro);
        pro.end = end;
        let d1 = math::normalize(pro.middle - start);
        let d2 = math::normalize(pro.middle - end);
        pro.plane_no = math::normalize(d1.cross(d2));
        if geom::nearly_parallel(d1, d2) {
            linear = true;
        } else {
            pro.plane_co = v_co;
            pro.proj_dir = pro.plane_no;
        }
    }
    pro.plane_co = start;
    linear
}

/// `set_profile_params` for boundary vertex `b` of `bv`.
pub(super) fn set_profile_params(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert, b: usize) {
    let bndv = &bv.bounds[b];
    let start = bndv.nv.co;
    let end = bv.bounds[bndv.next].nv.co;
    let mut pro = std::mem::take(&mut bv.bounds[b].profile);
    let bndv = &bv.bounds[b];
    let mut do_linear_interp = true;
    if let Some(e) = bndv.ebev {
        do_linear_interp = bev_edge_profile(ctx, emesh, bv, e, start, end, &mut pro);
    } else if bndv.is_arc_start {
        pro.start = start;
        pro.end = end;
        pro.super_r = PRO_CIRCLE_R;
        pro.plane_co = Vec3::ZERO;
        pro.plane_no = Vec3::ZERO;
        pro.proj_dir = Vec3::ZERO;
        do_linear_interp = false;
    } else if ctx.is_vertex_bevel() {
        pro.start = start;
        pro.middle = emesh.src.positions[bv.v as usize];
        pro.end = end;
        pro.super_r = ctx.pro_super_r;
        pro.plane_co = Vec3::ZERO;
        pro.plane_no = Vec3::ZERO;
        pro.proj_dir = Vec3::ZERO;
        do_linear_interp = false;
    }
    if do_linear_interp {
        pro.super_r = PRO_LINE_R;
        pro.start = start;
        pro.end = end;
        pro.middle = math::midpoint(start, end);
        pro.plane_co = Vec3::ZERO;
        pro.plane_no = Vec3::ZERO;
        pro.proj_dir = Vec3::ZERO;
    }
    bv.bounds[b].profile = pro;
}

/// `move_profile_plane`.
pub(super) fn move_profile_plane(pro: &mut Profile, bmvert_co: Vec3) {
    if math::is_zero(pro.proj_dir) {
        return;
    }
    let d1 = math::normalize(bmvert_co - pro.start);
    let d2 = math::normalize(bmvert_co - pro.end);
    let (no, l1) = math::normalize_len(d1.cross(d2));
    let (no2, l2) = math::normalize_len(d1.cross(pro.proj_dir));
    let (no3, l3) = math::normalize_len(d2.cross(pro.proj_dir));
    if l1 > geom::BEVEL_EPSILON_BIG && l2 > geom::BEVEL_EPSILON_BIG && l3 > geom::BEVEL_EPSILON_BIG
    {
        let dot2 = no.dot(no2);
        let dot3 = no.dot(no3);
        if dot2.abs() < 1.0 - geom::BEVEL_EPSILON_BIG && dot3.abs() < 1.0 - geom::BEVEL_EPSILON_BIG
        {
            pro.plane_no = no;
        }
    }
    pro.special_params = true;
}

/// `move_weld_profile_planes`.
pub(super) fn move_weld_profile_planes(bv: &mut BevVert, b1: usize, b2: usize, v_co: Vec3) {
    let (p1, p2) = (
        bv.bounds[b1].profile.proj_dir,
        bv.bounds[b2].profile.proj_dir,
    );
    if math::is_zero(p1) || math::is_zero(p2) {
        return;
    }
    let d1 = v_co - bv.bounds[b1].nv.co;
    let d2 = v_co - bv.bounds[b2].nv.co;
    let (no, l1) = math::normalize_len(d1.cross(d2));
    let (no2, l2) = math::normalize_len(d1.cross(p1));
    let (no3, l3) = math::normalize_len(d2.cross(p2));
    if l1 != 0.0 && (l2 != 0.0 || l3 != 0.0) {
        let dot1 = no.dot(no2).abs();
        let dot2 = no.dot(no3).abs();
        if (dot1 - 1.0).abs() > geom::BEVEL_EPSILON_D {
            bv.bounds[b1].profile.plane_no = no;
        }
        if (dot2 - 1.0).abs() > geom::BEVEL_EPSILON_D {
            bv.bounds[b2].profile.plane_no = no;
        }
    }
    bv.bounds[b1].profile.special_params = true;
    bv.bounds[b2].profile.special_params = true;
}

/// `calculate_profile_segments`.
pub(super) fn calculate_profile_segments(
    pro: &Profile,
    map: Option<&Mat4>,
    reversed: bool,
    ns: i32,
    xvals: &[f64],
    yvals: &[f64],
) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(ns as usize + 1);
    for k in 0..=ns {
        let co = if k == 0 {
            pro.start
        } else if k == ns {
            pro.end
        } else if let Some(map) = map {
            let ku = k as usize;
            let ri = (ns - k) as usize;
            let p = if reversed {
                Vec3::new(yvals[ri] as f32, xvals[ri] as f32, 0.0)
            } else {
                Vec3::new(xvals[ku] as f32, yvals[ku] as f32, 0.0)
            };
            math::transform_point(map, p)
        } else {
            math::interpolate(pro.start, pro.end, k as f32 / ns as f32)
        };
        if math::is_zero(pro.proj_dir) {
            out.push(co);
        } else {
            let co2 = co + pro.proj_dir;
            out.push(math::isect_line_plane(co, co2, pro.plane_co, pro.plane_no).unwrap_or(co));
        }
    }
    out
}

/// `calculate_profile`.
#[allow(clippy::float_cmp)]
pub(super) fn calculate_profile(ctx: &Ctx, pro: &mut Profile, reversed: bool) {
    let spacing = &ctx.pro_spacing;
    if ctx.segments <= 1 {
        return;
    }
    let need_2 = ctx.segments != spacing.seg_2;
    let map = if ctx.custom_profile.is_empty() && pro.super_r == PRO_LINE_R {
        None
    } else {
        geom::make_unit_square_map(pro.start, pro.middle, pro.end)
    };
    pro.prof_co = calculate_profile_segments(
        pro,
        map.as_ref(),
        reversed,
        ctx.segments,
        &spacing.xvals,
        &spacing.yvals,
    );
    pro.prof_co_2 = if need_2 {
        calculate_profile_segments(
            pro,
            map.as_ref(),
            reversed,
            spacing.seg_2,
            &spacing.xvals_2,
            &spacing.yvals_2,
        )
    } else {
        pro.prof_co.clone()
    };
}

/// `get_profile_point`.
pub(super) fn get_profile_point(ctx: &Ctx, pro: &Profile, i: i32, nseg: i32) -> Vec3 {
    if ctx.segments == 1 {
        return if i == 0 { pro.start } else { pro.end };
    }
    if nseg == ctx.segments {
        return pro.prof_co[i as usize];
    }
    let subsample_spacing = ctx.pro_spacing.seg_2 / nseg;
    pro.prof_co_2[(i * subsample_spacing) as usize]
}

/// `calculate_vm_profiles` for every boundary vertex of `bv`.
pub(super) fn calculate_vm_profiles(ctx: &Ctx, emesh: &EMesh, bv: &mut BevVert) {
    for b in bv.ring() {
        if !bv.bounds[b].profile.special_params {
            set_profile_params(ctx, emesh, bv, b);
        }
        let mut reverse_profile = false;
        if !ctx.custom_profile.is_empty() {
            let bndv = &bv.bounds[b];
            let miter_profile = bndv.is_arc_start || bndv.is_patch_start;
            reverse_profile = !bndv.is_profile_start && !miter_profile;
        }
        calculate_profile(ctx, &mut bv.bounds[b].profile, reverse_profile);
    }
}
