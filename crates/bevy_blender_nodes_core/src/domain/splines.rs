//! Curve attributes stay with each spline through joins, copies and sorting.
//! Columns on the point domain index control points, never tessellation samples.

mod edits;

use super::{Arc, AttrColumn, AttrDomainIr as Domain, AttrValue, GeoData, PointTable, Vec3};
use crate::curves::ops::{CurveType, evaluate_spline_keeping_handles};
use crate::domain::AttributeMap;
use crate::domain::FieldCtx;
use crate::{EvaluatedSpline, hash_uint2};

impl GeoData {
    /// Edits splines in their original field context, including inline instance references.
    /// Returning `None` preserves an unselected spline and its control point attributes.
    #[must_use]
    pub fn map_splines(
        self,
        mut edit: impl FnMut(&FieldCtx<'_>, usize, &EvaluatedSpline) -> Option<EvaluatedSpline>,
    ) -> Self {
        self.map_inline_geometry(|mut geo| {
            if let Some(curve) = &geo.curves {
                let fields = geo.fields();
                let splines = curve
                    .splines
                    .iter()
                    .enumerate()
                    .map(|(i, spline)| edit(&fields, i, spline).unwrap_or_else(|| spline.clone()))
                    .collect();
                geo.curves = Some(Arc::new(curve.with_splines(splines)));
            }
            geo
        })
    }

    /// Position for a mesh element, cloud point, curve control or spline centroid.
    pub fn domain_position(&self, domain: Domain, i: usize) -> Vec3 {
        match domain {
            Domain::Curve => self.spline_at(domain, i).map_or(Vec3::ZERO, |s| {
                (0..s.control_point_count)
                    .map(|j| s.control_position(j))
                    .sum::<Vec3>()
                    / s.control_point_count.max(1) as f32
            }),
            Domain::Point if self.points.is_empty() && self.curves.is_some() => self
                .control_at(i)
                .map_or(Vec3::ZERO, |(s, j)| s.control_position(j)),
            _ => self.points.domain_position(domain, i),
        }
    }

    /// Radius for a cloud point or curve control, averaged on the spline domain.
    pub fn domain_radius(&self, domain: Domain, i: usize) -> f32 {
        match domain {
            Domain::Curve => self
                .spline_at(domain, i)
                .map_or(0., EvaluatedSpline::mean_radius),
            Domain::Point if self.points.is_empty() && self.curves.is_some() => self
                .control_at(i)
                .map_or(0., |(spline, point)| spline.control_radius(point)),
            Domain::Point if self.points.is_point_cloud => {
                if let Some(column) = self.points.attributes.column(Domain::Point, "radius") {
                    column.get(i).as_f32()
                } else {
                    self.points.radii.get(i).copied().unwrap_or(0.)
                }
            }
            _ => self.points.radii.get(i).copied().unwrap_or(0.),
        }
    }

    /// Number of elements when evaluating attributes on one component.
    pub fn attribute_domain_len(&self, domain: Domain) -> usize {
        if domain == Domain::Point
            && self.points.is_empty()
            && let Some(curve) = &self.curves
        {
            return curve.control_point_count();
        }
        self.domain_len(domain)
    }

    /// The curve's control points as a point table: their positions, and every spline
    /// attribute read on the point domain (a curve value repeats on its points).
    pub(crate) fn curve_control_table(&self) -> Option<PointTable> {
        let curve = self.curves.as_ref()?;
        let mut table = PointTable {
            is_point_cloud: true,
            ..PointTable::default()
        };
        for spline in &curve.splines {
            let start = table.positions.len();
            table.positions.extend_from_slice(&spline.control_positions);
            spline.append_attributes(&mut table, start);
        }
        Some(table)
    }

    pub(crate) fn control_at(&self, i: usize) -> Option<(&EvaluatedSpline, usize)> {
        self.indexed_control(i)
            .map(|(_, spline, point)| (spline, point))
    }

    pub(super) fn control_id(&self, i: usize) -> Option<i32> {
        let (spline, point) = self.control_at(i)?;
        match spline.attributes.column(Domain::Point, "id")? {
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
            Domain::Curve => self
                .spline_at(domain, i)
                .and_then(|spline| spline.attribute(name, None)),
            Domain::Point if self.points.is_empty() && self.curves.is_some() => self
                .control_at(i)
                .and_then(|(spline, j)| spline.attribute(name, Some(j))),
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
            // Other built-in attributes are written on their own domain and in their own type,
            // or not at all.
            if matches!(name, "radius" | "tilt") {
                if let (Domain::Point, AttrColumn::Float(values)) = (domain, col) {
                    let values = values[start..start + spline.control_point_count].to_vec();
                    if name == "radius" {
                        spline.has_radius = true;
                        spline.control_radii = values;
                    } else {
                        spline.control_tilts = values;
                    }
                    evaluate_spline_keeping_handles(spline);
                }
                start += spline.control_point_count;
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
        amount: &impl Fn(&FieldCtx<'_>, usize) -> Option<i32>,
    ) -> Self {
        let Some(curve) = &self.curves else {
            return Self::default();
        };
        let mut splines = Vec::new();
        let fields = self.fields();
        for (i, spline) in curve.splines.iter().enumerate() {
            for member in 0..amount(&fields, i).unwrap_or_default() {
                let mut copy = spline.clone();
                copy.set_member(Domain::Curve, name, member);
                splines.push(copy);
            }
        }
        Self::from_curves(Arc::new(curve.with_splines(splines)))
    }

    pub(super) fn duplicate_control_points(
        &self,
        name: Option<&str>,
        amount: &impl Fn(&FieldCtx<'_>, usize) -> Option<i32>,
    ) -> Self {
        let Some(curve) = &self.curves else {
            return Self::default();
        };
        let mut splines = Vec::new();
        let mut start = 0;
        let fields = self.fields();
        for spline in &curve.splines {
            for j in 0..spline.control_point_count {
                for member in 0..amount(&fields, start + j).unwrap_or_default() {
                    let mut copy = EvaluatedSpline::from_polyline(
                        vec![spline.control_position(j)],
                        vec![spline.control_radius(j)],
                        vec![spline.control_tilt(j)],
                        false,
                    );
                    copy.has_radius = spline.has_radius;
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
        Self::from_curves(Arc::new(curve.with_splines(splines)))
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
        result.has_radius = self.has_radius;
        for (key, col) in &self.attributes {
            let values = if key.0 == Domain::Point {
                self.evaluated_column(col)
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
        result.has_radius = self.has_radius;
        for (key, col) in &self.attributes {
            let values = if key.0 == Domain::Point {
                // As in Blender through the evaluated points, so integers round twice.
                let evaluated = self.evaluated_column(col);
                let count = evaluated.len().max(1);
                evaluated.interpolate_controls(n, |i| {
                    let (left, t) = self.sample_segment(factor(i) * self.total_length);
                    (left % count, (left + 1) % count, t)
                })
            } else {
                col.clone()
            };
            result.attributes.insert(key.clone(), values);
        }
        result
    }

    /// The control points on both sides of an evaluated point and its place between them.
    fn control_location(&self, sample: usize) -> (usize, usize, f32) {
        let n = self.control_point_count.max(1);
        let offsets = &self.eval_offsets;
        // Segments between vector handles have one evaluated point, the others `resolution_u`.
        if self.curve_type == CurveType::Bezier
            && offsets.len() == n + 1
            && offsets[n] == self.evaluated_point_count()
        {
            let segment = offsets.partition_point(|&o| o <= sample).clamp(1, n) - 1;
            let step = 1.0 / (offsets[segment + 1] - offsets[segment]).max(1) as f32;
            let t = (sample - offsets[segment]) as f32 * step;
            return (segment, (segment + 1) % n, t);
        }
        let segments = n - usize::from(!self.cyclic);
        let position = sample as f32 * segments as f32 / (self.polyline.len() - 1).max(1) as f32;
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

    fn control_position(&self, point: usize) -> Vec3 {
        if self.curve_type == CurveType::Nurbs {
            let position = self.control_positions.get(point);
            position.copied().unwrap_or(Vec3::ZERO)
        } else {
            self.polyline[self.control_sample(point)]
        }
    }

    fn control_tilt(&self, point: usize) -> f32 {
        if self.curve_type == CurveType::Nurbs {
            self.control_tilts.get(point).copied().unwrap_or(0.0)
        } else {
            self.tilts[self.control_sample(point)]
        }
    }

    /// Radius at a control point, zero without the attribute.
    fn control_radius(&self, point: usize) -> f32 {
        if self.curve_type == CurveType::Nurbs {
            self.control_radii.get(point).copied().unwrap_or(0.0)
        } else {
            self.radii[self.control_sample(point)]
        }
    }

    /// Radius of the control points on average, which is its value on the curve domain.
    fn mean_radius(&self) -> f32 {
        let radii = (0..self.control_point_count).map(|i| self.control_radius(i));
        radii.sum::<f32>() / self.control_point_count.max(1) as f32
    }

    fn attribute(&self, name: &str, point: Option<usize>) -> Option<AttrValue> {
        if let Some(col) = self.attributes.column(Domain::Curve, name) {
            return Some(col.get(0));
        }
        if name == "cyclic" {
            return Some(AttrValue::Bool(self.cyclic));
        }
        if name == "radius" {
            let radius = point.map_or_else(|| self.mean_radius(), |i| self.control_radius(i));
            return Some(AttrValue::Float(radius));
        }
        if name == "tilt" && !self.attributes.has_column(Domain::Point, name) {
            let tilt = |i| self.control_tilt(i);
            return Some(AttrValue::Float(point.map_or_else(
                || {
                    (0..self.control_point_count).map(tilt).sum::<f32>()
                        / self.control_point_count.max(1) as f32
                },
                tilt,
            )));
        }
        let col = self.attributes.column(Domain::Point, name)?;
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
            if *domain == Domain::Curve && matches!(name.as_str(), "resolution" | "cyclic") {
                continue;
            }
            let column = points
                .attributes
                .entry((Domain::Point, name.clone()))
                .or_insert_with(|| col.zeros_like(start));
            let values = if *domain == Domain::Curve {
                col.gather(&vec![0; count])
            } else {
                let evaluated = self.evaluated_column(col);
                let per_sample = (count / self.evaluated_point_count().max(1)).max(1);
                let last = evaluated.len().saturating_sub(1);
                let rows: Vec<usize> = (0..count).map(|i| (i / per_sample).min(last)).collect();
                evaluated.gather(&rows)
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

impl EvaluatedSpline {
    /// Blender's `interpolate_to_evaluated`: control-point values on the evaluated points.
    /// Catmull-Rom and NURBS splines use their own basis, which can overshoot; integers round
    /// and booleans need half the weight, like Blender's `mix4`. Other spline types and value
    /// types mix linearly between control points.
    fn evaluated_column(&self, col: &AttrColumn) -> AttrColumn {
        use crate::curves::ops::{
            interpolate_point_f32_to_evaluated, interpolate_point_vec3_to_evaluated,
        };
        let count = self.evaluated_point_count();
        let own_basis = matches!(self.curve_type, CurveType::CatmullRom | CurveType::Nurbs);
        if !own_basis && count == self.control_point_count {
            return col.clone();
        }
        let linear = || col.interpolate_controls(count, |i| self.control_location(i));
        if !own_basis {
            return linear();
        }
        let numbers = |values: Vec<f32>| interpolate_point_f32_to_evaluated(self, &values);
        match col {
            AttrColumn::Float(v) => AttrColumn::Float(numbers(v.clone())),
            AttrColumn::Int(v) => AttrColumn::Int(
                numbers(v.iter().map(|&x| x as f32).collect())
                    .into_iter()
                    .map(|x| x.round() as i32)
                    .collect(),
            ),
            AttrColumn::Bool(v) => AttrColumn::Bool(
                numbers(v.iter().map(|&b| f32::from(u8::from(b))).collect())
                    .into_iter()
                    .map(|x| x >= 0.5)
                    .collect(),
            ),
            AttrColumn::Vec3(v) => AttrColumn::Vec3(interpolate_point_vec3_to_evaluated(self, v)),
            AttrColumn::Color(v) => {
                let channel = |k: usize| numbers(v.iter().map(|c| c[k]).collect());
                let [r, g, b, a] = [channel(0), channel(1), channel(2), channel(3)];
                AttrColumn::Color((0..r.len()).map(|i| [r[i], g[i], b[i], a[i]]).collect())
            }
            AttrColumn::Quat(_) | AttrColumn::Mat4(_) => linear(),
        }
    }
}

impl AttrColumn {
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
                rows.map(|(a, b, t)| {
                    let number = |i: usize| f32::from(u8::from(v[i]));
                    mix(number(a), number(b), t) >= 0.5
                })
                .collect(),
            ),
            Self::Vec3(v) => Self::Vec3(
                rows.map(|(a, b, t)| crate::curves::mix_vec3(v[a], v[b], t))
                    .collect(),
            ),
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
