//! Blender 5.2 `GeometryNodeMeshBevel` kernel.
//!
//! Supports both `Edges` (per-edge 4-offset asymmetric bevels) and `Vertices` modes,
//! arbitrary `Segments`, Blender 5.2 superellipse `Shape`, custom `Profile` curve sampling,
//! `adj` corner grid patches for multi-way junctions, attribute propagation, and the
//! `Vertex Face`, `Edge Face`, `Outer Edge`, and `Mid Edge` anonymous selection outputs.

use super::{AttrColumn, AttrDomainIr, AttrValue, GeoData, PointTable};
use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const EPS: f32 = 1e-6;

/// Target element kind for `GeometryNodeMeshBevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BevelAffect {
    /// Bevel selected vertices.
    Vertices,
    /// Bevel selected edges.
    Edges,
}

/// Optional internal anonymous attribute names emitted by `GeometryNodeMeshBevel`.
#[derive(Debug, Clone, Default)]
pub struct BevelAttrNames {
    /// `FACE` boolean mask marking new faces created for vertices.
    pub vertex_face: Option<String>,
    /// `FACE` boolean mask marking new faces created for edges.
    pub edge_face: Option<String>,
    /// `EDGE` boolean mask marking outer boundary edges of new edge bevel strips.
    pub outer_edge: Option<String>,
    /// `EDGE` boolean mask marking center edges of bevel strips.
    pub mid_edge: Option<String>,
}

/// Parameters controlling [`mesh_bevel`].
#[derive(Debug, Clone)]
pub struct BevelParams {
    /// Whether bevel operates on vertices or edges.
    pub affect: BevelAffect,
    /// Number of bevel profile segments (`>= 1`).
    pub segments: usize,
    /// Superellipse shape factor in `[0, 1]` (`0.5` = circular arc, `0.25` = linear chamfer).
    pub shape: f32,
    /// Optional sampled XY profile curve (`(0, 1) -> (1, 0)`).
    pub custom_profile: Vec<Vec2>,
    /// Optional anonymous selection output attribute names.
    pub attrs: BevelAttrNames,
}

/// Samples the first spline of a curve [`GeoData`] into `(x, y)` profile points.
#[must_use]
pub fn sample_profile_curve(curve_geo: &GeoData) -> Vec<Vec2> {
    let Some(spline) = curve_geo.curves.as_ref().and_then(|c| c.splines.first()) else {
        return Vec::new();
    };
    if spline.polyline.len() < 2 {
        return Vec::new();
    }
    spline
        .polyline
        .iter()
        .map(|p| Vec2::new(p.x, p.y))
        .collect()
}

/// Evaluates the Blender-exact beveled profile point between `p0` and `p1` around `corner`.
///
/// Matches Blender 5.2's superellipse parameterization:
/// at `t = 0.5`, `u = v = sqrt(shape)`.
fn eval_corner_arc_point(
    p0: Vec3,
    p1: Vec3,
    corner: Vec3,
    shape: f32,
    t: f32,
    custom_profile: &[Vec2],
) -> Vec3 {
    if t <= 0.0 {
        return p0;
    }
    if t >= 1.0 {
        return p1;
    }
    let m = (p0 - corner) + (p1 - corner);
    let p_origin = corner + m;
    let a0 = p0 - p_origin;
    let a1 = p1 - p_origin;
    if custom_profile.len() >= 2 {
        let fidx = t * ((custom_profile.len() - 1) as f32);
        let i0 = (fidx.floor() as usize).min(custom_profile.len() - 2);
        let frac = fidx - (i0 as f32);
        let s = custom_profile[i0].lerp(custom_profile[i0 + 1], frac);
        return p_origin + a0 * s.y + a1 * s.x;
    }
    let sh = shape.clamp(0.0, 1.0);
    if sh <= 1e-6 {
        return p_origin;
    }
    if sh >= 1.0 - 1e-6 {
        return corner;
    }
    let exp = -sh.log2();
    let angle = t * std::f32::consts::FRAC_PI_2;
    let u = angle.cos().powf(exp);
    let v = angle.sin().powf(exp);
    p_origin + a0 * u + a1 * v
}

struct HalfEdge {
    face: usize,
    dir: bool, // true if face traverses edge a->b, false if b->a
}

struct MeshTopo {
    edges: Vec<[u32; 2]>,
    edge_faces: Vec<Vec<HalfEdge>>,
    face_verts: Vec<Vec<u32>>,
    face_edges: Vec<Vec<usize>>,
    face_normals: Vec<Vec3>,
    vert_edges: Vec<Vec<usize>>,
}

impl MeshTopo {
    fn from_pt(pt: &PointTable) -> Self {
        let nv = pt.positions.len();
        let nf = pt.face_count();
        let mut edge_map = BTreeMap::new();
        for (ei, &[a, b]) in pt.edges.iter().enumerate() {
            let key = if a < b { [a, b] } else { [b, a] };
            edge_map.insert(key, ei);
        }
        let mut edges = pt.edges.clone();
        let mut edge_faces: Vec<Vec<HalfEdge>> = (0..edges.len()).map(|_| Vec::new()).collect();
        let mut face_verts = Vec::with_capacity(nf);
        let mut face_edges = Vec::with_capacity(nf);
        let mut face_normals = Vec::with_capacity(nf);
        for f in 0..nf {
            let s = pt.face_offsets[f] as usize;
            let e = pt.face_offsets[f + 1] as usize;
            let verts = pt.face_corners[s..e].to_vec();
            let mut fedges = Vec::with_capacity(verts.len());
            for i in 0..verts.len() {
                let a = verts[i];
                let b = verts[(i + 1) % verts.len()];
                let (key, dir) = if a < b {
                    ([a, b], true)
                } else {
                    ([b, a], false)
                };
                let ei = *edge_map.entry(key).or_insert_with(|| {
                    let id = edges.len();
                    edges.push(key);
                    edge_faces.push(Vec::new());
                    id
                });
                let stored_dir = edges[ei][0] == a;
                let _ = dir;
                edge_faces[ei].push(HalfEdge {
                    face: f,
                    dir: stored_dir,
                });
                fedges.push(ei);
            }
            face_normals.push(compute_face_normal(&pt.positions, &verts));
            face_verts.push(verts);
            face_edges.push(fedges);
        }
        let mut vert_edges: Vec<Vec<usize>> = (0..nv).map(|_| Vec::new()).collect();
        for (ei, &[a, b]) in edges.iter().enumerate() {
            if (a as usize) < nv {
                vert_edges[a as usize].push(ei);
            }
            if (b as usize) < nv {
                vert_edges[b as usize].push(ei);
            }
        }
        Self {
            edges,
            edge_faces,
            face_verts,
            face_edges,
            face_normals,
            vert_edges,
        }
    }

