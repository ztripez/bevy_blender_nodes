//! Curve-to-mesh profile sweeping (`GeometryNodeCurveToMesh`), curve/mesh point conversion,
//! and deterministic surface point scatter (`GeometryNodeDistributePointsOnFaces`).

use crate::{
    EvaluatedCurve,
    blender_hash::random_value_float,
    curves::{EvaluatedSpline, ops::curve_to_points_with_fields},
    domain::{AttrColumn, GeoData, PointTable},
    primitives::{polygon_normal, recompute_vertex_normals},
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

/// Sweeps `profile` along `path` using Parallel Transport frames and per-point curve radius
/// (`GeometryNodeCurveToMesh`).
///
/// When `profile` is `None`, returns a 1D edge-chain mesh tracing `path`.
pub fn curve_to_mesh(
    path: &EvaluatedCurve,
    profile: Option<&EvaluatedCurve>,
    scale_mul: f32,
    fill_caps: bool,
) -> GeoData {
    let Some(prof_curve) = profile else {
        return curve_to_wire_mesh(path);
    };
    let mut pt = PointTable {
        face_offsets: vec![0],
        ..PointTable::default()
    };

    for path_sp in &path.splines {
        if path_sp.polyline.len() < 2 {
            continue;
        }
        for prof_sp in &prof_curve.splines {
            if prof_sp.polyline.len() < 2 {
                continue;
            }
            let start = pt.len();
            let face_start = pt.face_count();
            sweep_single_spline_pair(&mut pt, path_sp, prof_sp, scale_mul, fill_caps);
            let mat_idx = path_sp
                .attributes
                .get(&(AttrDomainIr::Curve, "material_index".to_owned()))
                .map_or(0, |col| col.get(0).as_i32().max(0) as u16);
            pt.face_materials
                .resize(pt.face_count().max(face_start), mat_idx);
            path_sp.append_attributes(&mut pt, start);
        }
    }

    if pt.face_offsets.len() <= 1 {
        pt.face_offsets.clear();
    }
    let fc = pt.face_count();
    pt.face_materials.resize(fc, 0);
    pt.face_smooth.resize(fc, true);
    crate::primitives::complete_edges(&mut pt);
    recompute_vertex_normals(&mut pt);
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

fn curve_to_wire_mesh(path: &EvaluatedCurve) -> GeoData {
    let mut pt = PointTable::default();
    for sp in &path.splines {
        let base = pt.positions.len() as u32;
        let count = sp.evaluated_point_count();
        for (i, &p) in sp.polyline.iter().take(count).enumerate() {
            pt.positions.push(p);
            pt.normals
                .push(sp.normals.get(i).copied().unwrap_or(Vec3::Z));
            if i + 1 < count {
                pt.edges.push([base + i as u32, base + i as u32 + 1]);
            } else if sp.cyclic && count > 1 {
                pt.edges.push([base + i as u32, base]);
            }
        }
        sp.append_attributes(&mut pt, base as usize);
    }
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

fn sweep_single_spline_pair(
    pt: &mut PointTable,
    path_sp: &EvaluatedSpline,
    prof_sp: &EvaluatedSpline,
    scale_mul: f32,
    fill_caps: bool,
) {
    let n_path = path_sp.evaluated_point_count();
    let prof_closed = prof_sp.cyclic
        || (prof_sp.polyline.len() >= 3 && prof_sp.polyline.first() == prof_sp.polyline.last());
    let n_prof = if prof_closed && prof_sp.polyline.first() == prof_sp.polyline.last() {
        prof_sp.polyline.len() - 1
    } else {
        prof_sp.polyline.len()
    };
    if n_prof < 2 {
        return;
    }

    let base_v = pt.positions.len() as u32;
    for i in 0..n_path {
        let center = path_sp.polyline[i];
        let t = path_sp.tangents[i];
        let n = path_sp.normals[i];
        let b = t.cross(n).normalize_or_zero();
        let r = path_sp.radii[i] * scale_mul;
        for &pp in prof_sp.polyline.iter().take(n_prof) {
            pt.positions
                .push(center + (n * pp.x + b * pp.y + t * pp.z) * r);
        }
    }

    let seg_j = if prof_closed { n_prof } else { n_prof - 1 };
    let segments = n_path - usize::from(!path_sp.cyclic);
    for i in 0..segments {
        let next = (i + 1) % n_path;
        let v0 = (i as f32) / (segments as f32);
        let v1 = ((i + 1) as f32) / (segments as f32);
        for j in 0..seg_j {
            let jn = (j + 1) % n_prof;
            let a = base_v + (i * n_prof + j) as u32;
            let b = base_v + (i * n_prof + jn) as u32;
            let c = base_v + (next * n_prof + jn) as u32;
            let d = base_v + (next * n_prof + j) as u32;
            pt.face_corners.extend_from_slice(&[a, b, c, d]);
            pt.face_offsets.push(pt.face_corners.len() as u32);
            let u0 = (j as f32) / (seg_j as f32);
            let u1 = ((j + 1) as f32) / (seg_j as f32);
            pt.corner_uvs
                .extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        }
    }

    if fill_caps && prof_closed && !path_sp.cyclic && n_prof >= 3 {
        // Start cap (-tangent) and end cap (+tangent)
        for j in (0..n_prof).rev() {
            pt.face_corners.push(base_v + j as u32);
            pt.corner_uvs.push([0.5, 0.5]);
        }
        pt.face_offsets.push(pt.face_corners.len() as u32);

        let top_ring = base_v + ((n_path - 1) * n_prof) as u32;
        for j in 0..n_prof {
            pt.face_corners.push(top_ring + j as u32);
            pt.corner_uvs.push([0.5, 0.5]);
        }
        pt.face_offsets.push(pt.face_corners.len() as u32);
    }
}

/// Converts curve splines into a point cloud storing anonymous `\0ctp_*` tangent/normal/rotation
/// attributes and per-point radii (`GeometryNodeCurveToPoints`).
pub fn curve_to_points(
    curve: &EvaluatedCurve,
    resample_count: Option<u32>,
    resample_length: Option<f32>,
) -> GeoData {
    let geo = GeoData::from_curves(std::sync::Arc::new(curve.clone()));
    if let Some(c) = resample_count {
        let f = |_: &GeoData, _: usize| c as i32;
        curve_to_points_with_fields(&geo, Some(&f), None)
    } else if let Some(l) = resample_length {
        let f = |_: &GeoData, _: usize| l;
        curve_to_points_with_fields(&geo, None, Some(&f))
    } else {
        curve_to_points_with_fields(&geo, None, None)
    }
}

/// Converts mesh vertices or face centroids into a point cloud (`GeometryNodeMeshToPoints`).
pub fn mesh_to_points(geo: &GeoData, domain: AttrDomainIr, radius: f32) -> GeoData {
    geo.mesh_to_points_with_fields(domain, |g, i| {
        Some((g.points.domain_position(domain, i), radius))
    })
}

impl GeoData {
    /// Selects mesh elements and computes point position and radius in the source field context.
    #[must_use]
    pub fn mesh_to_points_with_fields(
        &self,
        domain: AttrDomainIr,
        field: impl Fn(&Self, usize) -> Option<(Vec3, f32)>,
    ) -> Self {
        if self.instances.is_empty() {
            return self.mesh_points_direct(domain, &field);
        }
        self.clone()
            .map_inline_geometry(|g| g.mesh_points_direct(domain, &field))
    }

    fn mesh_points_direct(
        &self,
        domain: AttrDomainIr,
        field: &impl Fn(&Self, usize) -> Option<(Vec3, f32)>,
    ) -> Self {
        let Some(pt) = self.mesh_points() else {
            return Self::default();
        };
        let count = pt.domain_len(domain);
        let mut indices = Vec::with_capacity(count);
        let mut points = PointTable {
            is_point_cloud: true,
            positions: Vec::with_capacity(count),
            normals: Vec::with_capacity(count),
            radii: Vec::with_capacity(count),
            ..PointTable::default()
        };
        for i in 0..count {
            let Some((position, radius)) = field(self, i) else {
                continue;
            };
            indices.push(i);
            points.positions.push(position);
            points.radii.push(radius.max(0.0));
            let normal = if domain == AttrDomainIr::Face && i < pt.face_count() {
                let (s, e) = (pt.face_offsets[i] as usize, pt.face_offsets[i + 1] as usize);
                polygon_normal(&pt.positions, &pt.face_corners[s..e])
            } else {
                pt.normals.get(i).copied().unwrap_or(Vec3::Z)
            };
            points.normals.push(normal);
        }
        let mut caches = AdaptCaches::default();
        for ((source, name), col) in &pt.attributes {
            if name == "radius" {
                continue;
            }
            let Some(values) =
                adapt_mesh_attr_to_points(pt, *source, domain, col, &indices, &mut caches)
            else {
                continue;
            };
            points
                .attributes
                .insert((AttrDomainIr::Point, name.clone()), values);
        }
        Self {
            points,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct AdaptCaches {
    faces: Option<Vec<Vec<usize>>>,
    edges: Option<Vec<Vec<usize>>>,
    corners: Option<Vec<Vec<usize>>>,
    endpoints: Option<Vec<Vec<usize>>>,
}

fn adapt_mesh_attr_to_points(
    pt: &PointTable,
    source: AttrDomainIr,
    domain: AttrDomainIr,
    col: &AttrColumn,
    indices: &[usize],
    caches: &mut AdaptCaches,
) -> Option<AttrColumn> {
    if source == domain {
        return Some(col.gather(indices));
    }
    if source == AttrDomainIr::Point && domain == AttrDomainIr::Corner {
        return Some(
            col.gather(
                &indices
                    .iter()
                    .map(|&i| pt.face_corners[i] as usize)
                    .collect::<Vec<_>>(),
            ),
        );
    }
    if source == AttrDomainIr::Point && domain == AttrDomainIr::Edge {
        let pairs = caches.endpoints.get_or_insert_with(|| {
            pt.edges
                .iter()
                .map(|&[a, b]| vec![a as usize, b as usize])
                .collect::<Vec<_>>()
        });
        return Some(col.adapted_column(domain, pairs, indices));
    }
    if source == AttrDomainIr::Edge && domain == AttrDomainIr::Point {
        let adjacent = caches.edges.get_or_insert_with(|| {
            let mut edges = vec![Vec::new(); pt.len()];
            for (i, &[a, b]) in pt.edges.iter().enumerate() {
                edges[a as usize].push(i);
                edges[b as usize].push(i);
            }
            edges
        });
        return Some(col.adapted_column(domain, adjacent, indices));
    }
    if matches!(
        (source, domain),
        (AttrDomainIr::Point, AttrDomainIr::Face) | (AttrDomainIr::Face, AttrDomainIr::Point)
    ) {
        let adjacent = caches
            .faces
            .get_or_insert_with(|| point_face_neighbors(pt, domain));
        return Some(col.adapted_column(domain, adjacent, indices));
    }
    if source == AttrDomainIr::Corner && matches!(domain, AttrDomainIr::Point | AttrDomainIr::Face)
    {
        let adjacent = caches
            .corners
            .get_or_insert_with(|| corner_to_domain_neighbors(pt, domain));
        return Some(col.adapted_column(domain, adjacent, indices));
    }
    None
}

fn corner_to_domain_neighbors(pt: &PointTable, target: AttrDomainIr) -> Vec<Vec<usize>> {
    let mut neighbors = vec![Vec::new(); pt.domain_len(target)];
    if target == AttrDomainIr::Point {
        for (c, &v) in pt.face_corners.iter().enumerate() {
            if let Some(slot) = neighbors.get_mut(v as usize) {
                slot.push(c);
            }
        }
    } else if target == AttrDomainIr::Face {
        for (face, range) in pt.face_offsets.windows(2).enumerate() {
            neighbors[face].extend(range[0] as usize..range[1] as usize);
        }
    }
    neighbors
}

// Compute the point/face incidence once, even when many named attributes cross domains.
fn point_face_neighbors(pt: &PointTable, target: AttrDomainIr) -> Vec<Vec<usize>> {
    let mut neighbors = vec![Vec::new(); pt.domain_len(target)];
    for (face, range) in pt.face_offsets.windows(2).enumerate() {
        for &vertex in &pt.face_corners[range[0] as usize..range[1] as usize] {
            if target == AttrDomainIr::Face {
                neighbors[face].push(vertex as usize);
            } else {
                neighbors[vertex as usize].push(face);
            }
        }
    }
    neighbors
}

/// Deterministically scatters points across selected polygon faces (`GeometryNodeDistributePointsOnFaces`),
/// supporting both `RANDOM` and `POISSON` minimum-distance modes and populating `normal` and `rotation`
/// point attributes.
pub fn distribute_points_on_faces<FSel>(
    geo: &GeoData,
    select_face: FSel,
    density: f32,
    distance_min: f32,
    seed: i32,
    poisson_disk: bool,
) -> GeoData
where
    FSel: Fn(usize) -> bool,
{
    let pt = &geo.points;
    let fc = pt.face_count();
    if fc == 0 || density <= 0.0 {
        return GeoData::default();
    }

    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut rotations = Vec::new();
    let min_d2 = if poisson_disk && distance_min > 0.0 {
        distance_min * distance_min
    } else {
        0.0
    };

    let mut sample_id = 0i32;
    for f in 0..fc {
        if !select_face(f) {
            continue;
        }
        let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
        let corners = &pt.face_corners[s..e];
        if corners.len() < 3 {
            continue;
        }
        let fnrm = polygon_normal(&pt.positions, corners);
        let rot_eul = crate::quat_to_euler_xyz(crate::align_rotation_to_vector_z_auto(fnrm));
        let p0 = pt.positions[corners[0] as usize];

        for k in 1..(corners.len() - 1) {
            let p1 = pt.positions[corners[k] as usize];
            let p2 = pt.positions[corners[k + 1] as usize];
            let area = 0.5 * (p1 - p0).cross(p2 - p0).length();
            let expected = area * density;
            let base_cnt = expected.floor() as usize;
            let frac = expected - (base_cnt as f32);
            let extra = usize::from(random_value_float(0.0, 1.0, sample_id, seed) < frac);
            sample_id = sample_id.wrapping_add(1);

            for _ in 0..(base_cnt + extra) {
                let mut u = random_value_float(0.0, 1.0, sample_id, seed.wrapping_add(101));
                let mut v = random_value_float(0.0, 1.0, sample_id, seed.wrapping_add(313));
                sample_id = sample_id.wrapping_add(1);
                if u + v > 1.0 {
                    u = 1.0 - u;
                    v = 1.0 - v;
                }
                let cand = p0 + (p1 - p0) * u + (p2 - p0) * v;
                if min_d2 > 0.0
                    && positions
                        .iter()
                        .any(|&q: &Vec3| q.distance_squared(cand) < min_d2)
                {
                    continue;
                }
                positions.push(cand);
                normals.push(fnrm);
                rotations.push(rot_eul);
            }
        }
    }

    GeoData {
        points: PointTable {
            is_point_cloud: true,
            positions,
            normals: normals.clone(),
            ..PointTable::default()
        },
        ..GeoData::default()
    }
    .store_attribute("normal", AttrColumn::Vec3(normals))
    .store_attribute("rotation", AttrColumn::Vec3(rotations))
}
