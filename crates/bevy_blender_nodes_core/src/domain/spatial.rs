//! Spatial queries and triangle-level geometric sampling on [`GeoData`].

mod bvh;

use super::{AttrDomainIr, GeoData, PointTable, cache_identity::cache_generation};
use bevy_math::{Mat4, Quat, Vec2, Vec3, Vec4};
use bvh::{Aabb, Bvh};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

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

/// Output of [`GeoData::proximity`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProximityResult {
    /// Closest point on the target geometry (or `Vec3::ZERO` when invalid).
    pub position: Vec3,
    /// Euclidean distance to the closest point (or `0.0` when invalid).
    pub distance: f32,
    /// Whether the sampled group contained at least one element.
    pub is_valid: bool,
}

/// Interpolation mode for `GeometryNodeRaycast`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaycastInterp {
    /// Barycentric interpolation across the hit triangle corners.
    Interpolated,
    /// Attribute evaluated at the nearest corner of the hit triangle.
    Nearest,
}

/// Output of [`GeoData::raycast_surface`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RaycastHit {
    /// Whether the ray hit a surface triangle.
    pub is_hit: bool,
    /// Surface hit position (or `Vec3::ZERO` on miss).
    pub position: Vec3,
    /// Unflipped geometric triangle normal (or `Vec3::ZERO` on miss).
    pub normal: Vec3,
    /// Distance along the normalized ray (or `ray_length` on miss when target has faces).
    pub distance: f32,
    /// Corner indices of the hit triangle.
    pub tri_corners: [usize; 3],
    /// Barycentric weights of the hit position on `tri_corners`.
    pub bary: Vec3,
    /// Nearest corner index among `tri_corners` to `position`.
    pub nearest_corner: usize,
}

/// Barycentric interpolation for mesh surface sampling (`SampleNearestSurface`, `Raycast`, `SampleUVSurface`).
pub trait BaryMix: Sized {
    /// Default zero/identity value returned when a sample misses or is invalid.
    fn default_val() -> Self;
    /// Interpolates three triangle corner values using barycentric weights `(w.x, w.y, w.z)`.
    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self;
}

impl BaryMix for f32 {
    fn default_val() -> Self {
        0.0
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        w.x * a + w.y * b + w.z * c
    }
}

impl BaryMix for i32 {
    fn default_val() -> Self {
        0
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        (f64::from(w.x) * f64::from(a)
            + f64::from(w.y) * f64::from(b)
            + f64::from(w.z) * f64::from(c))
        .round() as Self
    }
}

impl BaryMix for bool {
    fn default_val() -> Self {
        false
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        let sum = w.x * f32::from(u8::from(a))
            + w.y * f32::from(u8::from(b))
            + w.z * f32::from(u8::from(c));
        sum >= 0.5
    }
}

impl BaryMix for Vec3 {
    fn default_val() -> Self {
        Self::ZERO
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        a * w.x + b * w.y + c * w.z
    }
}

/// Linear RGBA colors mix per channel, alpha included.
impl BaryMix for Vec4 {
    fn default_val() -> Self {
        Self::ZERO
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        a * w.x + b * w.y + c * w.z
    }
}

impl BaryMix for Quat {
    fn default_val() -> Self {
        Self::IDENTITY
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        let qa = Vec4::from(a);
        let qb = Vec4::from(b);
        let qc = Vec4::from(c);
        let sb = if qb.dot(qa) < 0.0 { -1.0 } else { 1.0 };
        let sc = if qc.dot(qa) < 0.0 { -1.0 } else { 1.0 };
        let acc = qa * w.x + qb * (w.y * sb) + qc * (w.z * sc);
        if acc.length_squared() > 1e-24 {
            Self::from_vec4(acc.normalize())
        } else {
            Self::IDENTITY
        }
    }
}

impl BaryMix for Mat4 {
    fn default_val() -> Self {
        Self::IDENTITY
    }

