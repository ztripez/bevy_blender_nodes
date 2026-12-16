//! Blender curve topology queries. Point indices refer to controls across all splines,
//! excluding intermediate tessellation samples and cyclic closing samples.

use super::{AttrDomainIr as Domain, GeoData};
use crate::EvaluatedSpline;

impl GeoData {
    pub(super) fn indexed_control(&self, mut i: usize) -> Option<(usize, &EvaluatedSpline, usize)> {
        for (index, spline) in self.curves.as_ref()?.splines.iter().enumerate() {
            if i < spline.control_point_count {
                return Some((index, spline, i));
            }
            i -= spline.control_point_count;
        }
        None
    }

    /// The parent spline index and local point index. Invalid inputs return socket defaults.
    pub fn curve_of_point(&self, point: i32) -> (i32, i32) {
        self.indexed_control(point as usize)
            .map_or((0, 0), |(curve, _, local)| (curve as i32, local as i32))
    }

    /// Return the absolute shifted index and whether the shift remained in the original spline.
    /// Open splines clamp to the entire component, while cyclic ones wrap within the spline.
    pub fn offset_point_in_curve(&self, point: i32, offset: i32) -> (i32, bool) {
        let n = self.curves.as_ref().map_or(0, |c| c.control_point_count()) as i64;
        if n == 0 {
            return (0, false);
        }
        let source = i64::from(point).clamp(0, n - 1);
        let Some((_, spline, local)) = self.indexed_control(source as usize) else {
            return (0, false);
        };
        let valid = i64::from(point) == source;
        let local = local as i64;
        let size = spline.control_point_count as i64;
        let delta = i64::from(offset);
        if spline.cyclic {
            let wrapped = (local + delta).rem_euclid(size);
            ((source - local + wrapped) as i32, valid)
        } else {
            (
                (source + delta).clamp(0, n - 1) as i32,
                valid && (0..size).contains(&(local + delta)),
            )
        }
    }

    /// Start and end sizes are evaluated on each spline, including cyclic splines.
    pub fn curve_endpoint_selection(
        &self,
        domain: Domain,
        i: usize,
        sizes: impl FnOnce(usize) -> (i32, i32),
    ) -> bool {
        if domain != Domain::Point || !self.points.is_empty() {
            return false;
        }
        let Some((index, spline, local)) = self.indexed_control(i) else {
            return false;
        };
        let (start, end) = sizes(index);
        local < start.max(0) as usize || spline.control_point_count - local <= end.max(0) as usize
    }

    /// Arc distance, normalized factor and index on the current spline. On the curve
    /// domain, the distance and factor describe each spline's start within the whole set.
    pub fn spline_parameter(&self, domain: Domain, i: usize) -> (f32, f32, i32) {
        let Some(curve) = &self.curves else {
            return (0., 0., 0);
        };
        let (distance, total, index, count) = match domain {
            Domain::Point if self.points.is_empty() => {
                let Some((_, spline, local)) = self.indexed_control(i) else {
                    return (0., 0., 0);
                };
                (
                    spline.cumulative_lengths[spline.control_sample(local)],
                    spline.total_length,
                    local,
                    spline.control_point_count,
                )
            }
            Domain::Curve if i < curve.splines.len() => (
                curve.splines[..i].iter().map(|s| s.total_length).sum(),
                curve.total_length(),
                i,
                curve.splines.len(),
            ),
            _ => return (0., 0., 0),
        };
        let factor = if total > 0. {
            distance / total
        } else {
            index as f32 / count.saturating_sub(1).max(1) as f32
        };
        (
            distance,
            factor,
            if domain == Domain::Point {
                index as i32
            } else {
                0
            },
        )
    }
}
