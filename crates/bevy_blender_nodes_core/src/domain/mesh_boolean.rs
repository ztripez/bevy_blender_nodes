//! Pure-Rust polygon-preserving 3D CSG Mesh Boolean (`GeometryNodeMeshBoolean`).
//!
//! Uses exact `f64` plane clipping with local triangle-segment filtering, van Oosterom &
//! Strackee signed solid-angle winding classification, coplanar face merging, and
//! cross-mesh attribute propagation.

use super::{AttrColumn, AttrDomainIr, AttrValue, GeoData, PointTable};
use bevy_math::{DVec3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const PLANE_EPS: f64 = 1e-6;
const WELD_EPS: f64 = 1e-5;
const COPLANAR_DOT: f64 = 0.999_999;

/// Boolean operation mode for `GeometryNodeMeshBoolean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BooleanOperation {
    /// Keep volume common to all operands.
    Intersect,
    /// Combine volumes of all operands.
    Union,
    /// Subtract `Mesh 2` operands from `Mesh 1`.
    Difference,
}

/// Solver selection for `GeometryNodeMeshBoolean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BooleanSolver {
    /// Exact plane/winding solver (outputs `Intersecting Edges`).
    Exact,
    /// Fast floating-point solver (no `Intersecting Edges` output).
    Float,
    /// Manifold solver (outputs `Intersecting Edges`).
    Manifold,
}

/// Parameters controlling [`mesh_boolean`].
#[derive(Debug, Clone)]
pub struct BooleanParams {
    /// Boolean set operation.
    pub operation: BooleanOperation,
    /// Requested solver backend.
    pub solver: BooleanSolver,
    /// Allow self-intersecting inputs (`Exact` solver).
    pub self_intersection: bool,
    /// Tolerate non-watertight inputs (`Exact` solver).
    pub hole_tolerant: bool,
    /// Optional anonymous `EDGE` domain boolean attribute for intersection edges.
    pub intersecting_edges_attr: Option<String>,
}

#[derive(Debug, Clone)]
struct PolyFace {
    verts: Vec<DVec3>,
    normal: DVec3,
    plane_d: f64,
    aabb_min: DVec3,
    aabb_max: DVec3,
    src_mesh: usize,
    src_face: usize,
    flipped: bool,
    material: u16,
    smooth: bool,
}

