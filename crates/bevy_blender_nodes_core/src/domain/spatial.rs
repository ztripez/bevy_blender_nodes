//! Spatial queries and triangle-level geometric sampling on [`GeoData`].

use super::{AttrDomainIr, GeoData, PointTable};
use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Target element domain for `GeometryNodeProximity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProximityTarget {
    /// Closest point on vertices / point cloud points.
    Points,
    /// Closest point on mesh edges.
    Edges,
    /// Closest point on mesh faces (triangulated surface).
    Faces,
}

/// Selected output socket of `GeometryNodeProximity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProximityOutput {
    /// Closest 3D point on target geometry.
    Position,
    /// Euclidean distance to the closest point.
    Distance,
    /// Whether the target group was non-empty.
    IsValid,
}

/// Selected output socket of `GeometryNodeRaycast`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaycastOutput {
    /// Boolean hit flag.
    IsHit,
    /// Hit surface position.
    HitPosition,
    /// Geometric normal of the hit triangle.
    HitNormal,
    /// Distance along normalized ray (or `ray_length` on miss when target has faces).
    HitDistance,
    /// Sampled target attribute evaluated on the hit triangle.
    Attribute(super::fields_ops::FieldValueType),
}

/// Triangulates every polygon in `pt` into corner-index triples `( [c0, c1, c2], face_index )`.
///
/// Triangles and convex quads use direct fans; general n-gons use fan triangulation
/// around corner `0` matching [`PointTable::triangulate_with_tangent_mask`](GeoData::triangulate_with_tangent_mask).
pub(crate) fn mesh_corner_tris(pt: &PointTable) -> Vec<([usize; 3], usize)> {
    let mut tris = Vec::new();
    for f in 0..pt.face_count() {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let len = e.saturating_sub(s);
        if len < 3 {
            continue;
        }
        for k in 1..(len - 1) {
            tris.push(([s, s + k, s + k + 1], f));
        }
    }
    tris
}

/// Closest point on segment `[a, b]` to `p`.
#[inline]
pub fn closest_point_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom <= 1e-24 {
        return a;
    }
    let t = (p - a).dot(ab) / denom;
    a + ab * t.clamp(0.0, 1.0)
}

/// Closest point on triangle `(a, b, c)` to `p`, returning `(closest_point, barycentric_weights)`.
///
/// Uses Ericson's Voronoi-region test so degenerate triangles fall back gracefully without `NaNs`.
pub fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, Vec3) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, Vec3::new(1.0, 0.0, 0.0));
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, Vec3::new(0.0, 1.0, 0.0));
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let denom = d1 - d3;
        let v = if denom.abs() > 1e-24 { d1 / denom } else { 0.0 };
        return (a + ab * v, Vec3::new(1.0 - v, v, 0.0));
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, Vec3::new(0.0, 0.0, 1.0));
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let denom = d2 - d6;
        let w = if denom.abs() > 1e-24 { d2 / denom } else { 0.0 };
        return (a + ac * w, Vec3::new(1.0 - w, 0.0, w));
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = (d4 - d3) + (d5 - d6);
        let w = if denom.abs() > 1e-24 {
            (d4 - d3) / denom
        } else {
            0.0
        };
        return (b + (c - b) * w, Vec3::new(0.0, 1.0 - w, w));
    }

    let denom_sum = va + vb + vc;
    if denom_sum.abs() <= 1e-24 {
        return (a, Vec3::new(1.0, 0.0, 0.0));
    }
    let inv = 1.0 / denom_sum;
    let v = vb * inv;
    let w = vc * inv;
    let u = 1.0 - v - w;
    (a + ab * v + ac * w, Vec3::new(u, v, w))
}

/// Computes 3D barycentric coordinates `(u, v, w)` for `p` in triangle `(a, b, c)`.
pub fn barycentric_in_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let v0 = b - a;
    let v1 = c - a;
    let v2 = p - a;
    let d00 = v0.dot(v0);
    let d01 = v0.dot(v1);
    let d11 = v1.dot(v1);
    let d20 = v2.dot(v0);
    let d21 = v2.dot(v1);
    let denom = d00 * d11 - d01 * d01;
    if denom.abs() <= 1e-24 {
        return Vec3::new(1.0, 0.0, 0.0);
    }
    let v = (d11 * d20 - d01 * d21) / denom;
    let w = (d00 * d21 - d01 * d20) / denom;
    Vec3::new(1.0 - v - w, v, w)
}

