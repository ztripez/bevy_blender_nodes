//! Core Blender v5.2.0 curve spline evaluators, frame computations, and curve editing ops.

use super::{EvaluatedCurve, EvaluatedSpline};
use crate::domain::GeoData;
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Blender curve spline interpolation model.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum CurveType {
    /// Piecewise linear control-point segments.
    #[default]
    Poly,
    /// Uniform cubic Catmull-Rom spline.
    CatmullRom,
    /// Piecewise cubic Bézier spline with left/right handles.
    Bezier,
    /// Non-uniform rational B-spline.
    Nurbs,
}

impl CurveType {
    /// Parses a Blender RNA spline type string (`POLY`, `CATMULL_ROM`, `BEZIER`, `NURBS`).
    pub fn from_blender_str(s: &str) -> Self {
        match s.to_ascii_uppercase().as_str() {
            "CATMULL_ROM" | "CATMULL-ROM" => Self::CatmullRom,
            "BEZIER" => Self::Bezier,
            "NURBS" => Self::Nurbs,
            _ => Self::Poly,
        }
    }
}

/// Blender Bézier control-point handle mode (`HandleType`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum HandleType {
    /// Free unlinked handle.
    Free = 0,
    /// Automatic smooth tangent handle.
    #[default]
    Auto = 1,
    /// Linear segment corner handle pointing one-third toward the neighbor.
    Vector = 2,
    /// Collinearly aligned opposite handle.
    Align = 3,
}

impl HandleType {
    /// Parses a Blender RNA handle type string (`FREE`, `AUTO`, `VECTOR`, `ALIGN`).
    pub fn from_blender_str(s: &str) -> Self {
        match s.to_ascii_uppercase().as_str() {
            "FREE" => Self::Free,
            "VECTOR" => Self::Vector,
            "ALIGN" => Self::Align,
            _ => Self::Auto,
        }
    }
}

/// Curve normal calculation mode (`GeometryNodeSetCurveNormal`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum CurveNormalMode {
    /// Parallel-transport minimum twist with cyclic closure compensation.
    #[default]
    MinimumTwist,
    /// Cross product of tangent with world Z up (`(t.y, -t.x, 0)`).
    ZUp,
    /// Interpolated and normalized per-point custom normals.
    Free,
}

impl CurveNormalMode {
    /// Parses a Blender menu or RNA string (`Minimum Twist`, `MINIMUM_TWIST`, `Z Up`, `Z_UP`, `Free`, `FREE`).
    pub fn from_blender_str(s: &str) -> Self {
        let up = s.to_ascii_uppercase();
        if up.contains("FREE") {
            Self::Free
        } else if up.contains('Z') {
            Self::ZUp
        } else {
            Self::MinimumTwist
        }
    }
}

/// Blender NURBS knot vector generation mode.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum NurbsKnotsMode {
    /// Uniform interior knots.
    #[default]
    Normal,
    /// Clamped endpoint multiplicity knots.
    Endpoint,
    /// Piecewise Bézier multiplicity knots.
    Bezier,
    /// Clamped endpoint piecewise Bézier knots.
    EndpointBezier,
}

impl NurbsKnotsMode {
    /// Parses a Blender knot mode string.
    pub fn from_blender_str(s: &str) -> Self {
        match s.to_ascii_uppercase().as_str() {
            "ENDPOINT" => Self::Endpoint,
            "BEZIER" => Self::Bezier,
            "ENDPOINT_BEZIER" => Self::EndpointBezier,
            _ => Self::Normal,
        }
    }
}

/// Mode for `GeometryNodeCurvePrimitiveQuadrilateral`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum QuadMode {
    /// Centered axis-aligned rectangle (`Width`, `Height`).
    #[default]
    Rectangle,
    /// Centered sheared parallelogram (`Width`, `Height`, `Offset`).
    Parallelogram,
    /// Centered trapezoid (`Bottom Width`, `Top Width`, `Offset`, `Height`).
    Trapezoid,
    /// Kite/dart shape (`Width`, `Bottom Height`, `Top Height`).
    Kite,
    /// Arbitrary four-point quadrilateral (`Point 1..4`).
    Points,
}

/// Mode for `GeometryNodeFilletCurve`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum FilletMode {
    /// Replace corners with two Bézier points connected by an arc approximation.
    #[default]
    Bezier,
    /// Replace corners with `Count + 1` polygonal arc points.
    Poly,
}

/// Output topology mode for `GeometryNodeFillCurve`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum FillMode {
    /// Flat-shaded triangle soup within interior regions.
    #[default]
    Triangles,
    /// Interior triangles merged into polygonal N-gons.
    Ngons,
}

/// Winding fill rule for `GeometryNodeFillCurve`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum FillRule {
    /// Fill regions with odd winding number (`|w| % 2 == 1`).
    #[default]
    EvenOdd,
    /// Fill regions with non-zero winding number (`w != 0`).
    NonZero,
}

/// Bitflag selection of left and/or right Bézier handles.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize,
)]
pub enum HandleSide {
    /// Left incoming handle only.
    Left,
    /// Right outgoing handle only.
    Right,
    /// Both incoming and outgoing handles.
    #[default]
    Both,
    /// Neither handle selected.
    None,
}

impl HandleSide {
    /// Parses Blender's comma-joined `PROP_ENUM_FLAG` string (e.g. `"LEFT,RIGHT"` or `""`).
    pub fn from_flags_str(s: Option<&str>) -> Self {
        let Some(raw) = s else {
            return Self::Both;
        };
        let up = raw.to_ascii_uppercase();
        let has_l = up.contains("LEFT");
        let has_r = up.contains("RIGHT");
        match (has_l, has_r) {
            (true, true) => Self::Both,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (false, false) => Self::None,
        }
    }

    /// Returns `true` when the left handle side is active.
    pub const fn includes_left(self) -> bool {
        matches!(self, Self::Left | Self::Both)
    }