    fn mix3(w: Vec3, a: Self, b: Self, c: Self) -> Self {
        let ca = a.to_cols_array();
        let cb = b.to_cols_array();
        let cc = c.to_cols_array();
        let mut out = [0.0_f32; 16];
        for i in 0..16 {
            out[i] = w.x * ca[i] + w.y * cb[i] + w.z * cc[i];
        }
        Self::from_cols_array(&out)
    }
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
            AttrDomainIr::Curve | AttrDomainIr::Instance => 0,
        }
    }

    /// Evaluates `GeometryNodeProximity` on this target geometry.
    pub fn proximity(
        &self,
        target: ProximityTarget,
        cache_key: u64,
        query: Vec3,
        sample_group_id: i32,
        has_group_id: bool,
        group_id_fn: impl Fn(&Self, AttrDomainIr, usize) -> i32,
    ) -> ProximityResult {
        let index = self.cached_proximity_index(target, cache_key, has_group_id, &group_id_fn);
        let Some(group) = index.groups.get(&sample_group_id) else {
            return ProximityResult::default();
        };
        query_proximity_group(group, query)
    }

    /// Finds the closest surface triangle corners and barycentric weights for `GeometryNodeSampleNearestSurface`.
    pub fn sample_nearest_surface_tri(
        &self,
        cache_key: u64,
        query: Vec3,
        sample_group_id: i32,
        has_group_id: bool,
        group_id_fn: impl Fn(&Self, AttrDomainIr, usize) -> i32,
    ) -> Option<([usize; 3], Vec3)> {
        if self.mesh_points().is_none_or(|m| m.face_count() == 0) {
            return None;
        }
        let index = self.cached_proximity_index(
            ProximityTarget::Faces,
            cache_key,
            has_group_id,
            &group_id_fn,
        );
        let group = index.groups.get(&sample_group_id)?;
        let ProximityItems::Faces(tris) = &group.items else {
            return None;
        };
        let (_, tri_idx, bary) = nearest_in_tris(&group.bvh, tris, query)?;
        Some((tris[tri_idx].corners, bary))
    }

    /// Evaluates `GeometryNodeSampleNearestSurface` (`Value` output).
    pub fn sample_nearest_surface<T: BaryMix>(
        &self,
        cache_key: u64,
        query: Vec3,
        sample_group_id: i32,
        has_group_id: bool,
        group_id_fn: impl Fn(&Self, AttrDomainIr, usize) -> i32,
        val_fn: impl Fn(usize) -> T,
    ) -> T {
        let Some(([c0, c1, c2], bary)) = self.sample_nearest_surface_tri(
            cache_key,
            query,
            sample_group_id,
            has_group_id,
            group_id_fn,
        ) else {
            return T::default_val();
        };
        T::mix3(bary, val_fn(c0), val_fn(c1), val_fn(c2))
    }

    /// Evaluates `GeometryNodeSampleNearestSurface` (`Is Valid` output).
    pub fn sample_nearest_surface_valid(
        &self,
        cache_key: u64,
        query: Vec3,
        sample_group_id: i32,
        has_group_id: bool,
        group_id_fn: impl Fn(&Self, AttrDomainIr, usize) -> i32,
    ) -> bool {
        self.sample_nearest_surface_tri(
            cache_key,
            query,
            sample_group_id,
            has_group_id,
            group_id_fn,
        )
        .is_some()
    }

    /// Evaluates `GeometryNodeRaycast` against the target mesh's triangulated surface.
    pub fn raycast_surface(
        &self,
        cache_key: u64,
        origin: Vec3,
        dir: Vec3,
        ray_length: f32,
    ) -> RaycastHit {
        let Some(mesh) = self.mesh_points() else {
            return RaycastHit::default();
        };
        if mesh.face_count() == 0 {
            return RaycastHit::default();
        }
        let len_sq = dir.length_squared();
        if len_sq <= 1e-24 || !len_sq.is_finite() || ray_length < 0.0 {
            return RaycastHit {
                distance: ray_length,
                ..RaycastHit::default()
            };
        }
        let ndir = dir / len_sq.sqrt();
        let index =
            self.cached_proximity_index(ProximityTarget::Faces, cache_key, false, &|_, _, _| 0);
        let Some(group) = index.groups.get(&0) else {
            return RaycastHit {
                distance: ray_length,
                ..RaycastHit::default()
            };
        };
        let ProximityItems::Faces(tris) = &group.items else {
            return RaycastHit::default();
        };
        raycast_tris(&group.bvh, tris, origin, ndir, ray_length)
    }

    /// Evaluates `GeometryNodeRaycast` (`Attribute` output).
    pub fn raycast_attribute<T: BaryMix>(
        &self,
        cache_key: u64,
        origin: Vec3,
        dir: Vec3,
        ray_length: f32,
        interp: RaycastInterp,
        val_fn: impl Fn(usize) -> T,
    ) -> T {
        let hit = self.raycast_surface(cache_key, origin, dir, ray_length);
        if !hit.is_hit {
            return T::default_val();
        }
        match interp {
            RaycastInterp::Interpolated => T::mix3(
                hit.bary,
                val_fn(hit.tri_corners[0]),
                val_fn(hit.tri_corners[1]),
                val_fn(hit.tri_corners[2]),
            ),
            RaycastInterp::Nearest => val_fn(hit.nearest_corner),
        }
    }

    /// Finds the unique UV triangle corners and barycentric weights for `GeometryNodeSampleUVSurface`.
    pub fn sample_uv_surface_tri(
        &self,
        cache_key: u64,
        sample_uv: Vec2,
        uv_fn: impl Fn(usize) -> Vec2,
    ) -> Option<([usize; 3], Vec3)> {
        if self.mesh_points().is_none_or(|m| m.face_count() == 0) {
            return None;
        }
        let sampler = self.cached_uv_sampler(cache_key, &uv_fn);
        query_uv_sampler(&sampler, sample_uv)
    }

    /// Evaluates `GeometryNodeSampleUVSurface` (`Value` output).
    pub fn sample_uv_surface<T: BaryMix>(
        &self,
        cache_key: u64,
        sample_uv: Vec2,
        uv_fn: impl Fn(usize) -> Vec2,
        val_fn: impl Fn(usize) -> T,
    ) -> T {
        let Some(([c0, c1, c2], bary)) = self.sample_uv_surface_tri(cache_key, sample_uv, uv_fn)
        else {
            return T::default_val();
        };
        T::mix3(bary, val_fn(c0), val_fn(c1), val_fn(c2))
    }

    /// Evaluates `GeometryNodeSampleUVSurface` (`Is Valid` output).
    pub fn sample_uv_surface_valid(
        &self,
        cache_key: u64,
        sample_uv: Vec2,
        uv_fn: impl Fn(usize) -> Vec2,
    ) -> bool {
        self.sample_uv_surface_tri(cache_key, sample_uv, uv_fn)
            .is_some()
    }

    fn cached_uv_sampler(
        &self,
        cache_key: u64,
        uv_fn: &impl Fn(usize) -> Vec2,
    ) -> Arc<UvSamplerIndex> {
        let epoch = cache_generation();
        let key = SpatialCacheKey::from_geo(self, 3, cache_key);
        let hit = SPATIAL_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.epoch != epoch {
                cache.epoch = epoch;
                cache.proximity.clear();
                cache.uv_samplers.clear();
            }
            cache.uv_samplers.get(&key).cloned()
        });
        if let Some(found) = hit {
            return found;
        }
        let built = Arc::new(build_uv_sampler(self, uv_fn));
        SPATIAL_CACHE.with(|cell| {
            cell.borrow_mut()
                .uv_samplers
                .insert(key, Arc::clone(&built));
        });
        built
    }

    fn cached_proximity_index(
        &self,
        target: ProximityTarget,
        cache_key: u64,
        has_group_id: bool,
        group_id_fn: &impl Fn(&Self, AttrDomainIr, usize) -> i32,
    ) -> Arc<GroupedSpatialIndex> {
        let epoch = cache_generation();
        let key = SpatialCacheKey::from_geo(self, target_tag(target), cache_key);
        let hit = SPATIAL_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.epoch != epoch {
                cache.epoch = epoch;
                cache.proximity.clear();
                cache.uv_samplers.clear();
            }
            cache.proximity.get(&key).cloned()
        });
        if let Some(found) = hit {
            return found;
        }
        let built = Arc::new(build_proximity_index(
            self,
            target,
            has_group_id,
            group_id_fn,
        ));
        SPATIAL_CACHE.with(|cell| {
            cell.borrow_mut().proximity.insert(key, Arc::clone(&built));
        });
        built
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SpatialCacheKey {
    cache_key: u64,
    target_tag: u8,
    pt_ptr: usize,
    pos_ptr: usize,
    cloud_ptr: usize,
    nv: usize,
    ne: usize,
    nf: usize,
    nc: usize,
}

