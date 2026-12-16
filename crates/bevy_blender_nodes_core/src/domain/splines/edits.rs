//! Control-point edits retain handles, data columns and the original spline resolution.

use super::{Domain, EvaluatedSpline, GeoData, Vec3};
use bevy_blender_nodes_ir::{BezierPointIr, BezierSplineIr};

impl GeoData {
    /// Evaluate a selected radius or tilt field at global control indices, then interpolate
    /// the edited controls over the evaluated samples of the affected splines.
    #[must_use]
    pub fn set_curve_values(self, tilt: bool, value: impl Fn(&Self, usize) -> Option<f32>) -> Self {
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
            changed.then(|| sp.rebuild(points, sp.cyclic, sp.resolution()))
        })
    }
}

impl EvaluatedSpline {
    fn controls(&self) -> Vec<BezierPointIr> {
        (0..self.control_point_count)
            .map(|i| {
                let j = self.control_sample(i);
                let co = self.polyline[j];
                let [left, right] = self.bezier_handles.as_ref().map_or([co; 2], |h| h[i]);
                BezierPointIr {
                    co: co.to_array(),
                    handle_left: left.to_array(),
                    handle_right: right.to_array(),
                    radius: self.radii[j],
                    tilt: self.tilts[j],
                }
            })
            .collect()
    }

    fn resolution(&self) -> u32 {
        let segments = self
            .control_point_count
            .saturating_sub(usize::from(!self.cyclic))
            .max(1);
        ((self.polyline.len() - 1) / segments).max(1) as u32
    }

    fn rebuild(&self, points: Vec<BezierPointIr>, cyclic: bool, resolution_u: u32) -> Self {
        let mut out = if self.bezier_handles.is_some() {
            Self::from_bezier_ir(&BezierSplineIr {
                points,
                cyclic,
                resolution_u,
            })
        } else {
            Self::from_polyline(
                points.iter().map(|p| Vec3::from_array(p.co)).collect(),
                points.iter().map(|p| p.radius).collect(),
                points.iter().map(|p| p.tilt).collect(),
                cyclic,
            )
        };
        out.attributes.clone_from(&self.attributes);
        out
    }

    /// Reverse all control columns, swapping the incoming and outgoing handles.
    #[must_use]
    pub fn reversed(&self) -> Self {
        let mut points = self.controls();
        points.reverse();
        for p in &mut points {
            std::mem::swap(&mut p.handle_left, &mut p.handle_right);
        }
        let mut out = self.rebuild(points, self.cyclic, self.resolution());
        let order = (0..self.control_point_count).rev().collect::<Vec<_>>();
        for ((domain, _), col) in &mut out.attributes {
            if *domain == Domain::Point {
                *col = col.gather(&order);
            }
        }
        out
    }

    /// Open or close a spline at the first and last control points.
    #[must_use]
    pub fn with_cyclic(&self, cyclic: bool) -> Self {
        if cyclic == self.cyclic {
            return self.clone();
        }
        let mut edited = self.rebuild(self.controls(), cyclic, self.resolution());
        edited
            .attributes
            .remove(&(Domain::Curve, "cyclic".to_owned()));
        edited
    }

    /// Set subdivision resolution. Polyline positions do not depend on this attribute.
    #[must_use]
    pub fn with_spline_resolution(&self, resolution: i32) -> Self {
        let res = resolution.max(1) as u32;
        self.rebuild(self.controls(), self.cyclic, res)
            .with_resolution(res)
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
        let parameter = |v| {
            let length = if use_length { v } else { v * self.total_length };
            let (left, t) = self.sample_segment(length);
            (left as f32 + t) / resolution as f32
        };
        let a = parameter(start);
        let mut b = parameter(end);
        if b < a {
            b = if self.cyclic { b + n as f32 } else { a };
        }
        let mut keys = vec![a];
        if b > a {
            keys.extend((a.floor() as usize + 1..b.ceil() as usize).map(|i| i as f32));
            keys.push(b);
        }
        let controls = self.controls();
        let source = |key: f32| {
            (
                key.floor() as usize % n,
                (key.floor() as usize + 1) % n,
                key.fract(),
            )
        };
        let mut points = keys
            .iter()
            .map(|&key| {
                let (i, j, t) = source(key);
                let mut p = controls[i].clone();
                if t > 0. {
                    p.radius += (controls[j].radius - p.radius) * t;
                    p.tilt += (controls[j].tilt - p.tilt) * t;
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
                let width = pair[1] - pair[0];
                // The derivative of the restricted cubic scales with the parameter interval.
                let (start, d0) = segment(&controls[i], &controls[j], t, true);
                let (end, d1) = segment(&controls[i], &controls[j], t + width, true);
                points[k].handle_right = (start + width * d0).to_array();
                points[k + 1].handle_left = (end - width * d1).to_array();
            }
        }
        let mut out = self.rebuild(points, false, resolution);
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
        return (p.lerp(q, t), Vec3::ZERO);
    }
    let h = Vec3::from_array(a.handle_right);
    let k = Vec3::from_array(b.handle_left);
    let middle = h.lerp(k, t);
    let left = p.lerp(h, t).lerp(middle, t);
    let right = middle.lerp(k.lerp(q, t), t);
    (left.lerp(right, t), right - left)
}