    fn edge_other(&self, ei: usize, v: u32) -> u32 {
        let [a, b] = self.edges[ei];
        if a == v { b } else { a }
    }

    fn ordered_vert_fan(&self, pt: &PointTable, v: u32) -> Vec<usize> {
        let inc = &self.vert_edges[v as usize];
        if inc.len() <= 2 {
            return inc.clone();
        }
        let mut next_edge: BTreeMap<usize, usize> = BTreeMap::new();
        let mut in_deg: BTreeMap<usize, usize> = BTreeMap::new();
        for &ei in inc {
            in_deg.entry(ei).or_insert(0);
        }
        for &ei in inc {
            for he in &self.edge_faces[ei] {
                let fe = &self.face_edges[he.face];
                let fv = &self.face_verts[he.face];
                if let Some(pos) = fv.iter().position(|&x| x == v) {
                    let prev_e = fe[(pos + fe.len() - 1) % fe.len()];
                    let curr_e = fe[pos];
                    if prev_e != curr_e {
                        next_edge.insert(curr_e, prev_e);
                        *in_deg.entry(prev_e).or_insert(0) += 1;
                    }
                }
            }
        }
        let start = inc
            .iter()
            .copied()
            .find(|e| in_deg.get(e).copied().unwrap_or(0) == 0)
            .unwrap_or(inc[0]);
        let mut order = Vec::with_capacity(inc.len());
        let mut cur = start;
        let mut seen = BTreeSet::new();
        while seen.insert(cur) {
            order.push(cur);
            if let Some(&nx) = next_edge.get(&cur) {
                cur = nx;
            } else {
                break;
            }
        }
        for &ei in inc {
            if seen.insert(ei) {
                order.push(ei);
            }
        }
        let _ = pt;
        order
    }
}

