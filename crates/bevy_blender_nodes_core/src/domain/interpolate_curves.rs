//! `GeometryNodeInterpolateCurves`: child curves blended from the nearest guide curves.

use super::{AttrColumn, AttrDomainIr as Domain, AttrValue, GeoData};
use crate::EvaluatedSpline;
use crate::curves::ops::CurveType;
use crate::domain::AttributeMap;
use crate::domain::FieldCtx;
use bevy_math::{Mat3, Quat, Vec3};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Weighted guides of one child curve.
type Neighbors = Vec<(usize, f32)>;

/// `up` and `group` fields of the guides or the points.
type UpAndGroup = (Vec3, i32);

/// Where along one guide the points of a child curve read from.
enum Samples {
    /// Guides of a group with equal point counts are blended point by point.
    Direct(usize),
    /// `(segment, factor)` at equal arc lengths.
    ByLength(Vec<(usize, f32)>),
    /// A guide with a single point.
    Single(usize),
}

impl Samples {
    fn len(&self) -> usize {
        match self {
            Self::Direct(n) | Self::Single(n) => *n,
            Self::ByLength(samples) => samples.len(),
        }
    }

    fn by_length(positions: &[Vec3], count: usize) -> Self {
        let mut lengths = Vec::with_capacity(positions.len());
        let mut total = 0.0;
        for pair in positions.windows(2) {
            total += pair[0].distance(pair[1]);
            lengths.push(total);
        }
        if lengths.is_empty() {
            return Self::Single(count);
        }
        let step = if count > 1 {
            total / (count - 1) as f32
        } else {
            0.0
        };
        let samples = (0..count)
            .map(|i| {
                let at = i as f32 * step;
                let segment = lengths.partition_point(|&l| l < at).min(lengths.len() - 1);
                let start = segment.checked_sub(1).map_or(0.0, |s| lengths[s]);
                let span = lengths[segment] - start;
                let factor = if span > 0.0 {
                    ((at - start) / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (segment, factor)
            })
            .collect();
        Self::ByLength(samples)
    }
}

/// Weighted nearest guides of `root` among `guides`, given as `(index, root position)`.
fn neighbors(root: Vec3, guides: &[(usize, Vec3)], max: usize) -> Neighbors {
    let mut nearest: Vec<(usize, f32)> =
        guides.iter().map(|&(i, p)| (i, p.distance(root))).collect();
    nearest.sort_by(|a, b| a.1.total_cmp(&b.1));
    // One extra guide of weight zero keeps the transition between guides smooth.
    let extra = guides.len() > max;
    nearest.truncate(max.saturating_add(usize::from(extra)));
    let farthest = nearest.last().map_or(0.0, |n| n.1);
    if extra && farthest == 0.0 {
        return vec![(nearest[0].0, 1.0)];
    }
    let mut weighted: Neighbors = nearest
        .into_iter()
        .map(|(i, distance)| {
            let top = if extra { farthest - distance } else { 1.0 };
            (i, top / distance.max(0.000_001))
        })
        .filter(|n| n.1 > 0.0)
        .collect();
    let total: f32 = weighted.iter().map(|n| n.1).sum();
    if total > 0.0 {
        for n in &mut weighted {
            n.1 /= total;
        }
    }
    weighted
}

/// Blender's `rotation_between_vecs_to_mat3`, including its parallel cases.
fn rotation_between(from: Vec3, to: Vec3) -> Mat3 {
    if from == to {
        return Mat3::IDENTITY;
    }
    let axis = from.cross(to);
    let (sine, cosine) = (axis.length(), from.dot(to));
    if sine > f32::EPSILON {
        Mat3::from_axis_angle(axis / sine, sine.atan2(cosine))
    } else if cosine > 0.0 {
        Mat3::IDENTITY
    } else {
        -Mat3::IDENTITY
    }
}

/// Weighted blend of attribute values of one type. Rotations and matrices take the
/// value with the largest weight.
fn mix(values: &[(AttrValue, f32)], like: AttrValue) -> AttrValue {
    let float = || values.iter().map(|&(v, w)| v.as_f32() * w).sum::<f32>();
    let heaviest = || {
        values
            .iter()
            .fold(None::<(AttrValue, f32)>, |best, &(v, w)| {
                if best.is_some_and(|b| b.1 >= w) {
                    best
                } else {
                    Some((v, w))
                }
            })
    };
    match like {
        AttrValue::Float(_) => AttrValue::Float(float()),
        AttrValue::Int(_) => AttrValue::Int(float().round() as i32),
        AttrValue::Bool(_) => AttrValue::Bool(float() >= 0.5),
        AttrValue::Vec3(_) => AttrValue::Vec3(values.iter().map(|&(v, w)| v.as_vec3() * w).sum()),
        AttrValue::Color(_) => AttrValue::Color(std::array::from_fn(|c| {
            values
                .iter()
                .map(|&(v, w)| match v {
                    AttrValue::Color(color) => color[c] * w,
                    _ => 0.0,
                })
                .sum()
        })),
        AttrValue::Quat(_) => heaviest().map_or(AttrValue::Quat(Quat::IDENTITY), |v| v.0),
        AttrValue::Mat4(_) => heaviest().map_or(like, |v| v.0),
    }
}

/// Column of `values`, which all have the type of the first.
fn column(values: &[AttrValue]) -> Option<AttrColumn> {
    Some(match values.first()? {
        AttrValue::Float(_) => AttrColumn::Float(values.iter().map(|v| v.as_f32()).collect()),
        AttrValue::Int(_) => AttrColumn::Int(values.iter().map(|v| v.as_i32()).collect()),
        AttrValue::Bool(_) => AttrColumn::Bool(values.iter().map(|v| v.as_bool()).collect()),
        AttrValue::Vec3(_) => AttrColumn::Vec3(values.iter().map(|v| v.as_vec3()).collect()),
        AttrValue::Color(_) => AttrColumn::Color(
            values
                .iter()
                .map(|v| match v {
                    AttrValue::Color(c) => *c,
                    _ => [0.0; 4],
                })
                .collect(),
        ),
        AttrValue::Quat(_) => AttrColumn::Quat(
            values
                .iter()
                .map(|v| match v {
                    AttrValue::Quat(q) => *q,
                    _ => Quat::IDENTITY,
                })
                .collect(),
        ),
        AttrValue::Mat4(_) => AttrColumn::Mat4(values.iter().map(|v| v.as_mat4()).collect()),
    })
}

struct Guides<'a> {
    splines: &'a [EvaluatedSpline],
    up: Vec<Vec3>,
}

/// One child curve being built.
struct Child<'a> {
    guides: &'a Guides<'a>,
    neighbors: Neighbors,
    samples: Vec<Samples>,
    count: usize,
}