/// Computes 2D barycentric coordinates `(u, v, w)` for `p` in triangle `(a, b, c)` and signed double-area.
#[allow(dead_code)] // Used by SampleUVSurface in Tier 2A.
pub(crate) fn barycentric_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> Option<Vec3> {
    let v0 = b - a;
    let v1 = c - a;
    let denom = v0.x * v1.y - v0.y * v1.x;
    if denom.abs() <= 1e-12 {
        return None;
    }
    let v2 = p - a;
    let v = (v2.x * v1.y - v2.y * v1.x) / denom;
    let w = (v0.x * v2.y - v0.y * v2.x) / denom;
    let u = 1.0 - v - w;
    Some(Vec3::new(u, v, w))
}

impl GeoData {
    /// Finds the index of the nearest element on `domain` to `query` (`GeometryNodeSampleNearest`).
    ///
    /// Mirrors Blender's `GeometryNodeSampleNearest`: checks mesh first (falling back to point
    /// cloud on `Point` when no mesh points exist), and handles `Point`, `Edge`, `Face`, and
    /// `Corner` (closest corner on the closest face).
    pub fn sample_nearest_on_domain(&self, domain: AttrDomainIr, query: Vec3) -> i32 {
        let pt = if self.mesh_points().is_some_and(|m| m.domain_len(domain) > 0) {
            &self.points
        } else if domain == AttrDomainIr::Point
            && let Some(cloud) = self.cloud_points()
            && !cloud.is_empty()
        {
            cloud
        } else {
            return 0;
        };

        match domain {
            AttrDomainIr::Point => nearest_point_index(pt, query),
            AttrDomainIr::Edge => nearest_edge_index(pt, query),
            AttrDomainIr::Face => nearest_face_index(pt, query),
            AttrDomainIr::Corner => nearest_corner_index(pt, query),
            AttrDomainIr::Curve | AttrDomainIr::Instance | AttrDomainIr::Layer => 0,
        }
    }
}

fn nearest_point_index(pt: &PointTable, query: Vec3) -> i32 {
    let mut best_idx = 0_i32;
    let mut best_d2 = f32::MAX;
    for (i, &p) in pt.positions.iter().enumerate() {
        let d2 = p.distance_squared(query);
        if d2 < best_d2 {
            best_d2 = d2;
            best_idx = i as i32;
        }
    }
    best_idx
}

fn nearest_edge_index(pt: &PointTable, query: Vec3) -> i32 {
    let mut best_idx = 0_i32;
    let mut best_d2 = f32::MAX;
    for (i, &[a, b]) in pt.edges.iter().enumerate() {
        let Some(&pa) = pt.positions.get(a as usize) else {
            continue;
        };
        let Some(&pb) = pt.positions.get(b as usize) else {
            continue;
        };
        let cp = closest_point_on_segment(query, pa, pb);
        let d2 = cp.distance_squared(query);
        if d2 < best_d2 {
            best_d2 = d2;
            best_idx = i as i32;
        }
    }
    best_idx
}

fn nearest_face_index(pt: &PointTable, query: Vec3) -> i32 {
    let mut best_face = 0_i32;
    let mut best_d2 = f32::MAX;
    for (tri, face_idx) in mesh_corner_tris(pt) {
        let a = pt.positions[pt.face_corners[tri[0]] as usize];
        let b = pt.positions[pt.face_corners[tri[1]] as usize];
        let c = pt.positions[pt.face_corners[tri[2]] as usize];
        let (cp, _) = closest_point_on_triangle(query, a, b, c);
        let d2 = cp.distance_squared(query);
        if d2 < best_d2 {
            best_d2 = d2;
            best_face = face_idx as i32;
        }
    }
    best_face
}

fn nearest_corner_index(pt: &PointTable, query: Vec3) -> i32 {
    if pt.face_count() == 0 || pt.face_corners.is_empty() {
        return 0;
    }
    let face_idx = nearest_face_index(pt, query) as usize;
    let s = pt.face_offsets[face_idx] as usize;
    let e = pt.face_offsets[face_idx + 1] as usize;
    let mut best_corner = s as i32;
    let mut best_d2 = f32::MAX;
    for corner in s..e {
        let v = pt.face_corners[corner] as usize;
        let d2 = pt.positions[v].distance_squared(query);
        if d2 < best_d2 {
            best_d2 = d2;
            best_corner = corner as i32;
        }
    }
    best_corner
}