impl SpatialCacheKey {
    fn from_geo(geo: &GeoData, target_tag: u8, cache_key: u64) -> Self {
        Self {
            cache_key,
            target_tag,
            pt_ptr: std::ptr::from_ref::<PointTable>(&geo.points).addr(),
            pos_ptr: geo.points.positions.as_ptr().addr(),
            cloud_ptr: geo
                .point_cloud
                .as_deref()
                .map_or(0, |c| std::ptr::from_ref::<PointTable>(c).addr()),
            nv: geo.points.positions.len(),
            ne: geo.points.edges.len(),
            nf: geo.points.face_count(),
            nc: geo.points.face_corners.len(),
        }
    }
}

const fn target_tag(target: ProximityTarget) -> u8 {
    match target {
        ProximityTarget::Points => 0,
        ProximityTarget::Edges => 1,
        ProximityTarget::Faces => 2,
    }
}

#[derive(Debug, Clone, Copy)]
struct TriRecord {
    pts: [Vec3; 3],
    corners: [usize; 3],
    #[allow(dead_code)]
    face_idx: usize,
}

enum ProximityItems {
    Points(Vec<Vec3>),
    Edges(Vec<[Vec3; 2]>),
    Faces(Vec<TriRecord>),
}

struct ProximityGroup {
    bvh: Bvh,
    items: ProximityItems,
}

