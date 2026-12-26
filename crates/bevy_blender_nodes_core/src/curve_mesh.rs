//! Curve-to-mesh profile sweeping (`GeometryNodeCurveToMesh`) and curve/mesh point conversion
//! (Distribute Points on Faces lives in [`crate::distribute`]).

use crate::domain::FieldCtx;
use crate::{
    EvaluatedCurve,
    curves::{
        EvaluatedSpline,
        ops::{
            CurveType, HandleType, curve_to_points_with_fields, interpolate_point_f32_to_evaluated,
        },
    },
    domain::{AttrColumn, GeoData, GeometryComponent, PointTable},
    primitives::{polygon_normal, recompute_vertex_normals},
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use std::{collections::BTreeSet, sync::Arc};

/// Sweeps `profile` along `path` using Parallel Transport frames (`GeometryNodeCurveToMesh`).
///
/// `scales` holds the size of the profile at every control point of `path`, all splines in one
/// list; an empty slice keeps the profile's own size. As in Blender, the curve radius has no
/// effect. Connect it to the scale to use it.
///
/// The mesh has the material slots of `path`.
///
/// When `profile` is `None`, returns a 1D edge-chain mesh tracing `path`.
pub fn curve_to_mesh(
    path: &EvaluatedCurve,
    profile: Option<&EvaluatedCurve>,
    scales: &[f32],
    fill_caps: bool,
) -> GeoData {
    let Some(prof_curve) = profile else {
        return curve_to_wire_mesh(path);
    };
    let mut pt = PointTable {
        face_offsets: vec![0],
        material_slots: path.material_slots.clone(),
        ..PointTable::default()
    };
    let mut marks = SweepMarks::default();

    let mut first_point = 0;
    for path_sp in &path.splines {
        let points = first_point..first_point + path_sp.control_point_count;
        first_point = points.end;
        if path_sp.polyline.len() < 2 {
            continue;
        }
        let scales = scales
            .get(points)
            .map(|scales| interpolate_point_f32_to_evaluated(path_sp, scales));
        for prof_sp in &prof_curve.splines {
            if prof_sp.polyline.len() < 2 {
                continue;
            }
            let start = pt.len();
            sweep_single_spline_pair(
                &mut pt,
                &mut marks,
                path_sp,
                prof_sp,
                scales.as_deref(),
                fill_caps,
            );
            path_sp.append_attributes(&mut pt, start);
        }
    }

    if pt.face_offsets.len() <= 1 {
        pt.face_offsets.clear();
    }
    let fc = pt.face_count();
    pt.face_materials.resize(fc, 0);
    pt.face_smooth.resize(fc, true);
    for &f in &marks.cap_faces {
        pt.face_smooth[f] = false;
    }
    crate::primitives::complete_edges(&mut pt);
    // Blender writes `sharp_edge` with filled caps or a profile with a vector handle.
    let vector_profile = prof_curve.splines.iter().any(|sp| {
        sp.bezier_handle_types
            .as_ref()
            .is_some_and(|types| types.iter().flatten().any(|&h| h == HandleType::Vector))
    });
    if fill_caps || vector_profile {
        let sharp = pt
            .edges
            .iter()
            .map(|&[a, b]| marks.sharp_edges.contains(&(a.min(b), a.max(b))))
            .collect();
        pt.attributes.insert(
            (AttrDomainIr::Edge, "sharp_edge".to_owned()),
            AttrColumn::Bool(sharp),
        );
    }
    recompute_vertex_normals(&mut pt);
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

fn curve_to_wire_mesh(path: &EvaluatedCurve) -> GeoData {
    let mut pt = PointTable {
        material_slots: path.material_slots.clone(),
        ..PointTable::default()
    };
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

/// Faces and edges Blender's `curve_to_mesh_sweep` marks sharp.
#[derive(Default)]
struct SweepMarks {
    /// Cap faces (`sharp_face`).
    cap_faces: Vec<usize>,
    /// Vertex pairs of sharp edges (`sharp_edge`), smaller index first.
    sharp_edges: BTreeSet<(u32, u32)>,
}

impl SweepMarks {
    fn edge(&mut self, a: u32, b: u32) {
        self.sharp_edges.insert((a.min(b), a.max(b)));
    }
}

fn sweep_single_spline_pair(
    pt: &mut PointTable,
    marks: &mut SweepMarks,
    path_sp: &EvaluatedSpline,
    prof_sp: &EvaluatedSpline,
    scales: Option<&[f32]>,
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
        let scale = scales.map_or(1.0, |scales| scales[i]);
        // Blender's `build_point_matrix` and `math::scale`, applied by `transform_point`:
        // the axes are scaled first and summed column by column before the location.
        let x_axis = n * scale;
        let y_axis = crate::curves::normalize_div(t.cross(n)) * scale;
        let z_axis = t * scale;
        for &pp in prof_sp.polyline.iter().take(n_prof) {
            pt.positions
                .push(x_axis * pp.x + y_axis * pp.y + z_axis * pp.z + center);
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

    mark_sharp_sweep_edges(
        marks,
        base_v,
        path_sp,
        prof_sp,
        n_prof,
        prof_closed,
        fill_caps,
    );

    if fill_caps && prof_closed && !path_sp.cyclic && n_prof >= 3 {
        marks
            .cap_faces
            .extend([pt.face_count(), pt.face_count() + 1]);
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

/// Blender's sharp edges for one path and profile pair: with filled caps the first and last
/// profile rings of an open path around a cyclic profile (`curve_to_mesh_sweep`), and when the
/// profile has a vector handle the path-direction edges at each Bézier profile point with a
/// vector or free handle (`mark_bezier_vector_edges_sharp`).
fn mark_sharp_sweep_edges(
    marks: &mut SweepMarks,
    base_v: u32,
    path_sp: &EvaluatedSpline,
    prof_sp: &EvaluatedSpline,
    n_prof: usize,
    prof_closed: bool,
    fill_caps: bool,
) {
    let n_path = path_sp.evaluated_point_count();
    let ring = |i: usize, j: usize| base_v + (i * n_prof + j % n_prof) as u32;
    if fill_caps && !path_sp.cyclic && prof_closed {
        for i in [0, n_path - 1] {
            for j in 0..n_prof {
                marks.edge(ring(i, j), ring(i, j + 1));
            }
        }
    }
    let Some(types) = &prof_sp.bezier_handle_types else {
        return;
    };
    if prof_sp.curve_type != CurveType::Bezier
        || !types.iter().flatten().any(|&h| h == HandleType::Vector)
    {
        return;
    }
    let segments = n_path - usize::from(!path_sp.cyclic);
    for (k, pair) in types.iter().enumerate() {
        if !pair
            .iter()
            .any(|&h| matches!(h, HandleType::Vector | HandleType::Free))
        {
            continue;
        }
        let j = if k == 0 {
            0
        } else {
            prof_sp.eval_offsets.get(k).copied().unwrap_or(0)
        };
        for i in 0..segments {
            marks.edge(ring(i, j), ring((i + 1) % n_path, j));
        }
    }
}

/// Converts curve splines into a point cloud storing anonymous `\0ctp_*` tangent/normal/rotation
/// attributes and per-point radii (`GeometryNodeCurveToPoints`).
pub fn curve_to_points(
    curve: &EvaluatedCurve,
    resample_count: Option<u32>,
    resample_length: Option<f32>,
) -> GeoData {
    let geo = GeoData::from_curves(Arc::new(curve.clone()));
    if let Some(c) = resample_count {
        let f = |_: &FieldCtx<'_>, _: usize| c as i32;
        curve_to_points_with_fields(&geo, Some(&f), None)
    } else if let Some(l) = resample_length {
        let f = |_: &FieldCtx<'_>, _: usize| l;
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
    /// Curve to Mesh on every real geometry, also inside instances. `scale` gives the size of
    /// the profile at a control point of the curves. The new mesh replaces one beside the
    /// curves, a mesh without curves stays, and other components are dropped.
    #[must_use]
    pub fn sweep_curves(
        &self,
        profile: Option<&EvaluatedCurve>,
        fill_caps: bool,
        scale: impl Fn(&FieldCtx<'_>, usize) -> f32,
    ) -> Self {
        self.map_real_geometry(|real| {
            let Some(curves) = &real.curves else {
                return real.component(GeometryComponent::Mesh);
            };
            let points = curves.splines.iter().map(|sp| sp.control_point_count).sum();
            // Point fields of mixed geometry would read the mesh.
            let curves_only = Self::from_curves(Arc::clone(curves));
            let fields = curves_only.fields();
            let scales: Vec<f32> = match profile {
                Some(_) => (0..points).map(|i| scale(&fields, i)).collect(),
                None => Vec::new(),
            };
            curve_to_mesh(curves, profile, &scales, fill_caps)
        })
    }

    /// Selects mesh elements and computes point position and radius in the source field context.
    #[must_use]
    pub fn mesh_to_points_with_fields(
        &self,
        domain: AttrDomainIr,
        field: impl Fn(&FieldCtx<'_>, usize) -> Option<(Vec3, f32)>,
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
        field: &impl Fn(&FieldCtx<'_>, usize) -> Option<(Vec3, f32)>,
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
        let fields = self.fields();
        for i in 0..count {
            let Some((position, radius)) = field(&fields, i) else {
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
        let mut face_neighbors = None;
        let mut edge_neighbors = None;
        let mut endpoints = None;
        let mut vertex_corners = None;
        for ((source, name), col) in &pt.attributes {
            // Blender skips the mesh's builtin attributes, its radius and its edge and face
            // selection (`node_geo_mesh_to_points.cc`).
            if name == "radius"
                || name == ".select_edge"
                || name == ".select_poly"
                || crate::domain::point_adaptation::is_mesh_builtin(name)
            {
                continue;
            }
            let values = if *source == domain {
                col.gather(&indices)
            } else if *source == AttrDomainIr::Point && domain == AttrDomainIr::Corner {
                col.gather(
                    &indices
                        .iter()
                        .map(|&i| pt.face_corners[i] as usize)
                        .collect::<Vec<_>>(),
                )
            } else if *source == AttrDomainIr::Point && domain == AttrDomainIr::Edge {
                let pairs = endpoints.get_or_insert_with(|| {
                    pt.edges
                        .iter()
                        .map(|&[a, b]| vec![a as usize, b as usize])
                        .collect::<Vec<_>>()
                });
                col.adapted_column(domain, pairs, &indices)
            } else if *source == AttrDomainIr::Edge && domain == AttrDomainIr::Point {
                let adjacent = edge_neighbors.get_or_insert_with(|| {
                    let mut edges = vec![Vec::new(); pt.len()];
                    for (i, &[a, b]) in pt.edges.iter().enumerate() {
                        edges[a as usize].push(i);
                        edges[b as usize].push(i);
                    }
                    edges
                });
                col.adapted_column(domain, adjacent, &indices)
            } else if *source == AttrDomainIr::Corner && domain == AttrDomainIr::Point {
                let corners = vertex_corners.get_or_insert_with(|| {
                    let mut corners = vec![Vec::new(); pt.len()];
                    for (corner, &vertex) in pt.face_corners.iter().enumerate() {
                        corners[vertex as usize].push(corner);
                    }
                    corners
                });
                col.adapted_column(domain, corners, &indices)
            } else if matches!(
                (*source, domain),
                (AttrDomainIr::Point, AttrDomainIr::Face)
                    | (AttrDomainIr::Face, AttrDomainIr::Point)
            ) {
                let adjacent =
                    face_neighbors.get_or_insert_with(|| point_face_neighbors(pt, domain));
                col.adapted_column(domain, adjacent, &indices)
            } else {
                continue;
            };
            // A point cloud's selection is `.selection`.
            let name = if name == ".select_vert" {
                ".selection"
            } else {
                name
            };
            points
                .attributes
                .insert((AttrDomainIr::Point, name.to_owned()), values);
        }
        Self {
            points,
            ..Self::default()
        }
    }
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

#[cfg(test)]
mod sweep_tests {
    use super::{EvaluatedCurve, EvaluatedSpline, Vec3, curve_to_mesh};

    // Blender 5.2 output of Mesh to Curve -> Trim Curve (factor 0.2866666913032532..0.71) ->
    // Curve to Mesh with a 12-point Curve Circle, for the edge (0.1, 0.2, 0.3)-(1.7, -2.3, 0.9).
    const A: [[f32; 3]; 24] = [
        [-0.283_604_68, -1.055_720_3, 0.472],
        [-0.117_358_33, -1.066_943_6, -0.018_087_119],
        [0.230_028_39, -0.930_720_57, -0.376_855_85],
        [0.665_473_46, -0.683_552_15, -0.508_174_24],
        [1.072_299_7, -0.391_666_9, -0.376_855_8],
        [1.341_498_5, -0.133_275_27, -0.018_087_178],
        [1.400_938, 0.022_387_028, 0.472_000_1],
        [1.234_691_6, 0.033_610_225, 0.962_087_3],
        [0.887_304_96, -0.102_612_79, 1.320_855_9],
        [0.451_859_98, -0.349_781_16, 1.452_174_2],
        [0.045_033_753, -0.641_666_35, 1.320_855_9],
        [-0.224_165_14, -0.900_058_2, 0.962_086_9],
        [0.393_728_55, -2.114_053_5, 0.725_999_95],
        [0.559_974_9, -2.125_276_8, 0.235_912_83],
        [0.907_361_6, -1.989_053_7, -0.122_855_9],
        [1.342_806_7, -1.741_885_3, -0.254_174_3],
        [1.749_633_1, -1.45, -0.122_855_84],
        [2.018_831_7, -1.191_608_4, 0.235_912_77],
        [2.078_271_4, -1.035_946_1, 0.726],
        [1.912_024_9, -1.024_722_9, 1.216_087_2],
        [1.564_638_1, -1.160_945_9, 1.574_855_8],
        [1.129_193_2, -1.408_114_3, 1.706_174_1],
        [0.722_367, -1.699_999_5, 1.574_855_8],
        [0.453_168_1, -1.958_391_4, 1.216_086_9],
    ];

    // Blender 5.2 output for the cyclic loop below with Set Curve Tilt 0.25 and a 4-point
    // Curve Circle profile (minimum twist with the cyclic closure correction).
    const B1: [[f32; 3]; 24] = [
        [1.968_912_4, 0.0, 0.052_596_048],
        [0.752_596, 0.0, -0.668_912_4],
        [0.031_087_577, 0.0, 0.547_404_05],
        [1.247_404, 0.0, 1.268_912_4],
        [0.984_450_3, 1.705_105_3, -0.547_407_1],
        [0.376_302_84, 0.651_735_5, -1.268_911_6],
        [0.015_549_719, 0.026_894_689, -0.052_592_86],
        [0.623_697_16, 1.080_264_4, 0.668_911_64],
        [-0.984_447_1, 1.705_105_3, 0.052_586_704],
        [-0.376_290_38, 0.651_735_5, -0.668_91],
        [-0.015_552_878, 0.026_894_689, 0.547_413_4],
        [-0.623_709_6, 1.080_264_6, 1.268_91],
        [-1.968_909_3, -2.980_232_2e-08, -0.547_416_45],
        [-0.752_583_5, 1.302_700_9e-15, -1.268_909_2],
        [-0.031_090_736, 2.980_232_2e-08, -0.052_583_47],
        [-1.247_416_5, -3.553_891_4e-16, 0.668_909_25],
        [-0.984_447_06, -1.705_105_3, 0.052_586_704],
        [-0.376_290_38, -0.651_735_5, -0.668_91],
        [-0.015_552_938, -0.026_894_689, 0.547_413_4],
        [-0.623_709_6, -1.080_264_6, 1.268_91],
        [0.984_450_34, -1.705_105_3, -0.547_407_1],
        [0.376_302_84, -0.651_735_5, -1.268_911_6],
        [0.015_549_689_5, -0.026_894_748, -0.052_592_86],
        [0.623_697_16, -1.080_264_6, 0.668_911_64],
    ];

    fn swept(path: &EvaluatedCurve, profile_resolution: u32) -> Vec<[f32; 3]> {
        let profile = EvaluatedCurve::circle(profile_resolution, 1.0);
        let mesh = curve_to_mesh(path, Some(&profile), &[], false);
        // Adding zero folds -0.0 into 0.0 so the bitwise comparison ignores the sign of zero.
        mesh.points
            .positions
            .iter()
            .map(|p| (*p + Vec3::ZERO).to_array())
            .collect()
    }

    fn assert_bitwise(actual: &[[f32; 3]], expected: &[[f32; 3]]) {
        assert_eq!(actual.len(), expected.len());
        for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
            let same = a
                .iter()
                .zip(e)
                .all(|(x, y)| x.to_bits() == (y + 0.0).to_bits());
            assert!(same, "point {i}: {a:?} != Blender {e:?}");
        }
    }

    #[test]
    fn trimmed_sweep_matches_blender_bitwise() {
        let edge = vec![Vec3::new(0.1, 0.2, 0.3), Vec3::new(1.7, -2.3, 0.9)];
        let path = EvaluatedCurve::from(vec![EvaluatedSpline::from_polyline(
            edge,
            vec![1.0; 2],
            vec![0.0; 2],
            false,
        )])
        .trim_factor(0.286_666_7, 0.71);
        assert_bitwise(&swept(&path, 12), &A);
    }

    #[test]
    fn cyclic_tilted_sweep_matches_blender_bitwise() {
        let z = [0.3, -0.3, 0.3, -0.3, 0.3, -0.3];
        let xy = [
            (1.0, 0.0),
            (0.5, 0.866),
            (-0.5, 0.866),
            (-1.0, 0.0),
            (-0.5, -0.866),
            (0.5, -0.866),
        ];
        let loop_points = xy
            .iter()
            .zip(z)
            .map(|(&(x, y), z)| Vec3::new(x, y, z))
            .collect();
        let path = EvaluatedCurve::from(vec![EvaluatedSpline::from_polyline(
            loop_points,
            vec![1.0; 6],
            vec![0.25; 6],
            true,
        )]);
        assert_bitwise(&swept(&path, 4), &B1);
    }
}

#[cfg(test)]
mod sharp_tests {
    use super::{AttrDomainIr, EvaluatedCurve, EvaluatedSpline, Vec3, curve_to_mesh};
    use crate::domain::AttributeMap;
    use crate::domain::{AttrColumn, PointTable};
    use bevy_blender_nodes_ir::{BezierPointIr, BezierSplineIr};

    /// The edges `mesh` stores as `sharp_edge`, as sorted vertex pairs.
    fn sharp_edges(mesh: &PointTable) -> Vec<[u32; 2]> {
        let Some(AttrColumn::Bool(sharp)) =
            mesh.attributes.column(AttrDomainIr::Edge, "sharp_edge")
        else {
            panic!("no sharp_edge attribute");
        };
        let mut out: Vec<[u32; 2]> = mesh
            .edges
            .iter()
            .zip(sharp)
            .filter(|(_, s)| **s)
            .map(|(&[a, b], _)| [a.min(b), a.max(b)])
            .collect();
        out.sort_unstable();
        out
    }

    /// Blender 5.2 `curve_to_mesh_sweep` with Fill Caps: the profile rings at both ends of an
    /// open path are sharp edges and both caps are flat (`sharp_face`).
    #[test]
    fn filled_caps_are_flat_with_sharp_rims() {
        let path = EvaluatedCurve::line(Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0));
        let profile = EvaluatedCurve::circle(4, 1.0);
        let mesh = curve_to_mesh(&path, Some(&profile), &[], true).points;
        assert_eq!(
            sharp_edges(&mesh),
            [
                [0, 1],
                [0, 3],
                [1, 2],
                [2, 3],
                [4, 5],
                [4, 7],
                [5, 6],
                [6, 7]
            ]
        );
        assert_eq!(mesh.face_smooth, [true, true, true, true, false, false]);
    }

    /// Blender 5.2 `mark_bezier_vector_edges_sharp`: when the profile has a vector handle, the
    /// path-direction edges at each Bézier profile point with a vector or free handle are sharp.
    #[test]
    fn vector_profile_points_make_sharp_path_edges() {
        let point = |x: f32, left: &str| BezierPointIr {
            co: [x, 0.0, 0.0],
            handle_left: [x - 0.3, 0.2, 0.0],
            handle_right: [x + 0.3, 0.2, 0.0],
            handle_left_type: Some(left.to_owned()),
            handle_right_type: Some("ALIGN".to_owned()),
            radius: 1.0,
            tilt: 0.0,
        };
        let profile =
            EvaluatedCurve::from(vec![EvaluatedSpline::from_bezier_ir(&BezierSplineIr {
                spline_type: Some("BEZIER".to_owned()),
                resolution_u: 2,
                cyclic: false,
                points: vec![
                    point(0.0, "ALIGN"),
                    point(1.0, "VECTOR"),
                    point(2.0, "ALIGN"),
                ],
                ..BezierSplineIr::default()
            })]);
        let path = EvaluatedCurve::line(Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0));
        let mesh = curve_to_mesh(&path, Some(&profile), &[], false).points;
        assert_eq!(mesh.positions.len(), 10);
        assert_eq!(sharp_edges(&mesh), [[2, 7]]);
    }
}