fn compute_face_normal(positions: &[Vec3], verts: &[u32]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for i in 0..verts.len() {
        let a = positions[verts[i] as usize];
        let b = positions[verts[(i + 1) % verts.len()] as usize];
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    n.normalize_or_zero()
}

fn line_intersect_in_plane(p0: Vec3, d0: Vec3, p1: Vec3, d1: Vec3, normal: Vec3) -> Option<Vec3> {
    let cross = d0.cross(d1);
    let denom = cross.dot(normal);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (p1 - p0).cross(d1).dot(normal) / denom;
    Some(p0 + d0 * t)
}

fn inward_perp(edge_dir: Vec3, face_normal: Vec3, into_face_hint: Vec3) -> Vec3 {
    let p = face_normal.cross(edge_dir).normalize_or_zero();
    if p.dot(into_face_hint) >= 0.0 { p } else { -p }
}

fn slide_along_edge_for_offset(
    v_pos: Vec3,
    bevel_dir: Vec3,
    other_dir: Vec3,
    face_normal: Vec3,
    offset: f32,
) -> Vec3 {
    let hint = other_dir - bevel_dir * other_dir.dot(bevel_dir);
    let perp = inward_perp(bevel_dir, face_normal, hint);
    let denom = other_dir.dot(perp);
    if denom.abs() < 1e-5 {
        v_pos + other_dir * offset
    } else {
        let d = (offset / denom).max(0.0);
        v_pos + other_dir * d
    }
}

struct BevelOut {
    positions: Vec<Vec3>,
    faces: Vec<Vec<u32>>,
    face_src: Vec<Option<usize>>,
    face_is_vert: Vec<bool>,
    face_is_edge: Vec<bool>,
    outer_edges: BTreeSet<[u32; 2]>,
    mid_edges: BTreeSet<[u32; 2]>,
    edge_src: BTreeMap<[u32; 2], usize>,
    vert_src: Vec<u32>,
    face_materials: Vec<u16>,
    face_smooth: Vec<bool>,
}

impl BevelOut {
    fn new(src_pt: &PointTable) -> Self {
        Self {
            positions: src_pt.positions.clone(),
            faces: Vec::new(),
            face_src: Vec::new(),
            face_is_vert: Vec::new(),
            face_is_edge: Vec::new(),
            outer_edges: BTreeSet::new(),
            mid_edges: BTreeSet::new(),
            edge_src: BTreeMap::new(),
            vert_src: (0..src_pt.positions.len() as u32).collect(),
            face_materials: Vec::new(),
            face_smooth: Vec::new(),
        }
    }

    fn record_edge_src(&mut self, a: u32, b: u32, src_ei: usize) {
        let key = if a < b { [a, b] } else { [b, a] };
        self.edge_src.entry(key).or_insert(src_ei);
    }

    fn add_vert(&mut self, pos: Vec3, src_v: u32) -> u32 {
        let id = self.positions.len() as u32;
        self.positions.push(pos);
        self.vert_src.push(src_v);
        id
    }

    fn add_face(&mut self, verts: Vec<u32>, src_f: Option<usize>, mat: u16, smooth: bool) {
        if verts.len() < 3 {
            return;
        }
        self.faces.push(verts);
        self.face_src.push(src_f);
        self.face_is_vert.push(false);
        self.face_is_edge.push(false);
        self.face_materials.push(mat);
        self.face_smooth.push(smooth);
    }

    fn mark_edge(set: &mut BTreeSet<[u32; 2]>, a: u32, b: u32) {
        let key = if a < b { [a, b] } else { [b, a] };
        set.insert(key);
    }
}

struct PatchSpec {
    corner_pos: Vec3,
    src_v: u32,
    segs: usize,
    shape: f32,
    mat: u16,
    smooth: bool,
}

fn build_patch_rings(
    out: &mut BevelOut,
    arcs: &[Vec<u32>],
    spec: &PatchSpec,
    center_pos: Vec3,
) -> Vec<Vec<Vec<u32>>> {
    let k = arcs.len();
    let m = spec.segs / 2;
    let is_even = spec.segs.is_multiple_of(2);
    let center_v = is_even.then(|| out.add_vert(center_pos, spec.src_v));
    let mut rings: Vec<Vec<Vec<u32>>> = Vec::with_capacity(m + 1);
    rings.push(arcs.to_vec());
    for r in 1..=m {
        let sub = spec.segs - 2 * r;
        let t_r = (r as f32) / (m as f32 + if is_even { 0.0 } else { 0.5 });
        let mut ring = Vec::with_capacity(k);
        if sub == 0 {
            let cv = center_v.unwrap_or_else(|| out.add_vert(center_pos, spec.src_v));
            for _ in 0..k {
                ring.push(vec![cv]);
            }
        } else {
            // Allocate `sub` unique verts per arm so each arm shares its corner with the next arm.
            let mut arm_starts: Vec<Vec<u32>> = Vec::with_capacity(k);
            for arm in 0..k {
                let mut inner = Vec::with_capacity(sub);
                for j in 0..sub {
                    let bp = out.positions[rings[0][arm][j + r] as usize];
                    inner.push(out.add_vert(bp.lerp(center_pos, t_r * 0.85), spec.src_v));
                }
                arm_starts.push(inner);
            }
            for arm in 0..k {
                let mut full = arm_starts[arm].clone();
                full.push(arm_starts[(arm + 1) % k][0]);
                ring.push(full);
            }
        }
        rings.push(ring);
    }
    rings
}

/// Emits a `k`-way corner patch filling the ring of `k` boundary arcs (each of length `segs + 1`),
/// matching Blender's `adj` vertex/corner patch topology (`k >= 3`).
fn emit_corner_patch(out: &mut BevelOut, arcs: &[Vec<u32>], spec: &PatchSpec) {
    let k = arcs.len();
    if k < 3 {
        return;
    }
    if spec.segs == 1 {
        let poly: Vec<u32> = arcs.iter().map(|a| a[0]).collect();
        let idx = out.faces.len();
        out.add_face(poly, None, spec.mat, spec.smooth);
        if idx < out.face_is_vert.len() {
            out.face_is_vert[idx] = true;
        }
        return;
    }
    let m = spec.segs / 2;
    let is_even = spec.segs.is_multiple_of(2);
    let avg_bound: Vec3 = arcs
        .iter()
        .map(|a| out.positions[a[0] as usize])
        .sum::<Vec3>()
        / (k as f32);
    let bulge = (spec.shape.clamp(0.0, 1.0) * 2.0).sqrt().min(1.0);
    let center_pos = avg_bound.lerp(spec.corner_pos, (bulge - 0.5).max(0.0));
    let rings = build_patch_rings(out, arcs, spec, center_pos);
    for r in 0..m {
        emit_patch_ring_quads(out, &rings[r], &rings[r + 1], k, spec);
    }
    if !is_even {
        let poly: Vec<u32> = rings[m].iter().map(|arm| arm[0]).collect();
        let idx = out.faces.len();
        out.add_face(poly, None, spec.mat, spec.smooth);
        if idx < out.face_is_vert.len() {
            out.face_is_vert[idx] = true;
        }
    }
}

fn emit_patch_ring_quads(
    out: &mut BevelOut,
    outer: &[Vec<u32>],
    inner: &[Vec<u32>],
    k: usize,
    spec: &PatchSpec,
) {
    let sub_out = outer[0].len() - 1;
    for arm in 0..k {
        let o = &outer[arm];
        let prev_o = &outer[(arm + k - 1) % k];
        let inn = &inner[arm];
        if inn.len() == 1 {
            let mid = sub_out / 2;
            let q = vec![o[0], o[mid], inn[0], prev_o[mid]];
            let idx = out.faces.len();
            out.add_face(q, None, spec.mat, spec.smooth);
            if idx < out.face_is_vert.len() {
                out.face_is_vert[idx] = true;
            }
        } else {
            let q_corner = vec![o[0], o[1], inn[0], prev_o[prev_o.len() - 2]];
            let idx = out.faces.len();
            out.add_face(q_corner, None, spec.mat, spec.smooth);
            if idx < out.face_is_vert.len() {
                out.face_is_vert[idx] = true;
            }
            for j in 0..(inn.len() - 1) {
                let q_mid = vec![o[j + 1], o[j + 2], inn[j + 1], inn[j]];
                let idx2 = out.faces.len();
                out.add_face(q_mid, None, spec.mat, spec.smooth);
                if idx2 < out.face_is_vert.len() {
                    out.face_is_vert[idx2] = true;
                }
            }
        }
    }
}

fn bevel_vertices_mode(
    pt: &PointTable,
    topo: &MeshTopo,
    selected: &[bool],
    offsets: &[f32],
    params: &BevelParams,
) -> BevelOut {
    let mut out = BevelOut::new(pt);
    let nv = pt.positions.len();
    let mut slide_vert: BTreeMap<(u32, usize), u32> = BTreeMap::new();
    let mut vert_arcs: BTreeMap<u32, Vec<Vec<u32>>> = BTreeMap::new();

    for v in 0..nv as u32 {
        if !selected.get(v as usize).copied().unwrap_or(false) {
            continue;
        }
        let off = offsets.get(v as usize).copied().unwrap_or(0.0);
        if off <= EPS {
            continue;
        }
        let fan = topo.ordered_vert_fan(pt, v);
        if fan.is_empty() {
            continue;
        }
        let v_pos = pt.positions[v as usize];
        for &ei in &fan {
            let other = topo.edge_other(ei, v);
            let dir = (pt.positions[other as usize] - v_pos).normalize_or_zero();
            let sv = out.add_vert(v_pos + dir * off, v);
            slide_vert.insert((v, ei), sv);
        }
        if fan.len() >= 3 {
            let mut arcs = Vec::with_capacity(fan.len());
            for i in 0..fan.len() {
                let e0 = fan[i];
                let e1 = fan[(i + 1) % fan.len()];
                let v0 = slide_vert[&(v, e0)];
                let v1 = slide_vert[&(v, e1)];
                let mut arc = Vec::with_capacity(params.segments + 1);
                arc.push(v0);
                let p0 = out.positions[v0 as usize];
                let p1 = out.positions[v1 as usize];
                for s in 1..params.segments {
                    let t = (s as f32) / (params.segments as f32);
                    let pos = eval_corner_arc_point(
                        p0,
                        p1,
                        v_pos,
                        params.shape,
                        t,
                        &params.custom_profile,
                    );
                    arc.push(out.add_vert(pos, v));
                }
                arc.push(v1);
                arcs.push(arc);
            }
            let mat = pt.face_materials.first().copied().unwrap_or(0);
            let smooth = pt.face_smooth.first().copied().unwrap_or(false);
            emit_corner_patch(
                &mut out,
                &arcs,
                &PatchSpec {
                    corner_pos: v_pos,
                    src_v: v,
                    segs: params.segments,
                    shape: params.shape,
                    mat,
                    smooth,
                },
            );
            vert_arcs.insert(v, arcs);
        }
    }

    for (f, fv) in topo.face_verts.iter().enumerate() {
        let fe = &topo.face_edges[f];
        let mut new_verts = Vec::with_capacity(fv.len());
        for i in 0..fv.len() {
            let v = fv[i];
            let prev_e = fe[(i + fe.len() - 1) % fe.len()];
            let next_e = fe[i];
            if let (Some(&sv0), Some(&sv1)) =
                (slide_vert.get(&(v, prev_e)), slide_vert.get(&(v, next_e)))
            {
                if let Some(arcs) = vert_arcs.get(&v)
                    && let Some(arc) = arcs.iter().find(|a| {
                        (a[0] == sv0 && a[a.len() - 1] == sv1)
                            || (a[0] == sv1 && a[a.len() - 1] == sv0)
                    })
                {
                    if arc[0] == sv0 {
                        new_verts.extend(arc.iter().copied());
                    } else {
                        new_verts.extend(arc.iter().rev().copied());
                    }
                } else {
                    new_verts.push(sv0);
                    new_verts.push(sv1);
                }
            } else {
                new_verts.push(v);
            }
        }
        let mat = pt.face_materials.get(f).copied().unwrap_or(0);
        let smooth = pt.face_smooth.get(f).copied().unwrap_or(false);
        out.add_face(new_verts, Some(f), mat, smooth);
    }
    out
}

fn edge_offset_for_face(
    offsets: &[[f32; 4]],
    topo: &MeshTopo,
    ei: usize,
    v: u32,
    face: usize,
) -> f32 {
    let [a, _b] = topo.edges[ei];
    let is_start = v == a;
    let is_left = topo.edge_faces[ei]
        .iter()
        .find(|he| he.face == face)
        .is_some_and(|he| he.dir);
    let idx = match (is_start, is_left) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    };
    offsets[ei][idx].max(0.0)
}