impl<'a> Child<'a> {
    fn new(guides: &'a Guides<'a>, neighbors: Neighbors, uniform: Option<usize>) -> Self {
        let weighted = || {
            let sum: f32 = neighbors
                .iter()
                .map(|&(g, w)| w * guides.splines[g].control_point_count as f32)
                .sum();
            (sum.round() as usize).max(1)
        };
        let count = if neighbors.is_empty() {
            1
        } else {
            uniform.unwrap_or_else(weighted)
        };
        let samples = neighbors
            .iter()
            .map(|&(g, _)| {
                if uniform.is_some() {
                    Samples::Direct(count)
                } else {
                    Samples::by_length(&guides.splines[g].control_positions, count)
                }
            })
            .collect();
        Self {
            guides,
            neighbors,
            samples,
            count,
        }
    }

    fn weighted(&self) -> impl Iterator<Item = (&'a EvaluatedSpline, usize, f32, &Samples)> {
        self.neighbors
            .iter()
            .zip(&self.samples)
            .map(|(&(g, w), samples)| (&self.guides.splines[g], g, w, samples))
    }

    fn positions(&self, root: Vec3, up: Vec3) -> Vec<Vec3> {
        let mut positions = vec![root; self.count];
        for (spline, guide, weight, samples) in self.weighted() {
            let source = &spline.control_positions;
            let guide_root = source[0];
            let rotation = rotation_between(self.guides.up[guide], up);
            for (i, position) in positions.iter_mut().enumerate().take(samples.len()) {
                let relative = match samples {
                    Samples::Direct(_) => source[i] - guide_root,
                    // Blender adds the root itself for single point guides.
                    Samples::Single(_) => guide_root,
                    Samples::ByLength(at) => {
                        let (segment, factor) = at[i];
                        source[segment].lerp(source[segment + 1], factor) - guide_root
                    }
                };
                *position += rotation * relative * weight;
            }
        }
        positions
    }