#[derive(Debug, Clone, Copy)]
struct Tri {
    a: DVec3,
    b: DVec3,
    c: DVec3,
    normal: DVec3,
    aabb_min: DVec3,
    aabb_max: DVec3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Classification {
    Inside,
    Outside,
    CoplanarSame,
    CoplanarOpposite,
}

fn poly_aabb(verts: &[DVec3]) -> (DVec3, DVec3) {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for &v in verts {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    (lo, hi)
}

fn aabb_overlap(min_a: DVec3, max_a: DVec3, min_b: DVec3, max_b: DVec3, eps: f64) -> bool {
    min_a.x <= max_b.x + eps
        && max_a.x >= min_b.x - eps
        && min_a.y <= max_b.y + eps
        && max_a.y >= min_b.y - eps
        && min_a.z <= max_b.z + eps
        && max_a.z >= min_b.z - eps
}

fn newell_normal(verts: &[DVec3]) -> DVec3 {
    let mut n = DVec3::ZERO;
    for i in 0..verts.len() {
        let a = verts[i];
        let b = verts[(i + 1) % verts.len()];
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    n.normalize_or_zero()
}

fn make_poly(
    verts: Vec<DVec3>,
    normal: DVec3,
    src_mesh: usize,
    src_face: usize,
    flipped: bool,
    material: u16,
    smooth: bool,
) -> Option<PolyFace> {
    if verts.len() < 3 {
        return None;
    }
    let n = if normal.length_squared() > 1e-18 {
        normal.normalize()
    } else {
        let nn = newell_normal(&verts);
        if nn.length_squared() < 1e-18 {
            return None;
        }
        nn
    };
    let (aabb_min, aabb_max) = poly_aabb(&verts);
    let plane_d = n.dot(verts[0]);
    Some(PolyFace {
        verts,
        normal: n,
        plane_d,
        aabb_min,
        aabb_max,
        src_mesh,
        src_face,
        flipped,
        material,
        smooth,
    })
}

fn extract_polys(geo: &GeoData, src_mesh: usize) -> Vec<PolyFace> {
    let pt = &geo.points;
    let fc = pt.face_count();
    let mut out = Vec::with_capacity(fc);
    for f in 0..fc {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let verts: Vec<DVec3> = pt.face_corners[s..e]
            .iter()
            .filter_map(|&vi| pt.positions.get(vi as usize).map(|p| p.as_dvec3()))
            .collect();
        let mat = pt.face_materials.get(f).copied().unwrap_or(0);
        let smooth = pt.face_smooth.get(f).copied().unwrap_or(false);
        if let Some(p) = make_poly(verts, DVec3::ZERO, src_mesh, f, false, mat, smooth) {
            out.push(p);
        }
    }
    out
}

fn triangulate_polys(polys: &[PolyFace]) -> Vec<Tri> {
    let mut tris = Vec::new();
    for p in polys {
        let a = p.verts[0];
        for i in 1..p.verts.len().saturating_sub(1) {
            let b = p.verts[i];
            let c = p.verts[i + 1];
            let n = (b - a).cross(c - a);
            if n.length_squared() < 1e-20 {
                continue;
            }
            let (aabb_min, aabb_max) = poly_aabb(&[a, b, c]);
            tris.push(Tri {
                a,
                b,
                c,
                normal: p.normal,
                aabb_min,
                aabb_max,
            });
        }
    }
    tris
}

fn split_polygon_by_plane(poly: &PolyFace, n: DVec3, d: f64) -> Vec<PolyFace> {
    let dists: Vec<f64> = poly.verts.iter().map(|&v| n.dot(v) - d).collect();
    let has_pos = dists.iter().any(|&x| x > PLANE_EPS);
    let has_neg = dists.iter().any(|&x| x < -PLANE_EPS);
    if !has_pos || !has_neg {
        return vec![poly.clone()];
    }
    let mut front = Vec::new();
    let mut back = Vec::new();
    let len = poly.verts.len();
    for i in 0..len {
        let j = (i + 1) % len;
        let (vi, vj) = (poly.verts[i], poly.verts[j]);
        let (di, dj) = (dists[i], dists[j]);
        if di >= -PLANE_EPS {
            push_unique(&mut front, vi);
        }
        if di <= PLANE_EPS {
            push_unique(&mut back, vi);
        }
        if (di > PLANE_EPS && dj < -PLANE_EPS) || (di < -PLANE_EPS && dj > PLANE_EPS) {
            let t = di / (di - dj);
            let inter = vi + (vj - vi) * t;
            push_unique(&mut front, inter);
            push_unique(&mut back, inter);
        }
    }
    let mut res = Vec::new();
    if let Some(p) = make_poly(
        front,
        poly.normal,
        poly.src_mesh,
        poly.src_face,
        poly.flipped,
        poly.material,
        poly.smooth,
    ) {
        res.push(p);
    }
    if let Some(p) = make_poly(
        back,
        poly.normal,
        poly.src_mesh,
        poly.src_face,
        poly.flipped,
        poly.material,
        poly.smooth,
    ) {
        res.push(p);
    }
    if res.is_empty() {
        vec![poly.clone()]
    } else {
        res
    }
}

fn push_unique(verts: &mut Vec<DVec3>, p: DVec3) {
    if verts
        .last()
        .is_none_or(|&prev| prev.distance_squared(p) > 1e-14)
        && verts
            .first()
            .is_none_or(|&first| first.distance_squared(p) > 1e-14 || verts.len() < 2)
    {
        verts.push(p);
    }
}

fn tri_crosses_poly_plane(poly: &PolyFace, tri: &Tri) -> bool {
    let da = poly.normal.dot(tri.a) - poly.plane_d;
    let db = poly.normal.dot(tri.b) - poly.plane_d;
    let dc = poly.normal.dot(tri.c) - poly.plane_d;
    let has_pos = da > PLANE_EPS || db > PLANE_EPS || dc > PLANE_EPS;
    let has_neg = da < -PLANE_EPS || db < -PLANE_EPS || dc < -PLANE_EPS;
    has_pos && has_neg
}

fn tri_edge_clip_planes(tri: &Tri) -> [(DVec3, f64); 3] {
    let n = tri.normal;
    let edges = [(tri.a, tri.b), (tri.b, tri.c), (tri.c, tri.a)];
    edges.map(|(p0, p1)| {
        let en = (p1 - p0).cross(n).normalize_or_zero();
        (en, en.dot(p0))
    })
}

fn clip_polys_against(subject: &[PolyFace], cutter: &[PolyFace]) -> Vec<PolyFace> {
    let cutter_tris = triangulate_polys(cutter);
    let mut out = Vec::with_capacity(subject.len());
    for face in subject {
        let mut pieces = vec![face.clone()];
        for tri in &cutter_tris {
            if !aabb_overlap(
                face.aabb_min,
                face.aabb_max,
                tri.aabb_min,
                tri.aabb_max,
                PLANE_EPS,
            ) {
                continue;
            }
            if face.normal.dot(tri.normal).abs() > COPLANAR_DOT {
                let d_tri = (face.normal.dot(tri.a) - face.plane_d).abs();
                if d_tri <= PLANE_EPS {
                    let planes = tri_edge_clip_planes(tri);
                    let mut next = Vec::with_capacity(pieces.len());
                    for piece in pieces {
                        if aabb_overlap(
                            piece.aabb_min,
                            piece.aabb_max,
                            tri.aabb_min,
                            tri.aabb_max,
                            PLANE_EPS,
                        ) {
                            let mut sub = vec![piece];
                            for (en, ed) in planes {
                                if en.length_squared() < 0.5 {
                                    continue;
                                }
                                let mut sub2 = Vec::with_capacity(sub.len());
                                for sp in sub {
                                    sub2.extend(split_polygon_by_plane(&sp, en, ed));
                                }
                                sub = sub2;
                            }
                            next.extend(sub);
                        } else {
                            next.push(piece);
                        }
                    }
                    pieces = next;
                }
                continue;
            }
            if !tri_crosses_poly_plane(face, tri) {
                continue;
            }
            let tri_d = tri.normal.dot(tri.a);
            let mut next = Vec::with_capacity(pieces.len());
            for piece in pieces {
                if aabb_overlap(
                    piece.aabb_min,
                    piece.aabb_max,
                    tri.aabb_min,
                    tri.aabb_max,
                    PLANE_EPS,
                ) {
                    next.extend(split_polygon_by_plane(&piece, tri.normal, tri_d));
                } else {
                    next.push(piece);
                }
            }
            pieces = next;
        }
        out.extend(pieces);
    }
    out
}

fn poly_interior_point(poly: &PolyFace) -> DVec3 {
    let n = poly.verts.len() as f64;
    poly.verts.iter().copied().sum::<DVec3>() / n
}

fn point_in_tri(p: DVec3, tri: &Tri) -> bool {
    let v0 = tri.c - tri.a;
    let v1 = tri.b - tri.a;
    let v2 = p - tri.a;
    let d00 = v0.dot(v0);
    let d01 = v0.dot(v1);
    let d02 = v0.dot(v2);
    let d11 = v1.dot(v1);
    let d12 = v1.dot(v2);
    let denom = d00 * d11 - d01 * d01;
    if denom.abs() < 1e-20 {
        return false;
    }
    let inv = 1.0 / denom;
    let u = (d11 * d02 - d01 * d12) * inv;
    let v = (d00 * d12 - d01 * d02) * inv;
    u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5
}

fn solid_angle(p: DVec3, tri: &Tri) -> f64 {
    let a = tri.a - p;
    let b = tri.b - p;
    let c = tri.c - p;
    let la = a.length();
    let lb = b.length();
    let lc = c.length();
    if la < 1e-12 || lb < 1e-12 || lc < 1e-12 {
        return 0.0;
    }
    let num = a.dot(b.cross(c));
    let den = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    2.0 * num.atan2(den)
}

fn classify_poly(poly: &PolyFace, tris: &[Tri]) -> Classification {
    let p = poly_interior_point(poly);
    let mut omega = 0.0;
    for tri in tris {
        let d = (p - tri.a).dot(tri.normal);
        if d.abs() <= PLANE_EPS * 10.0
            && poly.normal.dot(tri.normal).abs() > COPLANAR_DOT
            && point_in_tri(p, tri)
        {
            return if poly.normal.dot(tri.normal) > 0.0 {
                Classification::CoplanarSame
            } else {
                Classification::CoplanarOpposite
            };
        }
        omega += solid_angle(p, tri);
    }
    if omega.abs() > std::f64::consts::TAU {
        Classification::Inside
    } else {
        Classification::Outside
    }
}

fn keep_face_a(op: BooleanOperation, cls: Classification) -> bool {
    match op {
        BooleanOperation::Union => {
            matches!(cls, Classification::Outside | Classification::CoplanarSame)
        }
        BooleanOperation::Intersect => {
            matches!(cls, Classification::Inside | Classification::CoplanarSame)
        }
        BooleanOperation::Difference => {
            matches!(
                cls,
                Classification::Outside | Classification::CoplanarOpposite
            )
        }
    }
}

fn keep_face_b(op: BooleanOperation, cls: Classification) -> (bool, bool) {
    match op {
        BooleanOperation::Union => (cls == Classification::Outside, false),
        BooleanOperation::Intersect => (cls == Classification::Inside, false),
        BooleanOperation::Difference => (cls == Classification::Inside, true),
    }
}

fn flip_poly(mut p: PolyFace) -> PolyFace {
    p.verts.reverse();
    p.normal = -p.normal;
    p.plane_d = p.normal.dot(p.verts[0]);
    p.flipped = !p.flipped;
    p
}

fn boolean_pair_polys(
    polys_a: &[PolyFace],
    polys_b: &[PolyFace],
    op: BooleanOperation,
) -> Vec<PolyFace> {
    if polys_a.is_empty() {
        return match op {
            BooleanOperation::Union => polys_b.to_vec(),
            BooleanOperation::Intersect | BooleanOperation::Difference => Vec::new(),
        };
    }
    if polys_b.is_empty() {
        return match op {
            BooleanOperation::Union | BooleanOperation::Difference => polys_a.to_vec(),
            BooleanOperation::Intersect => Vec::new(),
        };
    }
    let (min_a, max_a) = polys_bounds(polys_a);
    let (min_b, max_b) = polys_bounds(polys_b);
    if !aabb_overlap(min_a, max_a, min_b, max_b, PLANE_EPS) {
        return match op {
            BooleanOperation::Union => {
                let mut r = polys_a.to_vec();
                r.extend(polys_b.iter().cloned());
                r
            }
            BooleanOperation::Difference => polys_a.to_vec(),
            BooleanOperation::Intersect => Vec::new(),
        };
    }
    let tris_a = triangulate_polys(polys_a);
    let tris_b = triangulate_polys(polys_b);
    let split_a = clip_polys_against(polys_a, polys_b);
    let split_b = clip_polys_against(polys_b, polys_a);
    let mut kept = Vec::new();
    for p in split_a {
        if keep_face_a(op, classify_poly(&p, &tris_b)) {
            kept.push(p);
        }
    }
    for p in split_b {
        let (keep, flip) = keep_face_b(op, classify_poly(&p, &tris_a));
        if keep {
            kept.push(if flip { flip_poly(p) } else { p });
        }
    }
    kept
}

fn polys_bounds(polys: &[PolyFace]) -> (DVec3, DVec3) {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for p in polys {
        lo = lo.min(p.aabb_min);
        hi = hi.max(p.aabb_max);
    }
    (lo, hi)
}

#[derive(Debug, Clone)]
struct IndexedFace {
    verts: Vec<u32>,
    normal: DVec3,
    src_mesh: usize,
    src_face: usize,
    flipped: bool,
    material: u16,
    smooth: bool,
}

fn quantize_vert(v: DVec3) -> [i64; 3] {
    let inv = 1.0 / WELD_EPS;
    [
        (v.x * inv).round() as i64,
        (v.y * inv).round() as i64,
        (v.z * inv).round() as i64,
    ]
}

fn weld_faces(polys: &[PolyFace]) -> (Vec<DVec3>, Vec<IndexedFace>) {
    let mut positions: Vec<DVec3> = Vec::new();
    let mut lookup: BTreeMap<[i64; 3], u32> = BTreeMap::new();
    let mut faces = Vec::with_capacity(polys.len());
    for p in polys {
        let mut verts = Vec::with_capacity(p.verts.len());
        for &v in &p.verts {
            let key = quantize_vert(v);
            let idx = *lookup.entry(key).or_insert_with(|| {
                let id = positions.len() as u32;
                positions.push(v);
                id
            });
            if verts.last().copied() != Some(idx) {
                verts.push(idx);
            }
        }
        if verts.len() >= 2 && verts.first() == verts.last() {
            verts.pop();
        }
        if verts.len() >= 3 {
            faces.push(IndexedFace {
                verts,
                normal: p.normal,
                src_mesh: p.src_mesh,
                src_face: p.src_face,
                flipped: p.flipped,
                material: p.material,
                smooth: p.smooth,
            });
        }
    }
    (positions, faces)
}

fn try_merge_pair(a: &IndexedFace, b: &IndexedFace) -> Option<Vec<u32>> {
    if a.src_mesh != b.src_mesh
        || a.src_face != b.src_face
        || a.flipped != b.flipped
        || a.normal.dot(b.normal) < COPLANAR_DOT
    {
        return None;
    }
    let na = a.verts.len();
    let nb = b.verts.len();
    let mut shared = None;
    let mut shared_count = 0usize;
    for i in 0..na {
        let (u, v) = (a.verts[i], a.verts[(i + 1) % na]);
        for j in 0..nb {
            if b.verts[j] == v && b.verts[(j + 1) % nb] == u {
                shared = Some((i, j));
                shared_count += 1;
            }
        }
    }
    if shared_count != 1 {
        return None;
    }
    let (ia, jb) = shared?;
    let mut merged = Vec::with_capacity(na + nb - 2);
    for k in 0..na {
        merged.push(a.verts[(ia + 1 + k) % na]);
    }
    for k in 2..nb {
        merged.push(b.verts[(jb + k) % nb]);
    }
    let unique: BTreeSet<u32> = merged.iter().copied().collect();
    if unique.len() != merged.len() {
        return None;
    }
    Some(merged)
}

fn merge_coplanar_faces(faces: &mut Vec<IndexedFace>) {
    let mut changed = true;
    while changed {
        changed = false;
        let mut i = 0;
        'outer: while i < faces.len() {
            for j in (i + 1)..faces.len() {
                if let Some(merged) = try_merge_pair(&faces[i], &faces[j]) {
                    faces[i].verts = merged;
                    faces.remove(j);
                    changed = true;
                    continue 'outer;
                }
            }
            i += 1;
        }
    }
}

fn remove_collinear_and_compact(
    positions: &[DVec3],
    faces: &mut [IndexedFace],
) -> (Vec<Vec3>, Vec<IndexedFace>) {
    let mut vert_use: BTreeMap<u32, usize> = BTreeMap::new();
    for f in faces.iter() {
        for &v in &f.verts {
            *vert_use.entry(v).or_insert(0) += 1;
        }
    }
    let mut drop_vert: BTreeSet<u32> = BTreeSet::new();
    for f in faces.iter() {
        let n = f.verts.len();
        if n <= 3 {
            continue;
        }
        for i in 0..n {
            let v = f.verts[i];
            if vert_use.get(&v).copied().unwrap_or(0) != 1 {
                continue;
            }
            let prev = positions[f.verts[(i + n - 1) % n] as usize];
            let curr = positions[v as usize];
            let next = positions[f.verts[(i + 1) % n] as usize];
            let d1 = (curr - prev).normalize_or_zero();
            let d2 = (next - curr).normalize_or_zero();
            if d1.dot(d2) > COPLANAR_DOT {
                drop_vert.insert(v);
            }
        }
    }
    for f in faces.iter_mut() {
        if f.verts.len() > 3 {
            f.verts.retain(|v| !drop_vert.contains(v));
        }
    }
    let mut remap: BTreeMap<u32, u32> = BTreeMap::new();
    let mut out_pos = Vec::new();
    for f in faces.iter_mut() {
        for v in &mut f.verts {
            let id = *remap.entry(*v).or_insert_with(|| {
                let next = out_pos.len() as u32;
                out_pos.push(positions[*v as usize].as_vec3());
                next
            });
            *v = id;
        }
    }
    (out_pos, faces.to_vec())
}

fn lerp_attr_weighted(values: &[(f32, AttrValue)]) -> AttrValue {
    if values.is_empty() {
        return AttrValue::Float(0.0);
    }
    let total_w: f32 = values.iter().map(|(w, _)| *w).sum();
    if total_w <= 1e-12 {
        return values[0].1;
    }
    let inv = 1.0 / total_w;
    match values[0].1 {
        AttrValue::Float(_) => {
            AttrValue::Float(values.iter().map(|(w, v)| v.as_f32() * w).sum::<f32>() * inv)
        }
        AttrValue::Int(_) | AttrValue::Bool(_) => values[0].1,
        AttrValue::Vec3(_) => {
            let sum = values
                .iter()
                .fold(Vec3::ZERO, |acc, (w, v)| acc + v.as_vec3() * *w);
            AttrValue::Vec3(sum * inv)
        }
        AttrValue::Color(_) => {
            let mut acc = [0.0f32; 4];
            for &(w, v) in values {
                let c = if let AttrValue::Color(c) = v {
                    c
                } else {
                    let vv = v.as_vec3();
                    [vv.x, vv.y, vv.z, 1.0]
                };
                for k in 0..4 {
                    acc[k] += c[k] * w;
                }
            }
            AttrValue::Color(acc.map(|x| x * inv))
        }
        AttrValue::Quat(_) => {
            let mut q = Quat::IDENTITY;
            if let AttrValue::Quat(first) = values[0].1 {
                q = first;
            }
            AttrValue::Quat(q)
        }
        AttrValue::Mat4(_) => {
            let mut m = Mat4::IDENTITY;
            if let AttrValue::Mat4(first) = values[0].1 {
                m = first;
            }
            AttrValue::Mat4(m)
        }
    }
}

fn sample_corner_attr_on_face(
    pt: &PointTable,
    dom: AttrDomainIr,
    name: &str,
    src_face: usize,
    pos: Vec3,
) -> Option<AttrValue> {
    let col = pt.attributes.get(&(dom, name.to_owned()))?;
    let s = pt.face_offsets.get(src_face).copied()? as usize;
    let e = pt.face_offsets.get(src_face + 1).copied()? as usize;
    if s >= e {
        return None;
    }
    if dom == AttrDomainIr::Face {
        return Some(col.get(src_face));
    }
    let mut best = None;
    let mut weighted = Vec::with_capacity(e - s);
    for c in s..e {
        let vi = pt.face_corners[c] as usize;
        let p = pt.positions[vi];
        let d = p.distance(pos);
        let elem = match dom {
            AttrDomainIr::Point => vi,
            AttrDomainIr::Corner => c,
            _ => return None,
        };
        let val = col.get(elem);
        if d < 1e-4 {
            best = Some(val);
            break;
        }
        weighted.push((1.0 / d.max(1e-6), val));
    }
    best.or_else(|| Some(lerp_attr_weighted(&weighted)))
}

fn empty_like_col(tmpl: &AttrColumn) -> AttrColumn {
    tmpl.zeros_like(0)
}

fn push_attr_val(col: &mut AttrColumn, v: AttrValue) {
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

fn copy_single_attr_col(
    sources: &[GeoData],
    faces: &[IndexedFace],
    out_pt: &PointTable,
    dom: AttrDomainIr,
    name: &str,
    tmpl: &AttrColumn,
) -> Option<AttrColumn> {
    let mut col = empty_like_col(tmpl);
    match dom {
        AttrDomainIr::Face => {
            for f in faces {
                let v = sources[f.src_mesh]
                    .points
                    .attributes
                    .get(&(AttrDomainIr::Face, name.to_owned()))
                    .map_or_else(|| AttrValue::Float(0.0), |c| c.get(f.src_face));
                push_attr_val(&mut col, v);
            }
        }
        AttrDomainIr::Corner => {
            for f in faces {
                for &vi in &f.verts {
                    let p = out_pt.positions[vi as usize];
                    let v = sample_corner_attr_on_face(
                        &sources[f.src_mesh].points,
                        AttrDomainIr::Corner,
                        name,
                        f.src_face,
                        p,
                    )
                    .unwrap_or(AttrValue::Float(0.0));
                    push_attr_val(&mut col, v);
                }
            }
        }
        AttrDomainIr::Point => {
            let nv = out_pt.positions.len();
            let mut per_vert: Vec<Option<AttrValue>> = vec![None; nv];
            for f in faces {
                for &vi in &f.verts {
                    let idx = vi as usize;
                    if per_vert[idx].is_some() {
                        continue;
                    }
                    per_vert[idx] = sample_corner_attr_on_face(
                        &sources[f.src_mesh].points,
                        AttrDomainIr::Point,
                        name,
                        f.src_face,
                        out_pt.positions[idx],
                    );
                }
            }
            for v in per_vert {
                push_attr_val(&mut col, v.unwrap_or(AttrValue::Float(0.0)));
            }
        }
        _ => return None,
    }
    Some(col)
}

fn copy_attributes_and_uvs(
    sources: &[GeoData],
    faces: &[IndexedFace],
    out_pt: &mut PointTable,
    params: &BooleanParams,
) {
    let mut all_keys: BTreeSet<(AttrDomainIr, String)> = BTreeSet::new();
    let mut has_uv = false;
    for src in sources {
        if !src.points.corner_uvs.is_empty() {
            has_uv = true;
        }
        for k in src.points.attributes.keys() {
            if matches!(
                k.0,
                AttrDomainIr::Point | AttrDomainIr::Face | AttrDomainIr::Corner
            ) {
                all_keys.insert(k.clone());
            }
        }
    }
    if has_uv {
        let mut uvs = Vec::with_capacity(out_pt.face_corners.len());
        for f in faces {
            for &vi in &f.verts {
                uvs.push(sample_uv_on_face(
                    &sources[f.src_mesh].points,
                    f.src_face,
                    out_pt.positions[vi as usize],
                ));
            }
        }
        out_pt.corner_uvs = uvs;
    }
    for (dom, name) in all_keys {
        let Some(tmpl) = sources
            .iter()
            .find_map(|s| s.points.attributes.get(&(dom, name.clone())))
        else {
            continue;
        };
        if let Some(col) = copy_single_attr_col(sources, faces, out_pt, dom, &name, tmpl) {
            out_pt.attributes.insert((dom, name), col);
        }
    }
    if let Some(attr_name) = &params.intersecting_edges_attr
        && matches!(
            params.solver,
            BooleanSolver::Exact | BooleanSolver::Manifold
        )
    {
        let flags = compute_intersecting_edges(faces, &out_pt.edges);
        out_pt.attributes.insert(
            (AttrDomainIr::Edge, attr_name.clone()),
            AttrColumn::Bool(flags),
        );
    }
}

fn sample_uv_on_face(pt: &PointTable, src_face: usize, pos: Vec3) -> [f32; 2] {
    if pt.corner_uvs.is_empty() {
        return [0.0, 0.0];
    }
    let s = pt.face_offsets[src_face] as usize;
    let e = pt.face_offsets[src_face + 1] as usize;
    let mut sum = [0.0f32; 2];
    let mut tw = 0.0f32;
    for c in s..e {
        let uv = pt.corner_uvs.get(c).copied().unwrap_or([0.0, 0.0]);
        let d = pt.positions[pt.face_corners[c] as usize].distance(pos);
        if d < 1e-4 {
            return uv;
        }
        let w = 1.0 / d.max(1e-6);
        sum[0] += uv[0] * w;
        sum[1] += uv[1] * w;
        tw += w;
    }
    if tw > 1e-12 {
        [sum[0] / tw, sum[1] / tw]
    } else {
        [0.0, 0.0]
    }
}

fn build_edges_from_faces(faces: &[IndexedFace]) -> Vec<[u32; 2]> {
    let mut seen: BTreeSet<[u32; 2]> = BTreeSet::new();
    let mut edges = Vec::new();
    for f in faces {
        let n = f.verts.len();
        for i in 0..n {
            let a = f.verts[i];
            let b = f.verts[(i + 1) % n];
            let key = if a < b { [a, b] } else { [b, a] };
            if seen.insert(key) {
                edges.push(key);
            }
        }
    }
    edges
}

fn compute_intersecting_edges(faces: &[IndexedFace], edges: &[[u32; 2]]) -> Vec<bool> {
    let mut edge_meshes: BTreeMap<[u32; 2], BTreeSet<usize>> = BTreeMap::new();
    for f in faces {
        let n = f.verts.len();
        for i in 0..n {
            let a = f.verts[i];
            let b = f.verts[(i + 1) % n];
            let key = if a < b { [a, b] } else { [b, a] };
            edge_meshes.entry(key).or_default().insert(f.src_mesh);
        }
    }
    edges
        .iter()
        .map(|e| edge_meshes.get(e).is_some_and(|s| s.len() > 1))
        .collect()
}

/// Evaluates `GeometryNodeMeshBoolean` on `base` (`Mesh 1`) and `others` (`Mesh 2` multi-input).
#[must_use]
pub fn mesh_boolean(
    base: Option<GeoData>,
    others: Vec<GeoData>,
    params: &BooleanParams,
) -> GeoData {
    let mut sources: Vec<GeoData> = Vec::new();
    let mut acc_polys: Vec<PolyFace>;
    match params.operation {
        BooleanOperation::Difference => {
            let Some(first) = base else {
                return GeoData::default();
            };
            acc_polys = extract_polys(&first, 0);
            sources.push(first);
            for other in others {
                let idx = sources.len();
                let other_polys = extract_polys(&other, idx);
                sources.push(other);
                acc_polys = boolean_pair_polys(&acc_polys, &other_polys, params.operation);
            }
        }
        BooleanOperation::Union | BooleanOperation::Intersect => {
            let mut iter = others.into_iter();
            let Some(first) = iter.next() else {
                return GeoData::default();
            };
            acc_polys = extract_polys(&first, 0);
            sources.push(first);
            for other in iter {
                let idx = sources.len();
                let other_polys = extract_polys(&other, idx);
                sources.push(other);
                acc_polys = boolean_pair_polys(&acc_polys, &other_polys, params.operation);
            }
        }
    }
    let (raw_pos, mut indexed) = weld_faces(&acc_polys);
    merge_coplanar_faces(&mut indexed);
    let (positions, faces) = remove_collinear_and_compact(&raw_pos, &mut indexed);

    let mut face_offsets = Vec::with_capacity(faces.len() + 1);
    face_offsets.push(0u32);
    let mut face_corners = Vec::new();
    let mut face_materials = Vec::with_capacity(faces.len());
    let mut face_smooth = Vec::with_capacity(faces.len());
    for f in &faces {
        face_corners.extend_from_slice(&f.verts);
        face_offsets.push(face_corners.len() as u32);
        face_materials.push(f.material);
        face_smooth.push(f.smooth);
    }
    let edges = build_edges_from_faces(&faces);
    let mut out = GeoData::default();
    let pt = &mut out.points;
    let nv = positions.len();
    pt.positions = positions;
    pt.normals = vec![Vec3::Z; nv];
    pt.face_offsets = face_offsets;
    pt.face_corners = face_corners;
    pt.face_materials = face_materials;
    pt.face_smooth = face_smooth;
    pt.edges = edges;
    copy_attributes_and_uvs(&sources, &faces, pt, params);
    crate::primitives::recompute_vertex_normals(pt);
    out
}