struct GroupedSpatialIndex {
    groups: HashMap<i32, ProximityGroup>,
}

#[derive(Default)]
struct SpatialCache {
    /// Indexes hold positions, so they are valid for one geometry step only.
    epoch: (u64, u64),
    proximity: HashMap<SpatialCacheKey, Arc<GroupedSpatialIndex>>,
    uv_samplers: HashMap<SpatialCacheKey, Arc<UvSamplerIndex>>,
}

struct UvTriRecord {
    uvs: [Vec2; 3],
    corners: [usize; 3],
}

struct UvSamplerIndex {
    bvh: Bvh,
    tris: Vec<UvTriRecord>,
}

thread_local! {
    static SPATIAL_CACHE: RefCell<SpatialCache> = RefCell::new(SpatialCache::default());
}

fn build_proximity_index(
    geo: &GeoData,
    target: ProximityTarget,
    has_group_id: bool,
    group_id_fn: &impl Fn(&GeoData, AttrDomainIr, usize) -> i32,
) -> GroupedSpatialIndex {
    match target {
        ProximityTarget::Points => build_points_index(geo, has_group_id, group_id_fn),
        ProximityTarget::Edges => build_edges_index(geo, has_group_id, group_id_fn),
        ProximityTarget::Faces => build_faces_index(geo, has_group_id, group_id_fn),
    }
}