fn compute_corner_bound_pos(
    pt: &PointTable,
    topo: &MeshTopo,
    f: usize,
    i: usize,
    selected: &[bool],
    offsets: &[[f32; 4]],
) -> Option<Vec3> {
    let fv = &topo.face_verts[f];
    let fe = &topo.face_edges[f];
    let n = fv.len();
    let v = fv[i];
    let e_prev = fe[(i + n - 1) % n];
    let e_next = fe[i];
    let prev_bev = selected[e_prev];
    let next_bev = selected[e_next];
    if !prev_bev && !next_bev {
        return None;
    }
    let v_pos = pt.positions[v as usize];
    let fnrm = topo.face_normals[f];
    let p_prev = pt.positions[fv[(i + n - 1) % n] as usize];
    let p_next = pt.positions[fv[(i + 1) % n] as usize];
    let d_prev = (p_prev - v_pos).normalize_or_zero();
    let d_next = (p_next - v_pos).normalize_or_zero();
    if prev_bev && next_bev {
        let off_p = edge_offset_for_face(offsets, topo, e_prev, v, f);
        let off_n = edge_offset_for_face(offsets, topo, e_next, v, f);
        let perp_p = inward_perp(d_prev, fnrm, d_next);
        let perp_n = inward_perp(d_next, fnrm, d_prev);
        let origin_p = v_pos + perp_p * off_p;
        let origin_n = v_pos + perp_n * off_n;
        Some(
            line_intersect_in_plane(origin_p, d_prev, origin_n, d_next, fnrm)
                .unwrap_or_else(|| v_pos + (perp_p * off_p + perp_n * off_n) * 0.5),
        )
    } else if prev_bev {
        let off_p = edge_offset_for_face(offsets, topo, e_prev, v, f);
        Some(slide_along_edge_for_offset(
            v_pos, d_prev, d_next, fnrm, off_p,
        ))
    } else {
        let off_n = edge_offset_for_face(offsets, topo, e_next, v, f);
        Some(slide_along_edge_for_offset(
            v_pos, d_next, d_prev, fnrm, off_n,
        ))
    }
}