    /// Returns `true` when the right handle side is active.
    pub const fn includes_right(self) -> bool {
        matches!(self, Self::Right | Self::Both)
    }
}

/// Fallback orthogonal vector matching Blender's Z-up convention (`poly.cc`).
fn fallback_z_up_normal(tangent: Vec3) -> Vec3 {
    if tangent.x.abs() + tangent.y.abs() < 1.0e-4 {
        Vec3::X
    } else {
        Vec3::new(tangent.y, -tangent.x, 0.0).normalize_or(Vec3::X)
    }
}

fn delta_dir(pos: Vec3, next: Vec3) -> Option<Vec3> {
    let delta = next - pos;
    let len = delta.length();
    (len >= 1.0e-9).then(|| delta / len)
}

fn direction_bisect(pos: Vec3, next: Vec3, other_dir: &mut Vec3, is_equal: &mut bool) -> Vec3 {
    let prev_equal = *is_equal;
    let next_delta = next - pos;
    let next_norm = next_delta.length();
    *is_equal = next_norm < 1.0e-9;
    if *is_equal {
        return *other_dir;
    }
    let prev_dir = *other_dir;
    *other_dir = next_delta / next_norm;
    if prev_equal {
        return *other_dir;
    }
    let tangent = prev_dir + *other_dir;
    let norm = tangent.length();
    if norm < 0.662_761_9 {
        if norm < 2.0e-7 {
            return *other_dir;
        }
        let binormal = other_dir.cross(prev_dir);
        let normal = *other_dir - prev_dir;
        return binormal.cross(normal).normalize_or(*other_dir);
    }
    tangent / norm
}

/// Computes unit tangents matching Blender `bke::curves::poly::calculate_tangents`.
pub fn calculate_tangents(positions: &[Vec3], is_cyclic: bool) -> Vec<Vec3> {
    let n = positions.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![Vec3::Z];
    }
    let mut tangents = vec![Vec3::Z; n];
    let mut first_valid = None;
    for i in 0..(n - 1) {
        if let Some(dir) = delta_dir(positions[i], positions[i + 1]) {
            tangents[i] = dir;
            first_valid = Some(i);
            break;
        }
    }
    let Some(first_idx) = first_valid else {
        return tangents;
    };
    let first_tan = tangents[first_idx];
    tangents[..first_idx].fill(first_tan);

    let mut prev_delta = tangents[first_idx];
    let mut prev_equal = false;
    for i in (first_idx + 1)..(n - 1) {
        tangents[i] = direction_bisect(positions[i], positions[i + 1], &mut prev_delta, &mut prev_equal);
    }
    if is_cyclic {
        let first = positions[0];
        tangents[n - 1] = direction_bisect(positions[n - 1], first, &mut prev_delta, &mut prev_equal);
        tangents[0] = direction_bisect(first, positions[1], &mut prev_delta, &mut prev_equal);
    } else if let Some(dir) = delta_dir(positions[n - 2], positions[n - 1]) {
        tangents[n - 1] = dir;
    } else {
        tangents[n - 1] = prev_delta;
    }
    tangents
}

/// Computes Z-up curve normals matching Blender `bke::curves::poly::calculate_normals_z_up`.
pub fn calculate_normals_z_up(tangents: &[Vec3]) -> Vec<Vec3> {
    tangents.iter().map(|&t| fallback_z_up_normal(t)).collect()
}

fn calculate_next_normal(last_normal: Vec3, last_tangent: Vec3, current_tangent: Vec3) -> Vec3 {
    if last_tangent.length_squared() < 1.0e-12 || current_tangent.length_squared() < 1.0e-12 {
        return last_normal;
    }
    let rot = Quat::from_rotation_arc(last_tangent, current_tangent);
    let n = rot * last_normal;
    let ortho = (n - current_tangent * n.dot(current_tangent)).normalize_or_zero();
    if ortho.length_squared() > 1.0e-8 {
        ortho
    } else {
        n.normalize_or(last_normal)
    }
}

/// Computes minimum-twist parallel-transport normals with cyclic closure compensation.
pub fn calculate_normals_minimum(tangents: &[Vec3], cyclic: bool) -> Vec<Vec3> {
    let n = tangents.len();
    if n == 0 {
        return Vec::new();
    }
    let mut normals = Vec::with_capacity(n);
    normals.push(fallback_z_up_normal(tangents[0]));
    for i in 1..n {
        let next = calculate_next_normal(normals[i - 1], tangents[i - 1], tangents[i]);
        normals.push(next);
    }
    if !cyclic || n < 2 {
        return normals;
    }

    let uncorrected_last = calculate_next_normal(normals[n - 1], tangents[n - 1], tangents[0]);
    let t0 = tangents[0];
    if t0.length_squared() > 1.0e-12 {
        let sin_a = t0.dot(uncorrected_last.cross(normals[0]));
        let cos_a = uncorrected_last.dot(normals[0]);
        let correction = sin_a.atan2(cos_a);
        let step = correction / (n as f32);
        for (i, norm) in normals.iter_mut().enumerate() {
            let axis = tangents[i];
            if axis.length_squared() > 1.0e-12 {
                *norm = (Quat::from_axis_angle(axis.normalize(), step * (i as f32)) * *norm)
                    .normalize_or(*norm);
            }
        }
    }
    normals
}

/// Computes one Bézier `Vector` handle pointing one-third toward `next_point`.
pub fn calculate_vector_handle(point: Vec3, next_point: Vec3) -> Vec3 {
    point.lerp(next_point, 1.0 / 3.0)
}

/// Aligns `aligned_handle` directly opposite `other_handle` while preserving its length.
pub fn calculate_aligned_handle(position: Vec3, other_handle: Vec3, aligned_handle: Vec3) -> Vec3 {
    let len = aligned_handle.distance(position);
    let dir = (other_handle - position).normalize_or_zero();
    position - dir * len
}

