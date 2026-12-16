//! Cubic Bézier and polyline spline evaluation, Parallel Transport frames, curve primitives,
//! resampling, trimming, and uniform-arc-length `SampleCurve` (`< 3e-8 m` vs Blender 5.x).

use crate::domain::AttrColumn;
use bevy_blender_nodes_ir::{AttrDomainIr, BezierSplineIr, CurveObjectIr};
use bevy_math::{Quat, Vec3};
use std::collections::BTreeMap;
use std::f32::consts::TAU;

mod arc_star;

/// Full geometric frame sampled at an arc-length parameter along an [`EvaluatedSpline`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveSample {
    /// Sampled 3D position in authoring Z-up meters.
    pub position: Vec3,
    /// Unit forward tangent vector along the curve.
    pub tangent: Vec3,
    /// Unit minimum-twist normal vector (incorporating spline `tilt`).
    pub normal: Vec3,
    /// Interpolated curve radius multiplier.
    pub radius: f32,
    /// Interpolated curve tilt angle in radians.
    pub tilt: f32,
}

/// Discretized spline polyline with precomputed cumulative arc lengths and Parallel Transport frames.
#[derive(Debug, Clone)]
pub struct EvaluatedSpline {
    /// Named fields with one value per spline or one per control point.
    pub attributes: BTreeMap<(AttrDomainIr, String), AttrColumn>,
    /// Points on Blender's curve domain, before tessellation or a closing sample.
    pub control_point_count: usize,
    /// Incoming and outgoing Bézier handles in authoring space, absent on poly splines.
    pub bezier_handles: Option<Vec<[Vec3; 2]>>,
    /// Sampled polyline vertices.
    pub polyline: Vec<Vec3>,
    /// Unit forward tangent at each vertex.
    pub tangents: Vec<Vec3>,
    /// Unit minimum-twist normal at each vertex.
    pub normals: Vec<Vec3>,
    /// Radius at each vertex.
    pub radii: Vec<f32>,
    /// Twist tilt angle (radians) at each vertex.
    pub tilts: Vec<f32>,
    /// Monotonically non-decreasing arc length at each vertex (`cumulative_lengths[0] == 0.0`).
    pub cumulative_lengths: Vec<f32>,
    /// Total polyline arc length in meters.
    pub total_length: f32,
    /// Whether the spline is closed (`cyclic`).
    pub cyclic: bool,
}

impl EvaluatedSpline {
    /// Builds an [`EvaluatedSpline`] from raw polyline points, radii, tilts, and `cyclic` flag.
    pub fn from_polyline(
        points: Vec<Vec3>,
        radii: Vec<f32>,
        tilts: Vec<f32>,
        cyclic: bool,
    ) -> Self {
        Self::from_samples(points, radii, tilts, cyclic, None)
    }

    fn from_samples(
        points: Vec<Vec3>,
        radii: Vec<f32>,
        tilts: Vec<f32>,
        cyclic: bool,
        endpoint_tangents: Option<[Vec3; 2]>,
    ) -> Self {
        if points.is_empty() {
            return Self {
                attributes: BTreeMap::new(),
                bezier_handles: None,
                control_point_count: 0,
                polyline: vec![Vec3::ZERO],
                tangents: vec![Vec3::Z],
                normals: vec![Vec3::X],
                radii: vec![1.0],
                tilts: vec![0.0],
                cumulative_lengths: vec![0.0],
                total_length: 0.0,
                cyclic: false,
            };
        }
        let control_point_count = points.len();
        let mut poly = points;
        let mut rad = if radii.len() == poly.len() {
            radii
        } else {
            vec![1.0; poly.len()]
        };
        let mut tlt = if tilts.len() == poly.len() {
            tilts
        } else {
            vec![0.0; poly.len()]
        };
        if cyclic && poly.len() >= 2 && poly.first() != poly.last() {
            poly.push(poly[0]);
            rad.push(rad[0]);
            tlt.push(tlt[0]);
        }

        let n = poly.len();
        let mut cum = Vec::with_capacity(n);
        cum.push(0.0_f32);
        for i in 1..n {
            cum.push(cum[i - 1] + poly[i].distance(poly[i - 1]));
        }
        let total_length = *cum.last().unwrap_or(&0.0);
        let (tangents, normals) =
            compute_parallel_transport_frames(&poly, &tlt, cyclic, endpoint_tangents);

        Self {
            attributes: BTreeMap::new(),
            bezier_handles: None,
            control_point_count,
            polyline: poly,
            tangents,
            normals,
            radii: rad,
            tilts: tlt,
            cumulative_lengths: cum,
            total_length,
            cyclic,
        }
    }