fn emit_edge_bevel_strips(
    pt: &PointTable,
    topo: &MeshTopo,
    selected: &[bool],
    edge_end_arcs: &BTreeMap<(usize, u32), Vec<u32>>,
    segs: usize,
    out: &mut BevelOut,
) {
    let mid_idx = segs / 2;
    for (ei, &sel) in selected.iter().enumerate() {
        if !sel {
            continue;
        }
        let [va, vb] = topo.edges[ei];
        let (Some(arc_a), Some(arc_b)) =
            (edge_end_arcs.get(&(ei, va)), edge_end_arcs.get(&(ei, vb)))
        else {
            continue;
        };
        let mat = topo.edge_faces[ei]
            .first()
            .and_then(|he| pt.face_materials.get(he.face).copied())
            .unwrap_or(0);
        let src_face = topo.edge_faces[ei].first().map(|he| he.face);
        let smooth = topo.edge_faces[ei]
            .first()
            .and_then(|he| pt.face_smooth.get(he.face).copied())
            .unwrap_or(false);
        for s in 0..segs {
            let quad = vec![arc_a[s], arc_b[s], arc_b[s + 1], arc_a[s + 1]];
            let fidx = out.faces.len();
            out.add_face(quad, src_face, mat, smooth);
            if fidx < out.face_is_edge.len() {
                out.face_is_edge[fidx] = true;
            }
            out.record_edge_src(arc_a[s], arc_b[s], ei);
            out.record_edge_src(arc_a[s + 1], arc_b[s + 1], ei);
        }
        BevelOut::mark_edge(&mut out.outer_edges, arc_a[0], arc_b[0]);
        BevelOut::mark_edge(&mut out.outer_edges, arc_a[segs], arc_b[segs]);
        BevelOut::mark_edge(&mut out.mid_edges, arc_a[mid_idx], arc_b[mid_idx]);
    }
}

fn find_arc_for_unbeveled_corner(
    topo: &MeshTopo,
    f: usize,
    v: u32,
    e_prev: usize,
    e_next: usize,
    edge_end_arcs: &BTreeMap<(usize, u32), Vec<u32>>,
    corner_bv: &BTreeMap<(usize, u32), u32>,
) -> Option<Vec<u32>> {
    let f_prev = topo.edge_faces[e_prev]
        .iter()
        .find(|he| he.face != f)
        .map(|he| he.face);
    let f_next = topo.edge_faces[e_next]
        .iter()
        .find(|he| he.face != f)
        .map(|he| he.face);
    let bv_prev = f_prev.and_then(|fp| corner_bv.get(&(fp, v)).copied());
    let bv_next = f_next.and_then(|fnx| corner_bv.get(&(fnx, v)).copied());
    let (Some(vp), Some(vn)) = (bv_prev, bv_next) else {
        return None;
    };
    for &ei in &topo.vert_edges[v as usize] {
        if let Some(arc) = edge_end_arcs.get(&(ei, v)) {
            if arc.first().copied() == Some(vp) && arc.last().copied() == Some(vn) {
                return Some(arc.clone());
            }
            if arc.first().copied() == Some(vn) && arc.last().copied() == Some(vp) {
                return Some(arc.iter().rev().copied().collect());
            }
        }
    }
    None
}

fn rebuild_original_faces(
    pt: &PointTable,
    topo: &MeshTopo,
    corner_bv: &BTreeMap<(usize, u32), u32>,
    edge_end_arcs: &BTreeMap<(usize, u32), Vec<u32>>,
    segs: usize,
    out: &mut BevelOut,
) {
    for f in 0..topo.face_verts.len() {
        let fv = &topo.face_verts[f];
        let fe = &topo.face_edges[f];
        let n = fv.len();
        let mut new_verts = Vec::with_capacity(n + segs);
        let mut corner_last: Vec<u32> = Vec::with_capacity(n);
        let mut corner_first: Vec<u32> = Vec::with_capacity(n);
        for (i, &v) in fv.iter().enumerate() {
            let e_prev = fe[(i + n - 1) % n];
            let e_next = fe[i];
            let prev_bev = edge_end_arcs.contains_key(&(e_prev, v));
            let next_bev = edge_end_arcs.contains_key(&(e_next, v));
            let start_idx = new_verts.len();
            if !prev_bev && !next_bev {
                if let Some(arc) = find_arc_for_unbeveled_corner(
                    topo,
                    f,
                    v,
                    e_prev,
                    e_next,
                    edge_end_arcs,
                    corner_bv,
                ) {
                    new_verts.extend(arc);
                } else if let Some(&bv) = corner_bv.get(&(f, v)) {
                    new_verts.push(bv);
                } else {
                    new_verts.push(v);
                }
            } else if let Some(&bv) = corner_bv.get(&(f, v)) {
                new_verts.push(bv);
            } else {
                new_verts.push(v);
            }
            corner_first.push(new_verts[start_idx]);
            corner_last.push(*new_verts.last().unwrap_or(&v));
        }
        for (i, &orig_ei) in fe.iter().enumerate() {
            let a = corner_last[i];
            let b = corner_first[(i + 1) % n];
            if a != b {
                out.record_edge_src(a, b, orig_ei);
            }
        }
        let mat = pt.face_materials.get(f).copied().unwrap_or(0);
        let smooth = pt.face_smooth.get(f).copied().unwrap_or(false);
        out.add_face(new_verts, Some(f), mat, smooth);
    }
}

