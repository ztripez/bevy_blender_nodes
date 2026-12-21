//! Curve attributes stay with each spline through joins, copies and sorting.
//! Columns on the point domain index control points, never tessellation samples.

mod edits;

use super::{
    Arc, AttrColumn, AttrDomainIr as Domain, AttrValue, EvaluatedCurve, GeoData, PointTable, Vec3,
};
use crate::{EvaluatedSpline, curves::ops::CurveType, hash_uint2};

impl GeoData {
    /// Edits splines in their original field context, including inline instance references.
    /// Returning `None` preserves an unselected spline and its control point attributes.
    #[must_use]
    pub fn map_splines(
        self,
        mut edit: impl FnMut(&Self, usize, &EvaluatedSpline) -> Option<EvaluatedSpline>,
    ) -> Self {
        self.map_inline_geometry(|mut geo| {
            if let Some(curve) = &geo.curves {
                let splines = curve
                    .splines
                    .iter()
                    .enumerate()
                    .map(|(i, spline)| edit(&geo, i, spline).unwrap_or_else(|| spline.clone()))
                    .collect();
                geo.curves = Some(Arc::new(EvaluatedCurve { splines }));
            }
            geo
        })
    }

    /// Position for a mesh element, cloud point, curve control or spline centroid.
    pub fn domain_position(&self, domain: Domain, i: usize) -> Vec3 {
        match domain {
            Domain::Curve if self.curves.is_some() => {
                self.spline_at(domain, i).map_or(Vec3::ZERO, |s| {
                    (0..s.control_point_count)
                        .map(|j| {
                            if s.curve_type == CurveType::Nurbs {
                                s.control_positions.get(j).copied().unwrap_or(Vec3::ZERO)
                            } else {
                                s.polyline[s.control_sample(j)]
                            }
                        })
                        .sum::<Vec3>()
                        / s.control_point_count.max(1) as f32
                })
            }
            Domain::Point if self.points.is_empty() && self.curves.is_some() => {
                self.control_at(i).map_or(Vec3::ZERO, |(s, j)| {
                    if s.curve_type == CurveType::Nurbs {
                        s.control_positions.get(j).copied().unwrap_or(Vec3::ZERO)
                    } else {
                        s.polyline[s.control_sample(j)]
                    }
                })
            }
            Domain::Curve | Domain::Point
                if self.points.is_empty()
                    && self.curves.is_none()
                    && self.grease_pencil.is_some() =>
            {
                self.grease_pencil
                    .as_deref()
                    .and_then(|gp| gp.domain_position(domain, i))
                    .unwrap_or(Vec3::ZERO)
            }
            _ => self.points.domain_position(domain, i),
        }
    }

    /// Radius for a cloud point or curve control, averaged on the spline domain.
    pub fn domain_radius(&self, domain: Domain, i: usize) -> f32 {
        match domain {
            Domain::Curve => self.spline_at(domain, i).map_or(1., |s| {
                (0..s.control_point_count)
                    .map(|j| {
                        if s.curve_type == CurveType::Nurbs {
                            s.control_radii.get(j).copied().unwrap_or(1.0)
                        } else {
                            s.radii[s.control_sample(j)]
                        }
                    })
                    .sum::<f32>()
                    / s.control_point_count.max(1) as f32
            }),
            Domain::Point if self.points.is_empty() && self.curves.is_some() => {
                self.control_at(i).map_or(1., |(s, j)| {
                    if s.curve_type == CurveType::Nurbs {
                        s.control_radii.get(j).copied().unwrap_or(1.0)
                    } else {
                        s.radii[s.control_sample(j)]
                    }
                })
            }
            Domain::Point if self.points.is_point_cloud => {
                if let Some(column) = self
                    .points
                    .attributes
                    .get(&(Domain::Point, "radius".to_owned()))
                {
                    column.get(i).as_f32()
                } else {
                    self.points.radii.get(i).copied().unwrap_or(0.01)
                }
            }
            _ => self.points.radii.get(i).copied().unwrap_or(1.),
        }
    }