/// Aligns left and right handles to share a common tangent line, preserving lengths.
pub fn calculate_align_both_handles(position: Vec3, left_handle: Vec3, right_handle: Vec3) -> (Vec3, Vec3) {
    let left_dir = left_handle - position;
    let right_dir = right_handle - position;
    let left_len = left_dir.length();
    let right_len = right_dir.length();
    if left_len == 0.0 && right_len == 0.0 {
        return (left_handle, right_handle);
    }
    if left_len == 0.0 {
        return (position - right_dir, right_handle);
    }
    if right_len == 0.0 {
        return (left_handle, position - left_dir);
    }
    let align_dir = left_dir / left_len + right_dir / right_len;
    let align_len = align_dir.length();
    if align_len <= 0.0001 * (left_len + right_len) {
        return (left_handle, right_handle);
    }
    let axis = align_dir / align_len;
    let new_left = left_dir - axis * left_dir.dot(axis);
    let new_right = right_dir - axis * right_dir.dot(axis);
    (
        position + left_len * new_left.normalize_or_zero(),
        position + right_len * new_right.normalize_or_zero(),
    )
}

fn calculate_point_handles(
    type_left: HandleType,
    type_right: HandleType,
    position: Vec3,
    prev_position: Vec3,
    next_position: Vec3,
    left: &mut Vec3,
    right: &mut Vec3,
) {
    if type_left == HandleType::Auto || type_right == HandleType::Auto {
        let prev_diff = position - prev_position;
        let next_diff = next_position - position;
        let mut prev_len = prev_diff.length();
        let mut next_len = next_diff.length();
        if prev_len == 0.0 {
            prev_len = 1.0;
        }
        if next_len == 0.0 {
            next_len = 1.0;
        }
        let dir = next_diff / next_len + prev_diff / prev_len;
        let len = dir.length() * 2.5614;
        if len != 0.0 {
            if type_left == HandleType::Auto {
                let clamped = prev_len.min(next_len * 5.0);
                *left = position + dir * -(clamped / len);
            }
            if type_right == HandleType::Auto {
                let clamped = next_len.min(prev_len * 5.0);
                *right = position + dir * (clamped / len);
            }
        }
    }
    if type_left == HandleType::Vector {
        *left = calculate_vector_handle(position, prev_position);
    }
    if type_right == HandleType::Vector {
        *right = calculate_vector_handle(position, next_position);
    }
    if type_left == HandleType::Align && type_right != HandleType::Align {
        *left = calculate_aligned_handle(position, *right, *left);
    } else if type_left != HandleType::Align && type_right == HandleType::Align {
        *right = calculate_aligned_handle(position, *left, *right);
    }
}

/// Recalculates all `Auto`, `Vector`, and single-`Align` Bézier handles across a spline.
pub fn calculate_auto_handles(
    cyclic: bool,
    types: &[[HandleType; 2]],
    positions: &[Vec3],
    handles: &mut [[Vec3; 2]],
) {
    let n = positions.len();
    if n <= 1 || types.len() != n || handles.len() != n {
        return;
    }
    for i in 0..n {
        let prev = if i == 0 {
            if cyclic {
                positions[n - 1]
            } else {
                2.0 * positions[0] - positions[1]
            }
        } else {
            positions[i - 1]
        };
        let next = if i + 1 == n {
            if cyclic {
                positions[0]
            } else {
                2.0 * positions[n - 1] - positions[n - 2]
            }
        } else {
            positions[i + 1]
        };
        let (mut left, mut right) = (handles[i][0], handles[i][1]);
        calculate_point_handles(
            types[i][0],
            types[i][1],
            positions[i],
            prev,
            next,
            &mut left,
            &mut right,
        );
        handles[i] = [left, right];
    }
}

/// Computes Blender Bézier evaluated offsets (`len == control_count + 1`).
pub fn bezier_evaluated_offsets(
    types: &[[HandleType; 2]],
    cyclic: bool,
    resolution: u32,
) -> Vec<usize> {
    let n = types.len();
    let mut offsets = vec![0; n + 1];
    if n == 0 {
        return offsets;
    }
    if n == 1 {
        offsets[1] = 1;
        return offsets;
    }
    let res = resolution.max(1) as usize;
    let is_vec = |r: HandleType, l: HandleType| r == HandleType::Vector && l == HandleType::Vector;
    let mut off = 0;
    for i in 0..(n - 1) {
        offsets[i] = off;
        off += if is_vec(types[i][1], types[i + 1][0]) {
            1
        } else {
            res
        };
    }
    offsets[n - 1] = off;
    if cyclic {
        off += if is_vec(types[n - 1][1], types[0][0]) {
            1
        } else {
            res
        };
    } else {
        off += 1;
    }
    offsets[n] = off;
    offsets
}

/// Evaluates Catmull-Rom basis weights (sum = `2.0`, multiply blend by `0.5`).
fn catmull_rom_basis(parameter: f32) -> [f32; 4] {
    let t = parameter;
    let s = 1.0 - parameter;
    [
        -t * s * s,
        2.0 + t * t * (3.0 * t - 5.0),
        2.0 + s * s * (3.0 * s - 5.0),
        -s * t * t,
    ]
}