fn build_edge_arc_with_corner(
    out: &mut BevelOut,
    pt: &PointTable,
    topo: &MeshTopo,
    ei: usize,
    v: u32,
    pair: [u32; 2],
    params: &BevelParams,
) -> Vec<u32> {
    let [vl, vr] = pair;
    let segs = params.segments.max(1);
    let (p_l, p_r) = (out.positions[vl as usize], out.positions[vr as usize]);
    let v_pos = pt.positions[v as usize];
    let other = topo.edge_other(ei, v);
    let e_dir = (pt.positions[other as usize] - v_pos).normalize_or_zero();
    // Shift the arc corner onto the edge's cross-section plane only when both boundary
    // vertices share the same axial offset (e.g. b>=3 corner patches). At b==2 miter
    // corners where one vertex lies on the original unbeveled edge, keep `v_pos`.
    let dl = (p_l - v_pos).dot(e_dir);
    let dr = (p_r - v_pos).dot(e_dir);
    let arc_corner = if (dl - dr).abs() < 1e-4 {
        v_pos + e_dir * f32::midpoint(dl, dr)
    } else {
        v_pos
    };
    let mut arc = Vec::with_capacity(segs + 1);
    arc.push(vl);
    for s in 1..segs {
        let t = (s as f32) / (segs as f32);
        let pos = eval_corner_arc_point(
            p_l,
            p_r,
            arc_corner,
            params.shape,
            t,
            &params.custom_profile,
        );
        arc.push(out.add_vert(pos, v));
    }
    arc.push(vr);
    arc
}

fn bevel_edges_mode(
    pt: &PointTable,
    topo: &MeshTopo,
    selected: &[bool],
    offsets: &[[f32; 4]],
    params: &BevelParams,
) -> BevelOut {
    let mut out = BevelOut::new(pt);
    let mut corner_bv: BTreeMap<(usize, u32), u32> = BTreeMap::new();
    let mut edge_end_arcs: BTreeMap<(usize, u32), Vec<u32>> = BTreeMap::new();
    for f in 0..topo.face_verts.len() {
        for (i, &v) in topo.face_verts[f].iter().enumerate() {
            if let Some(pos) = compute_corner_bound_pos(pt, topo, f, i, selected, offsets) {
                corner_bv.insert((f, v), out.add_vert(pos, v));
            }
        }
    }
    // Weld identical bound verts shared across an unbeveled edge at b==2 miter corners.
    weld_miter_bound_verts(topo, selected, &mut corner_bv, &out.positions);
    let segs = params.segments.max(1);
    let mut shared_arc_by_ends: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
    for (ei, &sel) in selected.iter().enumerate() {
        if !sel || topo.edge_faces[ei].len() < 2 {
            continue;
        }
        let f_l = topo.edge_faces[ei]
            .iter()
            .find(|he| he.dir)
            .map(|he| he.face);
        let f_r = topo.edge_faces[ei]
            .iter()
            .find(|he| !he.dir)
            .map(|he| he.face);
        let (Some(fl), Some(fr)) = (f_l, f_r) else {
            continue;
        };
        for &v in &topo.edges[ei] {
            let (Some(&vl), Some(&vr)) = (corner_bv.get(&(fl, v)), corner_bv.get(&(fr, v))) else {
                continue;
            };
            let arc = if let Some(existing) = shared_arc_by_ends.get(&(vl, vr)) {
                existing.clone()
            } else if let Some(existing_rev) = shared_arc_by_ends.get(&(vr, vl)) {
                existing_rev.iter().rev().copied().collect()
            } else {
                let built = build_edge_arc_with_corner(&mut out, pt, topo, ei, v, [vl, vr], params);
                shared_arc_by_ends.insert((vl, vr), built.clone());
                built
            };
            edge_end_arcs.insert((ei, v), arc);
        }
    }
    emit_edge_bevel_strips(pt, topo, selected, &edge_end_arcs, segs, &mut out);
    emit_edge_vertex_patches(pt, topo, &edge_end_arcs, segs, params, &mut out);
    rebuild_original_faces(pt, topo, &corner_bv, &edge_end_arcs, segs, &mut out);
    out
}

fn weld_miter_bound_verts(
    topo: &MeshTopo,
    selected: &[bool],
    corner_bv: &mut BTreeMap<(usize, u32), u32>,
    positions: &[Vec3],
) {
    for (ei, &sel) in selected.iter().enumerate() {
        if sel || topo.edge_faces[ei].len() != 2 {
            continue;
        }
        let f0 = topo.edge_faces[ei][0].face;
        let f1 = topo.edge_faces[ei][1].face;
        for &v in &topo.edges[ei] {
            if let (Some(&b0), Some(&b1)) = (corner_bv.get(&(f0, v)), corner_bv.get(&(f1, v)))
                && b0 != b1
                && positions[b0 as usize].distance_squared(positions[b1 as usize]) < 1e-8
            {
                corner_bv.insert((f1, v), b0);
            }
        }
    }
}

fn orient_arc_ring(raw_arcs: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let k = raw_arcs.len();
    if k < 2 {
        return raw_arcs;
    }
    let mut arcs = raw_arcs;
    // Match arc[0] orientation so its end meets arc[1].
    if arcs[0].last() != arcs[1].first() && arcs[0].last() != arcs[1].last() {
        arcs[0].reverse();
    }
    for i in 1..k {
        let prev_end = arcs[i - 1].last().copied();
        if arcs[i].first().copied() != prev_end && arcs[i].last().copied() == prev_end {
            arcs[i].reverse();
        }
    }
    arcs
}