    /// Number of elements when evaluating attributes on one component.
    pub fn attribute_domain_len(&self, domain: Domain) -> usize {
        if domain == Domain::Point && self.points.is_empty() {
            if let Some(curve) = &self.curves {
                return curve.control_point_count();
            }
            if let Some(gp) = &self.grease_pencil {
                return gp.point_count();
            }
        }
        self.domain_len(domain)
    }

    pub(crate) fn control_at(&self, i: usize) -> Option<(&EvaluatedSpline, usize)> {
        self.indexed_control(i)
            .map(|(_, spline, point)| (spline, point))
    }

    pub(super) fn control_id(&self, i: usize) -> Option<i32> {
        let (spline, point) = self.control_at(i)?;
        match spline.attributes.get(&(Domain::Point, "id".into()))? {
            AttrColumn::Int(ids) => ids.get(point).copied(),
            _ => None,
        }
    }

    /// Read a named attribute in a mesh, cloud, spline, control or instance field context.
    pub fn attr_on_domain(&self, domain: Domain, name: &str, i: usize) -> AttrValue {
        let value = match domain {
            Domain::Instance => self
                .instances
                .get(i)
                .and_then(|item| item.attributes.get(name).copied()),
            Domain::Layer => self
                .grease_pencil
                .as_deref()
                .map(|gp| gp.layer_attr(name, i)),
            Domain::Curve if self.curves.is_some() => self
                .spline_at(domain, i)
                .and_then(|spline| spline.attribute(name, None)),
            Domain::Curve if self.grease_pencil.is_some() => self
                .grease_pencil
                .as_deref()
                .and_then(|gp| gp.attr_on_drawing(domain, name, i)),
            Domain::Point if self.points.is_empty() && self.curves.is_some() => self
                .control_at(i)
                .and_then(|(spline, j)| spline.attribute(name, Some(j))),
            Domain::Point
                if self.points.is_empty()
                    && self.curves.is_none()
                    && self.grease_pencil.is_some() =>
            {
                self.grease_pencil
                    .as_deref()
                    .and_then(|gp| gp.attr_on_drawing(domain, name, i))
            }
            _ => return self.points.attr_on_domain(domain, name, i),
        };
        value.unwrap_or(AttrValue::Float(0.))
    }

    pub(super) fn store_spline_attribute(&mut self, domain: Domain, name: &str, col: &AttrColumn) {
        let Some(curve) = &mut self.curves else {
            return;
        };
        let mut start = 0;
        for spline in &mut Arc::make_mut(curve).splines {
            // Blender reserves id for the point domain of a curve.
            if domain == Domain::Curve && name == "id" {
                continue;
            }
            let count = if domain == Domain::Curve {
                1
            } else {
                spline.control_point_count
            };
            let indices = (start..start + count).collect::<Vec<_>>();
            spline.attributes.retain(|(_, key), _| key != name);
            spline
                .attributes
                .insert((domain, name.to_owned()), col.gather(&indices));
            start += count;
        }
    }

    pub(super) fn duplicate_splines(
        &self,
        name: Option<&str>,
        amount: &impl Fn(&Self, usize) -> Option<i32>,
    ) -> Self {
        let Some(curve) = &self.curves else {
            return Self::default();
        };
        let mut splines = Vec::new();
        for (i, spline) in curve.splines.iter().enumerate() {
            for member in 0..amount(self, i).unwrap_or_default() {
                let mut copy = spline.clone();
                copy.set_member(Domain::Curve, name, member);
                splines.push(copy);
            }
        }
        Self::from_curves(Arc::new(EvaluatedCurve { splines }))
    }

    pub(super) fn duplicate_control_points(
        &self,
        name: Option<&str>,
        amount: &impl Fn(&Self, usize) -> Option<i32>,
    ) -> Self {
        let Some(curve) = &self.curves else {
            return Self::default();
        };
        let mut splines = Vec::new();
        let mut start = 0;
        for spline in &curve.splines {
            for j in 0..spline.control_point_count {
                let sample = spline.control_sample(j);
                for member in 0..amount(self, start + j).unwrap_or_default() {
                    let mut copy = EvaluatedSpline::from_polyline(
                        vec![spline.polyline[sample]],
                        vec![spline.radii[sample]],
                        vec![spline.tilts[sample]],
                        false,
                    );
                    for (key, col) in &spline.attributes {
                        let source = if key.0 == Domain::Point { j } else { 0 };
                        copy.attributes.insert(key.clone(), col.gather(&[source]));
                    }
                    copy.set_member(Domain::Point, name, member);
                    splines.push(copy);
                }
            }
            start += spline.control_point_count;
        }
        Self::from_curves(Arc::new(EvaluatedCurve { splines }))
    }
}