    /// Blends a per point value of the guides at every child point.
    fn point_values(
        &self,
        value: impl Fn(&EvaluatedSpline, usize) -> AttrValue,
        like: AttrValue,
    ) -> Vec<AttrValue> {
        (0..self.count)
            .map(|i| {
                let values: Vec<_> = self
                    .weighted()
                    .map(|(spline, _, weight, samples)| {
                        let sampled = match samples {
                            Samples::Direct(_) => value(spline, i),
                            Samples::Single(_) => value(spline, 0),
                            Samples::ByLength(at) => {
                                let (segment, factor) = at[i];
                                let (a, b) = (value(spline, segment), value(spline, segment + 1));
                                mix(&[(a, 1.0 - factor), (b, factor)], like)
                            }
                        };
                        (sampled, weight)
                    })
                    .collect();
                mix(&values, like)
            })
            .collect()
    }

    /// Blends a per curve value of the guides.
    fn curve_value(
        &self,
        value: impl Fn(&EvaluatedSpline) -> Option<AttrValue>,
        like: AttrValue,
    ) -> AttrValue {
        let values: Vec<_> = self
            .weighted()
            .map(|(spline, _, weight, _)| (value(spline).unwrap_or(like), weight))
            .collect();
        mix(&values, like)
    }

    fn radius(spline: &EvaluatedSpline, i: usize) -> AttrValue {
        AttrValue::Float(spline.control_radii.get(i).copied().unwrap_or(0.0))
    }

    fn tilt(spline: &EvaluatedSpline, i: usize) -> AttrValue {
        AttrValue::Float(spline.control_tilts.get(i).copied().unwrap_or(0.0))
    }

    fn spline(&self, root: Vec3, up: Vec3, names: &Names) -> EvaluatedSpline {
        let floats = |values: Vec<AttrValue>| values.iter().map(|v| v.as_f32()).collect();
        let zero = AttrValue::Float(0.0);
        let cyclic = self.curve_value(|s| Some(AttrValue::Bool(s.cyclic)), AttrValue::Bool(false));
        let mut spline = EvaluatedSpline::from_polyline(
            self.positions(root, up),
            floats(self.point_values(Self::radius, zero)),
            floats(self.point_values(Self::tilt, zero)),
            cyclic.as_bool(),
        );
        spline.has_radius = names.radius;
        spline.curve_type = CurveType::CatmullRom;
        if !self.neighbors.is_empty() {
            let resolution = self.curve_value(
                |s| Some(AttrValue::Int(s.resolution_u as i32)),
                AttrValue::Int(12),
            );
            spline.resolution_u = resolution.as_i32().max(1) as u32;
        }
        for ((domain, name), like) in &names.guide {
            let key = (*domain, name.clone());
            let read = |s: &EvaluatedSpline, i: usize| {
                s.attributes
                    .column(*domain, name.as_str())
                    .map_or(*like, |c| c.get(i))
            };
            let values = if *domain == Domain::Curve {
                vec![self.curve_value(|s| Some(read(s, 0)), *like)]
            } else {
                self.point_values(read, *like)
            };
            if let Some(values) = column(&values) {
                spline.attributes.insert(key, values);
            }
        }
        spline.recompute_evaluation();
        spline
    }
}

/// Guide attributes to blend, with one value giving the type of each.
struct Names {
    /// Whether the guides have a radius.
    radius: bool,
    guide: BTreeMap<(Domain, String), AttrValue>,
}