fn emit_edge_vertex_patches(
    pt: &PointTable,
    topo: &MeshTopo,
    edge_end_arcs: &BTreeMap<(usize, u32), Vec<u32>>,
    segs: usize,
    params: &BevelParams,
    out: &mut BevelOut,
) {
    for v in 0..pt.positions.len() as u32 {
        let bev_edges: Vec<usize> = topo
            .ordered_vert_fan(pt, v)
            .into_iter()
            .filter(|&ei| edge_end_arcs.contains_key(&(ei, v)))
            .collect();
        if bev_edges.len() >= 3 {
            let raw_arcs: Vec<Vec<u32>> = bev_edges
                .iter()
                .map(|&ei| edge_end_arcs[&(ei, v)].clone())
                .collect();
            let arcs = orient_arc_ring(raw_arcs);
            let mat = pt.face_materials.first().copied().unwrap_or(0);
            let smooth = pt.face_smooth.first().copied().unwrap_or(false);
            emit_corner_patch(
                out,
                &arcs,
                &PatchSpec {
                    corner_pos: pt.positions[v as usize],
                    src_v: v,
                    segs,
                    shape: params.shape,
                    mat,
                    smooth,
                },
            );
        }
    }
}

fn compact_and_build_pt(src_pt: &PointTable, out: BevelOut, params: &BevelParams) -> PointTable {
    let mut used = vec![false; out.positions.len()];
    for f in &out.faces {
        for &v in f {
            used[v as usize] = true;
        }
    }
    let mut remap = vec![0u32; out.positions.len()];
    let mut positions = Vec::new();
    let mut vert_src = Vec::new();
    for (i, &u) in used.iter().enumerate() {
        if u {
            remap[i] = positions.len() as u32;
            positions.push(out.positions[i]);
            vert_src.push(out.vert_src[i]);
        }
    }
    let mut face_offsets = Vec::with_capacity(out.faces.len() + 1);
    face_offsets.push(0u32);
    let mut face_corners = Vec::new();
    let mut seen_edges = BTreeSet::new();
    let mut edges = Vec::new();
    for f in &out.faces {
        let mapped: Vec<u32> = f.iter().map(|&v| remap[v as usize]).collect();
        for i in 0..mapped.len() {
            let a = mapped[i];
            let b = mapped[(i + 1) % mapped.len()];
            let key = if a < b { [a, b] } else { [b, a] };
            if seen_edges.insert(key) {
                edges.push(key);
            }
        }
        face_corners.extend(mapped);
        face_offsets.push(face_corners.len() as u32);
    }
    let remap_edge_src: BTreeMap<[u32; 2], usize> = out
        .edge_src
        .iter()
        .filter_map(|(&[a, b], &ei)| {
            if !used[a as usize] || !used[b as usize] {
                return None;
            }
            let (ra, rb) = (remap[a as usize], remap[b as usize]);
            Some((if ra < rb { [ra, rb] } else { [rb, ra] }, ei))
        })
        .collect();
    let mut pt = PointTable {
        positions,
        normals: vec![Vec3::Z; vert_src.len()],
        edges,
        face_offsets,
        face_corners,
        face_materials: out.face_materials,
        face_smooth: out.face_smooth,
        ..PointTable::default()
    };
    copy_bevel_attrs(src_pt, &out.face_src, &vert_src, &remap_edge_src, &mut pt);
    if let Some(name) = &params.attrs.vertex_face {
        pt.attributes.insert(
            (AttrDomainIr::Face, name.clone()),
            AttrColumn::Bool(out.face_is_vert),
        );
    }
    if let Some(name) = &params.attrs.edge_face {
        pt.attributes.insert(
            (AttrDomainIr::Face, name.clone()),
            AttrColumn::Bool(out.face_is_edge),
        );
    }
    let remap_edge_set = |set: &BTreeSet<[u32; 2]>| -> BTreeSet<[u32; 2]> {
        set.iter()
            .filter_map(|&[a, b]| {
                if !used[a as usize] || !used[b as usize] {
                    return None;
                }
                let (ra, rb) = (remap[a as usize], remap[b as usize]);
                Some(if ra < rb { [ra, rb] } else { [rb, ra] })
            })
            .collect()
    };
    if let Some(name) = &params.attrs.outer_edge {
        let s = remap_edge_set(&out.outer_edges);
        let flags = pt.edges.iter().map(|e| s.contains(e)).collect();
        pt.attributes
            .insert((AttrDomainIr::Edge, name.clone()), AttrColumn::Bool(flags));
    }
    if let Some(name) = &params.attrs.mid_edge {
        let s = remap_edge_set(&out.mid_edges);
        let flags = pt.edges.iter().map(|e| s.contains(e)).collect();
        pt.attributes
            .insert((AttrDomainIr::Edge, name.clone()), AttrColumn::Bool(flags));
    }
    crate::primitives::recompute_vertex_normals(&mut pt);
    pt
}

fn sample_face_corner_val(src_pt: &PointTable, col: &AttrColumn, f: usize, pos: Vec3) -> AttrValue {
    let s = src_pt.face_offsets[f] as usize;
    let e = src_pt.face_offsets[f + 1] as usize;
    if s >= e {
        return AttrValue::Float(0.0);
    }
    let mut sum_v = Vec3::ZERO;
    let mut sum_f = 0.0_f32;
    let mut tw = 0.0_f32;
    for c in s..e {
        let p = src_pt.positions[src_pt.face_corners[c] as usize];
        let d = p.distance(pos);
        if d < 1e-4 {
            return col.get(c);
        }
        let w = 1.0 / d.max(1e-6);
        let v = col.get(c);
        sum_v += v.as_vec3() * w;
        sum_f += v.as_f32() * w;
        tw += w;
    }
    let inv = if tw > 1e-12 { 1.0 / tw } else { 0.0 };
    match col {
        AttrColumn::Float(_) => AttrValue::Float(sum_f * inv),
        AttrColumn::Vec3(_) => AttrValue::Vec3(sum_v * inv),
        _ => col.get(s),
    }
}

