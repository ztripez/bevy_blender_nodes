//! Curve setters and curve-only field inputs. Setter callbacks see the unedited
//! curve component alone, so their point indices match Blender's curve domain.

use super::{Arc, AttrDomainIr as Domain, EvaluatedCurve, GeoData, Vec3};
use crate::EvaluatedSpline;
use crate::curves::ops::{
    CurveNormalMode, CurveType, HandleType, calculate_aligned_handle, calculate_tangents,
};
use crate::domain::FieldCtx;

/// Bezier handle sides chosen by a node's `mode` property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HandleSides {
    /// The incoming handle.
    pub left: bool,
    /// The outgoing handle.
    pub right: bool,
}

impl HandleSides {
    fn matches(self, pair: [HandleType; 2], kind: HandleType) -> bool {
        (self.left && pair[0] == kind) || (self.right && pair[1] == kind)
    }
}

/// Blender frees a handle that is moved by hand, keeping aligned pairs aligned.
fn unlock_moved_handle(pair: &mut [HandleType; 2], side: usize) {
    let other = 1 - side;
    match pair[side] {
        HandleType::Auto if pair[other] == HandleType::Auto => *pair = [HandleType::Align; 2],
        HandleType::Auto | HandleType::Vector => pair[side] = HandleType::Free,
        HandleType::Align if pair[other] != HandleType::Align => pair[side] = HandleType::Free,
        HandleType::Free | HandleType::Align => {}
    }
}

fn control_position(spline: &EvaluatedSpline, j: usize) -> Vec3 {
    spline
        .control_positions
        .get(j)
        .copied()
        .unwrap_or_else(|| spline.polyline[spline.control_sample(j)])
}

fn point_tangent(spline: &EvaluatedSpline, j: usize) -> Vec3 {
    let tangent = if spline.curve_type == CurveType::Nurbs {
        calculate_tangents(&spline.control_positions, spline.cyclic)
            .get(j)
            .copied()
    } else {
        spline.tangents.get(spline.control_sample(j)).copied()
    };
    tangent.unwrap_or(Vec3::Z)
}

fn reevaluate(spline: &mut EvaluatedSpline) {
    let n = spline.control_point_count;
    if spline.control_positions.len() != n {
        spline.control_positions = (0..n)
            .map(|j| spline.polyline[spline.control_sample(j)])
            .collect();
    }
    spline.recompute_evaluation();
}

impl GeoData {
    /// Runs `edit` on each real curve component, including inline instance geometry.
    /// The first argument holds the unedited curves for field evaluation.
    fn edit_curve_component(self, mut edit: impl FnMut(&Self, &mut [EvaluatedSpline])) -> Self {
        self.map_inline_geometry(|mut geo| {
            let Some(curve) = geo.curves.clone() else {
                return geo;
            };
            let context = Self::from_curves(Arc::clone(&curve));
            let mut splines = curve.splines.clone();
            edit(&context, &mut splines);
            geo.curves = Some(Arc::new(EvaluatedCurve { splines }));
            geo
        })
    }

    /// Global control index of the first point of spline `index`.
    fn spline_first_point(&self, index: usize) -> usize {
        self.curves.as_ref().map_or(0, |c| {
            c.splines
                .iter()
                .take(index)
                .map(|s| s.control_point_count)
                .sum()
        })
    }

    /// Sets the handle types of selected Bezier points (`GeometryNodeCurveSetHandles`).
    #[must_use]
    pub fn set_handle_types(
        self,
        sides: HandleSides,
        kind: HandleType,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
    ) -> Self {
        self.edit_curve_component(|context, splines| {
            let mut start = 0;
            let context_fields = context.fields();
            for spline in splines {
                let n = spline.control_point_count;
                if spline.curve_type == CurveType::Bezier
                    && let Some(types) = spline.bezier_handle_types.as_mut()
                {
                    for (j, pair) in types.iter_mut().enumerate().take(n) {
                        if !selection(&context_fields, start + j) {
                            continue;
                        }
                        if sides.left {
                            pair[0] = kind;
                        }
                        if sides.right {
                            pair[1] = kind;
                        }
                    }
                    reevaluate(spline);
                }
                start += n;
            }
        })
    }