fn eval_catmull_rom_attr<T: Copy>(
    src: &[T],
    cyclic: bool,
    resolution: u32,
    mix4: impl Fn([f32; 4], T, T, T, T) -> T,
) -> Vec<T> {
    let n = src.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![src[0]];
    }
    let res = resolution.max(1) as usize;
    let seg_count = if cyclic { n } else { n - 1 };
    let total = seg_count * res + usize::from(!cyclic);
    let mut out = Vec::with_capacity(total);
    let mut push_seg = |a: T, b: T, c: T, d: T| {
        out.push(b);
        let step = 1.0 / (res as f32);
        for s in 1..res {
            let w = catmull_rom_basis((s as f32) * step);
            out.push(mix4(w, a, b, c, d));
        }
    };
    if n == 2 {
        push_seg(src[0], src[0], src[1], src[1]);
        if cyclic {
            push_seg(src[1], src[1], src[0], src[0]);
        } else {
            out.push(src[1]);
        }
        return out;
    }
    for i in 0..seg_count {
        let a = if i == 0 {
            if cyclic { src[n - 1] } else { src[0] }
        } else {
            src[i - 1]
        };
        let b = src[i];
        let c = src[(i + 1) % n];
        let d = if cyclic {
            src[(i + 2) % n]
        } else {
            src[(i + 2).min(n - 1)]
        };
        push_seg(a, b, c, d);
    }
    if !cyclic {
        out.push(src[n - 1]);
    }
    out
}

/// Checks whether a NURBS curve has valid evaluation parameters (matching `curve_nurbs.cc`).
pub fn nurbs_valid_params(
    points_num: usize,
    order: u32,
    cyclic: bool,
    knots_mode: NurbsKnotsMode,
    resolution: u32,
) -> bool {
    let order = order as usize;
    if points_num < order || order < 2 || resolution < 1 {
        return false;
    }
    match knots_mode {
        NurbsKnotsMode::Bezier => {
            points_num > order && (!cyclic || points_num.is_multiple_of(order - 1))
        }
        NurbsKnotsMode::EndpointBezier => !cyclic || points_num.is_multiple_of(order - 1),
        NurbsKnotsMode::Normal | NurbsKnotsMode::Endpoint => true,
    }
}

fn nurbs_knots(
    points_num: usize,
    mode: NurbsKnotsMode,
    order: usize,
    cyclic: bool,
) -> Vec<f32> {
    let knots_len = points_num + order + usize::from(cyclic) * (order - 1);
    let mut knots = vec![0.0_f32; knots_len];
    let is_bezier = matches!(mode, NurbsKnotsMode::Bezier | NurbsKnotsMode::EndpointBezier);
    let is_end_point = matches!(mode, NurbsKnotsMode::Endpoint | NurbsKnotsMode::EndpointBezier);
    let repeat_inner = if is_bezier { order - 1 } else { 1 };
    let head = if is_end_point {
        order - usize::from(cyclic)
    } else if is_bezier {
        2.min(repeat_inner)
    } else {
        1
    };
    let tail = if cyclic {
        2 * order - 1
    } else if is_end_point {
        order
    } else {
        0
    };
    let mut r = head;
    let mut current = 0.0_f32;
    let offset = usize::from(is_end_point && cyclic);
    if offset > 0 {
        knots[0] = current;
        current += 1.0;
    }
    let body_end = knots_len.saturating_sub(tail);
    for knot in &mut knots[offset..body_end] {
        *knot = current;
        r = r.saturating_sub(1);
        if r == 0 {
            current += 1.0;
            r = repeat_inner;
        }
    }
    let tail_index = body_end;
    let k0 = knots[0];
    for i in 0..tail.min(knots_len - tail_index) {
        knots[tail_index + i] = current + (knots[i] - k0);
    }
    knots
}