fn copy_bevel_attrs(
    src_pt: &PointTable,
    face_src: &[Option<usize>],
    vert_src: &[u32],
    edge_src: &BTreeMap<[u32; 2], usize>,
    dst_pt: &mut PointTable,
) {
    let vert_indices: Vec<usize> = vert_src.iter().map(|&v| v as usize).collect();
    for (&(dom, ref name), col) in &src_pt.attributes {
        match dom {
            AttrDomainIr::Point => {
                dst_pt
                    .attributes
                    .insert((dom, name.clone()), col.gather(&vert_indices));
            }
            AttrDomainIr::Face => {
                let mut out_col = col.zeros_like(0);
                for sf in face_src {
                    let v = sf.map_or_else(|| AttrValue::Float(0.0), |f| col.get(f));
                    push_col_val(&mut out_col, v);
                }
                dst_pt.attributes.insert((dom, name.clone()), out_col);
            }
            AttrDomainIr::Edge => {
                let mut out_col = col.zeros_like(0);
                for e in &dst_pt.edges {
                    let key = if e[0] < e[1] { *e } else { [e[1], e[0]] };
                    let v = edge_src
                        .get(&key)
                        .map_or_else(|| default_zero_like(col), |&ei| col.get(ei));
                    push_col_val(&mut out_col, v);
                }
                dst_pt.attributes.insert((dom, name.clone()), out_col);
            }
            AttrDomainIr::Corner => {
                let mut out_col = col.zeros_like(0);
                for (fi, sf) in face_src.iter().enumerate() {
                    let s = dst_pt.face_offsets[fi] as usize;
                    let e = dst_pt.face_offsets[fi + 1] as usize;
                    for c in s..e {
                        let vi = dst_pt.face_corners[c] as usize;
                        let pos = dst_pt.positions[vi];
                        let v = sf.map_or_else(
                            || default_zero_like(col),
                            |f| sample_face_corner_val(src_pt, col, f, pos),
                        );
                        push_col_val(&mut out_col, v);
                    }
                }
                dst_pt.attributes.insert((dom, name.clone()), out_col);
            }
            _ => {}
        }
    }
}

fn default_zero_like(col: &AttrColumn) -> AttrValue {
    match col {
        AttrColumn::Float(_) => AttrValue::Float(0.0),
        AttrColumn::Int(_) => AttrValue::Int(0),
        AttrColumn::Bool(_) => AttrValue::Bool(false),
        AttrColumn::Vec3(_) => AttrValue::Vec3(Vec3::ZERO),
        AttrColumn::Color(_) => AttrValue::Color([0.0; 4]),
        AttrColumn::Quat(_) => AttrValue::Quat(bevy_math::Quat::IDENTITY),
        AttrColumn::Mat4(_) => AttrValue::Mat4(bevy_math::Mat4::IDENTITY),
    }
}

fn push_col_val(col: &mut AttrColumn, v: AttrValue) {
    match col {
        AttrColumn::Float(dst) => dst.push(v.as_f32()),
        AttrColumn::Int(dst) => dst.push(v.as_i32()),
        AttrColumn::Bool(dst) => dst.push(v.as_bool()),
        AttrColumn::Vec3(dst) => dst.push(v.as_vec3()),
        AttrColumn::Color(dst) => dst.push(if let AttrValue::Color(c) = v {
            c
        } else {
            let vv = v.as_vec3();
            [vv.x, vv.y, vv.z, 1.0]
        }),
        AttrColumn::Quat(dst) => dst.push(v.as_quat()),
        AttrColumn::Mat4(dst) => dst.push(v.as_mat4()),
    }
}

/// Evaluates Blender 5.2's `GeometryNodeMeshBevel` on `geo`.
#[must_use]
pub fn mesh_bevel(
    mut geo: GeoData,
    params: &BevelParams,
    select: impl Fn(&GeoData, usize) -> bool,
    vert_offset: impl Fn(&GeoData, usize) -> f32,
    edge_offsets: impl Fn(&GeoData, usize) -> [f32; 4],
) -> GeoData {
    if params.segments < 1 || geo.points.positions.is_empty() {
        return geo;
    }
    let topo = MeshTopo::from_pt(&geo.points);
    let out = match params.affect {
        BevelAffect::Vertices => {
            let nv = geo.points.positions.len();
            let sel: Vec<bool> = (0..nv).map(|v| select(&geo, v)).collect();
            if !sel.iter().any(|&b| b) {
                return geo;
            }
            let offs: Vec<f32> = (0..nv)
                .map(|v| {
                    if sel[v] {
                        vert_offset(&geo, v).max(0.0)
                    } else {
                        0.0
                    }
                })
                .collect();
            bevel_vertices_mode(&geo.points, &topo, &sel, &offs, params)
        }
        BevelAffect::Edges => {
            let ne = topo.edges.len();
            let sel: Vec<bool> = (0..ne).map(|e| select(&geo, e)).collect();
            if !sel.iter().any(|&b| b) {
                return geo;
            }
            let offs: Vec<[f32; 4]> = (0..ne)
                .map(|e| {
                    if sel[e] {
                        edge_offsets(&geo, e)
                    } else {
                        [0.0; 4]
                    }
                })
                .collect();
            bevel_edges_mode(&geo.points, &topo, &sel, &offs, params)
        }
    };
    geo.points = compact_and_build_pt(&geo.points, out, params);
    geo
}
