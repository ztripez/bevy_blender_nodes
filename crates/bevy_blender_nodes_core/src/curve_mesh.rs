//! Curve-to-mesh profile sweeping (`GeometryNodeCurveToMesh`), curve/mesh point conversion,
//! and deterministic surface point scatter (`GeometryNodeDistributePointsOnFaces`).

use crate::{
    EvaluatedCurve, align_rotation_to_vector_z_auto,
    blender_hash::random_value_float,
    curves::EvaluatedSpline,
    domain::{AttrColumn, GeoData, PointTable},
    primitives::{polygon_normal, recompute_vertex_normals},
    quat_to_euler_xyz,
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
            sweep_single_spline_pair(&mut pt, path_sp, prof_sp, scale_mul, fill_caps);
        }
    }

    if pt.face_offsets.len() <= 1 {
        pt.face_offsets.clear();
    }
    let fc = pt.face_count();
    pt.face_materials.resize(fc, 0);
    pt.face_smooth.resize(fc, true);
    recompute_vertex_normals(&mut pt);
    GeoData {
        points: pt,
        curves: None,
        instances: Vec::new(),
    }
}

fn curve_to_wire_mesh(path: &EvaluatedCurve) -> GeoData {
    let mut pt = PointTable::default();
    for sp in &path.splines {
        let base = pt.positions.len() as u32;
        for (i, &p) in sp.polyline.iter().enumerate() {
            pt.positions.push(p);
            pt.normals
                .push(sp.normals.get(i).copied().unwrap_or(Vec3::Z));
            if i + 1 < sp.polyline.len() {
                pt.edges.push([base + i as u32, base + i as u32 + 1]);
            }
        }
    }
    GeoData {
        points: pt,
        curves: None,
        instances: Vec::new(),
    }
}

fn sweep_single_spline_pair(
    pt: &mut PointTable,
    path_sp: &EvaluatedSpline,
    prof_sp: &EvaluatedSpline,
    scale_mul: f32,
    fill_caps: bool,
) {
    let n_path = path_sp.polyline.len();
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
    for i in 0..(n_path - 1) {
        let v0 = (i as f32) / ((n_path - 1) as f32);
        let v1 = ((i + 1) as f32) / ((n_path - 1) as f32);
        for j in 0..seg_j {
            let jn = (j + 1) % n_prof;
            let a = base_v + (i * n_prof + j) as u32;
            let b = base_v + (i * n_prof + jn) as u32;
            let c = base_v + ((i + 1) * n_prof + jn) as u32;
            let d = base_v + ((i + 1) * n_prof + j) as u32;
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

/// Converts curve splines into a point cloud storing `tangent`, `normal`, `rotation`, and `radius`
/// point attributes (`GeometryNodeCurveToPoints`).
pub fn curve_to_points(
    curve: &EvaluatedCurve,
    resample_count: Option<u32>,
    resample_length: Option<f32>,
) -> GeoData {
    let working = if let Some(c) = resample_count {
        curve.resample_count(c)
    } else if let Some(l) = resample_length {
        curve.resample_length(l)
    } else {
        curve.clone()
    };

    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut tangents = Vec::new();
    let mut rotations = Vec::new();
    let mut radii = Vec::new();

    for sp in &working.splines {
        for i in 0..sp.polyline.len() {
            let t = sp.tangents[i];
            positions.push(sp.polyline[i]);
            normals.push(sp.normals[i]);
            tangents.push(t);
            rotations.push(quat_to_euler_xyz(align_rotation_to_vector_z_auto(t)));
            radii.push(sp.radii[i]);
        }
    }

    GeoData {
        points: PointTable {
            positions,
            normals: normals.clone(),
            radii: radii.clone(),
            ..PointTable::default()
        },
        curves: None,
        instances: Vec::new(),
    }
    .store_attribute("tangent", AttrColumn::Vec3(tangents))
    .store_attribute("normal", AttrColumn::Vec3(normals))
    .store_attribute("rotation", AttrColumn::Vec3(rotations))
    .store_attribute("radius", AttrColumn::Float(radii))
}

/// Converts mesh vertices or face centroids into a point cloud (`GeometryNodeMeshToPoints`).
pub fn mesh_to_points(geo: &GeoData, domain: AttrDomainIr, radius: f32) -> GeoData {
    let pt = &geo.points;
    let count = pt.domain_len(domain);
    let mut positions = Vec::with_capacity(count);
    let mut normals = Vec::with_capacity(count);
    for i in 0..count {
        positions.push(pt.domain_position(domain, i));
        let n = if domain == AttrDomainIr::Face && i < pt.face_count() {
            let (s, e) = (pt.face_offsets[i] as usize, pt.face_offsets[i + 1] as usize);
            polygon_normal(&pt.positions, &pt.face_corners[s..e])
        } else {
            pt.normals.get(i).copied().unwrap_or(Vec3::Z)
        };
        normals.push(n);
    }
    GeoData {
        points: PointTable {
            positions,
            normals,
            radii: vec![radius.max(0.0); count],
            ..PointTable::default()
        },
        curves: None,
        instances: Vec::new(),
    }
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
        let rot_eul = quat_to_euler_xyz(align_rotation_to_vector_z_auto(fnrm));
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
            positions,
            normals: normals.clone(),
            ..PointTable::default()
        },
        curves: None,
        instances: Vec::new(),
    }
    .store_attribute("normal", AttrColumn::Vec3(normals))
    .store_attribute("rotation", AttrColumn::Vec3(rotations))
}