impl Names {
    fn new(splines: &[EvaluatedSpline]) -> Self {
        let guide = splines
            .iter()
            .flat_map(|s| &s.attributes)
            .filter(|((_, name), column)| {
                !matches!(name.as_str(), "position" | "radius" | "tilt") && !column.is_empty()
            })
            .map(|(key, column)| (key.clone(), column.get(0)))
            .collect();
        let radius = splines.iter().any(|spline| spline.has_radius);
        Self { radius, guide }
    }
}

impl GeoData {
    /// Interpolates one Catmull-Rom curve per point of `points` from the guide curves
    /// of `self`. `guide` is evaluated per curve and `point` per point. The closest
    /// guide of each child is stored in the curve attributes `outputs`.
    #[must_use]
    pub fn interpolate_curves(
        &self,
        points: &Self,
        guide: impl Fn(&FieldCtx<'_>, usize) -> UpAndGroup,
        point: impl Fn(&FieldCtx<'_>, usize) -> UpAndGroup,
        max_neighbors: i32,
        outputs: [&str; 2],
    ) -> Self {
        let table = points.cloud_points().or_else(|| points.mesh_points());
        let (Some(curve), Some(table)) = (self.curves.as_ref(), table) else {
            return Self::default();
        };
        if curve.splines.is_empty() || table.is_empty() {
            return Self::default();
        }
        let guide_context = Self::from_curves(Arc::clone(curve));
        let point_context = Self {
            points: table.clone(),
            ..Self::default()
        };
        let mut groups = BTreeMap::<i32, Vec<(usize, Vec3)>>::new();
        let mut up = Vec::with_capacity(curve.splines.len());
        let guide_context_fields = guide_context.fields();
        for (i, spline) in curve.splines.iter().enumerate() {
            let (guide_up, group) = guide(&guide_context_fields, i);
            up.push(guide_up.normalize_or_zero());
            if let Some(&root) = spline.control_positions.first() {
                groups.entry(group).or_default().push((i, root));
            }
        }
        let uniform: BTreeMap<i32, usize> = groups
            .iter()
            .filter_map(|(&group, members)| {
                let mut counts = members
                    .iter()
                    .map(|&(i, _)| curve.splines[i].control_point_count);
                let first = counts.next()?;
                counts.all(|n| n == first).then_some((group, first))
            })
            .collect();
        let guides = Guides {
            splines: &curve.splines,
            up,
        };
        let names = Names::new(&curve.splines);
        let guide_names: BTreeSet<&String> = names.guide.keys().map(|(_, name)| name).collect();
        let carried: Vec<_> = table
            .attributes
            .iter()
            .filter(|((domain, name), _)| {
                *domain == Domain::Point
                    && !guide_names.contains(name)
                    && !matches!(name.as_str(), "position" | "radius")
            })
            .collect();
        let max = max_neighbors.max(1) as usize;
        let point_context_fields = point_context.fields();
        let splines = (0..table.len())
            .map(|i| {
                let (point_up, group) = point(&point_context_fields, i);
                let root = table.positions[i];
                let near = groups
                    .get(&group)
                    .map_or_else(Vec::new, |members| neighbors(root, members, max));
                let closest = near.iter().fold(
                    (0, 0.0),
                    |best, &(g, w)| {
                        if w > best.1 { (g, w) } else { best }
                    },
                );
                let child = Child::new(&guides, near, uniform.get(&group).copied());
                let mut spline = child.spline(root, point_up.normalize_or_zero(), &names);
                for ((_, name), column) in &carried {
                    spline
                        .attributes
                        .insert((Domain::Curve, name.clone()), column.gather(&[i]));
                }
                let [index_name, weight_name] = outputs;
                spline.attributes.insert(
                    (Domain::Curve, index_name.to_string()),
                    AttrColumn::Int(vec![closest.0 as i32]),
                );
                spline.attributes.insert(
                    (Domain::Curve, weight_name.to_string()),
                    AttrColumn::Float(vec![closest.1]),
                );
                spline
            })
            .collect();
        Self {
            curves: Some(Arc::new(curve.with_splines(splines))),
            bundle: self.bundle.clone(),
            ..Self::default()
        }
    }
}