    /// Moves one handle of selected Bezier points (`GeometryNodeSetCurveHandlePositions`).
    /// A `position` of `None` keeps the current handle, matching the implicit field.
    #[must_use]
    pub fn set_handle_positions(
        self,
        right: bool,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
        position: impl Fn(&FieldCtx<'_>, usize) -> Option<Vec3>,
        offset: impl Fn(&FieldCtx<'_>, usize) -> Vec3,
    ) -> Self {
        let side = usize::from(right);
        self.edit_curve_component(|context, splines| {
            let mut start = 0;
            let context_fields = context.fields();
            for spline in splines {
                let n = spline.control_point_count;
                if spline.curve_type == CurveType::Bezier
                    && let (Some(types), Some(handles)) = (
                        spline.bezier_handle_types.as_mut(),
                        spline.bezier_handles.as_mut(),
                    )
                {
                    for (j, (pair, handle)) in types.iter_mut().zip(handles).enumerate().take(n) {
                        let i = start + j;
                        if !selection(&context_fields, i) {
                            continue;
                        }
                        unlock_moved_handle(pair, side);
                        handle[side] = position(&context_fields, i).unwrap_or(handle[side])
                            + offset(&context_fields, i);
                        if pair[1 - side] == HandleType::Align {
                            handle[1 - side] = calculate_aligned_handle(
                                spline.control_positions[j],
                                handle[side],
                                handle[1 - side],
                            );
                        }
                    }
                    reevaluate(spline);
                }
                start += n;
            }
        })
    }

    /// `GeometryNodeCurveHandleTypeSelection`. A curve matches when all its points do.
    #[must_use]
    pub fn handle_type_selection(
        &self,
        domain: Domain,
        i: usize,
        sides: HandleSides,
        kind: HandleType,
    ) -> bool {
        let point = |spline: &EvaluatedSpline, j: usize| {
            spline.curve_type == CurveType::Bezier
                && spline
                    .bezier_handle_types
                    .as_ref()
                    .and_then(|types| types.get(j))
                    .is_some_and(|&pair| sides.matches(pair, kind))
        };
        match domain {
            Domain::Point if self.points.is_empty() => {
                self.control_at(i).is_some_and(|(s, j)| point(s, j))
            }
            Domain::Curve => self
                .spline_at(domain, i)
                .is_some_and(|s| (0..s.control_point_count).all(|j| point(s, j))),
            _ => false,
        }
    }

    /// Averages a per-point curve value onto the curve domain, or reads one point.
    fn curve_point_value(
        &self,
        domain: Domain,
        i: usize,
        value: impl Fn(&EvaluatedSpline, usize, usize) -> Vec3,
    ) -> Vec3 {
        match domain {
            Domain::Point if self.points.is_empty() => self
                .indexed_control(i)
                .map_or(Vec3::ZERO, |(_, s, j)| value(s, j, i)),
            Domain::Curve => self.spline_at(domain, i).map_or(Vec3::ZERO, |s| {
                let first = self.spline_first_point(i);
                (0..s.control_point_count)
                    .map(|j| value(s, j, first + j))
                    .sum::<Vec3>()
                    / s.control_point_count.max(1) as f32
            }),
            _ => Vec3::ZERO,
        }
    }

    /// One handle of `GeometryNodeInputCurveHandlePositions`. Curves without Bezier
    /// handles have a zero handle. `relative` is evaluated per control point.
    #[must_use]
    pub fn curve_handle_position(
        &self,
        domain: Domain,
        i: usize,
        right: bool,
        relative: impl Fn(usize) -> bool,
    ) -> Vec3 {
        self.curve_point_value(domain, i, |spline, j, global| {
            let handle = spline
                .bezier_handles
                .as_ref()
                .filter(|_| spline.curve_type == CurveType::Bezier)
                .and_then(|handles| handles.get(j))
                .map_or(Vec3::ZERO, |pair| pair[usize::from(right)]);
            if relative(global) {
                handle - control_position(spline, j)
            } else {
                handle
            }
        })
    }

    /// `GeometryNodeInputTangent` at control points.
    #[must_use]
    pub fn curve_tangent(&self, domain: Domain, i: usize) -> Vec3 {
        self.curve_point_value(domain, i, |spline, j, _| point_tangent(spline, j))
    }

    /// Number of control points in curve `curve`, or zero when it does not exist.
    #[must_use]
    pub fn curve_point_total(&self, curve: i32) -> i32 {
        usize::try_from(curve)
            .ok()
            .and_then(|i| self.curves.as_ref()?.splines.get(i))
            .map_or(0, |s| s.control_point_count as i32)
    }

    /// `Point Index` of `GeometryNodePointsOfCurve`. `weight` is evaluated per point
    /// and orders them with a stable sort.
    #[must_use]
    pub fn point_of_curve(
        &self,
        curve: i32,
        sort_index: i32,
        weight: Option<&dyn Fn(usize) -> f32>,
    ) -> i32 {
        let size = self.curve_point_total(curve);
        if size == 0 {
            return 0;
        }
        let first = self.spline_first_point(curve as usize);
        let wrapped = sort_index.rem_euclid(size) as usize;
        let Some(weight) = weight else {
            return (first + wrapped) as i32;
        };
        let mut order: Vec<(f32, usize)> = (first..first + size as usize)
            // Adding zero makes -0 and 0 compare equal under `total_cmp`.
            .map(|i| (weight(i) + 0.0, i))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        order[wrapped].1 as i32
    }

    /// `GeometryNodeSetCurveNormal`. `selection` indexes curves, `normal` points.
    #[must_use]
    pub fn set_curve_normals(
        self,
        mode: CurveNormalMode,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
        normal: impl Fn(&FieldCtx<'_>, usize) -> Vec3,
    ) -> Self {
        self.edit_curve_component(|context, splines| {
            let mut start = 0;
            let context_fields = context.fields();
            for (i, spline) in splines.iter_mut().enumerate() {
                let n = spline.control_point_count;
                if selection(&context_fields, i) {
                    if mode == CurveNormalMode::Free {
                        spline.custom_normals = Some(
                            (start..start + n)
                                .map(|k| normal(&context_fields, k))
                                .collect(),
                        );
                    }
                    spline.normal_mode = mode;
                    reevaluate(spline);
                }
                start += n;
            }
        })
    }

    /// `GeometryNodeSetNURBSOrder` on selected NURBS curves.
    #[must_use]
    pub fn set_nurbs_order(
        self,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
        order: impl Fn(&FieldCtx<'_>, usize) -> i32,
    ) -> Self {
        self.edit_curve_component(|context, splines| {
            let context_fields = context.fields();
            for (i, spline) in splines.iter_mut().enumerate() {
                if spline.curve_type == CurveType::Nurbs && selection(&context_fields, i) {
                    spline.nurbs_order =
                        order(&context_fields, i).clamp(1, i32::from(i8::MAX)) as u32;
                    reevaluate(spline);
                }
            }
        })
    }

    /// `GeometryNodeSetNURBSWeight` on selected points of NURBS curves.
    #[must_use]
    pub fn set_nurbs_weights(
        self,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
        weight: impl Fn(&FieldCtx<'_>, usize) -> f32,
    ) -> Self {
        self.edit_curve_component(|context, splines| {
            let mut start = 0;
            let context_fields = context.fields();
            for spline in splines {
                let n = spline.control_point_count;
                if spline.curve_type == CurveType::Nurbs {
                    let mut weights = spline.nurbs_weights.take().unwrap_or_default();
                    weights.resize(n, 1.0);
                    for (j, value) in weights.iter_mut().enumerate() {
                        if selection(&context_fields, start + j) {
                            *value = weight(&context_fields, start + j).max(0.0);
                        }
                    }
                    spline.nurbs_weights = Some(weights);
                    reevaluate(spline);
                }
                start += n;
            }
        })
    }
}