fn nurbs_basis_for_point(
    knots: &[f32],
    degree: usize,
    parameter: f32,
    span_index: usize,
    weights_out: &mut [f32],
) -> usize {
    let order = degree + 1;
    let mut left = vec![0.0_f32; order];
    let mut right = vec![0.0_f32; order];
    weights_out[0] = 1.0;
    for j in 1..=degree {
        left[j] = parameter - knots[span_index + 1 - j];
        right[j] = knots[span_index + j] - parameter;
        let mut saved = 0.0_f32;
        for r in 0..j {
            let denom = right[r + 1] + left[j - r];
            let temp = if denom.abs() > 1.0e-12 {
                weights_out[r] / denom
            } else {
                0.0
            };
            weights_out[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        weights_out[j] = saved;
    }
    span_index - degree
}

struct NurbsBasis {
    valid: bool,
    order: usize,
    eval_num: usize,
    weights: Vec<f32>,
    start_indices: Vec<usize>,
}

fn compute_nurbs_basis(
    points_num: usize,
    order: u32,
    resolution: u32,
    cyclic: bool,
    knots_mode: NurbsKnotsMode,
) -> NurbsBasis {
    let order_usize = order as usize;
    let res = resolution.max(1) as usize;
    if !nurbs_valid_params(points_num, order, cyclic, knots_mode, resolution) {
        return NurbsBasis {
            valid: false,
            order: order_usize,
            eval_num: points_num,
            weights: Vec::new(),
            start_indices: Vec::new(),
        };
    }
    let degree = order_usize - 1;
    let wrapped = points_num + if cyclic { degree } else { 0 };
    let knots = nurbs_knots(points_num, knots_mode, order_usize, cyclic);
    let mut span_offsets = Vec::new();
    for span in degree..wrapped {
        if knots[span + 1] - knots[span] > 0.0 {
            span_offsets.push(span);
        }
    }
    if span_offsets.is_empty() {
        return NurbsBasis {
            valid: false,
            order: order_usize,
            eval_num: points_num,
            weights: Vec::new(),
            start_indices: Vec::new(),
        };
    }
    let eval_num = res * span_offsets.len() + usize::from(!cyclic);
    let mut weights = vec![0.0_f32; eval_num * order_usize];
    let mut start_indices = vec![0_usize; eval_num];
    for (idx, &span) in span_offsets.iter().enumerate() {
        let step = (knots[span + 1] - knots[span]) / (res as f32);
        for s in 0..res {
            let eval_pt = idx * res + s;
            let param = knots[span] + (s as f32) * step;
            start_indices[eval_pt] = nurbs_basis_for_point(
                &knots,
                degree,
                param,
                span,
                &mut weights[eval_pt * order_usize..(eval_pt + 1) * order_usize],
            );
        }
    }
    if !cyclic && let Some(&last_span) = span_offsets.last() {
        let last = eval_num - 1;
        start_indices[last] = nurbs_basis_for_point(
            &knots,
            degree,
            knots[wrapped],
            last_span,
            &mut weights[last * order_usize..(last + 1) * order_usize],
        );
    }
    NurbsBasis {
        valid: true,
        order: order_usize,
        eval_num,
        weights,
        start_indices,
    }
}

fn eval_nurbs_rational_f32(basis: &NurbsBasis, ctrl_weights: Option<&[f32]>, src: &[f32]) -> Vec<f32> {
    if !basis.valid {
        return src.to_vec();
    }
    let n = src.len();
    let mut out = Vec::with_capacity(basis.eval_num);
    for i in 0..basis.eval_num {
        let bw = &basis.weights[i * basis.order..(i + 1) * basis.order];
        let start = basis.start_indices[i];
        let mut acc = 0.0_f32;
        let mut wsum = 0.0_f32;
        for (j, &b) in bw.iter().enumerate() {
            let pi = (start + j) % n;
            let cw = ctrl_weights.and_then(|w| w.get(pi).copied()).unwrap_or(1.0);
            let w = b * cw;
            acc += src[pi] * w;
            wsum += w;
        }
        out.push(if wsum.abs() > 1.0e-12 { acc / wsum } else { 0.0 });
    }
    out
}

fn eval_nurbs_rational_vec3(basis: &NurbsBasis, ctrl_weights: Option<&[f32]>, src: &[Vec3]) -> Vec<Vec3> {
    if !basis.valid {
        return src.to_vec();
    }
    let n = src.len();
    let mut out = Vec::with_capacity(basis.eval_num);
    for i in 0..basis.eval_num {
        let bw = &basis.weights[i * basis.order..(i + 1) * basis.order];
        let start = basis.start_indices[i];
        let mut acc = Vec3::ZERO;
        let mut wsum = 0.0_f32;
        for (j, &b) in bw.iter().enumerate() {
            let pi = (start + j) % n;
            let cw = ctrl_weights.and_then(|w| w.get(pi).copied()).unwrap_or(1.0);
            let w = b * cw;
            acc += src[pi] * w;
            wsum += w;
        }
        out.push(if wsum.abs() > 1.0e-12 {
            acc / wsum
        } else {
            Vec3::ZERO
        });
    }
    out
}

/// Interpolates control-point `f32` values to the unique evaluated samples (`0..evaluated_point_count()`).
pub fn interpolate_point_f32_to_evaluated(sp: &EvaluatedSpline, src: &[f32]) -> Vec<f32> {
    match sp.curve_type {
        CurveType::Poly => src.to_vec(),
        CurveType::CatmullRom => eval_catmull_rom_attr(src, sp.cyclic, sp.resolution_u, |w, a, b, c, d| {
            0.5 * (w[0] * a + w[1] * b + w[2] * c + w[3] * d)
        }),
        CurveType::Bezier => {
            let n = src.len();
            if n <= 1 {
                return src.to_vec();
            }
            let offsets = &sp.eval_offsets;
            let total = offsets.last().copied().unwrap_or(n);
            let mut out = Vec::with_capacity(total);
            let segs = if sp.cyclic { n } else { n - 1 };
            for i in 0..segs {
                let next = (i + 1) % n;
                let len = offsets.get(i + 1).copied().unwrap_or(i + 1)
                    .saturating_sub(offsets.get(i).copied().unwrap_or(i))
                    .max(1);
                let step = 1.0 / (len as f32);
                for s in 0..len {
                    let t = (s as f32) * step;
                    out.push(src[i] * (1.0 - t) + src[next] * t);
                }
            }
            if !sp.cyclic {
                out.push(src[n - 1]);
            }
            out
        }
        CurveType::Nurbs => {
            let basis = compute_nurbs_basis(
                src.len(),
                sp.nurbs_order,
                sp.resolution_u,
                sp.cyclic,
                sp.nurbs_knots_mode,
            );
            eval_nurbs_rational_f32(&basis, sp.nurbs_weights.as_deref(), src)
        }
    }
}

/// Interpolates control-point `Vec3` values to the unique evaluated samples (`0..evaluated_point_count()`).
pub fn interpolate_point_vec3_to_evaluated(sp: &EvaluatedSpline, src: &[Vec3]) -> Vec<Vec3> {
    match sp.curve_type {
        CurveType::Poly => src.to_vec(),
        CurveType::CatmullRom => eval_catmull_rom_attr(src, sp.cyclic, sp.resolution_u, |w, a, b, c, d| {
            0.5 * (w[0] * a + w[1] * b + w[2] * c + w[3] * d)
        }),
        CurveType::Bezier => {
            let n = src.len();
            if n <= 1 {
                return src.to_vec();
            }
            let offsets = &sp.eval_offsets;
            let total = offsets.last().copied().unwrap_or(n);
            let mut out = Vec::with_capacity(total);
            let segs = if sp.cyclic { n } else { n - 1 };
            for i in 0..segs {
                let next = (i + 1) % n;
                let len = offsets.get(i + 1).copied().unwrap_or(i + 1)
                    .saturating_sub(offsets.get(i).copied().unwrap_or(i))
                    .max(1);
                let step = 1.0 / (len as f32);
                for s in 0..len {
                    out.push(src[i].lerp(src[next], (s as f32) * step));
                }
            }
            if !sp.cyclic {
                out.push(src[n - 1]);
            }
            out
        }
        CurveType::Nurbs => {
            let basis = compute_nurbs_basis(
                src.len(),
                sp.nurbs_order,
                sp.resolution_u,
                sp.cyclic,
                sp.nurbs_knots_mode,
            );
            eval_nurbs_rational_vec3(&basis, sp.nurbs_weights.as_deref(), src)
        }
    }
}

/// Computes tangents and tilt-adjusted normals for a sampled polyline matching Blender v5.2.0.
pub fn compute_tangents_and_normals(
    poly: &[Vec3],
    tilts: &[f32],
    cyclic: bool,
    normal_mode: CurveNormalMode,
    eval_custom_normals: Option<&[Vec3]>,
    bezier_endpoint_tangents: Option<[Vec3; 2]>,
) -> (Vec<Vec3>, Vec<Vec3>) {
    let total = poly.len();
    if total == 0 {
        return (Vec::new(), Vec::new());
    }
    let unique = if cyclic && total >= 2 {
        total - 1
    } else {
        total
    };
    let mut tangents = calculate_tangents(&poly[..unique], cyclic);
    if !cyclic && let Some([first, last]) = bezier_endpoint_tangents && !tangents.is_empty() {
        if let Some(d) = first.try_normalize() {
            tangents[0] = d;
        }
        if let Some(d) = last.try_normalize() {
            let last_idx = tangents.len() - 1;
            tangents[last_idx] = d;
        }
    }

    let mut base_normals = match normal_mode {
        CurveNormalMode::ZUp => calculate_normals_z_up(&tangents),
        CurveNormalMode::MinimumTwist => calculate_normals_minimum(&tangents, cyclic),
        CurveNormalMode::Free => {
            if let Some(custom) = eval_custom_normals && custom.len() == unique {
                custom
                    .iter()
                    .map(|&n| n.try_normalize().unwrap_or(Vec3::Z))
                    .collect()
            } else {
                calculate_normals_z_up(&tangents)
            }
        }
    };

    for (i, norm) in base_normals.iter_mut().enumerate() {
        let tilt = tilts.get(i).copied().unwrap_or(0.0);
        if tilt.abs() > 1.0e-7 && tangents[i].length_squared() > 1.0e-12 {
            *norm = (Quat::from_axis_angle(tangents[i].normalize(), tilt) * *norm)
                .normalize_or(*norm);
        }
    }

    if cyclic && unique < total {
        let t0 = tangents[0];
        let n0 = base_normals[0];
        tangents.push(t0);
        base_normals.push(n0);
    }
    (tangents, base_normals)
}

fn eval_bezier_spline(sp: &EvaluatedSpline) -> (Vec<Vec3>, Vec<f32>, Vec<f32>, Vec<usize>) {
    let n = sp.control_positions.len();
    let res = sp.resolution_u.max(1) as usize;
    let types = sp.bezier_handle_types.as_deref().unwrap_or(&[]);
    let handles = sp.bezier_handles.as_deref().unwrap_or(&[]);
    let offs = bezier_evaluated_offsets(types, sp.cyclic, sp.resolution_u);
    if n == 1 {
        return (
            vec![sp.control_positions[0]],
            vec![sp.control_radii[0]],
            vec![sp.control_tilts[0]],
            offs,
        );
    }
    let total = offs[n];
    let mut pos = Vec::with_capacity(total + 1);
    let mut rad = Vec::with_capacity(total + 1);
    let mut tlt = Vec::with_capacity(total + 1);
    let segs = if sp.cyclic { n } else { n - 1 };
    for seg in 0..segs {
        let next = (seg + 1) % n;
        let len = (offs[seg + 1] - offs[seg]).max(1);
        if len == 1 {
            pos.push(sp.control_positions[seg]);
            rad.push(sp.control_radii[seg]);
            tlt.push(sp.control_tilts[seg]);
        } else {
            let p0 = sp.control_positions[seg];
            let p1 = handles[seg][1];
            let p2 = handles[next][0];
            let p3 = sp.control_positions[next];
            for s in 0..res {
                let t = (s as f32) / (res as f32);
                let u = 1.0 - t;
                pos.push(
                    (u * u * u) * p0
                        + (3.0 * u * u * t) * p1
                        + (3.0 * u * t * t) * p2
                        + (t * t * t) * p3,
                );
                rad.push(sp.control_radii[seg] + (sp.control_radii[next] - sp.control_radii[seg]) * t);
                tlt.push(sp.control_tilts[seg] + (sp.control_tilts[next] - sp.control_tilts[seg]) * t);
            }
        }
    }
    if !sp.cyclic {
        pos.push(sp.control_positions[n - 1]);
        rad.push(sp.control_radii[n - 1]);
        tlt.push(sp.control_tilts[n - 1]);
    }
    (pos, rad, tlt, offs)
}

fn eval_catmull_rom_spline(sp: &EvaluatedSpline) -> (Vec<Vec3>, Vec<f32>, Vec<f32>, Vec<usize>) {
    let n = sp.control_positions.len();
    let mix = |w: [f32; 4], a: f32, b: f32, c: f32, d: f32| {
        0.5 * (w[0] * a + w[1] * b + w[2] * c + w[3] * d)
    };
    let mix3 = |w: [f32; 4], a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
        0.5 * (w[0] * a + w[1] * b + w[2] * c + w[3] * d)
    };
    let pos = eval_catmull_rom_attr(&sp.control_positions, sp.cyclic, sp.resolution_u, mix3);
    let rad = eval_catmull_rom_attr(&sp.control_radii, sp.cyclic, sp.resolution_u, mix);
    let tlt = eval_catmull_rom_attr(&sp.control_tilts, sp.cyclic, sp.resolution_u, mix);
    let res = sp.resolution_u.max(1) as usize;
    let mut offs: Vec<usize> = (0..n).map(|i| i * res).collect();
    offs.push(pos.len());
    (pos, rad, tlt, offs)
}

fn eval_nurbs_spline(sp: &EvaluatedSpline) -> (Vec<Vec3>, Vec<f32>, Vec<f32>, Vec<usize>) {
    let n = sp.control_positions.len();
    let basis = compute_nurbs_basis(
        n,
        sp.nurbs_order,
        sp.resolution_u,
        sp.cyclic,
        sp.nurbs_knots_mode,
    );
    let cw = sp.nurbs_weights.as_deref();
    let pos = eval_nurbs_rational_vec3(&basis, cw, &sp.control_positions);
    let rad = eval_nurbs_rational_f32(&basis, cw, &sp.control_radii);
    let tlt = eval_nurbs_rational_f32(&basis, cw, &sp.control_tilts);
    (pos, rad, tlt, vec![0; n + 1])
}

/// Evaluates `sp` from its control-point arrays (`control_positions`, `control_radii`,
/// `control_tilts`, Bézier handles/types, or NURBS order/knots/weights) into `polyline`,
/// `tangents`, `normals`, `cumulative_lengths`, and `eval_offsets`.
pub fn evaluate_spline(sp: &mut EvaluatedSpline) {
    let n = sp.control_positions.len();
    sp.control_point_count = n;
    if n == 0 {
        sp.polyline = vec![Vec3::ZERO];
        sp.tangents = vec![Vec3::Z];
        sp.normals = vec![Vec3::X];
        sp.radii = vec![1.0];
        sp.tilts = vec![0.0];
        sp.cumulative_lengths = vec![0.0];
        sp.total_length = 0.0;
        sp.eval_offsets = vec![0];
        sp.cyclic = false;
        return;
    }
    if sp.control_radii.len() != n {
        sp.control_radii.resize(n, 1.0);
    }
    if sp.control_tilts.len() != n {
        sp.control_tilts.resize(n, 0.0);
    }
    if sp.curve_type == CurveType::Bezier {
        if sp.bezier_handle_types.as_ref().is_none_or(|t| t.len() != n) {
            sp.bezier_handle_types = Some(vec![[HandleType::Free, HandleType::Free]; n]);
        }
        if sp.bezier_handles.as_ref().is_none_or(|h| h.len() != n) {
            sp.bezier_handles = Some(sp.control_positions.iter().map(|&p| [p, p]).collect());
        }
        if let (Some(types), Some(handles)) = (
            sp.bezier_handle_types.as_deref(),
            sp.bezier_handles.as_deref_mut(),
        ) {
            calculate_auto_handles(sp.cyclic, types, &sp.control_positions, handles);
        }
    }

    let (mut eval_pos, mut eval_rad, mut eval_tilt, offsets) = match sp.curve_type {
        CurveType::Poly => (
            sp.control_positions.clone(),
            sp.control_radii.clone(),
            sp.control_tilts.clone(),
            (0..=n).collect::<Vec<_>>(),
        ),
        CurveType::CatmullRom => eval_catmull_rom_spline(sp),
        CurveType::Bezier => eval_bezier_spline(sp),
        CurveType::Nurbs => eval_nurbs_spline(sp),
    };

    sp.eval_offsets = offsets;

    let eval_custom = if sp.normal_mode == CurveNormalMode::Free {
        sp.custom_normals
            .as_deref()
            .filter(|cn| cn.len() == n)
            .map(|cn| interpolate_point_vec3_to_evaluated(sp, cn))
    } else {
        None
    };

    if sp.cyclic && eval_pos.len() >= 2 {
        eval_pos.push(eval_pos[0]);
        eval_rad.push(eval_rad[0]);
        eval_tilt.push(eval_tilt[0]);
    }

    let endpoint_tangents = (!sp.cyclic && sp.curve_type == CurveType::Bezier)
        .then(|| {
            sp.bezier_handles.as_deref().and_then(|h| {
                if n == 0 {
                    return None;
                }
                let d0 = h[0][1] - sp.control_positions[0];
                let d1 = sp.control_positions[n - 1] - h[n - 1][0];
                Some([d0, d1])
            })
        })
        .flatten();

    let (tangents, normals) = compute_tangents_and_normals(
        &eval_pos,
        &eval_tilt,
        sp.cyclic,
        sp.normal_mode,
        eval_custom.as_deref(),
        endpoint_tangents,
    );

    let m = eval_pos.len();
    let mut cum = Vec::with_capacity(m);
    cum.push(0.0_f32);
    for i in 1..m {
        cum.push(cum[i - 1] + eval_pos[i].distance(eval_pos[i - 1]));
    }
    sp.total_length = cum.last().copied().unwrap_or(0.0);
    sp.cumulative_lengths = cum;
    sp.polyline = eval_pos;
    sp.radii = eval_rad;
    sp.tilts = eval_tilt;
    sp.tangents = tangents;
    sp.normals = normals;
}

/// Evaluates `Normal` built-in for one spline control point (`geometry_component_curves.cc`).
pub fn curve_normal_point_domain(sp: &EvaluatedSpline, ctrl_idx: usize) -> Vec3 {
    if sp.control_point_count == 0 || ctrl_idx >= sp.control_point_count {
        return Vec3::Z;
    }
    match sp.curve_type {
        CurveType::Nurbs => {
            if sp.normal_mode == CurveNormalMode::Free {
                return sp
                    .custom_normals
                    .as_ref()
                    .and_then(|cn| cn.get(ctrl_idx).copied())
                    .unwrap_or(Vec3::Z);
            }
            let tangents = calculate_tangents(&sp.control_positions, sp.cyclic);
            let normals = match sp.normal_mode {
                CurveNormalMode::ZUp => calculate_normals_z_up(&tangents),
                CurveNormalMode::MinimumTwist | CurveNormalMode::Free => {
                    calculate_normals_minimum(&tangents, sp.cyclic)
                }
            };
            normals.get(ctrl_idx).copied().unwrap_or(Vec3::Z)
        }
        CurveType::Poly | CurveType::CatmullRom | CurveType::Bezier => {
            let sample = sp.control_sample(ctrl_idx);
            sp.normals.get(sample).copied().unwrap_or(Vec3::Z)
        }
    }
}

/// Returns the spline arc-length distance and total length for `SplineParameter` on `Point`.
pub fn spline_point_length_and_total(sp: &EvaluatedSpline, local: usize) -> (f32, f32) {
    if sp.curve_type == CurveType::Nurbs {
        let pos = &sp.control_positions;
        if pos.is_empty() {
            return (0.0, 0.0);
        }
        let mut len = 0.0_f32;
        let mut at = 0.0_f32;
        for i in 0..pos.len().saturating_sub(1) {
            if i == local {
                at = len;
            }
            len += pos[i].distance(pos[i + 1]);
        }
        if local >= pos.len() - 1 {
            at = len;
        }
        if sp.cyclic && pos.len() >= 2 {
            len += pos[0].distance(pos[pos.len() - 1]);
        }
        return (at, len);
    }
    let sample = sp.control_sample(local);
    let dist = sp.cumulative_lengths.get(sample).copied().unwrap_or(0.0);
    (dist, sp.total_length)
}

/// Updates curve control-point positions via `field(geo, global_ctrl_idx)`, translating Bézier
/// handles rigidly and recalculating auto/vector/align handles (`GeometryNodeSetPosition`).
pub fn set_curve_positions(geo: GeoData, field: &impl Fn(&GeoData, usize) -> Vec3) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let curve_ctx = GeoData::from_curves(Arc::clone(curve));
    let mut global = 0_usize;
    let mut splines = Vec::with_capacity(curve.splines.len());
    for sp in &curve.splines {
        let n = sp.control_point_count;
        let mut next = sp.clone();
        if n > 0 {
            if next.control_positions.len() != n {
                next.control_positions = (0..n)
                    .map(|j| next.polyline[next.control_sample(j)])
                    .collect();
            }
            let old_pos = next.control_positions.clone();
            let new_pos: Vec<Vec3> = (0..n).map(|j| field(&curve_ctx, global + j)).collect();
            if let Some(handles) = next.bezier_handles.as_mut() {
                for (j, pair) in handles.iter_mut().enumerate().take(n) {
                    let delta = new_pos[j] - old_pos[j];
                    pair[0] += delta;
                    pair[1] += delta;
                }
            }
            next.control_positions = new_pos;
            evaluate_spline(&mut next);
        }
        global += n;
        splines.push(next);
    }
    let mut out = geo;
    out.curves = Some(Arc::new(EvaluatedCurve { splines }));
    out
}

