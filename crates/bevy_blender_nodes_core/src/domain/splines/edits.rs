//! Control-point edits retain handles, data columns and the original spline resolution.

use super::{Domain, EvaluatedSpline, GeoData, Vec3};
use crate::curves::ops::{CurveType, HandleType, evaluate_spline};
use crate::domain::FieldCtx;
use bevy_blender_nodes_ir::BezierPointIr;

impl GeoData {
    /// Evaluate a selected radius or tilt field at global control indices, then interpolate
    /// the edited controls over the evaluated samples of the affected splines.
    #[must_use]
    pub fn set_curve_values(
        self,
        tilt: bool,
        value: impl Fn(&FieldCtx<'_>, usize) -> Option<f32>,
    ) -> Self {
        let mut start = 0;
        self.map_splines(|g, index, sp| {
            if index == 0 {
                start = 0;
            }
            let mut changed = false;
            let mut points = sp.controls();
            for point in &mut points {
                if let Some(v) = value(g, start) {
                    if tilt {
                        point.tilt = v;
                    } else {
                        point.radius = v;
                    }
                    changed = true;
                }
                start += 1;
            }
            changed.then(|| sp.rebuild(&points, sp.cyclic, sp.resolution()))
        })
    }
}

fn handle_type_str(t: HandleType) -> &'static str {
    match t {
        HandleType::Free => "FREE",
        HandleType::Auto => "AUTO",
        HandleType::Vector => "VECTOR",
        HandleType::Align => "ALIGN",
    }
}

impl EvaluatedSpline {
    fn controls(&self) -> Vec<BezierPointIr> {
        (0..self.control_point_count)
            .map(|i| {
                let j = self.control_sample(i);
                let co = if self.curve_type == CurveType::Nurbs {
                    self.control_positions.get(i).copied().unwrap_or(Vec3::ZERO)
                } else {
                    self.polyline[j]
                };
                let [left, right] = self.bezier_handles.as_ref().map_or([co; 2], |h| h[i]);
                let [lt, rt] = self
                    .bezier_handle_types
                    .as_ref()
                    .and_then(|ht| ht.get(i).copied())
                    .unwrap_or([HandleType::Free, HandleType::Free]);
                let radius = if self.curve_type == CurveType::Nurbs {
                    self.control_radii.get(i).copied().unwrap_or(1.0)
                } else {
                    self.radii[j]
                };
                let tilt = if self.curve_type == CurveType::Nurbs {
                    self.control_tilts.get(i).copied().unwrap_or(0.0)
                } else {
                    self.tilts[j]
                };
                BezierPointIr {
                    co: co.to_array(),
                    handle_left: left.to_array(),
                    handle_right: right.to_array(),
                    handle_left_type: Some(handle_type_str(lt).to_owned()),
                    handle_right_type: Some(handle_type_str(rt).to_owned()),
                    radius,
                    tilt,
                }
            })
            .collect()
    }

    fn resolution(&self) -> u32 {
        self.resolution_u.max(1)
    }

    fn rebuild(&self, points: &[BezierPointIr], cyclic: bool, resolution_u: u32) -> Self {
        let mut out = self.clone();
        let n = points.len();
        out.control_point_count = n;
        out.cyclic = cyclic && n >= 2;
        out.resolution_u = resolution_u.max(1);
        out.control_positions = points.iter().map(|p| Vec3::from_array(p.co)).collect();
        out.control_radii = points.iter().map(|p| p.radius).collect();
        out.control_tilts = points.iter().map(|p| p.tilt).collect();
        if out.curve_type == CurveType::Bezier || self.bezier_handles.is_some() {
            out.bezier_handles = Some(
                points
                    .iter()
                    .map(|p| {
                        [
                            Vec3::from_array(p.handle_left),
                            Vec3::from_array(p.handle_right),
                        ]
                    })
                    .collect(),
            );
            out.bezier_handle_types = Some(
                points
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
                    .collect(),
            );
        }
        evaluate_spline(&mut out);
        out
    }

    /// Reverse all control columns, swapping the incoming and outgoing handles.
    #[must_use]
    pub fn reversed(&self) -> Self {
        let mut points = self.controls();
        points.reverse();
        for p in &mut points {
            std::mem::swap(&mut p.handle_left, &mut p.handle_right);
            std::mem::swap(&mut p.handle_left_type, &mut p.handle_right_type);
        }
        let mut out = self.rebuild(&points, self.cyclic, self.resolution());
        if let Some(w) = &mut out.nurbs_weights {
            w.reverse();
        }
        if let Some(cn) = &mut out.custom_normals {
            cn.reverse();
        }
        let order = (0..self.control_point_count).rev().collect::<Vec<_>>();
        for ((domain, _), col) in &mut out.attributes {
            if *domain == Domain::Point {
                *col = col.gather(&order);
            }
        }
        if out.curve_type == CurveType::Nurbs
            || out.normal_mode == crate::curves::ops::CurveNormalMode::Free
        {
            evaluate_spline(&mut out);
        }
        out
    }

    /// Open or close a spline at the first and last control points.
    #[must_use]
    pub fn with_cyclic(&self, cyclic: bool) -> Self {
        if cyclic == self.cyclic {
            return self.clone();
        }
        let mut edited = self.rebuild(&self.controls(), cyclic, self.resolution());
        edited
            .attributes
            .remove(&(Domain::Curve, "cyclic".to_owned()));
        edited
    }