    pub(crate) fn with_resolution(mut self, resolution: u32) -> Self {
        self.attributes.insert(
            (AttrDomainIr::Curve, "resolution".into()),
            AttrColumn::Int(vec![resolution as i32]),
        );
        self
    }

    /// Evaluates a Blender [`BezierSplineIr`] into a uniform-subdivision [`EvaluatedSpline`].
    pub fn from_bezier_ir(ir: &BezierSplineIr) -> Self {
        let res = ir.resolution_u.max(1) as usize;
        if ir.points.is_empty() {
            return Self::from_polyline(Vec::new(), Vec::new(), Vec::new(), false);
        }
        let handles = || {
            Some(
                ir.points
                    .iter()
                    .map(|p| {
                        [
                            Vec3::from_array(p.handle_left),
                            Vec3::from_array(p.handle_right),
                        ]
                    })
                    .collect(),
            )
        };
        if ir.points.len() == 1 {
            let p = &ir.points[0];
            return Self {
                bezier_handles: handles(),
                ..Self::from_polyline(
                    vec![Vec3::from_array(p.co)],
                    vec![p.radius],
                    vec![p.tilt],
                    false,
                )
            }
            .with_resolution(ir.resolution_u);
        }

        let seg_count = if ir.cyclic {
            ir.points.len()
        } else {
            ir.points.len() - 1
        };
        let cap = seg_count * res + 1;
        let mut poly = Vec::with_capacity(cap);
        let mut radii = Vec::with_capacity(cap);
        let mut tilts = Vec::with_capacity(cap);

        for seg in 0..seg_count {
            let next = (seg + 1) % ir.points.len();
            let bp0 = &ir.points[seg];
            let bp1 = &ir.points[next];
            let p0 = Vec3::from_array(bp0.co);
            let p1 = Vec3::from_array(bp0.handle_right);
            let p2 = Vec3::from_array(bp1.handle_left);
            let p3 = Vec3::from_array(bp1.co);
            for s in 0..res {
                let t = (s as f32) / (res as f32);
                let u = 1.0 - t;
                let pt = (u * u * u) * p0
                    + (3.0 * u * u * t) * p1
                    + (3.0 * u * t * t) * p2
                    + (t * t * t) * p3;
                poly.push(pt);
                radii.push(bp0.radius + (bp1.radius - bp0.radius) * t);
                tilts.push(bp0.tilt + (bp1.tilt - bp0.tilt) * t);
            }
        }
        let end_pt = &ir.points[if ir.cyclic { 0 } else { ir.points.len() - 1 }];
        poly.push(Vec3::from_array(end_pt.co));
        radii.push(end_pt.radius);
        tilts.push(end_pt.tilt);

        // Blender uses the actual outer Bézier handles at the endpoints. Poly
        // splines are exported with coincident handles and use their edge direction.
        let first = &ir.points[0];
        let endpoint_tangents = (!ir.cyclic).then(|| {
            [
                Vec3::from_array(first.handle_right) - Vec3::from_array(first.co),
                Vec3::from_array(end_pt.co) - Vec3::from_array(end_pt.handle_left),
            ]
        });
        Self {
            bezier_handles: handles(),
            control_point_count: ir.points.len(),
            ..Self::from_samples(poly, radii, tilts, ir.cyclic, endpoint_tangents)
        }
        .with_resolution(ir.resolution_u)
    }

