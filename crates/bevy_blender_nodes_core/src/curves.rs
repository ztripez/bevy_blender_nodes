//! Cubic Bézier and polyline spline evaluation, Parallel Transport frames, curve primitives,
//! resampling, trimming, and uniform-arc-length `SampleCurve` (`< 3e-8 m` vs Blender 5.x).

use crate::domain::AttrColumn;
use bevy_blender_nodes_ir::{AttrDomainIr, BezierSplineIr, CurveObjectIr};
use bevy_math::{Quat, Vec3};
use std::collections::BTreeMap;
use std::f32::consts::TAU;

mod arc_star;
pub mod ops;

use ops::{CurveNormalMode, CurveType, HandleType, NurbsKnotsMode};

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
    /// Blender spline interpolation type (`Poly`, `CatmullRom`, `Bezier`, or `Nurbs`).
    pub curve_type: CurveType,
    /// Segment subdivision resolution (`resolution_u`).
    pub resolution_u: u32,
    /// Control-point positions on Blender's curve point domain.
    pub control_positions: Vec<Vec3>,
    /// Whether the curve has a `radius` attribute. Blender's curve primitives have none, and
    /// its nodes then read a radius of zero.
    pub has_radius: bool,
    /// Radius at each control point, zero without the attribute.
    pub control_radii: Vec<f32>,
    /// Control-point tilt angles in radians.
    pub control_tilts: Vec<f32>,
    /// Incoming and outgoing Bézier handles in authoring space, absent on poly splines.
    pub bezier_handles: Option<Vec<[Vec3; 2]>>,
    /// Incoming and outgoing Bézier handle types per control point.
    pub bezier_handle_types: Option<Vec<[HandleType; 2]>>,
    /// NURBS spline order (`2..=6`).
    pub nurbs_order: u32,
    /// NURBS knot vector mode.
    pub nurbs_knots_mode: NurbsKnotsMode,
    /// Per-control-point NURBS rational weights.
    pub nurbs_weights: Option<Vec<f32>>,
    /// Blender spline normal calculation mode.
    pub normal_mode: CurveNormalMode,
    /// Custom normals per control point when `normal_mode == CurveNormalMode::Free`.
    pub custom_normals: Option<Vec<Vec3>>,
    /// Evaluated sample offsets for each control point (`len == control_point_count + 1`).
    pub eval_offsets: Vec<usize>,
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
    ///
    /// Without one radius for each point the curve has no `radius` attribute.
    pub fn from_polyline(
        points: Vec<Vec3>,
        radii: Vec<f32>,
        tilts: Vec<f32>,
        cyclic: bool,
    ) -> Self {
        Self::from_samples(points, radii, tilts, cyclic, None)
    }

    /// Re-evaluates `polyline`, `tangents`, `normals`, `radii`, `tilts`, `cumulative_lengths`,
    /// and `eval_offsets` from control-point buffers and spline metadata.
    pub fn recompute_evaluation(&mut self) {
        ops::evaluate_spline(self);
    }

    /// Removes the `radius` attribute.
    pub(crate) fn clear_radius(&mut self) {
        self.has_radius = false;
        self.control_radii.fill(0.0);
        self.radii.fill(0.0);
    }

    /// Removes the `tilt` attribute, which untwists the curve.
    pub(crate) fn clear_tilt(&mut self) {
        if self.control_tilts.iter().any(|&tilt| tilt != 0.0) {
            self.control_tilts.fill(0.0);
            ops::evaluate_spline_keeping_handles(self);
        }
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
                control_point_count: 0,
                curve_type: CurveType::Poly,
                resolution_u: 12,
                control_positions: Vec::new(),
                has_radius: false,
                control_radii: Vec::new(),
                control_tilts: Vec::new(),
                bezier_handles: None,
                bezier_handle_types: None,
                nurbs_order: 4,
                nurbs_knots_mode: NurbsKnotsMode::Normal,
                nurbs_weights: None,
                normal_mode: CurveNormalMode::MinimumTwist,
                custom_normals: None,
                eval_offsets: vec![0],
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
        let has_radius = radii.len() == control_point_count;
        let ctrl_rad = if has_radius {
            radii
        } else {
            vec![0.0; control_point_count]
        };
        let ctrl_tlt = if tilts.len() == control_point_count {
            tilts
        } else {
            vec![0.0; control_point_count]
        };
        let control_positions = points.clone();
        let control_radii = ctrl_rad.clone();
        let control_tilts = ctrl_tlt.clone();
        let mut poly = points;
        let mut rad = ctrl_rad;
        let mut tlt = ctrl_tlt;
        if cyclic && poly.len() >= 2 {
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
        let (tangents, normals) = ops::compute_tangents_and_normals(
            &poly,
            &tlt,
            cyclic,
            CurveNormalMode::MinimumTwist,
            None,
            endpoint_tangents,
        );
        let eval_offsets = (0..=control_point_count).collect();

        Self {
            attributes: BTreeMap::new(),
            control_point_count,
            curve_type: CurveType::Poly,
            resolution_u: 12,
            control_positions,
            has_radius,
            control_radii,
            control_tilts,
            bezier_handles: None,
            bezier_handle_types: None,
            nurbs_order: 4,
            nurbs_knots_mode: NurbsKnotsMode::Normal,
            nurbs_weights: None,
            normal_mode: CurveNormalMode::MinimumTwist,
            custom_normals: None,
            eval_offsets,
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
        self.resolution_u = resolution.max(1);
        self.attributes.insert(
            (AttrDomainIr::Curve, "resolution".into()),
            AttrColumn::Int(vec![resolution as i32]),
        );
        self
    }

    /// Evaluates a Blender [`BezierSplineIr`] into a uniform-subdivision [`EvaluatedSpline`].
    pub fn from_bezier_ir(ir: &BezierSplineIr) -> Self {
        if ir.points.is_empty() {
            return Self::from_polyline(Vec::new(), Vec::new(), Vec::new(), false);
        }
        let curve_type = match ir.spline_type.as_deref() {
            Some(s) => CurveType::from_blender_str(s),
            None => CurveType::Bezier,
        };
        let n = ir.points.len();
        let control_positions: Vec<Vec3> =
            ir.points.iter().map(|p| Vec3::from_array(p.co)).collect();
        let control_radii: Vec<f32> = ir.points.iter().map(|p| p.radius).collect();
        let control_tilts: Vec<f32> = ir.points.iter().map(|p| p.tilt).collect();
        let is_bezier = curve_type == CurveType::Bezier;
        let bezier_handles = is_bezier.then(|| {
            ir.points
                .iter()
                .map(|p| {
                    [
                        Vec3::from_array(p.handle_left),
                        Vec3::from_array(p.handle_right),
                    ]
                })
                .collect()
        });
        let bezier_handle_types = is_bezier.then(|| {
            ir.points
                .iter()
                .map(|p| {
                    [
                        p.handle_left_type
                            .as_deref()
                            .map_or(HandleType::Free, HandleType::from_blender_str),
                        p.handle_right_type
                            .as_deref()
                            .map_or(HandleType::Free, HandleType::from_blender_str),
                    ]
                })
                .collect()
        });
        let nurbs_order = ir.order_u.unwrap_or(4).max(2);
        let nurbs_knots_mode = ir
            .knots_mode
            .as_deref()
            .map_or(NurbsKnotsMode::Normal, NurbsKnotsMode::from_blender_str);
        let nurbs_weights =
            (curve_type == CurveType::Nurbs && ir.weights.len() == n).then(|| ir.weights.clone());
        let resolution_u = ir.resolution_u.max(1);
        let mut spline = Self {
            attributes: BTreeMap::new(),
            control_point_count: n,
            curve_type,
            resolution_u,
            control_positions,
            has_radius: true,
            control_radii,
            control_tilts,
            bezier_handles,
            bezier_handle_types,
            nurbs_order,
            nurbs_knots_mode,
            nurbs_weights,
            normal_mode: ir.normal_mode.as_deref().map_or(
                CurveNormalMode::MinimumTwist,
                CurveNormalMode::from_blender_str,
            ),
            custom_normals: None,
            eval_offsets: Vec::new(),
            polyline: Vec::new(),
            tangents: Vec::new(),
            normals: Vec::new(),
            radii: Vec::new(),
            tilts: Vec::new(),
            cumulative_lengths: Vec::new(),
            total_length: 0.0,
            cyclic: ir.cyclic && n >= 2,
        };
        ops::evaluate_spline_keeping_handles(&mut spline);
        spline.with_resolution(ir.resolution_u)
    }

    /// Transform the evaluated path while retaining Bézier endpoint directions.
    pub(crate) fn transformed(&self, matrix: bevy_math::Mat4) -> Self {
        let mut out = self.clone();
        out.control_positions = if out.control_positions.len() == out.control_point_count {
            out.control_positions
                .iter()
                .map(|&p| matrix.transform_point3(p))
                .collect()
        } else {
            (0..out.control_point_count)
                .map(|j| {
                    let s = out.eval_offsets.get(j).copied().unwrap_or(j);
                    matrix.transform_point3(out.polyline[s])
                })
                .collect()
        };
        if let Some(handles) = &mut out.bezier_handles {
            for pair in handles {
                pair[0] = matrix.transform_point3(pair[0]);
                pair[1] = matrix.transform_point3(pair[1]);
            }
        }
        if let Some(cn) = &mut out.custom_normals {
            for n in cn {
                *n = matrix.transform_vector3(*n).normalize_or(*n);
            }
        }
        ops::evaluate_spline(&mut out);
        out
    }

    /// Recompute samples and frames after an edit that preserves the control points.
    pub(crate) fn with_samples(&self, points: Vec<Vec3>, radii: Vec<f32>, tilts: Vec<f32>) -> Self {
        let base = Self::from_polyline(points, radii, tilts, self.cyclic);
        Self {
            attributes: self.attributes.clone(),
            control_point_count: self.control_point_count,
            curve_type: self.curve_type,
            resolution_u: self.resolution_u,
            control_positions: if self.control_positions.len() == self.control_point_count {
                self.control_positions.clone()
            } else {
                base.control_positions
            },
            has_radius: self.has_radius,
            control_radii: self.control_radii.clone(),
            control_tilts: self.control_tilts.clone(),
            bezier_handles: self.bezier_handles.clone(),
            bezier_handle_types: self.bezier_handle_types.clone(),
            nurbs_order: self.nurbs_order,
            nurbs_knots_mode: self.nurbs_knots_mode,
            nurbs_weights: self.nurbs_weights.clone(),
            normal_mode: self.normal_mode,
            custom_normals: self.custom_normals.clone(),
            eval_offsets: if self.eval_offsets.len() == self.control_point_count + 1 {
                self.eval_offsets.clone()
            } else {
                base.eval_offsets
            },
            ..base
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
        // Blender's `length_parameterize::sample_at_length` multiplies by the inverse length;
        // dividing rounds differently and tilts short trimmed segments.
        let alpha = if seg_len > 1e-12 {
            ((target - l0) * (1.0 / seg_len)).clamp(0.0, 1.0)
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

/// Blender's `math::interpolate` / `attribute_math::mix2`: `a * (1 - t) + b * t`.
///
/// glam's `lerp` evaluates `a + (b - a) * t`, which rounds differently.
pub(crate) fn mix_vec3(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    a * (1.0 - t) + b * t
}

/// Blender's `math::normalize`: divides by the length (glam multiplies by its reciprocal) and
/// returns zero for vectors with a squared length at or below `1e-35`.
pub(crate) fn normalize_div(v: Vec3) -> Vec3 {
    let len_sq = v.length_squared();
    if len_sq > 1.0e-35 {
        v / len_sq.sqrt()
    } else {
        Vec3::ZERO
    }
}

fn fallback_ortho(tangent: Vec3) -> Vec3 {
    if tangent.x.abs() + tangent.y.abs() < 1.0e-4 {
        Vec3::X
    } else {
        Vec3::new(tangent.y, -tangent.x, 0.0).normalize_or(Vec3::X)
    }
}

/// Why the named attributes of `ir` cannot be split across its splines, if they cannot.
#[must_use]
pub fn curve_attribute_error(ir: &CurveObjectIr) -> Option<String> {
    let points: usize = ir.splines.iter().map(|s| s.points.len()).sum();
    ir.attributes.iter().find_map(|attr| {
        let expected = match attr.domain {
            AttrDomainIr::Point => points,
            AttrDomainIr::Curve => ir.splines.len(),
            other => {
                return Some(format!(
                    "curve attribute `{}` is on the {other:?} domain",
                    attr.name
                ));
            }
        };
        let len = AttrColumn::from_ir(&attr.values).len();
        (len != expected).then(|| {
            format!(
                "curve attribute `{}` has {len} values for {expected} elements",
                attr.name
            )
        })
    })
}

/// Multi-spline curve object supporting Blender curve primitives, resampling, trimming, and sweeping.
#[derive(Debug, Clone, Default)]
pub struct EvaluatedCurve {
    /// Ordered splines inside this curve datablock.
    pub splines: Vec<EvaluatedSpline>,
    /// The material of each slot, as an index into the project's materials. `0` is an empty
    /// slot. A mesh that is swept along the curve takes the slots over.
    pub material_slots: Vec<u16>,
}

impl From<Vec<EvaluatedSpline>> for EvaluatedCurve {
    /// A curve of these splines, without materials.
    fn from(splines: Vec<EvaluatedSpline>) -> Self {
        Self {
            splines,
            material_slots: Vec::new(),
        }
    }
}

impl EvaluatedCurve {
    /// Other splines with the materials of this curve.
    #[must_use]
    pub fn with_splines(&self, splines: Vec<EvaluatedSpline>) -> Self {
        Self {
            splines,
            material_slots: self.material_slots.clone(),
        }
    }

    /// Evaluates a serialized [`CurveObjectIr`], giving each spline its share of the named
    /// `Point` and `Curve` attributes. Attributes on other domains, or of the wrong length,
    /// are left out: [`curve_attribute_error`] reports them.
    pub fn from_ir(ir: &CurveObjectIr) -> Self {
        let mut splines: Vec<EvaluatedSpline> = ir
            .splines
            .iter()
            .map(EvaluatedSpline::from_bezier_ir)
            .collect();
        if ir.without_radius {
            for spline in &mut splines {
                spline.clear_radius();
            }
        }
        if curve_attribute_error(ir).is_none() {
            let mut first = 0;
            for (i, (spline, src)) in splines.iter_mut().zip(&ir.splines).enumerate() {
                let points: Vec<usize> = (first..first + src.points.len()).collect();
                first += src.points.len();
                for attr in &ir.attributes {
                    let column = AttrColumn::from_ir(&attr.values);
                    let rows = if attr.domain == AttrDomainIr::Point {
                        points.as_slice()
                    } else {
                        std::slice::from_ref(&i)
                    };
                    spline
                        .attributes
                        .insert((attr.domain, attr.name.clone()), column.gather(rows));
                }
            }
        }
        Self {
            splines,
            material_slots: ir.material_slots.clone(),
        }
    }

    /// Builds a single straight line segment (`GeometryNodeCurvePrimitiveLine`).
    pub fn line(start: Vec3, end: Vec3) -> Self {
        Self::from(vec![EvaluatedSpline::from_polyline(
            vec![start, end],
            Vec::new(),
            vec![0.0, 0.0],
            false,
        )])
    }

    /// Builds a closed circular curve in the XY plane (`GeometryNodeCurvePrimitiveCircle`).
    pub fn circle(resolution: u32, radius: f32) -> Self {
        let res = resolution.max(3) as usize;
        let mut pts = Vec::with_capacity(res);
        // Blender divides `2 * M_PI` in double, steps in float and evaluates the C `cos`/`sin`
        // in double before rounding each coordinate back to float.
        let step = (std::f64::consts::TAU / res as f64) as f32;
        let r = f64::from(radius);
        for i in 0..res {
            let theta = f64::from(step * i as f32);
            pts.push(Vec3::new(
                (r * theta.cos()) as f32,
                (r * theta.sin()) as f32,
                0.0,
            ));
        }
        Self::from(vec![EvaluatedSpline::from_polyline(
            pts,
            Vec::new(),
            vec![0.0; res],
            true,
        )])
    }

    /// Builds a closed rectangle in the XY plane (`GeometryNodeCurvePrimitiveQuadrilateral`).
    pub fn quadrilateral(width: f32, height: f32) -> Self {
        let hw = width.max(0.0) * 0.5;
        let hh = height.max(0.0) * 0.5;
        let pts = vec![
            Vec3::new(hw, hh, 0.0),
            Vec3::new(-hw, hh, 0.0),
            Vec3::new(-hw, -hh, 0.0),
            Vec3::new(hw, -hh, 0.0),
        ];
        Self::from(vec![EvaluatedSpline::from_polyline(
            pts,
            Vec::new(),
            vec![0.0; 4],
            true,
        )])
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
        let rotations = rotations.max(0.0);
        if rotations == 0.0 {
            return Self::default();
        }
        let steps = ((resolution.max(1) as f32 * rotations) as i32).max(1) as usize;
        let mut pts = Vec::with_capacity(steps + 1);
        let dir = if reverse { 1.0 } else { -1.0 };
        let delta_theta = TAU * rotations / (steps as f32) * dir;
        let delta_radius = (end_radius - start_radius) / (steps as f32);
        let delta_height = height / (steps as f32);
        for i in 0..=steps {
            let fi = i as f32;
            let theta = fi * delta_theta;
            let r = start_radius + fi * delta_radius;
            pts.push(Vec3::new(
                r * theta.cos(),
                r * theta.sin(),
                delta_height * fi,
            ));
        }
        let n = pts.len();
        Self::from(vec![EvaluatedSpline::from_polyline(
            pts,
            Vec::new(),
            vec![0.0; n],
            false,
        )])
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
        Self::from(vec![EvaluatedSpline::from_polyline(
            pts,
            Vec::new(),
            vec![0.0; n],
            false,
        )])
    }

    /// Builds a cubic Bézier segment (`GeometryNodeCurvePrimitiveBezierSegment`).
    pub fn bezier_segment(
        resolution: u32,
        start: Vec3,
        start_handle: Vec3,
        end_handle: Vec3,
        end: Vec3,
    ) -> Self {
        let mut sp =
            EvaluatedSpline::from_polyline(vec![start, end], Vec::new(), vec![0.0, 0.0], false);
        sp.curve_type = CurveType::Bezier;
        sp.resolution_u = resolution.max(1);
        sp.bezier_handles = Some(vec![
            [2.0 * start - start_handle, start_handle],
            [end_handle, 2.0 * end - end_handle],
        ]);
        sp.bezier_handle_types = Some(vec![[HandleType::Align, HandleType::Align]; 2]);
        ops::evaluate_spline(&mut sp);
        Self::from(vec![sp.with_resolution(resolution.max(1))])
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
        self.with_splines(splines)
    }

    /// Resamples every spline using approximate step `length` in meters (`GeometryNodeResampleCurve`).
    #[must_use]
    pub fn resample_length(&self, step_length: f32) -> Self {
        let splines = self
            .splines
            .iter()
            .map(|sp| sp.resample_length(step_length, true))
            .collect();
        self.with_splines(splines)
    }

    /// Trims every spline to a normalized arc-length interval.
    #[must_use]
    pub fn trim_factor(&self, start: f32, end: f32) -> Self {
        let splines = self.splines.iter();
        self.with_splines(splines.map(|s| s.trimmed(start, end, false)).collect())
    }

    /// Reverses control point order on every spline.
    #[must_use]
    pub fn reverse(&self) -> Self {
        self.with_splines(self.splines.iter().map(EvaluatedSpline::reversed).collect())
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
                let mut out = sp.with_samples(sp.polyline.clone(), radii, sp.tilts.clone());
                out.has_radius = true;
                out
            })
            .collect();
        self.with_splines(splines)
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
        self.with_splines(splines)
    }
}