impl EvaluatedSpline {
    /// The last sample of a cyclic polyline is an internal closing segment endpoint.
    pub(crate) fn evaluated_point_count(&self) -> usize {
        self.polyline.len() - usize::from(self.cyclic && self.polyline.len() > 1)
    }

    /// Converts the evaluated samples into polyline controls without redistributing them.
    #[must_use]
    pub fn resample_evaluated(&self) -> Self {
        let n = self.evaluated_point_count();
        let mut result = Self::from_polyline(
            self.polyline[..n].to_vec(),
            self.radii[..n].to_vec(),
            self.tilts[..n].to_vec(),
            self.cyclic,
        );
        for (key, col) in &self.attributes {
            let values = if key.0 == Domain::Point && n != self.control_point_count {
                col.interpolate_controls(n, |i| self.control_location(i as f32))
            } else {
                col.clone()
            };
            result.attributes.insert(key.clone(), values);
        }
        result
    }

    /// Blender clamps Count to one. A single sample is the first point.
    #[must_use]
    pub fn resample_count(&self, count: u32) -> Self {
        self.resampled(count.max(1) as usize, 0., 1., self.cyclic)
    }

    /// Blender truncates the number of segments, then redistributes samples uniformly.
    /// Keep Last Segment preserves both endpoints of short splines except for a zero step.
    #[must_use]
    pub fn resample_length(&self, step: f32, keep_last_segment: bool) -> Self {
        let count = if step == 0. {
            1
        } else {
            let segments = (self.total_length / step) as i32;
            segments
                .saturating_add(1)
                .max(if keep_last_segment { 2 } else { 1 }) as u32
        };
        self.resample_count(count)
    }

    pub(crate) fn resampled(&self, n: usize, start: f32, end: f32, cyclic: bool) -> Self {
        let steps = n.saturating_sub(usize::from(!cyclic)).max(1) as f32;
        let factor = |i: usize| start + (end - start) * (i as f32 / steps);
        let mut positions = Vec::with_capacity(n);
        let mut radii = Vec::with_capacity(n);
        let mut tilts = Vec::with_capacity(n);
        for i in 0..n {
            let sample = self.sample_full_factor(factor(i));
            positions.push(sample.position);
            radii.push(sample.radius);
            tilts.push(sample.tilt);
        }
        let mut result = Self::from_polyline(positions, radii, tilts, cyclic);
        for (key, col) in &self.attributes {
            let values = if key.0 == Domain::Point {
                col.interpolate_controls(n, |i| {
                    let (left, t) = self.sample_segment(factor(i) * self.total_length);
                    self.control_location(left as f32 + t)
                })
            } else {
                col.clone()
            };
            result.attributes.insert(key.clone(), values);
        }
        result
    }

    fn control_location(&self, sample: f32) -> (usize, usize, f32) {
        let n = self.control_point_count.max(1);
        let segments = n - usize::from(!self.cyclic);
        let position = sample * segments as f32 / (self.polyline.len() - 1).max(1) as f32;
        let first = position.floor() as usize;
        (first % n, (first + 1) % n, position.fract())
    }

    fn set_member(&mut self, domain: Domain, name: Option<&str>, index: i32) {
        if index > 0
            && let Some(AttrColumn::Int(ids)) =
                self.attributes.get_mut(&(Domain::Point, "id".into()))
        {
            for id in ids {
                *id = hash_uint2(*id as u32, index as u32) as i32;
            }
        }
        if let Some(name) = name {
            self.attributes
                .insert((domain, name.into()), AttrColumn::Int(vec![index]));
        }
    }