    /// Transform the evaluated path while retaining Bézier endpoint directions.
    pub(crate) fn transformed(&self, matrix: bevy_math::Mat4) -> Self {
        let points = self
            .polyline
            .iter()
            .map(|&p| matrix.transform_point3(p))
            .collect();
        let ends = (!self.cyclic && !self.tangents.is_empty()).then(|| {
            [
                matrix.transform_vector3(self.tangents[0]),
                matrix.transform_vector3(self.tangents[self.tangents.len() - 1]),
            ]
        });
        Self {
            attributes: self.attributes.clone(),
            control_point_count: self.control_point_count,
            bezier_handles: self.bezier_handles.as_ref().map(|pairs| {
                pairs
                    .iter()
                    .map(|pair| pair.map(|v| matrix.transform_point3(v)))
                    .collect()
            }),
            ..Self::from_samples(
                points,
                self.radii.clone(),
                self.tilts.clone(),
                self.cyclic,
                ends,
            )
        }
    }

    /// Recompute samples and frames after an edit that preserves the control points.
    pub(crate) fn with_samples(&self, points: Vec<Vec3>, radii: Vec<f32>, tilts: Vec<f32>) -> Self {
        Self {
            attributes: self.attributes.clone(),
            control_point_count: self.control_point_count,
            bezier_handles: self.bezier_handles.clone(),
            ..Self::from_polyline(points, radii, tilts, self.cyclic)
        }
    }

    /// Samples position at normalized arc-length `factor` in `[0, 1]`, matching
    /// Blender's `GeometryNodeSampleCurve` (`mode = "FACTOR"`).
    pub fn sample_factor(&self, factor: f32) -> Vec3 {
        self.sample_full_factor(factor).position
    }

    /// Samples the full [`CurveSample`] frame at normalized arc-length `factor` in `[0, 1]`.
    pub fn sample_full_factor(&self, factor: f32) -> CurveSample {
        let target = factor.clamp(0.0, 1.0) * self.total_length;
        self.sample_full_length(target)
    }

