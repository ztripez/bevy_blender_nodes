//! Mesh attribute interpolation shared by individual field reads and Mesh to Points.

use super::{AttrColumn, AttrDomainIr as Domain, AttrValue};
use bevy_math::{Mat4, Quat, Vec3, Vec4};

impl AttrColumn {
    /// Average numeric columns across neighboring elements. Mesh selection flags
    /// instead propagate to all touched points, or to fully selected edges/faces.
    pub(super) fn adapted_value(
        &self,
        target: Domain,
        indices: impl Iterator<Item = usize>,
    ) -> AttrValue {
        let mut count = 0u32;
        let values = indices.inspect(|_| count += 1).map(|i| self.get(i));
        match self {
            Self::Float(_) => {
                let sum = values.map(AttrValue::as_f32).sum::<f32>();
                AttrValue::Float(sum / count.max(1) as f32)
            }
            Self::Int(_) if target == Domain::Edge => {
                // Blender mixes two endpoints in single precision, then rounds
                // halves away from zero before reducing to a signed 32-bit value.
                let sum = values.map(AttrValue::as_f32).sum::<f32>();
                AttrValue::Int((sum / count.max(1) as f32).round() as i64 as i32)
            }
            Self::Int(_) => {
                // Incident edge IDs can exceed f32's exact integer range.
                let sum = values.map(|v| f64::from(v.as_i32())).sum::<f64>();
                AttrValue::Int((sum / f64::from(count.max(1))).round() as i32)
            }
            Self::Bool(_) => {
                let mut flags = values.map(AttrValue::as_bool);
                let Some(first) = flags.next() else {
                    return AttrValue::Bool(false);
                };
                AttrValue::Bool(if target == Domain::Point {
                    first || flags.any(std::convert::identity)
                } else {
                    first && flags.all(std::convert::identity)
                })
            }
            Self::Vec3(_) => {
                let sum = values.map(AttrValue::as_vec3).sum::<Vec3>();
                AttrValue::Vec3(sum / count.max(1) as f32)
            }
            Self::Color(_) => {
                let sum = values
                    .map(|v| match v {
                        AttrValue::Color(c) => Vec4::from_array(c),
                        _ => Vec4::ZERO,
                    })
                    .sum::<Vec4>();
                AttrValue::Color((sum / count.max(1) as f32).to_array())
            }
            Self::Quat(_) => {
                let mut acc = Vec4::ZERO;
                let mut first: Option<Vec4> = None;
                for v in values {
                    let q = Vec4::from(v.as_quat());
                    let sign = first.map_or(1.0, |f| if q.dot(f) < 0.0 { -1.0 } else { 1.0 });
                    first.get_or_insert(q);
                    acc += q * sign;
                }
                let q = if acc.length_squared() > 0.0 {
                    Quat::from_vec4(acc.normalize())
                } else {
                    Quat::IDENTITY
                };
                AttrValue::Quat(q)
            }
            Self::Mat4(_) => {
                let mut sum = [0.0_f32; 16];
                for v in values {
                    let cols = v.as_mat4().to_cols_array();
                    for (dst, src) in sum.iter_mut().zip(cols) {
                        *dst += src;
                    }
                }
                let inv = 1.0 / count.max(1) as f32;
                for dst in &mut sum {
                    *dst *= inv;
                }
                AttrValue::Mat4(Mat4::from_cols_array(&sum))
            }
        }
    }

    /// Reuse a single adjacency table across the selected rows of each column.
    pub(crate) fn adapted_column(
        &self,
        target: Domain,
        neighbors: &[Vec<usize>],
        selection: &[usize],
    ) -> Self {
        let values = selection
            .iter()
            .map(|&i| self.adapted_value(target, neighbors[i].iter().copied()));
        match self {
            Self::Float(_) => Self::Float(values.map(AttrValue::as_f32).collect()),
            Self::Int(_) => Self::Int(values.map(AttrValue::as_i32).collect()),
            Self::Bool(_) => Self::Bool(values.map(AttrValue::as_bool).collect()),
            Self::Vec3(_) => Self::Vec3(values.map(AttrValue::as_vec3).collect()),
            Self::Color(_) => Self::Color(
                values
                    .map(|v| match v {
                        AttrValue::Color(c) => c,
                        _ => [0.; 4],
                    })
                    .collect(),
            ),
            Self::Quat(_) => Self::Quat(values.map(AttrValue::as_quat).collect()),
            Self::Mat4(_) => Self::Mat4(values.map(AttrValue::as_mat4).collect()),
        }
    }
}
