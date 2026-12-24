//! Point cloud edits and conversion of top-level instance fields.
use super::{AttrColumn, AttrDomainIr, AttrValue, GeoData, PointTable};
use crate::domain::FieldCtx;
use bevy_math::Vec3;
use std::collections::BTreeMap;

impl GeoData {
    /// Evaluate all point fields against the unmodified cloud before updating selected radii.
    #[must_use]
    pub fn set_point_radius(self, radius: impl Fn(&FieldCtx<'_>, usize) -> Option<f32>) -> Self {
        self.map_inline_geometry(|geometry| {
            geometry.map_point_components(|mut g| {
                let g_fields = g.fields();
                if g.points.is_point_cloud {
                    let key = (AttrDomainIr::Point, "radius".to_owned());
                    let values = (0..g.points.len())
                        .map(|i| {
                            radius(&g_fields, i)
                                .unwrap_or_else(|| g.domain_radius(AttrDomainIr::Point, i))
                        })
                        .collect();
                    g.points.attributes.remove(&key);
                    g.points.radii = values;
                }
                g
            })
        })
    }

    /// Convert selected outer instances, without realizing their children. Preserve typed
    /// instance attributes on the resulting point domain, including the original IDs.
    #[must_use]
    pub fn instances_to_points(
        &self,
        field: impl Fn(&FieldCtx<'_>, usize) -> Option<(Vec3, f32)>,
    ) -> Self {
        let mut points = PointTable {
            is_point_cloud: true,
            ..Default::default()
        };
        let mut columns = BTreeMap::new();
        let fields = self.fields();
        for (i, instance) in self.instances.iter().enumerate() {
            let Some((position, radius)) = field(&fields, i) else {
                continue;
            };
            let index = points.len();
            points.positions.push(position);
            points.normals.push(Vec3::Z);
            points.radii.push(radius);
            for (name, &value) in &instance.attributes {
                if matches!(
                    name.as_str(),
                    "position" | "radius" | "instance_transform" | ".reference_index"
                ) {
                    continue;
                }
                let col = columns.entry(name.as_str()).or_insert_with(|| match value {
                    AttrValue::Float(_) => AttrColumn::Float(Vec::new()),
                    AttrValue::Int(_) => AttrColumn::Int(Vec::new()),
                    AttrValue::Bool(_) => AttrColumn::Bool(Vec::new()),
                    AttrValue::Vec3(_) => AttrColumn::Vec3(Vec::new()),
                    AttrValue::Color(_) => AttrColumn::Color(Vec::new()),
                    AttrValue::Quat(_) => AttrColumn::Quat(Vec::new()),
                    AttrValue::Mat4(_) => AttrColumn::Mat4(Vec::new()),
                });
                fill_to(col, index);
                match col {
                    AttrColumn::Float(v) => v.push(value.as_f32()),
                    AttrColumn::Int(v) => v.push(value.as_i32()),
                    AttrColumn::Bool(v) => v.push(value.as_bool()),
                    AttrColumn::Vec3(v) => v.push(value.as_vec3()),
                    AttrColumn::Color(v) => v.push(match value {
                        AttrValue::Color(c) => c,
                        _ => value.as_vec3().extend(1.).to_array(),
                    }),
                    AttrColumn::Quat(v) => v.push(value.as_quat()),
                    AttrColumn::Mat4(v) => v.push(value.as_mat4()),
                }
            }
        }
        for (name, mut col) in columns {
            fill_to(&mut col, points.len());
            points
                .attributes
                .insert((AttrDomainIr::Point, name.to_owned()), col);
        }
        Self {
            points,
            ..Default::default()
        }
    }
}

fn fill_to(col: &mut AttrColumn, n: usize) {
    match col {
        AttrColumn::Float(v) => v.resize(n, 0.),
        AttrColumn::Int(v) => v.resize(n, 0),
        AttrColumn::Bool(v) => v.resize(n, false),
        AttrColumn::Vec3(v) => v.resize(n, Vec3::ZERO),
        AttrColumn::Color(v) => v.resize(n, [0.; 4]),
        AttrColumn::Quat(v) => v.resize(n, bevy_math::Quat::IDENTITY),
        AttrColumn::Mat4(v) => v.resize(n, bevy_math::Mat4::IDENTITY),
    }
}