fn build_points_index(
    geo: &GeoData,
    has_group_id: bool,
    group_id_fn: &impl Fn(&GeoData, AttrDomainIr, usize) -> i32,
) -> GroupedSpatialIndex {
    let mut by_group: HashMap<i32, Vec<Vec3>> = HashMap::new();
    if let Some(mesh) = geo.mesh_points() {
        for (i, &p) in mesh.positions.iter().enumerate() {
            let gid = if has_group_id {
                group_id_fn(geo, AttrDomainIr::Point, i)
            } else {
                0
            };
            by_group.entry(gid).or_default().push(p);
        }
    }
    if let Some(cloud) = geo.cloud_points() {
        let cloud_wrapper = (has_group_id && !geo.points.is_point_cloud).then(|| GeoData {
            points: cloud.clone(),
            ..GeoData::default()
        });
        let ctx_geo = cloud_wrapper.as_ref().unwrap_or(geo);
        for (i, &p) in cloud.positions.iter().enumerate() {
            let gid = if has_group_id {
                group_id_fn(ctx_geo, AttrDomainIr::Point, i)
            } else {
                0
            };
            by_group.entry(gid).or_default().push(p);
        }
    }
    let groups = by_group
        .into_iter()
        .map(|(gid, pts)| {
            let aabbs: Vec<Aabb> = pts.iter().map(|&p| Aabb { min: p, max: p }).collect();
            let bvh = Bvh::build(&aabbs);
            (
                gid,
                ProximityGroup {
                    bvh,
                    items: ProximityItems::Points(pts),
                },
            )
        })
        .collect();
    GroupedSpatialIndex { groups }
}

fn build_edges_index(
    geo: &GeoData,
    has_group_id: bool,
    group_id_fn: &impl Fn(&GeoData, AttrDomainIr, usize) -> i32,
) -> GroupedSpatialIndex {
    let Some(mesh) = geo.mesh_points() else {
        return GroupedSpatialIndex {
            groups: HashMap::new(),
        };
    };
    let mut by_group: HashMap<i32, Vec<[Vec3; 2]>> = HashMap::new();
    for (ei, &[a, b]) in mesh.edges.iter().enumerate() {
        let (Some(&pa), Some(&pb)) = (
            mesh.positions.get(a as usize),
            mesh.positions.get(b as usize),
        ) else {
            continue;
        };
        let gid = if has_group_id {
            group_id_fn(geo, AttrDomainIr::Edge, ei)
        } else {
            0
        };
        by_group.entry(gid).or_default().push([pa, pb]);
    }
    let groups = by_group
        .into_iter()
        .map(|(gid, edges)| {
            let aabbs: Vec<Aabb> = edges.iter().map(|e| Aabb::from_points(e)).collect();
            let bvh = Bvh::build(&aabbs);
            (
                gid,
                ProximityGroup {
                    bvh,
                    items: ProximityItems::Edges(edges),
                },
            )
        })
        .collect();
    GroupedSpatialIndex { groups }
}

fn build_faces_index(
    geo: &GeoData,
    has_group_id: bool,
    group_id_fn: &impl Fn(&GeoData, AttrDomainIr, usize) -> i32,
) -> GroupedSpatialIndex {
    let Some(mesh) = geo.mesh_points() else {
        return GroupedSpatialIndex {
            groups: HashMap::new(),
        };
    };
    let face_groups: Vec<i32> = if has_group_id {
        (0..mesh.face_count())
            .map(|f| group_id_fn(geo, AttrDomainIr::Face, f))
            .collect()
    } else {
        Vec::new()
    };
    let mut by_group: HashMap<i32, Vec<TriRecord>> = HashMap::new();
    for (corners, face_idx) in mesh_corner_tris(mesh) {
        let a = mesh.positions[mesh.face_corners[corners[0]] as usize];
        let b = mesh.positions[mesh.face_corners[corners[1]] as usize];
        let c = mesh.positions[mesh.face_corners[corners[2]] as usize];
        let gid = face_groups.get(face_idx).copied().unwrap_or(0);
        by_group.entry(gid).or_default().push(TriRecord {
            pts: [a, b, c],
            corners,
            face_idx,
        });
    }
    let groups = by_group
        .into_iter()
        .map(|(gid, tris)| {
            let aabbs: Vec<Aabb> = tris.iter().map(|t| Aabb::from_points(&t.pts)).collect();
            let bvh = Bvh::build(&aabbs);
            (
                gid,
                ProximityGroup {
                    bvh,
                    items: ProximityItems::Faces(tris),
                },
            )
        })
        .collect();
    GroupedSpatialIndex { groups }
}

