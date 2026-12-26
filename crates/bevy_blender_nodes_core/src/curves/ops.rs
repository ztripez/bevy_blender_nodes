//! Core Blender v5.2.0 curve spline evaluators, frame computations, and curve editing ops.

use super::{EvaluatedCurve, EvaluatedSpline, normalize_div};
use crate::domain::FieldCtx;
use crate::domain::{AttrColumn, GeoData, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Mat3, Mat4, Quat, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

/// Blender curve spline interpolation model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
            "ALIGN" | "ALIGNED" => Self::Align,
            _ => Self::Auto,
        }
    }
}

/// Curve normal calculation mode (`GeometryNodeSetCurveNormal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FilletMode {
    /// Replace corners with two Bézier points connected by an arc approximation.
    #[default]
    Bezier,
    /// Replace corners with `Count + 1` polygonal arc points.
    Poly,
}

/// Output topology mode for `GeometryNodeFillCurve`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FillMode {
    /// Flat-shaded triangle soup within interior regions.
    #[default]
    Triangles,
    /// Interior triangles merged into polygonal N-gons.
    Ngons,
}

/// Winding fill rule for `GeometryNodeFillCurve`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FillRule {
    /// Fill regions with odd winding number (`|w| % 2 == 1`).
    #[default]
    EvenOdd,
    /// Fill regions with non-zero winding number (`w != 0`).
    NonZero,
}

/// Bitflag selection of left and/or right Bézier handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
        normalize_div(Vec3::new(tangent.y, -tangent.x, 0.0))
    }
}

/// Blender's `safe_asinf`.
fn safe_asinf(a: f32) -> f32 {
    if a <= -1.0 {
        -std::f32::consts::FRAC_PI_2
    } else if a >= 1.0 {
        std::f32::consts::FRAC_PI_2
    } else {
        a.asin()
    }
}

/// Blender's `angle_normalized_v3v3`: the angle between two unit vectors via the chord length.
pub(crate) fn angle_normalized_v3v3(v1: Vec3, v2: Vec3) -> f32 {
    if v1.dot(v2) >= 0.0 {
        return 2.0 * safe_asinf(v1.distance(v2) / 2.0);
    }
    std::f32::consts::PI - 2.0 * safe_asinf(v1.distance(-v2) / 2.0)
}

/// Blender's `normalize_v3_v3`: multiplies by the reciprocal length (unlike `math::normalize`).
fn normalize_v3_mul(v: Vec3) -> Vec3 {
    let d = v.length_squared();
    if d > 1.0e-35 {
        v * (1.0 / d.sqrt())
    } else {
        Vec3::ZERO
    }
}

/// Blender's `angle_signed_on_axis_v3v3_v3`, in `[0, 2 * PI)`.
fn angle_signed_on_axis_v3v3_v3(v1: Vec3, v2: Vec3, axis: Vec3) -> f32 {
    let v1_proj = v1 + axis * -v1.dot(axis);
    let v2_proj = v2 + axis * -v2.dot(axis);
    let angle = angle_normalized_v3v3(normalize_v3_mul(v1_proj), normalize_v3_mul(v2_proj));
    if v2_proj.cross(v1_proj).dot(axis) < 0.0 {
        std::f32::consts::TAU - angle
    } else {
        angle
    }
}

/// Blender's `math::rotate_direction_around_axis` for a unit `axis`.
pub(crate) fn rotate_direction_around_axis(direction: Vec3, axis: Vec3, angle: f32) -> Vec3 {
    if angle == 0.0 || direction.abs().max_element() <= f32::EPSILON {
        return direction;
    }
    let axis_scaled = axis * direction.dot(axis);
    let diff = direction - axis_scaled;
    let cross = axis.cross(diff);
    axis_scaled + diff * angle.cos() + cross * angle.sin()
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
        return normalize_div(binormal.cross(normal));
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
        tangents[i] = direction_bisect(
            positions[i],
            positions[i + 1],
            &mut prev_delta,
            &mut prev_equal,
        );
    }
    if is_cyclic {
        let first = positions[0];
        tangents[n - 1] =
            direction_bisect(positions[n - 1], first, &mut prev_delta, &mut prev_equal);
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
    if last_tangent == Vec3::ZERO || current_tangent == Vec3::ZERO {
        return last_normal;
    }
    let angle = angle_normalized_v3v3(last_tangent, current_tangent);
    if angle != 0.0 {
        let axis = normalize_div(last_tangent.cross(current_tangent));
        if axis != Vec3::ZERO {
            return normalize_div(rotate_direction_around_axis(last_normal, axis, angle));
        }
    }
    last_normal
}