    pub(crate) fn sample_segment(&self, length: f32) -> (usize, f32) {
        if self.polyline.len() < 2 {
            return (0, 0.);
        }
        let target = length.clamp(0.0, self.total_length);
        let idx = match self
            .cumulative_lengths
            .binary_search_by(|v| v.total_cmp(&target))
        {
            Ok(exact) => exact.min(self.polyline.len() - 2),
            Err(ins) => ins.saturating_sub(1).min(self.polyline.len() - 2),
        };
        let l0 = self.cumulative_lengths[idx];
        let l1 = self.cumulative_lengths[idx + 1];
        let seg_len = l1 - l0;
        let alpha = if seg_len > 1e-12 {
            ((target - l0) / seg_len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (idx, alpha)
    }

    /// Samples the full [`CurveSample`] frame at metric arc-length `length` in `[0, total_length]`.
    pub fn sample_full_length(&self, length: f32) -> CurveSample {
        if self.polyline.len() <= 1 || self.total_length <= 0.0 {
            return CurveSample {
                position: self.polyline.first().copied().unwrap_or(Vec3::ZERO),
                tangent: self.tangents.first().copied().unwrap_or(Vec3::Z),
                normal: self.normals.first().copied().unwrap_or(Vec3::X),
                radius: self.radii.first().copied().unwrap_or(1.0),
                tilt: self.tilts.first().copied().unwrap_or(0.0),
            };
        }
        let (idx, alpha) = self.sample_segment(length);
        let position = self.polyline[idx].lerp(self.polyline[idx + 1], alpha);
        let tangent = self.tangents[idx]
            .lerp(self.tangents[idx + 1], alpha)
            .try_normalize()
            .unwrap_or_else(|| (self.polyline[idx + 1] - self.polyline[idx]).normalize_or_zero());
        let mut normal = self.normals[idx].lerp(self.normals[idx + 1], alpha);
        normal = (normal - tangent * normal.dot(tangent)).normalize_or_zero();
        if normal.length_squared() < 1e-8 {
            normal = fallback_ortho(tangent);
        }
        CurveSample {
            position,
            tangent,
            normal,
            radius: self.radii[idx] + (self.radii[idx + 1] - self.radii[idx]) * alpha,
            tilt: self.tilts[idx] + (self.tilts[idx + 1] - self.tilts[idx]) * alpha,
        }
    }
}

fn fallback_ortho(tangent: Vec3) -> Vec3 {
    let ref_up = if tangent.z.abs() < 0.99 {
        Vec3::Z
    } else {
        Vec3::X
    };
    tangent.cross(ref_up).normalize_or_zero()
}

fn compute_parallel_transport_frames(
    poly: &[Vec3],
    tilts: &[f32],
    cyclic: bool,
    endpoint_tangents: Option<[Vec3; 2]>,
) -> (Vec<Vec3>, Vec<Vec3>) {
    let n = poly.len();
    if n <= 1 {
        return (vec![Vec3::Z; n], vec![Vec3::X; n]);
    }
    let mut tangents = Vec::with_capacity(n);
    for i in 0..n {
        let dir = if i + 1 < n {
            let d = poly[i + 1] - poly[i];
            if i > 0 && d.length_squared() > 1e-16 {
                let prev = poly[i] - poly[i - 1];
                (prev.normalize_or_zero() + d.normalize_or_zero()).normalize_or_zero()
            } else {
                d.normalize_or_zero()
            }
        } else if cyclic && n >= 3 {
            (poly[1] - poly[n - 2]).normalize_or_zero()
        } else {
            (poly[n - 1] - poly[n - 2]).normalize_or_zero()
        };
        tangents.push(if dir.length_squared() > 1e-12 {
            dir
        } else {
            Vec3::Z
        });
    }

    if let Some([first, last]) = endpoint_tangents {
        tangents[0] = first.try_normalize().unwrap_or(tangents[0]);
        tangents[n - 1] = last.try_normalize().unwrap_or(tangents[n - 1]);
    }

    let mut base_normals = Vec::with_capacity(n);
    let mut cur_n = fallback_ortho(tangents[0]);
    base_normals.push(cur_n);
    for i in 1..n {
        let t_prev = tangents[i - 1];
        let t_cur = tangents[i];
        let rot = Quat::from_rotation_arc(t_prev, t_cur);
        cur_n = (rot * cur_n).normalize_or_zero();
        cur_n = (cur_n - t_cur * cur_n.dot(t_cur)).normalize_or_zero();
        if cur_n.length_squared() < 1e-8 {
            cur_n = fallback_ortho(t_cur);
        }
        base_normals.push(cur_n);
    }

    let normals = base_normals
        .into_iter()
        .enumerate()
        .map(|(i, bn)| {
            let tilt = tilts.get(i).copied().unwrap_or(0.0);
            if tilt.abs() > 1e-7 {
                (Quat::from_axis_angle(tangents[i], tilt) * bn).normalize_or_zero()
            } else {
                bn
            }
        })
        .collect();
    (tangents, normals)
}

/// Multi-spline curve object supporting Blender curve primitives, resampling, trimming, and sweeping.
#[derive(Debug, Clone, Default)]
pub struct EvaluatedCurve {
    /// Ordered splines inside this curve datablock.
    pub splines: Vec<EvaluatedSpline>,
}

impl EvaluatedCurve {
    /// Evaluates a serialized [`CurveObjectIr`].
    pub fn from_ir(ir: &CurveObjectIr) -> Self {
        Self {
            splines: ir
                .splines
                .iter()
                .map(EvaluatedSpline::from_bezier_ir)
                .collect(),
        }
    }

    /// Builds a single straight line segment (`GeometryNodeCurvePrimitiveLine`).
    pub fn line(start: Vec3, end: Vec3) -> Self {
        Self {
            splines: vec![EvaluatedSpline::from_polyline(
                vec![start, end],
                vec![1.0, 1.0],
                vec![0.0, 0.0],
                false,
            )],
        }
    }

    /// Builds a closed circular curve in the XY plane (`GeometryNodeCurvePrimitiveCircle`).
    pub fn circle(resolution: u32, radius: f32) -> Self {
        let res = resolution.max(3) as usize;
        let mut pts = Vec::with_capacity(res);
        for i in 0..res {
            let a = TAU * (i as f32) / (res as f32);
            pts.push(Vec3::new(radius * a.cos(), radius * a.sin(), 0.0));
        }
        Self {
            splines: vec![EvaluatedSpline::from_polyline(
                pts,
                vec![1.0; res],
                vec![0.0; res],
                true,
            )],
        }
    }

    /// Builds a closed rectangle in the XY plane (`GeometryNodeCurvePrimitiveQuadrilateral`).
    pub fn quadrilateral(width: f32, height: f32) -> Self {
        let hw = width * 0.5;
        let hh = height * 0.5;
        let pts = vec![
            Vec3::new(-hw, -hh, 0.0),
            Vec3::new(hw, -hh, 0.0),
            Vec3::new(hw, hh, 0.0),
            Vec3::new(-hw, hh, 0.0),
        ];
        Self {
            splines: vec![EvaluatedSpline::from_polyline(
                pts,
                vec![1.0; 4],
                vec![0.0; 4],
                true,
            )],
        }
    }

    /// Builds a 3D helical spiral curve (`GeometryNodeCurvePrimitiveSpiral`).
    pub fn spiral(
        resolution: u32,
        rotations: f32,
        start_radius: f32,
        end_radius: f32,
        height: f32,
        reverse: bool,
    ) -> Self {
        let total_steps = ((resolution.max(1) as f32) * rotations.abs().max(0.01)).ceil() as usize;
        let steps = total_steps.max(2);
        let mut pts = Vec::with_capacity(steps + 1);
        let dir = if reverse { -1.0 } else { 1.0 };
        for i in 0..=steps {
            let t = (i as f32) / (steps as f32);
            let angle = dir * TAU * rotations * t;
            let r = start_radius + (end_radius - start_radius) * t;
            pts.push(Vec3::new(r * angle.cos(), r * angle.sin(), height * t));
        }
        let n = pts.len();
        Self {
            splines: vec![EvaluatedSpline::from_polyline(
                pts,
                vec![1.0; n],
                vec![0.0; n],
                false,
            )],
        }
    }

    /// Builds a quadratic Bézier curve (`GeometryNodeCurveQuadraticBezier`).
    pub fn quadratic_bezier(resolution: u32, start: Vec3, middle: Vec3, end: Vec3) -> Self {
        let res = resolution.max(1) as usize;
        let mut pts = Vec::with_capacity(res + 1);
        for i in 0..=res {
            let t = (i as f32) / (res as f32);
            let u = 1.0 - t;
            pts.push((u * u) * start + (2.0 * u * t) * middle + (t * t) * end);
        }
        let n = pts.len();
        Self {
            splines: vec![EvaluatedSpline::from_polyline(
                pts,
                vec![1.0; n],
                vec![0.0; n],
                false,
            )],
        }
    }

    /// Builds a cubic Bézier segment (`GeometryNodeCurvePrimitiveBezierSegment`).
    pub fn bezier_segment(
        resolution: u32,
        start: Vec3,
        start_handle: Vec3,
        end_handle: Vec3,
        end: Vec3,
    ) -> Self {
        let res = resolution.max(1) as usize;
        let mut pts = Vec::with_capacity(res + 1);
        for i in 0..=res {
            let t = (i as f32) / (res as f32);
            let u = 1.0 - t;
            pts.push(
                (u * u * u) * start
                    + (3.0 * u * u * t) * start_handle
                    + (3.0 * u * t * t) * end_handle
                    + (t * t * t) * end,
            );
        }
        let n = pts.len();
        Self {
            splines: vec![
                EvaluatedSpline {
                    bezier_handles: Some(vec![
                        [2. * start - start_handle, start_handle],
                        [end_handle, 2. * end - end_handle],
                    ]),
                    control_point_count: 2,
                    ..EvaluatedSpline::from_polyline(pts, vec![1.0; n], vec![0.0; n], false)
                }
                .with_resolution(resolution.max(1)),
            ],
        }
    }

    /// Point Count for Domain Size with the curve component selected.
    pub fn control_point_count(&self) -> usize {
        self.splines.iter().map(|s| s.control_point_count).sum()
    }

    /// Sum of arc lengths across all splines (`GeometryNodeCurveLength`).
    pub fn total_length(&self) -> f32 {
        self.splines.iter().map(|s| s.total_length).sum()
    }

    /// Samples position on `curve_index` at normalized `factor` in `[0, 1]`.
    pub fn sample_spline_factor(&self, curve_index: i32, factor: f32) -> Vec3 {
        self.sample_spline_full(curve_index, factor, false).position
    }

    /// Samples the full [`CurveSample`] frame on `curve_index` by normalized `factor` or `length`.
    pub fn sample_spline_full(
        &self,
        curve_index: i32,
        param: f32,
        use_length: bool,
    ) -> CurveSample {
        // A missing spline evaluates to socket defaults, including a zero Radius value.
        let empty = CurveSample {
            position: Vec3::ZERO,
            tangent: Vec3::ZERO,
            normal: Vec3::ZERO,
            radius: 0.0,
            tilt: 0.0,
        };
        if curve_index < 0 {
            return empty;
        }
        self.splines.get(curve_index as usize).map_or(empty, |sp| {
            if use_length {
                sp.sample_full_length(param)
            } else {
                sp.sample_full_factor(param)
            }
        })
    }

    /// Resamples every spline to `count` uniform-arc-length vertices (`GeometryNodeResampleCurve`).
    #[must_use]
    pub fn resample_count(&self, count: u32) -> Self {
        let splines = self
            .splines
            .iter()
            .map(|sp| sp.resample_count(count))
            .collect();
        Self { splines }
    }

    /// Resamples every spline using approximate step `length` in meters (`GeometryNodeResampleCurve`).
    #[must_use]
    pub fn resample_length(&self, step_length: f32) -> Self {
        let splines = self
            .splines
            .iter()
            .map(|sp| sp.resample_length(step_length, true))
            .collect();
        Self { splines }
    }

    /// Trims every spline to a normalized arc-length interval.
    #[must_use]
    pub fn trim_factor(&self, start: f32, end: f32) -> Self {
        Self {
            splines: self
                .splines
                .iter()
                .map(|s| s.trimmed(start, end, false))
                .collect(),
        }
    }

    /// Reverses control point order on every spline.
    #[must_use]
    pub fn reverse(&self) -> Self {
        Self {
            splines: self.splines.iter().map(EvaluatedSpline::reversed).collect(),
        }
    }

    /// Returns a copy with per-point radii updated by `map_radius(spline_idx, pt_idx, factor)`
    /// (`GeometryNodeSetCurveRadius`).
    #[must_use]
    pub fn with_radii<F>(&self, map_radius: F) -> Self
    where
        F: Fn(usize, usize, f32) -> f32,
    {
        let splines = self
            .splines
            .iter()
            .enumerate()
            .map(|(si, sp)| {
                let denom = sp.total_length.max(1e-12);
                let radii = sp
                    .cumulative_lengths
                    .iter()
                    .enumerate()
                    .map(|(pi, &l)| map_radius(si, pi, (l / denom).clamp(0.0, 1.0)).max(0.0))
                    .collect();
                sp.with_samples(sp.polyline.clone(), radii, sp.tilts.clone())
            })
            .collect();
        Self { splines }
    }

    /// Returns a copy with per-point twist tilts updated by `map_tilt(spline_idx, pt_idx, factor)`
    /// (`GeometryNodeSetCurveTilt`).
    #[must_use]
    pub fn with_tilts<F>(&self, map_tilt: F) -> Self
    where
        F: Fn(usize, usize, f32) -> f32,
    {
        let splines = self
            .splines
            .iter()
            .enumerate()
            .map(|(si, sp)| {
                let denom = sp.total_length.max(1e-12);
                let tilts = sp
                    .cumulative_lengths
                    .iter()
                    .enumerate()
                    .map(|(pi, &l)| map_tilt(si, pi, (l / denom).clamp(0.0, 1.0)))
                    .collect();
                sp.with_samples(sp.polyline.clone(), sp.radii.clone(), tilts)
            })
            .collect();
        Self { splines }
    }
}