fn query_proximity_group(group: &ProximityGroup, query: Vec3) -> ProximityResult {
    match &group.items {
        ProximityItems::Points(pts) => {
            if pts.is_empty() {
                return ProximityResult::default();
            }
            let mut best_pos = Vec3::ZERO;
            let mut best_d2 = f32::MAX;
            group.bvh.nearest(query, |item, cur_best| {
                let p = pts[item as usize];
                let d2 = p.distance_squared(query);
                if d2 < cur_best {
                    best_d2 = d2;
                    best_pos = p;
                    d2
                } else {
                    cur_best
                }
            });
            ProximityResult {
                position: best_pos,
                distance: best_d2.sqrt(),
                is_valid: true,
            }
        }
        ProximityItems::Edges(edges) => {
            if edges.is_empty() {
                return ProximityResult::default();
            }
            let mut best_pos = Vec3::ZERO;
            let mut best_d2 = f32::MAX;
            group.bvh.nearest(query, |item, cur_best| {
                let [a, b] = edges[item as usize];
                let cp = closest_point_on_segment(query, a, b);
                let d2 = cp.distance_squared(query);
                if d2 < cur_best {
                    best_d2 = d2;
                    best_pos = cp;
                    d2
                } else {
                    cur_best
                }
            });
            ProximityResult {
                position: best_pos,
                distance: best_d2.sqrt(),
                is_valid: true,
            }
        }
        ProximityItems::Faces(tris) => {
            let Some((best_pos, _, _)) = nearest_in_tris(&group.bvh, tris, query) else {
                return ProximityResult::default();
            };
            ProximityResult {
                position: best_pos,
                distance: best_pos.distance(query),
                is_valid: true,
            }
        }
    }
}

fn nearest_in_tris(bvh: &Bvh, tris: &[TriRecord], query: Vec3) -> Option<(Vec3, usize, Vec3)> {
    if tris.is_empty() {
        return None;
    }
    let mut best_pos = Vec3::ZERO;
    let mut best_idx = 0_usize;
    let mut best_bary = Vec3::X;
    bvh.nearest(query, |item, cur_best| {
        let t = &tris[item as usize];
        let (cp, bary) = closest_point_on_triangle(query, t.pts[0], t.pts[1], t.pts[2]);
        let d2 = cp.distance_squared(query);
        if d2 < cur_best {
            best_pos = cp;
            best_idx = item as usize;
            best_bary = bary;
            d2
        } else {
            cur_best
        }
    });
    Some((best_pos, best_idx, best_bary))
}

fn raycast_tris(
    bvh: &Bvh,
    tris: &[TriRecord],
    origin: Vec3,
    ndir: Vec3,
    ray_length: f32,
) -> RaycastHit {
    let mut best_tri: Option<(usize, f32, Vec3)> = None;
    bvh.raycast(origin, ndir, ray_length, |item, max_t| {
        let t = &tris[item as usize];
        let (hit_t, bary) = intersect_ray_tri(origin, ndir, t.pts[0], t.pts[1], t.pts[2], max_t)?;
        best_tri = Some((item as usize, hit_t, bary));
        Some(hit_t)
    });
    let Some((tri_idx, dist, bary)) = best_tri else {
        return RaycastHit {
            distance: ray_length,
            ..RaycastHit::default()
        };
    };
    let tri = &tris[tri_idx];
    let hit_pos = origin + ndir * dist;
    let normal = (tri.pts[1] - tri.pts[0])
        .cross(tri.pts[2] - tri.pts[0])
        .normalize_or_zero();
    let d0 = hit_pos.distance_squared(tri.pts[0]);
    let d1 = hit_pos.distance_squared(tri.pts[1]);
    let d2 = hit_pos.distance_squared(tri.pts[2]);
    let nearest_corner = if d0 <= d1 && d0 <= d2 {
        tri.corners[0]
    } else if d1 <= d2 {
        tri.corners[1]
    } else {
        tri.corners[2]
    };
    RaycastHit {
        is_hit: true,
        position: hit_pos,
        normal,
        distance: dist,
        tri_corners: tri.corners,
        bary,
        nearest_corner,
    }
}