/// Computes minimum-twist normals matching Blender `bke::curves::poly::calculate_normals_minimum`,
/// spreading the cyclic closure correction evenly over the points.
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
    if !cyclic {
        return normals;
    }

    let uncorrected_last = calculate_next_normal(normals[n - 1], tangents[n - 1], tangents[0]);
    let mut correction = angle_signed_on_axis_v3v3_v3(normals[0], uncorrected_last, tangents[0]);
    if f64::from(correction) > std::f64::consts::PI {
        correction = (f64::from(correction) - std::f64::consts::TAU) as f32;
    }
    let step = correction / n as f32;
    for (i, (norm, &axis)) in normals.iter_mut().zip(tangents).enumerate() {
        if axis != Vec3::ZERO {
            *norm = rotate_direction_around_axis(*norm, axis, step * i as f32);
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
pub fn calculate_align_both_handles(
    position: Vec3,
    left_handle: Vec3,
    right_handle: Vec3,
) -> (Vec3, Vec3) {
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

fn nurbs_knots(points_num: usize, mode: NurbsKnotsMode, order: usize, cyclic: bool) -> Vec<f32> {
    let knots_len = points_num + order + usize::from(cyclic) * (order - 1);
    let mut knots = vec![0.0_f32; knots_len];
    let is_bezier = matches!(
        mode,
        NurbsKnotsMode::Bezier | NurbsKnotsMode::EndpointBezier
    );
    let is_end_point = matches!(
        mode,
        NurbsKnotsMode::Endpoint | NurbsKnotsMode::EndpointBezier
    );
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

fn eval_nurbs_rational_f32(
    basis: &NurbsBasis,
    ctrl_weights: Option<&[f32]>,
    src: &[f32],
) -> Vec<f32> {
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
        out.push(if wsum.abs() > 1.0e-12 {
            acc / wsum
        } else {
            0.0
        });
    }
    out
}

fn eval_nurbs_rational_vec3(
    basis: &NurbsBasis,
    ctrl_weights: Option<&[f32]>,
    src: &[Vec3],
) -> Vec<Vec3> {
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
        CurveType::CatmullRom => {
            eval_catmull_rom_attr(src, sp.cyclic, sp.resolution_u, |w, a, b, c, d| {
                0.5 * (w[0] * a + w[1] * b + w[2] * c + w[3] * d)
            })
        }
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
                let len = offsets
                    .get(i + 1)
                    .copied()
                    .unwrap_or(i + 1)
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
        CurveType::CatmullRom => {
            eval_catmull_rom_attr(src, sp.cyclic, sp.resolution_u, |w, a, b, c, d| {
                0.5 * (w[0] * a + w[1] * b + w[2] * c + w[3] * d)
            })
        }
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
                let len = offsets
                    .get(i + 1)
                    .copied()
                    .unwrap_or(i + 1)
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
    if !cyclic
        && let Some([first, last]) = bezier_endpoint_tangents
        && !tangents.is_empty()
    {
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
            if let Some(custom) = eval_custom_normals
                && custom.len() == unique
            {
                custom.iter().map(|&n| normalize_div(n)).collect()
            } else {
                calculate_normals_z_up(&tangents)
            }
        }
    };

    // Blender's `rotate_directions_around_axes` with the evaluated tilts.
    for (i, norm) in base_normals.iter_mut().enumerate() {
        let tilt = tilts.get(i).copied().unwrap_or(0.0);
        if tangents[i] != Vec3::ZERO {
            *norm = rotate_direction_around_axis(*norm, tangents[i], tilt);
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
                rad.push(
                    sp.control_radii[seg] + (sp.control_radii[next] - sp.control_radii[seg]) * t,
                );
                tlt.push(
                    sp.control_tilts[seg] + (sp.control_tilts[next] - sp.control_tilts[seg]) * t,
                );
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
    evaluate_spline_handles(sp, true);
}

/// [`evaluate_spline`] without recalculating automatic and aligned Bézier handles. Blender
/// keeps the handle positions of a legacy curve object as stored (`curve_legacy_convert.cc`).
pub fn evaluate_spline_keeping_handles(sp: &mut EvaluatedSpline) {
    evaluate_spline_handles(sp, false);
}

fn evaluate_spline_handles(sp: &mut EvaluatedSpline, recalculate_handles: bool) {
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
        // Blender's default for the points of a curve that has the attribute.
        let missing = if sp.has_radius { 1.0 } else { 0.0 };
        sp.control_radii.resize(n, missing);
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
        if let (true, Some(types), Some(handles)) = (
            recalculate_handles,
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
pub fn set_curve_positions(geo: GeoData, field: &impl Fn(&FieldCtx<'_>, usize) -> Vec3) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let curve_ctx = GeoData::from_curves(Arc::clone(curve));
    let mut global = 0_usize;
    let mut splines = Vec::with_capacity(curve.splines.len());
    let curve_ctx_fields = curve_ctx.fields();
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
            let new_pos: Vec<Vec3> = (0..n)
                .map(|j| field(&curve_ctx_fields, global + j))
                .collect();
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
    let edited = curve.with_splines(splines);
    let mut out = geo;
    out.curves = Some(Arc::new(edited));
    out
}

/// Deletes curve control points where `delete_mask(geo, global_ctrl_idx)` returns `true`.
pub fn delete_curve_points(
    geo: GeoData,
    delete_mask: &impl Fn(&FieldCtx<'_>, usize) -> bool,
) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let curve_ctx = GeoData::from_curves(Arc::clone(curve));
    let mut global = 0_usize;
    let mut splines = Vec::new();
    let curve_ctx_fields = curve_ctx.fields();
    for sp in &curve.splines {
        let n = sp.control_point_count;
        let keep: Vec<usize> = (0..n)
            .filter(|&j| !delete_mask(&curve_ctx_fields, global + j))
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
    let kept = (!splines.is_empty()).then(|| Arc::new(curve.with_splines(splines)));
    let mut out = geo;
    out.curves = kept;
    out
}

/// Deletes splines where `delete_mask(geo, spline_idx)` returns `true` (`AttrDomainIr::Curve`).
pub fn delete_curves(geo: GeoData, delete_mask: &impl Fn(&FieldCtx<'_>, usize) -> bool) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let curve_ctx = GeoData::from_curves(Arc::clone(curve));
    let curve_ctx_fields = curve_ctx.fields();
    let splines: Vec<EvaluatedSpline> = curve
        .splines
        .iter()
        .enumerate()
        .filter(|(i, _)| !delete_mask(&curve_ctx_fields, *i))
        .map(|(_, sp)| sp.clone())
        .collect();
    let kept = (!splines.is_empty()).then(|| Arc::new(curve.with_splines(splines)));
    let mut out = geo;
    out.curves = kept;
    out
}

/// Computes Blender's full orientation quaternion `(normal, binormal, tangent)` and converts
/// to XYZ Euler angles in radians (`node_geo_curve_to_points.cc:78-91`).
pub fn tangent_normal_to_rotation_euler(tangent: Vec3, normal: Vec3) -> Vec3 {
    let t = tangent.normalize_or(Vec3::Z);
    let binormal = t.cross(normal).normalize_or_zero();
    if binormal.length_squared() < 1.0e-12 {
        return crate::quat_to_euler_xyz(crate::align_rotation_to_vector_z_auto(t));
    }
    let ortho_normal = binormal.cross(t).normalize_or(normal);
    let mat = bevy_math::Mat3::from_cols(ortho_normal, binormal, t);
    crate::quat_to_euler_xyz(Quat::from_mat3(&mat))
}

/// Per-curve integer count callback for curve-to-points resampling.
pub type CurveCountField<'a> = &'a dyn Fn(&FieldCtx<'_>, usize) -> i32;

/// Per-curve arc-length step callback for curve-to-points resampling.
pub type CurveLengthField<'a> = &'a dyn Fn(&FieldCtx<'_>, usize) -> f32;

fn sample_resampled_frame(sp: &EvaluatedSpline, i: usize, count: usize) -> (Vec3, Vec3) {
    if sp.polyline.is_empty() || sp.tangents.is_empty() || sp.normals.is_empty() {
        return (Vec3::Z, Vec3::X);
    }
    if count <= 1 || sp.total_length <= 0.0 || sp.polyline.len() <= 1 {
        return (sp.tangents[0], sp.normals[0]);
    }
    let steps = count.saturating_sub(usize::from(!sp.cyclic)).max(1) as f32;
    let target = (i as f32 / steps).clamp(0.0, 1.0) * sp.total_length;
    let (i0, frac) = sp.sample_segment(target);
    let i1 = (i0 + 1).min(sp.polyline.len() - 1);
    let t = sp.tangents[i0]
        .lerp(sp.tangents[i1], frac)
        .normalize_or_zero();
    let n = sp.normals[i0]
        .lerp(sp.normals[i1], frac)
        .normalize_or_zero();
    (t, n)
}

/// Converts curve splines into a point cloud using Curve-domain `count` / `length` fields,
/// storing tangent, normal, and rotation under anonymous `\0ctp_*` point attributes.
pub fn curve_to_points_with_fields(
    geo: &GeoData,
    count_fn: Option<CurveCountField<'_>>,
    length_fn: Option<CurveLengthField<'_>>,
) -> GeoData {
    let Some(curve) = &geo.curves else {
        return GeoData::default();
    };
    let mut points = crate::domain::PointTable {
        is_point_cloud: true,
        ..Default::default()
    };
    let mut normals = Vec::new();
    let mut tangents = Vec::new();
    let mut rotations = Vec::new();
    let mut radii = Vec::new();

    let geo_fields = geo.fields();
    for (si, sp) in curve.splines.iter().enumerate() {
        let resampled;
        let (active, is_resampled) = if let Some(f) = count_fn {
            let cnt = f(&geo_fields, si).max(1) as u32;
            resampled = sp.resample_count(cnt);
            (&resampled, true)
        } else if let Some(f) = length_fn {
            let len = f(&geo_fields, si).max(0.0);
            resampled = sp.resample_length(len, true);
            (&resampled, true)
        } else {
            (sp, false)
        };

        let start = points.len();
        let out_count = active.evaluated_point_count();
        for i in 0..out_count {
            let (t, n) = if is_resampled {
                sample_resampled_frame(sp, i, out_count)
            } else {
                (active.tangents[i], active.normals[i])
            };
            points.positions.push(active.polyline[i]);
            normals.push(n);
            tangents.push(t);
            rotations.push(tangent_normal_to_rotation_euler(t, n));
            radii.push(active.radii[i]);
        }
        active.append_attributes(&mut points, start);
    }

    if !curve.splines.iter().any(|spline| spline.has_radius) {
        radii.clear();
    }
    GeoData {
        points: crate::domain::PointTable {
            normals: normals.clone(),
            radii,
            ..points
        },
        ..GeoData::default()
    }
    .store_attribute("\0ctp_tangent", crate::domain::AttrColumn::Vec3(tangents))
    .store_attribute("\0ctp_normal", crate::domain::AttrColumn::Vec3(normals))
    .store_attribute("\0ctp_rotation", crate::domain::AttrColumn::Vec3(rotations))
}

/// Three-point circle calculation matching `node_geo_curve_primitive_circle.cc`.
/// Returns `(center, curve)`; returns `(Vec3::ZERO, empty)` if points are colinear or coincident.
pub fn circle_from_points(resolution: i32, p1: Vec3, p2: Vec3, p3: Vec3) -> (Vec3, EvaluatedCurve) {
    use bevy_math::DVec3;

    let res = resolution.max(3) as usize;
    let d12 = p2 - p1;
    let d23 = p3 - p2;
    let d13 = p3 - p1;
    if d12.length_squared() < 1.0e-12
        || d23.length_squared() < 1.0e-12
        || d13.length_squared() < 1.0e-12
    {
        return (Vec3::ZERO, EvaluatedCurve::default());
    }
    let a = d12.normalize();
    let b = d13.normalize();
    if a.abs_diff_eq(b, 1.0e-6) || a.abs_diff_eq(-b, 1.0e-6) {
        return (Vec3::ZERO, EvaluatedCurve::default());
    }

    let p1d = p1.as_dvec3();
    let p2d = p2.as_dvec3();
    let p3d = p3.as_dvec3();
    let q1 = (p1d + p2d) * 0.5;
    let q2 = (p2d + p3d) * 0.5;
    let v1 = (p2d - p1d).normalize();
    let v2 = (p3d - p2d).normalize();
    let cross = v1.cross(v2);
    if cross.length_squared() < 1.0e-16 {
        return (Vec3::ZERO, EvaluatedCurve::default());
    }
    let v3 = cross.normalize();
    let v4 = v3.cross(v1).normalize();

    let c23 = v1.cross(v2);
    let c31 = v2.cross(v3);
    let c12 = v3.cross(v1);
    let det = v3.dot(c23);
    if det.abs() < 1.0e-14 {
        return (Vec3::ZERO, EvaluatedCurve::default());
    }
    let rhs1 = v3.dot(q1);
    let rhs2 = v1.dot(q1);
    let rhs3 = v2.dot(q2);
    let center_d: DVec3 = (rhs1 * c23 + rhs2 * c31 + rhs3 * c12) / det;
    let r = p1d.distance(center_d);
    let center = center_d.as_vec3();
    let v1_f = v1.as_vec3();
    let v4_f = v4.as_vec3();
    // Blender: `center + r * sin(theta) * v1 + r * cos(theta) * v4`, with a double step
    // rounded to float and the C trigonometry evaluated in double.
    let step = (std::f64::consts::TAU / res as f64) as f32;
    let r = f64::from(r as f32);
    let mut pts = Vec::with_capacity(res);
    for i in 0..res {
        let theta = f64::from(step * (i as f32));
        let s = (r * theta.sin()) as f32;
        let c = (r * theta.cos()) as f32;
        pts.push(center + s * v1_f + c * v4_f);
    }
    (
        center,
        EvaluatedCurve::from(vec![EvaluatedSpline::from_polyline(
            pts,
            Vec::new(),
            vec![0.0; res],
            true,
        )]),
    )
}

/// Builds a two-point poly line curve from start point, direction, and length.
pub fn curve_line_direction(start: Vec3, direction: Vec3, length: f32) -> EvaluatedCurve {
    let end = start + direction.normalize_or_zero() * length;
    EvaluatedCurve::line(start, end)
}

/// Builds a cyclic 4-point poly quadrilateral matching `node_geo_curve_primitive_quadrilateral.cc`.
pub fn quadrilateral_mode(mode: QuadMode, a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> EvaluatedCurve {
    let pts = match mode {
        QuadMode::Rectangle => {
            let hw = a.x.max(0.0) * 0.5;
            let hh = b.x.max(0.0) * 0.5;
            vec![
                Vec3::new(hw, hh, 0.0),
                Vec3::new(-hw, hh, 0.0),
                Vec3::new(-hw, -hh, 0.0),
                Vec3::new(hw, -hh, 0.0),
            ]
        }
        QuadMode::Parallelogram => {
            let hw = a.x.max(0.0) * 0.5;
            let hh = b.x.max(0.0) * 0.5;
            let ho = c.x * 0.5;
            vec![
                Vec3::new(hw + ho, hh, 0.0),
                Vec3::new(-hw + ho, hh, 0.0),
                Vec3::new(-hw - ho, -hh, 0.0),
                Vec3::new(hw - ho, -hh, 0.0),
            ]
        }
        QuadMode::Trapezoid => {
            let hb = a.x.max(0.0) * 0.5;
            let ht = b.x.max(0.0) * 0.5;
            let off = c.x;
            let hh = d.x.max(0.0) * 0.5;
            vec![
                Vec3::new(ht + off, hh, 0.0),
                Vec3::new(-ht + off, hh, 0.0),
                Vec3::new(-hb, -hh, 0.0),
                Vec3::new(hb, -hh, 0.0),
            ]
        }
        QuadMode::Kite => {
            let hw = a.x.max(0.0) * 0.5;
            let bh = b.x.max(0.0);
            let th = c.x;
            vec![
                Vec3::new(0.0, -bh, 0.0),
                Vec3::new(hw, 0.0, 0.0),
                Vec3::new(0.0, th, 0.0),
                Vec3::new(-hw, 0.0, 0.0),
            ]
        }
        QuadMode::Points => vec![a, b, c, d],
    };
    EvaluatedCurve::from(vec![EvaluatedSpline::from_polyline(
        pts,
        Vec::new(),
        vec![0.0; 4],
        true,
    )])
}

/// Resolves `(spline_idx, control_offset, eval_i0, eval_i1, frac)` for `SampleCurve`.
pub fn sample_curve_location(
    curve: &EvaluatedCurve,
    curve_index: i32,
    param: f32,
    use_length: bool,
    use_all_curves: bool,
) -> Option<(usize, usize, usize, usize, f32)> {
    if curve.splines.is_empty() {
        return None;
    }
    let (si, len_in_curve) = if use_all_curves {
        let total = curve.total_length();
        let mut target = if use_length {
            param.clamp(0.0, total)
        } else {
            param.clamp(0.0, 1.0) * total
        };
        let mut picked = curve.splines.len() - 1;
        for (idx, sp) in curve.splines.iter().enumerate() {
            if target <= sp.total_length || idx + 1 == curve.splines.len() {
                picked = idx;
                break;
            }
            target -= sp.total_length;
        }
        (
            picked,
            target.clamp(0.0, curve.splines[picked].total_length),
        )
    } else {
        if curve_index < 0 || (curve_index as usize) >= curve.splines.len() {
            return None;
        }
        let idx = curve_index as usize;
        let sp = &curve.splines[idx];
        let l = if use_length {
            param
        } else {
            param.clamp(0.0, 1.0) * sp.total_length
        };
        (idx, l)
    };
    let ctrl_start: usize = curve.splines[..si]
        .iter()
        .map(|s| s.control_point_count)
        .sum();
    let sp = &curve.splines[si];
    if sp.polyline.len() <= 1 || sp.total_length <= 0.0 {
        return Some((si, ctrl_start, 0, 0, 0.0));
    }
    let (i0, frac) = sp.sample_segment(len_in_curve);
    let i1 = (i0 + 1).min(sp.polyline.len() - 1);
    Some((si, ctrl_start, i0, i1, frac))
}

/// Samples full position, tangent, normal, radius, and tilt with `use_all_curves` support.
pub fn sample_curve_full(
    curve: &EvaluatedCurve,
    curve_index: i32,
    param: f32,
    use_length: bool,
    use_all_curves: bool,
) -> super::CurveSample {
    let empty = super::CurveSample {
        position: Vec3::ZERO,
        tangent: Vec3::ZERO,
        normal: Vec3::ZERO,
        radius: 0.0,
        tilt: 0.0,
    };
    let Some((si, _, i0, i1, frac)) =
        sample_curve_location(curve, curve_index, param, use_length, use_all_curves)
    else {
        return empty;
    };
    let sp = &curve.splines[si];
    if sp.polyline.is_empty() {
        return empty;
    }
    if i0 == i1 {
        return super::CurveSample {
            position: sp.polyline[i0],
            tangent: sp.tangents.get(i0).copied().unwrap_or(Vec3::Z),
            normal: sp.normals.get(i0).copied().unwrap_or(Vec3::X),
            radius: sp.radii.get(i0).copied().unwrap_or(1.0),
            tilt: sp.tilts.get(i0).copied().unwrap_or(0.0),
        };
    }
    let pos = sp.polyline[i0].lerp(sp.polyline[i1], frac);
    let tan = sp.tangents[i0]
        .lerp(sp.tangents[i1], frac)
        .try_normalize()
        .unwrap_or_else(|| (sp.polyline[i1] - sp.polyline[i0]).normalize_or(Vec3::Z));
    let n = sp.normals[i0]
        .lerp(sp.normals[i1], frac)
        .try_normalize()
        .unwrap_or_else(|| fallback_z_up_normal(tan));
    super::CurveSample {
        position: pos,
        tangent: tan,
        normal: n,
        radius: sp.radii[i0] + (sp.radii[i1] - sp.radii[i0]) * frac,
        tilt: sp.tilts[i0] + (sp.tilts[i1] - sp.tilts[i0]) * frac,
    }
}

/// Evaluates an `f32` control-point slice at sampled `(i0, i1, frac)` along `sp`.
pub fn sample_curve_value_f32(
    sp: &EvaluatedSpline,
    vals: &[f32],
    i0: usize,
    i1: usize,
    frac: f32,
) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut eval = interpolate_point_f32_to_evaluated(sp, vals);
    if eval.is_empty() {
        return 0.0;
    }
    if sp.cyclic && eval.len() >= 2 {
        eval.push(eval[0]);
    }
    let a = eval.get(i0).copied().unwrap_or(eval[0]);
    let b = eval.get(i1).copied().unwrap_or(a);
    a + (b - a) * frac
}

/// Evaluates an `i32` control-point slice at sampled `(i0, i1, frac)` along `sp`.
pub fn sample_curve_value_i32(
    sp: &EvaluatedSpline,
    vals: &[i32],
    i0: usize,
    i1: usize,
    frac: f32,
) -> i32 {
    let as_f: Vec<f32> = vals.iter().map(|&v| v as f32).collect();
    sample_curve_value_f32(sp, &as_f, i0, i1, frac).round() as i32
}

/// Evaluates a `bool` control-point slice at sampled `(i0, i1, frac)` along `sp`.
pub fn sample_curve_value_bool(
    sp: &EvaluatedSpline,
    vals: &[bool],
    i0: usize,
    i1: usize,
    frac: f32,
) -> bool {
    let as_f: Vec<f32> = vals.iter().map(|&b| if b { 1.0 } else { 0.0 }).collect();
    sample_curve_value_f32(sp, &as_f, i0, i1, frac) >= 0.5
}

/// Evaluates a `Vec3` control-point slice at sampled `(i0, i1, frac)` along `sp`.
pub fn sample_curve_value_vec3(
    sp: &EvaluatedSpline,
    vals: &[Vec3],
    i0: usize,
    i1: usize,
    frac: f32,
) -> Vec3 {
    if vals.is_empty() {
        return Vec3::ZERO;
    }
    let mut eval = interpolate_point_vec3_to_evaluated(sp, vals);
    if eval.is_empty() {
        return Vec3::ZERO;
    }
    if sp.cyclic && eval.len() >= 2 {
        eval.push(eval[0]);
    }
    let a = eval.get(i0).copied().unwrap_or(eval[0]);
    let b = eval.get(i1).copied().unwrap_or(a);
    a.lerp(b, frac)
}

/// Per-element boolean field callback for curve / point selections.
pub type CurveBoolField<'a> = &'a dyn Fn(&FieldCtx<'_>, usize) -> bool;

/// Per-element integer field callback for curve / point integer sockets.
pub type CurveIntField<'a> = &'a dyn Fn(&FieldCtx<'_>, usize) -> i32;

/// Per-element float field callback for curve / point float sockets.
pub type CurveFloatField<'a> = &'a dyn Fn(&FieldCtx<'_>, usize) -> f32;

fn blank_spline_like(sp: &EvaluatedSpline, curve_type: CurveType) -> EvaluatedSpline {
    EvaluatedSpline {
        attributes: BTreeMap::new(),
        control_point_count: 0,
        curve_type,
        resolution_u: sp.resolution_u,
        control_positions: Vec::new(),
        has_radius: sp.has_radius,
        control_radii: Vec::new(),
        control_tilts: Vec::new(),
        bezier_handles: None,
        bezier_handle_types: None,
        nurbs_order: sp.nurbs_order,
        nurbs_knots_mode: sp.nurbs_knots_mode,
        nurbs_weights: None,
        normal_mode: sp.normal_mode,
        custom_normals: None,
        eval_offsets: Vec::new(),
        polyline: Vec::new(),
        tangents: Vec::new(),
        normals: Vec::new(),
        radii: Vec::new(),
        tilts: Vec::new(),
        cumulative_lengths: Vec::new(),
        total_length: 0.0,
        cyclic: sp.cyclic,
    }
}

fn mix_f32_rows(src: &[f32], weights: &[Vec<(usize, f32)>]) -> Vec<f32> {
    weights
        .iter()
        .map(|row| {
            row.iter()
                .map(|&(idx, w)| src.get(idx).copied().unwrap_or(0.0) * w)
                .sum()
        })
        .collect()
}

fn mix_vec3_rows(src: &[Vec3], weights: &[Vec<(usize, f32)>]) -> Vec<Vec3> {
    weights
        .iter()
        .map(|row| {
            row.iter().fold(Vec3::ZERO, |acc, &(idx, w)| {
                acc + src.get(idx).copied().unwrap_or(Vec3::ZERO) * w
            })
        })
        .collect()
}

/// Weighted rotation blend: aligns signs with the first key, then renormalizes.
fn mix_quat_rows(values: &[Quat], weights: &[Vec<(usize, f32)>]) -> Vec<Quat> {
    weights
        .iter()
        .map(|row| {
            let mut first = None;
            let mut sum = Vec4::ZERO;
            for &(idx, weight) in row {
                let q = Vec4::from(values.get(idx).copied().unwrap_or(Quat::IDENTITY));
                let sign = if q.dot(*first.get_or_insert(q)) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                sum += q * sign * weight;
            }
            if sum.length_squared() > 0.0 {
                Quat::from_vec4(sum.normalize())
            } else {
                Quat::IDENTITY
            }
        })
        .collect()
}

/// Weighted component-wise matrix blend; an empty row keeps the identity.
fn mix_mat4_rows(values: &[Mat4], weights: &[Vec<(usize, f32)>]) -> Vec<Mat4> {
    weights
        .iter()
        .map(|row| {
            if row.is_empty() {
                return Mat4::IDENTITY;
            }
            let mut sum = [0.0_f32; 16];
            for &(idx, weight) in row {
                let cols = values
                    .get(idx)
                    .copied()
                    .unwrap_or(Mat4::IDENTITY)
                    .to_cols_array();
                for (dst, src) in sum.iter_mut().zip(cols) {
                    *dst += src * weight;
                }
            }
            Mat4::from_cols_array(&sum)
        })
        .collect()
}

fn mix_spline_attributes(
    attrs: &BTreeMap<(AttrDomainIr, String), AttrColumn>,
    weights: &[Vec<(usize, f32)>],
) -> BTreeMap<(AttrDomainIr, String), AttrColumn> {
    let mut out = BTreeMap::new();
    for ((dom, name), col) in attrs {
        if *dom != AttrDomainIr::Point {
            out.insert((*dom, name.clone()), col.clone());
            continue;
        }
        let mixed = match col {
            AttrColumn::Float(v) => AttrColumn::Float(mix_f32_rows(v, weights)),
            AttrColumn::Int(v) => AttrColumn::Int(
                weights
                    .iter()
                    .map(|row| {
                        let sum: f32 = row
                            .iter()
                            .map(|&(idx, w)| v.get(idx).copied().unwrap_or(0) as f32 * w)
                            .sum();
                        sum.round() as i32
                    })
                    .collect(),
            ),
            AttrColumn::Bool(v) => AttrColumn::Bool(
                weights
                    .iter()
                    .map(|row| {
                        let sum: f32 = row
                            .iter()
                            .map(|&(idx, w)| {
                                if v.get(idx).copied().unwrap_or(false) {
                                    w
                                } else {
                                    0.0
                                }
                            })
                            .sum();
                        sum >= 0.5
                    })
                    .collect(),
            ),
            AttrColumn::Vec3(v) => AttrColumn::Vec3(mix_vec3_rows(v, weights)),
            AttrColumn::Color(v) => AttrColumn::Color(
                weights
                    .iter()
                    .map(|row| {
                        row.iter().fold([0.0; 4], |acc, &(idx, w)| {
                            let c = v.get(idx).copied().unwrap_or([0.0; 4]);
                            [
                                acc[0] + c[0] * w,
                                acc[1] + c[1] * w,
                                acc[2] + c[2] * w,
                                acc[3] + c[3] * w,
                            ]
                        })
                    })
                    .collect(),
            ),
            AttrColumn::Quat(v) => AttrColumn::Quat(mix_quat_rows(v, weights)),
            AttrColumn::Mat4(v) => AttrColumn::Mat4(mix_mat4_rows(v, weights)),
        };
        out.insert((*dom, name.clone()), mixed);
    }
    out
}

fn finish_remixed_spline(
    sp: &EvaluatedSpline,
    mut out: EvaluatedSpline,
    weights: &[Vec<(usize, f32)>],
) -> EvaluatedSpline {
    out.control_point_count = out.control_positions.len();
    out.control_radii = mix_f32_rows(&sp.control_radii, weights);
    out.control_tilts = mix_f32_rows(&sp.control_tilts, weights);
    out.custom_normals = sp
        .custom_normals
        .as_deref()
        .map(|cn| mix_vec3_rows(cn, weights));
    out.attributes = mix_spline_attributes(&sp.attributes, weights);
    evaluate_spline(&mut out);
    out
}

fn combine_weight_rows(a: &[(usize, f32)], b: &[(usize, f32)], alpha: f32) -> Vec<(usize, f32)> {
    let mut map: BTreeMap<usize, f32> = BTreeMap::new();
    for &(i, w) in a {
        *map.entry(i).or_default() += w * (1.0 - alpha);
    }
    for &(i, w) in b {
        *map.entry(i).or_default() += w * alpha;
    }
    map.into_iter().collect()
}

fn convert_poly_catmull_or_nurbs_to_bezier(sp: &EvaluatedSpline) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let mut out = blank_spline_like(sp, CurveType::Bezier);
    if sp.curve_type == CurveType::Nurbs {
        return convert_nurbs_to_bezier(sp);
    }
    out.control_positions.clone_from(&sp.control_positions);
    out.control_point_count = n;
    let mut types = vec![[HandleType::Vector, HandleType::Vector]; n];
    let mut handles = vec![[Vec3::ZERO, Vec3::ZERO]; n];
    if sp.curve_type == CurveType::CatmullRom {
        types = vec![[HandleType::Align, HandleType::Align]; n];
        for (i, handle) in handles.iter_mut().enumerate() {
            let p = sp.control_positions[i];
            if n <= 1 {
                *handle = [p, p];
                continue;
            }
            let prev = if i > 0 {
                sp.control_positions[i - 1]
            } else if sp.cyclic {
                sp.control_positions[n - 1]
            } else {
                p
            };
            let next = if i + 1 < n {
                sp.control_positions[i + 1]
            } else if sp.cyclic {
                sp.control_positions[0]
            } else {
                p
            };
            let d = (next - prev) / 6.0;
            *handle = [p - d, p + d];
        }
    } else {
        calculate_auto_handles(sp.cyclic, &types, &out.control_positions, &mut handles);
    }
    out.bezier_handle_types = Some(types);
    out.bezier_handles = Some(handles);
    let weights: Vec<Vec<(usize, f32)>> = (0..n).map(|i| vec![(i, 1.0)]).collect();
    finish_remixed_spline(sp, out, &weights)
}

fn convert_bezier_to_nurbs(sp: &EvaluatedSpline) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let mut out = blank_spline_like(sp, CurveType::Nurbs);
    let handles = sp.bezier_handles.as_deref().unwrap_or(&[]);
    let mut pos = Vec::with_capacity(n * 3);
    let mut w_rows = Vec::with_capacity(n * 3);
    for (i, &p) in sp.control_positions.iter().enumerate() {
        let [hl, hr] = handles.get(i).copied().unwrap_or([p, p]);
        pos.extend_from_slice(&[hl, p, hr]);
        w_rows.extend_from_slice(&[vec![(i, 1.0)], vec![(i, 1.0)], vec![(i, 1.0)]]);
    }
    out.control_positions = pos;
    out.nurbs_order = 4;
    out.nurbs_knots_mode = NurbsKnotsMode::Bezier;
    out.nurbs_weights = Some(vec![1.0; n * 3]);
    finish_remixed_spline(sp, out, &w_rows)
}

fn convert_nurbs_bezier_mode(sp: &EvaluatedSpline) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let mut out = blank_spline_like(sp, CurveType::Bezier);
    if n == 4 {
        let p = sp.control_positions[0];
        out.control_positions = vec![p];
        out.bezier_handles = Some(vec![[p, p]]);
        out.bezier_handle_types = Some(vec![[HandleType::Free, HandleType::Free]]);
        return finish_remixed_spline(sp, out, &[vec![(0, 1.0)]]);
    }
    let out_n = (n + 1) / 3;
    let mut handles = Vec::with_capacity(out_n);
    let mut w_rows = Vec::with_capacity(out_n);
    for i in 0..out_n {
        let pi = (1 + 3 * i).min(n - 1);
        let p = sp.control_positions[pi];
        let hl = sp.control_positions[pi.saturating_sub(1)];
        let hr = if pi + 1 < n {
            sp.control_positions[pi + 1]
        } else {
            2.0 * p - hl
        };
        out.control_positions.push(p);
        handles.push([hl, hr]);
        w_rows.push(vec![(pi, 1.0)]);
    }
    out.bezier_handles = Some(handles);
    out.bezier_handle_types = Some(vec![[HandleType::Align, HandleType::Align]; out_n]);
    finish_remixed_spline(sp, out, &w_rows)
}

fn convert_nurbs_normal_cubic(sp: &EvaluatedSpline) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let mut out = blank_spline_like(sp, CurveType::Bezier);
    let out_n = if sp.cyclic { n } else { n.saturating_sub(2) };
    let mut handles = Vec::with_capacity(out_n);
    let mut w_rows = Vec::with_capacity(out_n);
    for i in 0..out_n {
        let i0 = i % n;
        let i1 = (i + 1) % n;
        let i2 = (i + 2) % n;
        let a = sp.control_positions[i0];
        let b = sp.control_positions[i1];
        let c = sp.control_positions[i2];
        let pos = (a + 4.0 * b + c) / 6.0;
        let hl = (a + 2.0 * b) / 3.0;
        let hr = (2.0 * b + c) / 3.0;
        out.control_positions.push(pos);
        handles.push([hl, hr]);
        w_rows.push(vec![(i0, 1.0 / 6.0), (i1, 4.0 / 6.0), (i2, 1.0 / 6.0)]);
    }
    out.bezier_handles = Some(handles);
    out.bezier_handle_types = Some(vec![[HandleType::Align, HandleType::Align]; out_n]);
    finish_remixed_spline(sp, out, &w_rows)
}

fn convert_nurbs_endpoint_cubic(sp: &EvaluatedSpline) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let mut out = blank_spline_like(sp, CurveType::Bezier);
    let deg = 3usize;
    let k_max = n - deg;
    let mut knots: Vec<f32> = std::iter::repeat_n(0.0, 4)
        .chain((1..k_max).map(|i| i as f32))
        .chain(std::iter::repeat_n(k_max as f32, 4))
        .collect();
    let mut ctrl = sp.control_positions.clone();
    let mut ctrl_w: Vec<Vec<(usize, f32)>> = (0..n).map(|i| vec![(i, 1.0)]).collect();
    for knot_i in 1..k_max {
        let u = knot_i as f32;
        for _ in 0..2 {
            let k = knots
                .iter()
                .enumerate()
                .take(knots.len() - 1)
                .filter(|&(_, &kv)| kv <= u)
                .map(|(idx, _)| idx)
                .max()
                .unwrap_or(deg);
            let mut ins_p = Vec::with_capacity(deg);
            let mut ins_w = Vec::with_capacity(deg);
            for i in (k + 1 - deg)..=k {
                let denom = (knots[i + deg] - knots[i]).max(1e-8);
                let alpha = (u - knots[i]) / denom;
                ins_p.push(ctrl[i - 1].lerp(ctrl[i], alpha));
                ins_w.push(combine_weight_rows(&ctrl_w[i - 1], &ctrl_w[i], alpha));
            }
            ctrl.splice((k + 1 - deg)..k, ins_p);
            ctrl_w.splice((k + 1 - deg)..k, ins_w);
            knots.insert(k + 1, u);
        }
    }
    let out_n = k_max + 1;
    let mut handles = Vec::with_capacity(out_n);
    let mut w_rows = Vec::with_capacity(out_n);
    for i in 0..out_n {
        let pos = ctrl[3 * i];
        let hl = if i > 0 {
            ctrl[3 * i - 1]
        } else {
            2.0 * pos - ctrl[1]
        };
        let hr = if i + 1 < out_n {
            ctrl[3 * i + 1]
        } else {
            2.0 * pos - ctrl[3 * i - 1]
        };
        out.control_positions.push(pos);
        handles.push([hl, hr]);
        w_rows.push(ctrl_w[3 * i].clone());
    }
    out.bezier_handles = Some(handles);
    out.bezier_handle_types = Some(vec![[HandleType::Align, HandleType::Align]; out_n]);
    finish_remixed_spline(sp, out, &w_rows)
}

fn convert_nurbs_to_bezier(sp: &EvaluatedSpline) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    if n == 0 {
        return blank_spline_like(sp, CurveType::Bezier);
    }
    if sp.nurbs_order == 4
        && !sp.cyclic
        && matches!(
            sp.nurbs_knots_mode,
            NurbsKnotsMode::Bezier | NurbsKnotsMode::EndpointBezier
        )
        && n >= 4
    {
        return convert_nurbs_bezier_mode(sp);
    }
    if sp.nurbs_order == 4
        && matches!(sp.nurbs_knots_mode, NurbsKnotsMode::Normal)
        && ((sp.cyclic && n >= 1) || (!sp.cyclic && n >= 3))
    {
        return convert_nurbs_normal_cubic(sp);
    }
    if sp.nurbs_order == 4 && !sp.cyclic && n >= 4 {
        return convert_nurbs_endpoint_cubic(sp);
    }
    let mut out = blank_spline_like(sp, CurveType::Bezier);
    out.control_positions.clone_from(&sp.control_positions);
    let htype = if sp.nurbs_order <= 2 {
        HandleType::Vector
    } else {
        HandleType::Auto
    };
    let types = vec![[htype, htype]; n];
    let mut handles = vec![[Vec3::ZERO, Vec3::ZERO]; n];
    calculate_auto_handles(sp.cyclic, &types, &out.control_positions, &mut handles);
    out.bezier_handle_types = Some(types);
    out.bezier_handles = Some(handles);
    let w_rows: Vec<Vec<(usize, f32)>> = (0..n).map(|i| vec![(i, 1.0)]).collect();
    finish_remixed_spline(sp, out, &w_rows)
}

fn convert_spline_type(sp: &EvaluatedSpline, dst: CurveType) -> EvaluatedSpline {
    if sp.curve_type == dst || sp.control_positions.is_empty() {
        return sp.clone();
    }
    let n = sp.control_positions.len();
    match (sp.curve_type, dst) {
        (_, CurveType::Poly | CurveType::CatmullRom) => {
            let mut out = sp.clone();
            out.curve_type = dst;
            out.bezier_handles = None;
            out.bezier_handle_types = None;
            out.nurbs_weights = None;
            evaluate_spline(&mut out);
            out
        }
        (_, CurveType::Bezier) => convert_poly_catmull_or_nurbs_to_bezier(sp),
        (CurveType::Poly | CurveType::Nurbs, CurveType::Nurbs) => {
            let mut out = sp.clone();
            out.curve_type = CurveType::Nurbs;
            out.bezier_handles = None;
            out.bezier_handle_types = None;
            out.nurbs_order = 4;
            out.nurbs_knots_mode = if sp.cyclic {
                NurbsKnotsMode::Normal
            } else {
                NurbsKnotsMode::Endpoint
            };
            out.nurbs_weights = Some(vec![1.0; n]);
            evaluate_spline(&mut out);
            out
        }
        (CurveType::Bezier, CurveType::Nurbs) => convert_bezier_to_nurbs(sp),
        (CurveType::CatmullRom, CurveType::Nurbs) => {
            let bez = convert_poly_catmull_or_nurbs_to_bezier(sp);
            convert_bezier_to_nurbs(&bez)
        }
    }
}

/// Converts selected splines in `geo` to `target` curve type (`GeometryNodeCurveSplineType`).
pub fn set_spline_type_with_selection(
    geo: GeoData,
    target: CurveType,
    selection: CurveBoolField<'_>,
) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let mut splines = Vec::with_capacity(curve.splines.len());
    let geo_fields = geo.fields();
    for (si, sp) in curve.splines.iter().enumerate() {
        if selection(&geo_fields, si) {
            splines.push(convert_spline_type(sp, target));
        } else {
            splines.push(sp.clone());
        }
    }
    let edited = curve.with_splines(splines);
    let mut out = geo;
    out.curves = Some(Arc::new(edited));
    out
}

fn catmull_rom_eval_pos(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    let w0 = -t + 2.0 * t2 - t3;
    let w1 = 2.0 - 5.0 * t2 + 3.0 * t3;
    let w2 = t + 4.0 * t2 - 3.0 * t3;
    let w3 = -t2 + t3;
    0.5 * (w0 * p0 + w1 * p1 + w2 * p2 + w3 * p3)
}

fn de_casteljau_split(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> [Vec3; 7] {
    let p01 = p0.lerp(p1, t);
    let p12 = p1.lerp(p2, t);
    let p23 = p2.lerp(p3, t);
    let p012 = p01.lerp(p12, t);
    let p123 = p12.lerp(p23, t);
    let mid = p012.lerp(p123, t);
    [p0, p01, p012, mid, p123, p23, p3]
}

fn split_bezier_end_type(ty: HandleType, is_vec_vec: bool) -> HandleType {
    if is_vec_vec {
        ty
    } else if ty == HandleType::Vector {
        HandleType::Free
    } else if ty == HandleType::Auto {
        HandleType::Align
    } else {
        ty
    }
}

fn subdivide_bezier_spline(sp: &EvaluatedSpline, cuts: &[usize]) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let handles = sp.bezier_handles.as_deref().unwrap_or(&[]);
    let types = sp.bezier_handle_types.as_deref().unwrap_or(&[]);
    let mut out_handles: Vec<[Vec3; 2]> = sp
        .control_positions
        .iter()
        .enumerate()
        .map(|(i, &p)| handles.get(i).copied().unwrap_or([p, p]))
        .collect();
    let mut out_types: Vec<[HandleType; 2]> = (0..n)
        .map(|i| types.get(i).copied().unwrap_or([HandleType::Align; 2]))
        .collect();
    let mut dst_pos = Vec::new();
    let mut dst_handles = Vec::new();
    let mut dst_types = Vec::new();
    let mut dst_w = Vec::new();

    for (i, &p_i) in sp.control_positions.iter().enumerate() {
        let has_seg = sp.cyclic || i + 1 < n;
        let c = if has_seg { cuts[i] } else { 0 };
        let j = (i + 1) % n;
        if c == 0 {
            dst_pos.push(p_i);
            dst_handles.push(out_handles[i]);
            dst_types.push(out_types[i]);
            dst_w.push(vec![(i, 1.0)]);
            continue;
        }
        let m = c + 1;
        let mut p0 = p_i;
        let mut hr = out_handles[i][1];
        let p1 = sp.control_positions[j];
        let mut hl_next = out_handles[j][0];
        let is_vec_vec =
            out_types[i][1] == HandleType::Vector && out_types[j][0] == HandleType::Vector;
        let start_out_idx = dst_pos.len();
        dst_pos.push(p0);
        dst_handles.push(out_handles[i]);
        let mut start_t = out_types[i];
        start_t[1] = split_bezier_end_type(start_t[1], is_vec_vec);
        dst_types.push(start_t);
        dst_w.push(vec![(i, 1.0)]);

        for s in 0..c {
            let t = 1.0 / ((m - s) as f32);
            let frac_global = ((s + 1) as f32) / (m as f32);
            let [_, l1, l2, mid, r1, r2, _] = if is_vec_vec {
                let mid = p0.lerp(p1, t);
                [
                    p0,
                    calculate_vector_handle(p0, mid),
                    calculate_vector_handle(mid, p0),
                    mid,
                    calculate_vector_handle(mid, p1),
                    calculate_vector_handle(p1, mid),
                    p1,
                ]
            } else {
                de_casteljau_split(p0, hr, hl_next, p1, t)
            };
            let prev_idx = if s == 0 {
                start_out_idx
            } else {
                dst_handles.len() - 1
            };
            dst_handles[prev_idx][1] = l1;
            dst_pos.push(mid);
            dst_handles.push([l2, r1]);
            let htype = if is_vec_vec {
                HandleType::Vector
            } else {
                HandleType::Align
            };
            dst_types.push([htype, htype]);
            dst_w.push(vec![(i, 1.0 - frac_global), (j, frac_global)]);
            p0 = mid;
            hr = r1;
            hl_next = r2;
        }
        if i + 1 < n {
            out_handles[j][0] = hl_next;
            out_types[j][0] = split_bezier_end_type(out_types[j][0], is_vec_vec);
        } else if sp.cyclic && !dst_handles.is_empty() {
            dst_handles[0][0] = hl_next;
            dst_types[0][0] = split_bezier_end_type(dst_types[0][0], is_vec_vec);
        }
    }

    let mut out = blank_spline_like(sp, CurveType::Bezier);
    out.control_positions = dst_pos;
    out.bezier_handles = Some(dst_handles);
    out.bezier_handle_types = Some(dst_types);
    finish_remixed_spline(sp, out, &dst_w)
}

fn subdivide_spline(sp: &EvaluatedSpline, cuts_slice: &[i32]) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    if n <= 1 {
        return sp.clone();
    }
    let cuts: Vec<usize> = (0..n)
        .map(|i| {
            let has_seg = sp.cyclic || i + 1 < n;
            if has_seg {
                cuts_slice.get(i).copied().unwrap_or(0).clamp(0, 1000) as usize
            } else {
                0
            }
        })
        .collect();
    if cuts.iter().all(|&c| c == 0) {
        return sp.clone();
    }
    if sp.curve_type == CurveType::Bezier {
        return subdivide_bezier_spline(sp, &cuts);
    }
    let mut out = blank_spline_like(sp, sp.curve_type);
    let mut w_rows = Vec::new();
    let mut new_nurbs_w = Vec::new();
    let src_nw = sp.nurbs_weights.as_deref();
    for (i, &c) in cuts.iter().enumerate().take(n) {
        let j = (i + 1) % n;
        let p_i = sp.control_positions[i];
        out.control_positions.push(p_i);
        w_rows.push(vec![(i, 1.0)]);
        if let Some(nw) = src_nw {
            new_nurbs_w.push(nw.get(i).copied().unwrap_or(1.0));
        }
        if c == 0 {
            continue;
        }
        let p_j = sp.control_positions[j];
        let p_prev = if i > 0 {
            sp.control_positions[i - 1]
        } else if sp.cyclic {
            sp.control_positions[n - 1]
        } else {
            p_i
        };
        let p_next2 = if i + 2 < n {
            sp.control_positions[i + 2]
        } else if sp.cyclic {
            sp.control_positions[(i + 2) % n]
        } else {
            p_j
        };
        let wi = src_nw.and_then(|nw| nw.get(i).copied()).unwrap_or(1.0);
        let wj = src_nw.and_then(|nw| nw.get(j).copied()).unwrap_or(1.0);
        for k in 1..=c {
            let t = (k as f32) / ((c + 1) as f32);
            let pos = if sp.curve_type == CurveType::CatmullRom {
                catmull_rom_eval_pos(p_prev, p_i, p_j, p_next2, t)
            } else {
                p_i.lerp(p_j, t)
            };
            out.control_positions.push(pos);
            w_rows.push(vec![(i, 1.0 - t), (j, t)]);
            if src_nw.is_some() {
                new_nurbs_w.push(wi + (wj - wi) * t);
            }
        }
    }
    if src_nw.is_some() {
        out.nurbs_weights = Some(new_nurbs_w);
    }
    finish_remixed_spline(sp, out, &w_rows)
}

/// Subdivides curve segments according to Point-domain `Cuts` (`GeometryNodeSubdivideCurve`).
pub fn subdivide_curves_with_field(geo: GeoData, cuts_fn: CurveIntField<'_>) -> GeoData {
    let Some(curve) = &geo.curves else {
        return geo;
    };
    let mut splines = Vec::with_capacity(curve.splines.len());
    let mut pt_offset = 0usize;
    let geo_fields = geo.fields();
    for sp in &curve.splines {
        let n = sp.control_point_count;
        let cuts_slice: Vec<i32> = (0..n)
            .map(|i| cuts_fn(&geo_fields, pt_offset + i))
            .collect();
        pt_offset += n;
        splines.push(subdivide_spline(sp, &cuts_slice));
    }
    let edited = curve.with_splines(splines);
    let mut out = geo;
    out.curves = Some(Arc::new(edited));
    out
}

/// `math::safe_divide`.
fn safe_divide(a: f32, b: f32) -> f32 {
    if b == 0.0 { 0.0 } else { a / b }
}

/// `angle_v3v3` between the directions to both neighbors, as the turn of the corner
/// (`calculate_angles`). The subtraction is in double precision.
fn turn_angle(to_previous: Vec3, to_next: Vec3) -> f32 {
    let angle = angle_normalized_v3v3(normalize_v3_mul(to_previous), normalize_v3_mul(to_next));
    (std::f64::consts::PI - f64::from(angle)) as f32
}

/// The corners of one spline, as `fillet_curves.cc` computes them.
struct FilletCorners {
    /// Unit direction from each point to the next, cyclic.
    directions: Vec<Vec3>,
    /// Turn at each point: zero on a straight line, half a turn at a fold.
    angles: Vec<f32>,
    /// Radius at each point, reduced where neighboring arcs would overlap.
    radii: Vec<f32>,
}

impl FilletCorners {
    fn new(sp: &EvaluatedSpline, radii: &[f32], limit_radius: bool) -> Self {
        let positions = &sp.control_positions;
        let n = positions.len();
        let directions: Vec<Vec3> = (0..n)
            .map(|i| normalize_div(positions[(i + 1) % n] - positions[i]))
            .collect();
        let angles: Vec<f32> = (0..n)
            .map(|i| turn_angle(-directions[(i + n - 1) % n], directions[i]))
            .collect();
        let radii = if limit_radius {
            limit_radii(positions, &angles, radii, sp.cyclic)
        } else {
            radii.to_vec()
        };
        Self {
            directions,
            angles,
            radii,
        }
    }

    /// Directions from point `i` to the previous and to the next point.
    fn to_neighbors(&self, i: usize) -> [Vec3; 2] {
        let n = self.directions.len();
        [-self.directions[(i + n - 1) % n], self.directions[i]]
    }

    /// The points that replace `point`, the `i`-th, with an arc of `count` points
    /// (`calculate_fillet_positions`). A straight or folded corner gives coincident or far
    /// points; Blender does not skip it.
    fn arc(&self, i: usize, point: Vec3, count: usize) -> Vec<Vec3> {
        let [to_previous, to_next] = self.to_neighbors(i);
        let (angle, radius) = (self.angles[i], self.radii[i]);
        let displacement = radius * (angle / 2.0).tan();
        let start = point + to_previous * displacement;
        let end = point + to_next * displacement;
        let axis = -normalize_div(to_previous.cross(to_next));
        let to_center = normalize_div((to_next + to_previous) * 0.5);
        let center = point + to_center * (radius * radius + displacement * displacement).sqrt();
        let segment = angle / (count - 1) as f32;
        (0..count)
            .map(|k| match k {
                0 => start,
                k if k + 1 == count => end,
                k => rotate_around_axis(start, center, axis, segment * k as f32),
            })
            .collect()
    }
}

/// `math::rotate_around_axis`, through the matrix of `axis_angle_normalized_to_mat3`. With a
/// zero axis, as at a straight or folded corner, that matrix scales by the cosine.
fn rotate_around_axis(point: Vec3, center: Vec3, axis: Vec3, angle: f32) -> Vec3 {
    let (sin, cos) = angle.sin_cos();
    let ico = 1.0 - cos;
    let nsi = axis * sin;
    let n_00 = (axis.x * axis.x) * ico;
    let n_01 = (axis.x * axis.y) * ico;
    let n_11 = (axis.y * axis.y) * ico;
    let n_02 = (axis.x * axis.z) * ico;
    let n_12 = (axis.y * axis.z) * ico;
    let n_22 = (axis.z * axis.z) * ico;
    let matrix = Mat3::from_cols(
        Vec3::new(n_00 + cos, n_01 + nsi.z, n_02 - nsi.y),
        Vec3::new(n_01 - nsi.z, n_11 + cos, n_12 + nsi.x),
        Vec3::new(n_02 + nsi.y, n_12 - nsi.x, n_22 + cos),
    );
    matrix * (point - center) + center
}

/// Reduces each radius so that the arcs at both ends of a segment meet at most (`limit_radii`).
/// The ends of an open spline have no arc.
fn limit_radii(positions: &[Vec3], angles: &[f32], radii: &[f32], cyclic: bool) -> Vec<f32> {
    let n = positions.len();
    let is_end = |i: usize| !cyclic && (i == 0 || i + 1 == n);
    let displacement = |i: usize| {
        let radius = if is_end(i) { 0.0 } else { radii[i] };
        radius * (angles[i] / 2.0).tan()
    };
    (0..n)
        .map(|i| {
            if is_end(i) {
                return 0.0;
            }
            let factor = |neighbor: usize| {
                let length = positions[i].distance(positions[neighbor]);
                let total = displacement(neighbor) + displacement(i);
                safe_divide(length, total).clamp(0.0, 1.0)
            };
            radii[i] * factor((i + n - 1) % n).min(factor((i + 1) % n))
        })
        .collect()
}

/// `radii` and `counts` hold one value per control point; `counts` is the number of points
/// added to a corner.
fn fillet_spline(
    sp: &EvaluatedSpline,
    mode: FilletMode,
    limit_radius: bool,
    radii: &[f32],
    counts: &[i32],
) -> EvaluatedSpline {
    let n = sp.control_positions.len();
    let corners = FilletCorners::new(sp, radii, limit_radius);
    let bezier = sp.curve_type == CurveType::Bezier;
    let mut out = blank_spline_like(sp, sp.curve_type);
    let mut handles = Vec::new();
    let mut types = Vec::new();
    let mut sources = Vec::new();
    for (i, &point) in sp.control_positions.iter().enumerate() {
        let is_end = !sp.cyclic && (i == 0 || i + 1 == n);
        // The radius before the limit decides: a corner limited to nothing keeps its points.
        let added = if is_end || radii[i] == 0.0 {
            0
        } else {
            counts[i].max(0) as usize
        };
        sources.extend(std::iter::repeat_n(i, added + 1));
        if added == 0 {
            out.control_positions.push(point);
            if bezier {
                let old = sp.bezier_handles.as_ref().and_then(|h| h.get(i));
                let old_types = sp.bezier_handle_types.as_ref().and_then(|t| t.get(i));
                handles.push(old.copied().unwrap_or([point; 2]));
                types.push(old_types.copied().unwrap_or([HandleType::Free; 2]));
            }
            continue;
        }
        let arc = corners.arc(i, point, added + 1);
        if bezier {
            // Evaluating the spline places the vector handles, which need the points of the
            // neighboring corners.
            let first = handles.len();
            handles.extend(arc.iter().map(|&p| [p; 2]));
            types.extend(std::iter::repeat_n([HandleType::Vector; 2], arc.len()));
            if mode == FilletMode::Bezier {
                let [to_previous, to_next] = corners.to_neighbors(i);
                let length = (4.0 / 3.0) * corners.radii[i] * (corners.angles[i] / 4.0).tan();
                handles[first][1] = arc[0] - to_previous * length;
                handles[first + 1][0] = arc[1] - to_next * length;
                types[first][1] = HandleType::Align;
                types[first + 1][0] = HandleType::Align;
            }
        }
        out.control_positions.extend(arc);
    }
    if bezier {
        out.bezier_handles = Some(handles);
        out.bezier_handle_types = Some(types);
    }
    if let Some(weights) = &sp.nurbs_weights {
        out.nurbs_weights = Some(
            sources
                .iter()
                .map(|&i| weights.get(i).copied().unwrap_or(1.0))
                .collect(),
        );
    }
    let rows: Vec<_> = sources.iter().map(|&i| vec![(i, 1.0)]).collect();
    finish_remixed_spline(sp, out, &rows)
}

/// Fillets curve corners on every real geometry, also inside instances
/// (`GeometryNodeFilletCurve`). `count_fn` is used by [`FilletMode::Poly`].
pub fn fillet_curves_with_fields(
    geo: GeoData,
    mode: FilletMode,
    limit_radius: bool,
    radius_fn: CurveFloatField<'_>,
    count_fn: Option<CurveIntField<'_>>,
) -> GeoData {
    geo.map_owned_real_geometry(|mut real| {
        let Some(curves) = real.curves.take() else {
            return real;
        };
        // Point fields of mixed geometry would read the mesh.
        let input = GeoData::from_curves(Arc::clone(&curves));
        let fields = input.fields();
        let mut first_point = 0;
        let splines = curves
            .splines
            .iter()
            .map(|sp| {
                let points = first_point..first_point + sp.control_point_count;
                first_point = points.end;
                let radii: Vec<f32> = points.clone().map(|i| radius_fn(&fields, i)).collect();
                let counts: Vec<i32> = match (mode, count_fn) {
                    (FilletMode::Poly, Some(count)) => points.map(|i| count(&fields, i)).collect(),
                    _ => vec![1; radii.len()],
                };
                fillet_spline(sp, mode, limit_radius, &radii, &counts)
            })
            .collect();
        real.curves = Some(Arc::new(curves.with_splines(splines)));
        real
    })
}

fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn incircle_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    let ax = a[0] - d[0];
    let ay = a[1] - d[1];
    let bx = b[0] - d[0];
    let by = b[1] - d[1];
    let cx = c[0] - d[0];
    let cy = c[1] - d[1];
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    ax * (by * c2 - b2 * cy) - ay * (bx * c2 - b2 * cx) + a2 * (bx * cy - by * cx)
}

fn seg_intersect_2d(
    a: [f64; 2],
    b: [f64; 2],
    c: [f64; 2],
    d: [f64; 2],
) -> Option<(f64, f64, [f64; 2])> {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom.abs() <= 1e-12 {
        return None;
    }
    let qp = [c[0] - a[0], c[1] - a[1]];
    let t = (qp[0] * s[1] - qp[1] * s[0]) / denom;
    let u = (qp[0] * r[1] - qp[1] * r[0]) / denom;
    if (-1e-7..=1.0 + 1e-7).contains(&t) && (-1e-7..=1.0 + 1e-7).contains(&u) {
        let tc = t.clamp(0.0, 1.0);
        let uc = u.clamp(0.0, 1.0);
        Some((tc, uc, [a[0] + tc * r[0], a[1] + tc * r[1]]))
    } else {
        None
    }
}

fn point_seg_t(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Option<f64> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let l2 = dx * dx + dy * dy;
    if l2 <= 1e-18 {
        return None;
    }
    let t = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2;
    if t <= 1e-6 || t >= 1.0 - 1e-6 {
        return None;
    }
    let px = a[0] + t * dx - p[0];
    let py = a[1] + t * dy - p[1];
    if px * px + py * py <= 1e-12 {
        Some(t)
    } else {
        None
    }
}

fn planarize_loops_2d(loops: &[Vec<[f64; 2]>]) -> (Vec<[f64; 2]>, Vec<[usize; 2]>) {
    let mut verts: Vec<[f64; 2]> = Vec::new();
    let add_vert = |verts: &mut Vec<[f64; 2]>, p: [f64; 2]| -> usize {
        for (idx, q) in verts.iter().enumerate() {
            let dx = p[0] - q[0];
            let dy = p[1] - q[1];
            if dx * dx + dy * dy <= 1e-12 {
                return idx;
            }
        }
        let idx = verts.len();
        verts.push(p);
        idx
    };
    let mut segs: Vec<[usize; 2]> = Vec::new();
    for lp in loops {
        if lp.len() < 2 {
            continue;
        }
        let ids: Vec<usize> = lp.iter().map(|&p| add_vert(&mut verts, p)).collect();
        for i in 0..ids.len() {
            let a = ids[i];
            let b = ids[(i + 1) % ids.len()];
            if a != b {
                segs.push([a, b]);
            }
        }
    }
    for _pass in 0..12 {
        let mut splits: Vec<Vec<(f64, usize)>> = vec![Vec::new(); segs.len()];
        let mut changed = false;
        let cur_segs_len = segs.len();
        for i in 0..cur_segs_len {
            let [a0, b0] = segs[i];
            let pa = verts[a0];
            let pb = verts[b0];
            for (v_idx, &pv) in verts.iter().enumerate() {
                if v_idx == a0 || v_idx == b0 {
                    continue;
                }
                if let Some(t) = point_seg_t(pv, pa, pb) {
                    splits[i].push((t, v_idx));
                    changed = true;
                }
            }
            for j in (i + 1)..cur_segs_len {
                let [c0, d0] = segs[j];
                if a0 == c0 || a0 == d0 || b0 == c0 || b0 == d0 {
                    continue;
                }
                if let Some((t, u, ip)) = seg_intersect_2d(pa, pb, verts[c0], verts[d0]) {
                    let v = add_vert(&mut verts, ip);
                    if t > 1e-6 && t < 1.0 - 1e-6 {
                        splits[i].push((t, v));
                        changed = true;
                    }
                    if u > 1e-6 && u < 1.0 - 1e-6 {
                        splits[j].push((u, v));
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
        let mut next_segs = Vec::with_capacity(segs.len());
        for (i, [a, b]) in segs.into_iter().enumerate() {
            if splits[i].is_empty() {
                next_segs.push([a, b]);
                continue;
            }
            let mut list = std::mem::take(&mut splits[i]);
            list.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = a;
            for (_, mid) in list {
                if mid != prev && mid != b {
                    next_segs.push([prev, mid]);
                    prev = mid;
                }
            }
            if prev != b {
                next_segs.push([prev, b]);
            }
        }
        segs = next_segs;
    }
    let mut unique_edges = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for [a, b] in segs {
        if a != b && seen.insert([a.min(b), a.max(b)]) {
            unique_edges.push([a.min(b), a.max(b)]);
        }
    }
    (verts, unique_edges)
}

fn cdt_bowyer_watson(pts: &[[f64; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for &[x, y] in pts {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let span = (max_x - min_x).max(max_y - min_y).max(1.0) * 100.0;
    let cx = f64::midpoint(min_x, max_x);
    let cy = f64::midpoint(min_y, max_y);
    let mut all = pts.to_vec();
    let s0 = n;
    let s1 = n + 1;
    let s2 = n + 2;
    all.push([cx - 3.0 * span, cy - span]);
    all.push([cx + 3.0 * span, cy - span]);
    all.push([cx, cy + 3.0 * span]);
    let mut tris = vec![[s0, s1, s2]];

    for (vi, &p) in pts.iter().enumerate() {
        let mut bad = Vec::new();
        let mut keep = Vec::new();
        for tri in tris {
            let mut ccw = tri;
            if orient2d(all[ccw[0]], all[ccw[1]], all[ccw[2]]) < 0.0 {
                ccw.swap(1, 2);
            }
            if incircle_2d(all[ccw[0]], all[ccw[1]], all[ccw[2]], p) > 1e-12 {
                bad.push(ccw);
            } else {
                keep.push(ccw);
            }
        }
        let mut edge_counts: BTreeMap<[usize; 2], usize> = BTreeMap::new();
        let mut dir_edges: Vec<[usize; 2]> = Vec::new();
        for tri in &bad {
            for e in 0..3 {
                let a = tri[e];
                let b = tri[(e + 1) % 3];
                *edge_counts.entry([a.min(b), a.max(b)]).or_default() += 1;
                dir_edges.push([a, b]);
            }
        }
        for [a, b] in dir_edges {
            if edge_counts.get(&[a.min(b), a.max(b)]).copied().unwrap_or(0) == 1 {
                if orient2d(all[a], all[b], p) >= 0.0 {
                    keep.push([a, b, vi]);
                } else {
                    keep.push([b, a, vi]);
                }
            }
        }
        tris = keep;
    }
    tris.retain(|t| t[0] < n && t[1] < n && t[2] < n);
    tris
}

fn cdt_enforce_constraints(pts: &[[f64; 2]], tris: &mut [[usize; 3]], edges: &[[usize; 2]]) {
    let constraints: std::collections::BTreeSet<[usize; 2]> =
        edges.iter().map(|&[a, b]| [a.min(b), a.max(b)]).collect();
    for &[u, v] in &constraints {
        if tris.iter().any(|t| {
            [0, 1, 2].iter().any(|&k| {
                let a = t[k];
                let b = t[(k + 1) % 3];
                [a.min(b), a.max(b)] == [u, v]
            })
        }) {
            continue;
        }
        let mut crossing = VecDeque::new();
        for t in tris.iter() {
            for k in 0..3 {
                let a = t[k];
                let b = t[(k + 1) % 3];
                let key = [a.min(b), a.max(b)];
                if a == u || a == v || b == u || b == v {
                    continue;
                }
                if let Some((t_hit, s_hit, _)) = seg_intersect_2d(pts[u], pts[v], pts[a], pts[b])
                    && t_hit > 1e-6
                    && t_hit < 1.0 - 1e-6
                    && s_hit > 1e-6
                    && s_hit < 1.0 - 1e-6
                    && !crossing.contains(&key)
                {
                    crossing.push_back(key);
                }
            }
        }
        let mut guard = crossing.len() * crossing.len() + 32;
        while let Some([a, b]) = crossing.pop_front() {
            if guard == 0 {
                break;
            }
            guard -= 1;
            if constraints.contains(&[a, b]) {
                continue;
            }
            let mut adj = Vec::with_capacity(2);
            for (ti, t) in tris.iter().enumerate() {
                let has_a = t.contains(&a);
                let has_b = t.contains(&b);
                if has_a && has_b {
                    adj.push(ti);
                }
            }
            if adj.len() != 2 {
                continue;
            }
            let t0 = tris[adj[0]];
            let t1 = tris[adj[1]];
            let Some(c) = t0.iter().copied().find(|&x| x != a && x != b) else {
                continue;
            };
            let Some(d) = t1.iter().copied().find(|&x| x != a && x != b) else {
                continue;
            };
            let o1 = orient2d(pts[a], pts[c], pts[b]) * orient2d(pts[a], pts[b], pts[d]);
            let o2 = orient2d(pts[c], pts[d], pts[a]) * orient2d(pts[c], pts[b], pts[d]);
            if o1 <= 1e-12 || o2 <= 1e-12 {
                crossing.push_back([a, b]);
                continue;
            }
            let mut n0 = [c, d, a];
            if orient2d(pts[n0[0]], pts[n0[1]], pts[n0[2]]) < 0.0 {
                n0.swap(1, 2);
            }
            let mut n1 = [d, c, b];
            if orient2d(pts[n1[0]], pts[n1[1]], pts[n1[2]]) < 0.0 {
                n1.swap(1, 2);
            }
            tris[adj[0]] = n0;
            tris[adj[1]] = n1;
            if [c.min(d), c.max(d)] != [u, v]
                && let Some((th, sh, _)) = seg_intersect_2d(pts[u], pts[v], pts[c], pts[d])
                && th > 1e-6
                && th < 1.0 - 1e-6
                && sh > 1e-6
                && sh < 1.0 - 1e-6
            {
                crossing.push_back([c.min(d), c.max(d)]);
            }
        }
    }
}

fn loop_winding_number(loops: &[Vec<[f64; 2]>], pt: [f64; 2]) -> i32 {
    let mut wn = 0i32;
    for lp in loops {
        let m = lp.len();
        if m < 3 {
            continue;
        }
        for i in 0..m {
            let a = lp[i];
            let b = lp[(i + 1) % m];
            if a[1] <= pt[1] {
                if b[1] > pt[1] && orient2d(a, b, pt) > 0.0 {
                    wn += 1;
                }
            } else if b[1] <= pt[1] && orient2d(a, b, pt) < 0.0 {
                wn -= 1;
            }
        }
    }
    wn
}

fn merge_polygon_pair(a: &[usize], b: &[usize], edge: [usize; 2]) -> Option<Vec<usize>> {
    let find_dir_pos = |poly: &[usize], u: usize, v: usize| -> Option<usize> {
        (0..poly.len()).find(|&i| poly[i] == u && poly[(i + 1) % poly.len()] == v)
    };
    let (pa, pb) = if let (Some(i), Some(j)) = (
        find_dir_pos(a, edge[0], edge[1]),
        find_dir_pos(b, edge[1], edge[0]),
    ) {
        (i, j)
    } else if let (Some(i), Some(j)) = (
        find_dir_pos(a, edge[1], edge[0]),
        find_dir_pos(b, edge[0], edge[1]),
    ) {
        (i, j)
    } else {
        return None;
    };
    let mut out = Vec::with_capacity(a.len() + b.len() - 2);
    for k in 1..a.len() {
        out.push(a[(pa + k) % a.len()]);
    }
    for k in 1..b.len() {
        out.push(b[(pb + k) % b.len()]);
    }
    let uniq: std::collections::BTreeSet<usize> = out.iter().copied().collect();
    (uniq.len() == out.len()).then_some(out)
}

fn merge_faces_ngons(tris: Vec<[usize; 3]>, constraints: &[[usize; 2]]) -> Vec<Vec<usize>> {
    let cset: std::collections::BTreeSet<[usize; 2]> = constraints
        .iter()
        .map(|&[a, b]| [a.min(b), a.max(b)])
        .collect();
    let mut polys: Vec<Option<Vec<usize>>> = tris.into_iter().map(|t| Some(t.to_vec())).collect();
    let mut candidates = Vec::new();
    for p in polys.iter().flatten() {
        for k in 0..p.len() {
            let e = [
                p[k].min(p[(k + 1) % p.len()]),
                p[k].max(p[(k + 1) % p.len()]),
            ];
            if !cset.contains(&e) {
                candidates.push(e);
            }
        }
    }
    candidates.sort_unstable();
    candidates.dedup();
    for edge in candidates {
        let owners: Vec<usize> = polys
            .iter()
            .enumerate()
            .filter_map(|(fi, opt)| {
                let p = opt.as_ref()?;
                (0..p.len())
                    .any(|k| {
                        let u = p[k];
                        let v = p[(k + 1) % p.len()];
                        [u.min(v), u.max(v)] == edge
                    })
                    .then_some(fi)
            })
            .collect();
        if owners.len() != 2 {
            continue;
        }
        let (f0, f1) = (owners[0], owners[1]);
        if let (Some(a), Some(b)) = (&polys[f0], &polys[f1])
            && let Some(merged) = merge_polygon_pair(a, b, edge)
        {
            polys[f0] = Some(merged);
            polys[f1] = None;
        }
    }
    polys.into_iter().flatten().collect()
}

fn cdt_2d_fill(
    loops: &[Vec<[f64; 2]>],
    mode: FillMode,
    fill_rule: FillRule,
) -> (Vec<[f32; 3]>, Vec<Vec<usize>>) {
    let (pts, constraints) = planarize_loops_2d(loops);
    if pts.len() < 3 {
        return (Vec::new(), Vec::new());
    }
    let mut tris = cdt_bowyer_watson(&pts);
    cdt_enforce_constraints(&pts, &mut tris, &constraints);
    let kept: Vec<[usize; 3]> = tris
        .into_iter()
        .filter(|&[a, b, c]| {
            if orient2d(pts[a], pts[b], pts[c]).abs() <= 1e-12 {
                return false;
            }
            let mid = [
                (pts[a][0] + pts[b][0] + pts[c][0]) / 3.0,
                (pts[a][1] + pts[b][1] + pts[c][1]) / 3.0,
            ];
            let wn = loop_winding_number(loops, mid);
            match fill_rule {
                FillRule::EvenOdd => wn.rem_euclid(2) != 0,
                FillRule::NonZero => wn != 0,
            }
        })
        .map(|mut t| {
            if orient2d(pts[t[0]], pts[t[1]], pts[t[2]]) < 0.0 {
                t.swap(1, 2);
            }
            t
        })
        .collect();
    let faces = match mode {
        FillMode::Triangles => kept.into_iter().map(|t| t.to_vec()).collect(),
        FillMode::Ngons => merge_faces_ngons(kept, &constraints),
    };
    let mut used = vec![None; pts.len()];
    let mut out_pts = Vec::new();
    let mut out_faces = Vec::with_capacity(faces.len());
    for face in faces {
        let mut nf = Vec::with_capacity(face.len());
        for vi in face {
            let mapped = if let Some(m) = used[vi] {
                m
            } else {
                let m = out_pts.len();
                out_pts.push([pts[vi][0] as f32, pts[vi][1] as f32, 0.0]);
                used[vi] = Some(m);
                m
            };
            nf.push(mapped);
        }
        out_faces.push(nf);
    }
    (out_pts, out_faces)
}

/// Fills closed XY-projected curve loops into a flat mesh (`GeometryNodeFillCurve`).
pub fn fill_curves_with_fields(
    geo: &GeoData,
    mode: FillMode,
    fill_rule: FillRule,
    group_id_fn: CurveIntField<'_>,
) -> GeoData {
    let Some(curve) = &geo.curves else {
        return GeoData::default();
    };
    if curve.splines.is_empty() {
        return GeoData::default();
    }
    let mut groups: Vec<(i32, Vec<usize>)> = Vec::new();
    let mut group_pos: BTreeMap<i32, usize> = BTreeMap::new();
    let geo_fields = geo.fields();
    for si in 0..curve.splines.len() {
        let gid = group_id_fn(&geo_fields, si);
        if let Some(&pos) = group_pos.get(&gid) {
            groups[pos].1.push(si);
        } else {
            let pos = groups.len();
            group_pos.insert(gid, pos);
            groups.push((gid, vec![si]));
        }
    }

    let mut pt = PointTable::default();
    for (_, spline_idxs) in groups {
        let loops: Vec<Vec<[f64; 2]>> = spline_idxs
            .iter()
            .filter_map(|&si| {
                let sp = &curve.splines[si];
                let uc = sp.evaluated_point_count();
                (uc >= 2).then(|| {
                    (0..uc)
                        .map(|k| [f64::from(sp.polyline[k].x), f64::from(sp.polyline[k].y)])
                        .collect()
                })
            })
            .collect();
        let (v_pts, faces) = cdt_2d_fill(&loops, mode, fill_rule);
        let base_v = pt.positions.len() as u32;
        pt.positions.extend(v_pts.into_iter().map(Vec3::from_array));
        for face in faces {
            if pt.face_offsets.is_empty() {
                pt.face_offsets.push(0);
            }
            for vi in face {
                pt.face_corners.push(base_v + vi as u32);
            }
            pt.face_offsets.push(pt.face_corners.len() as u32);
            pt.face_materials.push(0);
            pt.face_smooth.push(false);
        }
    }
    crate::primitives::complete_edges(&mut pt);
    crate::primitives::recompute_vertex_normals(&mut pt);
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

/// Converts a point cloud into Poly curves grouped by `Curve Group ID` and ordered by `Weight`
/// (`GeometryNodePointsToCurves`).
pub fn points_to_curves_with_fields(
    geo: &GeoData,
    group_id_fn: CurveIntField<'_>,
    weight_fn: CurveFloatField<'_>,
) -> GeoData {
    let pt = &geo.points;
    if !pt.is_point_cloud || pt.is_empty() {
        return GeoData::default();
    }
    let n = pt.len();
    let geo_fields = geo.fields();
    let weights: Vec<f32> = (0..n).map(|i| weight_fn(&geo_fields, i)).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_map: BTreeMap<i32, usize> = BTreeMap::new();
    let geo_fields = geo.fields();
    for i in 0..n {
        let gid = group_id_fn(&geo_fields, i);
        if let Some(&pos) = group_map.get(&gid) {
            groups[pos].push(i);
        } else {
            let pos = groups.len();
            group_map.insert(gid, pos);
            groups.push(vec![i]);
        }
    }
    let mut splines = Vec::with_capacity(groups.len());
    for mut idxs in groups {
        idxs.sort_by(|&a, &b| {
            let wa = weights[a];
            let wb = weights[b];
            if wa < wb {
                std::cmp::Ordering::Less
            } else if wb < wa {
                std::cmp::Ordering::Greater
            } else {
                a.cmp(&b)
            }
        });
        let positions: Vec<Vec3> = idxs.iter().map(|&i| pt.positions[i]).collect();
        let radii: Vec<f32> = idxs
            .iter()
            .filter_map(|&i| pt.radii.get(i).copied())
            .collect();
        let tilts = vec![0.0_f32; idxs.len()];
        let mut sp = EvaluatedSpline::from_polyline(positions, radii, tilts, false);
        for ((dom, name), col) in &pt.attributes {
            if *dom == AttrDomainIr::Point && !name.starts_with('\0') {
                sp.attributes
                    .insert((*dom, name.clone()), col.gather(&idxs));
            }
        }
        splines.push(sp);
    }
    GeoData::from_curves(Arc::new(splines.into()))
}