/// Deletes curve control points where `delete_mask(geo, global_ctrl_idx)` returns `true`.
pub fn delete_curve_points(
    geo: GeoData,
    delete_mask: &impl Fn(&GeoData, usize) -> bool,
) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let curve_ctx = GeoData::from_curves(Arc::clone(curve));
    let mut global = 0_usize;
    let mut splines = Vec::new();
    for sp in &curve.splines {
        let n = sp.control_point_count;
        let keep: Vec<usize> = (0..n)
            .filter(|&j| !delete_mask(&curve_ctx, global + j))
            .collect();
        global += n;
        if keep.is_empty() {
            continue;
        }
        if keep.len() == n {
            splines.push(sp.clone());
            continue;
        }
        let mut next = sp.clone();
        next.control_point_count = keep.len();
        if sp.control_positions.len() == n {
            next.control_positions = keep.iter().map(|&j| sp.control_positions[j]).collect();
        } else {
            next.control_positions = keep
                .iter()
                .map(|&j| sp.polyline[sp.control_sample(j)])
                .collect();
        }
        next.control_radii = keep
            .iter()
            .map(|&j| {
                sp.control_radii
                    .get(j)
                    .copied()
                    .unwrap_or_else(|| sp.radii[sp.control_sample(j)])
            })
            .collect();
        next.control_tilts = keep
            .iter()
            .map(|&j| {
                sp.control_tilts
                    .get(j)
                    .copied()
                    .unwrap_or_else(|| sp.tilts[sp.control_sample(j)])
            })
            .collect();
        next.bezier_handles = sp
            .bezier_handles
            .as_ref()
            .map(|h| keep.iter().map(|&j| h[j]).collect());
        next.bezier_handle_types = sp
            .bezier_handle_types
            .as_ref()
            .map(|ht| keep.iter().map(|&j| ht[j]).collect());
        next.nurbs_weights = sp
            .nurbs_weights
            .as_ref()
            .map(|w| keep.iter().map(|&j| w[j]).collect());
        next.custom_normals = sp
            .custom_normals
            .as_ref()
            .map(|cn| keep.iter().map(|&j| cn[j]).collect());
        for ((domain, _), col) in &mut next.attributes {
            if *domain == AttrDomainIr::Point {
                *col = col.gather(&keep);
            }
        }
        evaluate_spline(&mut next);
        splines.push(next);
    }
    let mut out = geo;
    out.curves = if splines.is_empty() {
        None
    } else {
        Some(Arc::new(EvaluatedCurve { splines }))
    };
    out
}

/// Deletes splines where `delete_mask(geo, spline_idx)` returns `true` (`AttrDomainIr::Curve`).
pub fn delete_curves(geo: GeoData, delete_mask: &impl Fn(&GeoData, usize) -> bool) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let curve_ctx = GeoData::from_curves(Arc::clone(curve));
    let splines: Vec<EvaluatedSpline> = curve
        .splines
        .iter()
        .enumerate()
        .filter(|(i, _)| !delete_mask(&curve_ctx, *i))
        .map(|(_, sp)| sp.clone())
        .collect();
    let mut out = geo;
    out.curves = if splines.is_empty() {
        None
    } else {
        Some(Arc::new(EvaluatedCurve { splines }))
    };
    out
}