fn intersect_ray_tri(
    origin: Vec3,
    dir: Vec3,
    a: Vec3,
    b: Vec3,
    c: Vec3,
    max_t: f32,
) -> Option<(f32, Vec3)> {
    let e1 = b - a;
    let e2 = c - a;
    let pvec = dir.cross(e2);
    let det = e1.dot(pvec);
    if det.abs() <= 1e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = origin - a;
    let u = tvec.dot(pvec) * inv_det;
    let eps = -1e-6;
    if u < eps || u > 1.0 + 1e-6 {
        return None;
    }
    let qvec = tvec.cross(e1);
    let v = dir.dot(qvec) * inv_det;
    if v < eps || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = e2.dot(qvec) * inv_det;
    if t < 0.0 || t > max_t {
        return None;
    }
    Some((t, Vec3::new(1.0 - u - v, u, v)))
}

fn build_uv_sampler(geo: &GeoData, uv_fn: &impl Fn(usize) -> Vec2) -> UvSamplerIndex {
    let Some(mesh) = geo.mesh_points() else {
        return UvSamplerIndex {
            bvh: Bvh::default(),
            tris: Vec::new(),
        };
    };
    let corner_uvs: Vec<Vec2> = (0..mesh.face_corners.len()).map(uv_fn).collect();
    let corner_tris = mesh_corner_tris(mesh);
    let mut tris = Vec::with_capacity(corner_tris.len());
    let mut aabbs = Vec::with_capacity(corner_tris.len());
    for (corners, _) in corner_tris {
        let uvs = [
            corner_uvs[corners[0]],
            corner_uvs[corners[1]],
            corner_uvs[corners[2]],
        ];
        let min_uv = uvs[0].min(uvs[1]).min(uvs[2]);
        let max_uv = uvs[0].max(uvs[1]).max(uvs[2]);
        aabbs.push(Aabb {
            min: Vec3::new(min_uv.x, min_uv.y, -0.5),
            max: Vec3::new(max_uv.x, max_uv.y, 0.5),
        });
        tris.push(UvTriRecord { uvs, corners });
    }
    let bvh = Bvh::build(&aabbs);
    UvSamplerIndex { bvh, tris }
}

fn query_uv_sampler(sampler: &UvSamplerIndex, sample_uv: Vec2) -> Option<([usize; 3], Vec3)> {
    const BOUND_EPS: f32 = 1e-4;
    const INTERIOR_EPS: f32 = 1e-5;
    let query = Aabb {
        min: Vec3::new(sample_uv.x - BOUND_EPS, sample_uv.y - BOUND_EPS, -1.0),
        max: Vec3::new(sample_uv.x + BOUND_EPS, sample_uv.y + BOUND_EPS, 1.0),
    };
    let mut interior_hits = 0_usize;
    let mut best_interior: Option<([usize; 3], Vec3)> = None;
    let mut best_boundary: Option<(f32, [usize; 3], Vec3)> = None;
    sampler.bvh.query_aabb(query, |item| {
        let tri = &sampler.tris[item as usize];
        let Some(bary) = barycentric_2d(sample_uv, tri.uvs[0], tri.uvs[1], tri.uvs[2]) else {
            return;
        };
        let min_b = bary.x.min(bary.y).min(bary.z);
        if min_b > INTERIOR_EPS {
            interior_hits += 1;
            if interior_hits == 1 {
                best_interior = Some((tri.corners, bary));
            }
        } else if min_b >= -BOUND_EPS
            && best_boundary.is_none_or(|(prev_min, _, _)| min_b > prev_min)
        {
            best_boundary = Some((min_b, tri.corners, bary));
        }
    });
    if interior_hits > 1 {
        return None;
    }
    if let Some(hit) = best_interior {
        return Some(hit);
    }
    best_boundary.map(|(_, corners, bary)| (corners, bary))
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