    /// Set subdivision resolution. Polyline positions do not depend on this attribute.
    #[must_use]
    pub fn with_spline_resolution(&self, resolution: i32) -> Self {
        let res = resolution.max(1) as u32;
        self.rebuild(&self.controls(), self.cyclic, res)
            .with_resolution(res)
    }

    fn sample_to_control_param(&self, left: usize, t: f32) -> f32 {
        if self.curve_type == CurveType::Poly {
            return left as f32 + t;
        }
        if self.curve_type == CurveType::Nurbs || self.eval_offsets.len() < 2 {
            let segments = self
                .control_point_count
                .saturating_sub(usize::from(!self.cyclic))
                .max(1);
            let eval_segs = self.polyline.len().saturating_sub(1).max(1);
            return (left as f32 + t) * (segments as f32) / (eval_segs as f32);
        }
        let segs = self.eval_offsets.len() - 1;
        let seg = self
            .eval_offsets
            .partition_point(|&off| off <= left)
            .saturating_sub(1)
            .min(segs - 1);
        let s0 = self.eval_offsets[seg];
        let s1 = self.eval_offsets[seg + 1];
        let seg_len = s1.saturating_sub(s0).max(1) as f32;
        seg as f32 + ((left.saturating_sub(s0) as f32) + t) / seg_len
    }

    /// Trim by normalized arc factor or absolute length, preserving interior controls.
    /// On cyclic splines a descending interval traverses the closing segment.
    #[must_use]
    pub fn trimmed(&self, start: f32, end: f32, use_length: bool) -> Self {
        let n = self.control_point_count;
        if n <= 1 {
            return self.with_cyclic(false);
        }
        let resolution = self.resolution();
        // Keys are exact (control segment, factor) pairs: folding them into one float loses
        // the factor's low bits past the first segment.
        let parameter = |v| {
            let length = if use_length { v } else { v * self.total_length };
            let (left, t) = self.sample_segment(length);
            if self.curve_type == CurveType::Poly {
                return (left, t);
            }
            let p = self.sample_to_control_param(left, t);
            (p.floor() as usize, p.fract())
        };
        let a = parameter(start);
        let mut b = parameter(end);
        let flat = |(i, t): (usize, f32)| i as f32 + t;
        if flat(b) < flat(a) {
            b = if self.cyclic { (b.0 + n, b.1) } else { a };
        }
        let mut keys = vec![a];
        if flat(b) > flat(a) {
            keys.extend((a.0 + 1..b.0 + usize::from(b.1 > 0.)).map(|i| (i, 0.)));
            keys.push(b);
        }
        let controls = self.controls();
        // Blender only interpolates attributes that exist; a curve without a radius keeps
        // reading the default instead of drifting to `(1 - t) + t`.
        let default_radius = self
            .control_radii
            .iter()
            .all(|r| r.to_bits() == 1.0_f32.to_bits());
        let source = |(i, t): (usize, f32)| (i % n, (i + 1) % n, t);
        let mut points = keys
            .iter()
            .map(|&key| {
                let (i, j, t) = source(key);
                let mut p = controls[i].clone();
                if t > 0. {
                    // Blender's `attribute_math::mix2`.
                    if !default_radius {
                        p.radius = (1. - t) * p.radius + t * controls[j].radius;
                    }
                    p.tilt = (1. - t) * p.tilt + t * controls[j].tilt;
                    p.co = segment(&controls[i], &controls[j], t, self.bezier_handles.is_some())
                        .0
                        .to_array();
                }
                p
            })
            .collect::<Vec<_>>();
        if self.bezier_handles.is_some() {
            for (k, pair) in keys.windows(2).enumerate() {
                let (i, j, t) = source(pair[0]);
                let width = flat(pair[1]) - flat(pair[0]);
                // The derivative of the restricted cubic scales with the parameter interval.
                let (start, d0) = segment(&controls[i], &controls[j], t, true);
                let (end, d1) = segment(&controls[i], &controls[j], t + width, true);
                points[k].handle_right = (start + width * d0).to_array();
                points[k + 1].handle_left = (end - width * d1).to_array();
                points[k].handle_right_type = Some("FREE".into());
                points[k + 1].handle_left_type = Some("FREE".into());
            }
        }
        let mut out = self.rebuild(&points, false, resolution);
        for ((domain, _), col) in &mut out.attributes {
            if *domain == Domain::Point {
                *col = col.interpolate_controls(keys.len(), |i| source(keys[i]));
            }
        }
        out
    }
}

/// Evaluate position and one third of the parameter derivative by de Casteljau subdivision.
fn segment(a: &BezierPointIr, b: &BezierPointIr, t: f32, cubic: bool) -> (Vec3, Vec3) {
    let p = Vec3::from_array(a.co);
    let q = Vec3::from_array(b.co);
    if !cubic {
        return (crate::curves::mix_vec3(p, q, t), Vec3::ZERO);
    }
    let h = Vec3::from_array(a.handle_right);
    let k = Vec3::from_array(b.handle_left);
    let middle = h.lerp(k, t);
    let left = p.lerp(h, t).lerp(middle, t);
    let right = middle.lerp(k.lerp(q, t), t);
    (left.lerp(right, t), right - left)
}