    pub(crate) fn control_sample(&self, point: usize) -> usize {
        if self.curve_type != CurveType::Nurbs
            && let Some(&offset) = self.eval_offsets.get(point)
        {
            return offset.min(self.polyline.len().saturating_sub(1));
        }
        let segments = self
            .control_point_count
            .saturating_sub(usize::from(!self.cyclic))
            .max(1);
        point * (self.polyline.len() - 1) / segments
    }

    pub(crate) fn attribute(&self, name: &str, point: Option<usize>) -> Option<AttrValue> {
        if let Some(col) = self.attributes.get(&(Domain::Curve, name.to_owned())) {
            return Some(col.get(0));
        }
        if name == "cyclic" {
            return Some(AttrValue::Bool(self.cyclic));
        }
        if name == "tilt"
            && !self
                .attributes
                .contains_key(&(Domain::Point, name.to_owned()))
        {
            let tilt = |i| {
                if self.curve_type == CurveType::Nurbs {
                    self.control_tilts.get(i).copied().unwrap_or(0.0)
                } else {
                    self.tilts[self.control_sample(i)]
                }
            };
            return Some(AttrValue::Float(point.map_or_else(
                || {
                    (0..self.control_point_count).map(tilt).sum::<f32>()
                        / self.control_point_count.max(1) as f32
                },
                tilt,
            )));
        }
        let col = self.attributes.get(&(Domain::Point, name.to_owned()))?;
        if let Some(i) = point {
            return Some(col.get(i));
        }
        let n = col.len().max(1) as f32;
        Some(match col {
            AttrColumn::Float(values) => AttrValue::Float(values.iter().sum::<f32>() / n),
            AttrColumn::Int(values) => {
                AttrValue::Int((values.iter().map(|&v| v as f32).sum::<f32>() / n).round() as i32)
            }
            AttrColumn::Bool(values) => AttrValue::Bool(values.iter().all(|v| *v)),
            AttrColumn::Vec3(values) => AttrValue::Vec3(values.iter().copied().sum::<Vec3>() / n),
            AttrColumn::Color(values) => AttrValue::Color(std::array::from_fn(|i| {
                values.iter().map(|c| c[i]).sum::<f32>() / n
            })),
            AttrColumn::Quat(values) => {
                let first = values.first().copied().unwrap_or(bevy_math::Quat::IDENTITY);
                AttrValue::Quat(first)
            }
            AttrColumn::Mat4(values) => {
                let mut sum = [0.0_f32; 16];
                for m in values {
                    for (dst, src) in sum.iter_mut().zip(m.to_cols_array()) {
                        *dst += src;
                    }
                }
                for dst in &mut sum {
                    *dst /= n;
                }
                AttrValue::Mat4(bevy_math::Mat4::from_cols_array(&sum))
            }
        })
    }

    pub(crate) fn append_attributes(&self, points: &mut PointTable, start: usize) {
        let count = points.len() - start;
        for ((domain, name), col) in &self.attributes {
            // Curve evaluation settings have no corresponding mesh or point-cloud
            // attribute. Keep them on the spline for subsequent curve operations.
            if *domain == Domain::Curve
                && matches!(name.as_str(), "resolution" | "cyclic" | "material_index")
            {
                continue;
            }
            let column = points
                .attributes
                .entry((Domain::Point, name.clone()))
                .or_insert_with(|| col.zeros_like(start));
            let values = if *domain == Domain::Curve {
                col.gather(&vec![0; count])
            } else if self.curve_type == CurveType::Poly && count == self.control_point_count {
                col.clone()
            } else {
                let eval_n = self.evaluated_point_count().max(1);
                let per_sample = (count / eval_n).max(1);
                let eval_col = col.interpolate_spline(self, eval_n);
                if count == eval_n {
                    eval_col
                } else {
                    let indices: Vec<usize> = (0..count)
                        .map(|i| (i / per_sample).min(eval_n - 1))
                        .collect();
                    eval_col.gather(&indices)
                }
            };
            column.extend_from(&values, count);
        }
        for col in points.attributes.values_mut() {
            let missing = start + count - col.len();
            if missing > 0 {
                col.extend_from(&col.zeros_like(missing), missing);
            }
        }
    }
}

impl AttrColumn {
    fn interpolate_spline(&self, sp: &EvaluatedSpline, eval_n: usize) -> Self {
        use crate::curves::ops::{
            interpolate_point_f32_to_evaluated, interpolate_point_vec3_to_evaluated,
        };
        if sp.control_point_count == 0
            || self.len() != sp.control_point_count
            || !matches!(
                sp.curve_type,
                CurveType::CatmullRom | CurveType::Nurbs | CurveType::Bezier
            )
        {
            return self.interpolate_controls(eval_n, |i| sp.control_location(i as f32));
        }
        let fit = |mut out: Self| {
            if out.len() != eval_n {
                let idx: Vec<usize> = (0..eval_n)
                    .map(|i| i.min(out.len().saturating_sub(1)))
                    .collect();
                out = out.gather(&idx);
            }
            out
        };
        match self {
            Self::Float(v) => fit(Self::Float(interpolate_point_f32_to_evaluated(sp, v))),
            Self::Int(v) => {
                let f: Vec<f32> = v.iter().map(|&x| x as f32).collect();
                fit(Self::Int(
                    interpolate_point_f32_to_evaluated(sp, &f)
                        .into_iter()
                        .map(|x| x.round() as i32)
                        .collect(),
                ))
            }
            Self::Bool(v) => {
                let f: Vec<f32> = v.iter().map(|&b| if b { 1.0 } else { 0.0 }).collect();
                fit(Self::Bool(
                    interpolate_point_f32_to_evaluated(sp, &f)
                        .into_iter()
                        .map(|x| x >= 0.5)
                        .collect(),
                ))
            }
            Self::Vec3(v) => fit(Self::Vec3(interpolate_point_vec3_to_evaluated(sp, v))),
            Self::Color(v) => {
                let rgb: Vec<Vec3> = v.iter().map(|c| Vec3::new(c[0], c[1], c[2])).collect();
                let a: Vec<f32> = v.iter().map(|c| c[3]).collect();
                let rgb_e = interpolate_point_vec3_to_evaluated(sp, &rgb);
                let a_e = interpolate_point_f32_to_evaluated(sp, &a);
                fit(Self::Color(
                    rgb_e
                        .into_iter()
                        .zip(a_e)
                        .map(|(c, alpha)| [c.x, c.y, c.z, alpha])
                        .collect(),
                ))
            }
            Self::Quat(_) | Self::Mat4(_) => {
                self.interpolate_controls(eval_n, |i| sp.control_location(i as f32))
            }
        }
    }

    fn interpolate_controls(
        &self,
        n: usize,
        location: impl Fn(usize) -> (usize, usize, f32),
    ) -> Self {
        let rows = (0..n).map(location);
        let mix = |a: f32, b: f32, t: f32| a * (1. - t) + b * t;
        match self {
            Self::Float(v) => Self::Float(rows.map(|(a, b, t)| mix(v[a], v[b], t)).collect()),
            Self::Int(v) => Self::Int(
                rows.map(|(a, b, t)| mix(v[a] as f32, v[b] as f32, t).round() as i32)
                    .collect(),
            ),
            Self::Bool(v) => Self::Bool(
                rows.map(|(a, b, t)| if t < 0.5 { v[a] } else { v[b] })
                    .collect(),
            ),
            Self::Vec3(v) => Self::Vec3(rows.map(|(a, b, t)| v[a].lerp(v[b], t)).collect()),
            Self::Color(v) => Self::Color(
                rows.map(|(a, b, t)| std::array::from_fn(|j| mix(v[a][j], v[b][j], t)))
                    .collect(),
            ),
            Self::Quat(v) => Self::Quat(rows.map(|(a, b, t)| v[a].slerp(v[b], t)).collect()),
            Self::Mat4(v) => Self::Mat4(
                rows.map(|(a, b, t)| {
                    let ma = v[a].to_cols_array();
                    let mb = v[b].to_cols_array();
                    bevy_math::Mat4::from_cols_array(&std::array::from_fn(|j| mix(ma[j], mb[j], t)))
                })
                .collect(),
            ),
        }
    }
}
