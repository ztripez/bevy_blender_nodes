//! Pure-Rust helpers for string operations, color space conversions, instance pivot
//! transforms, and scene/image/bone inputs.

use bevy_blender_nodes_ir::PrototypeCollectionIr;
use bevy_math::{EulerRot, Mat3, Mat4, Quat, Vec3};
use std::{collections::BTreeMap, sync::Arc};

use super::{GeoData, InstanceSource, PlacedInstance};
use crate::matrix_ops::separate_transform;
use crate::rotations::quat_to_euler_xyz;
use crate::volume::{DynType, DynamicVal, GeoList};

/// Match mode for `FunctionNodeMatchString`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StringMatchOp {
    /// True when the string starts with `key`.
    StartsWith,
    /// True when the string ends with `key`.
    EndsWith,
    /// True when the string contains `key`.
    Contains,
}

/// Splits `s` using `separator`, matching Blender's `FunctionNodeSplitString`.
#[must_use]
pub fn split_string_list(s: &str, separator: &str) -> GeoList {
    let items = if separator.is_empty() {
        vec![DynamicVal::String(s.to_owned())]
    } else {
        s.split(separator)
            .map(|part| DynamicVal::String(part.to_owned()))
            .collect()
    };
    GeoList {
        elem_type: DynType::String,
        items,
    }
}

/// Parses a signed 32-bit integer prefix from `s` in `base` (`2..=36`), matching
/// Blender's `FunctionNodeStringToValue` (`INT` mode / `std::from_chars`).
#[must_use]
pub fn string_to_int(s: &str, base: i32) -> (i32, i32) {
    if !(2..=36).contains(&base) {
        return (0, 0);
    }
    let bytes = s.as_bytes();
    let mut pos = 0;
    let negative = if bytes.first() == Some(&b'-') {
        pos = 1;
        true
    } else {
        false
    };
    let radix = base as u32;
    let limit: u64 = if negative {
        (i32::MAX as u64) + 1
    } else {
        i32::MAX as u64
    };
    let mut acc: u64 = 0;
    let mut digits = 0usize;
    let mut overflow = false;
    while let Some(&b) = bytes.get(pos) {
        let digit = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'a'..=b'z' => u32::from(b - b'a') + 10,
            b'A'..=b'Z' => u32::from(b - b'A') + 10,
            _ => break,
        };
        if digit >= radix {
            break;
        }
        digits += 1;
        pos += 1;
        if !overflow {
            acc = acc
                .saturating_mul(u64::from(radix))
                .saturating_add(u64::from(digit));
            if acc > limit {
                overflow = true;
            }
        }
    }
    if digits == 0 || overflow {
        return (0, 0);
    }
    let value = if negative {
        if acc == (i32::MAX as u64) + 1 {
            i32::MIN
        } else {
            -(acc as i32)
        }
    } else {
        acc as i32
    };
    (value, i32::try_from(pos).unwrap_or(i32::MAX))
}

fn match_special_float(bytes: &[u8], start: usize) -> Option<usize> {
    let rest = bytes.get(start..)?;
    if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"infinity") {
        return Some(start + 8);
    }
    if rest.len() >= 3 && rest[..3].eq_ignore_ascii_case(b"inf") {
        return Some(start + 3);
    }
    if rest.len() >= 3 && rest[..3].eq_ignore_ascii_case(b"nan") {
        let mut p = start + 3;
        if bytes.get(p) == Some(&b'(') {
            let mut q = p + 1;
            while let Some(&b) = bytes.get(q) {
                if b.is_ascii_alphanumeric() || b == b'_' {
                    q += 1;
                } else {
                    break;
                }
            }
            if bytes.get(q) == Some(&b')') {
                p = q + 1;
            }
        }
        return Some(p);
    }
    None
}

/// Parses a floating-point prefix from `s`, matching Blender's `FunctionNodeStringToValue`
/// (`FLOAT` mode / `fast_float::from_chars`).
#[must_use]
pub fn string_to_float(s: &str) -> (f32, i32) {
    let bytes = s.as_bytes();
    let mut pos = usize::from(bytes.first() == Some(&b'-'));
    if let Some(end) = match_special_float(bytes, pos) {
        let is_neg = bytes.first() == Some(&b'-');
        let slice = &s[pos..end];
        let val = if slice.as_bytes().first().is_some_and(|b| b.eq_ignore_ascii_case(&b'n')) {
            if is_neg { -f32::NAN } else { f32::NAN }
        } else if is_neg {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        };
        return (val, i32::try_from(end).unwrap_or(i32::MAX));
    }
    let int_start = pos;
    while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
        pos += 1;
    }
    let has_int = pos > int_start;
    let mut has_frac = false;
    if bytes.get(pos) == Some(&b'.') {
        let frac_start = pos + 1;
        let mut p = frac_start;
        while bytes.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
        }
        has_frac = p > frac_start;
        if has_int || has_frac {
            pos = p;
        }
    }
    if !has_int && !has_frac {
        return (0.0, 0);
    }
    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
        let mut ep = pos + 1;
        if matches!(bytes.get(ep), Some(b'+' | b'-')) {
            ep += 1;
        }
        let exp_start = ep;
        while bytes.get(ep).is_some_and(u8::is_ascii_digit) {
            ep += 1;
        }
        if ep > exp_start {
            pos = ep;
        }
    }
    let prefix = &s[..pos];
    match prefix.parse::<f32>() {
        Ok(v) if v.is_finite() => (v, i32::try_from(pos).unwrap_or(i32::MAX)),
        _ => (0.0, 0),
    }
}

/// Evaluates `FunctionNodeMatchString`.
#[must_use]
pub fn match_string(text: &str, key: &str, op: StringMatchOp) -> bool {
    match op {
        StringMatchOp::StartsWith => text.starts_with(key),
        StringMatchOp::EndsWith => text.ends_with(key),
        StringMatchOp::Contains => text.contains(key),
    }
}

/// Evaluates `FunctionNodeFindInString` (`First Found` or `Count`).
#[must_use]
pub fn find_in_string(text: &str, search: &str, from_end: bool, want_count: bool) -> i32 {
    if text.is_empty() || search.is_empty() {
        return 0;
    }
    if want_count {
        return i32::try_from(text.matches(search).count()).unwrap_or(i32::MAX);
    }
    let pos = if from_end {
        text.rfind(search)
    } else {
        text.find(search)
    };
    let byte_end = pos.unwrap_or(text.len());
    i32::try_from(text[..byte_end].chars().count()).unwrap_or(i32::MAX)
}

/// Evaluates `FunctionNodeSetStringCase` per-codepoint, matching Blender's UTF-32 mapping.
#[must_use]
pub fn set_string_case(text: &str, uppercase: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if uppercase {
            let mut it = ch.to_uppercase();
            if let (Some(first), None) = (it.next(), it.next()) {
                out.push(first);
            } else {
                out.push(ch);
            }
        } else {
            let mut it = ch.to_lowercase();
            if let (Some(first), None) = (it.next(), it.next()) {
                out.push(first);
            } else {
                out.push(ch);
            }
        }
    }
    out
}

/// Evaluates `FunctionNodeSliceString` on UTF-8 character indices.
#[must_use]
pub fn slice_string(text: &str, position: i32, length: i32) -> String {
    let start = position.max(0);
    let end = position.saturating_add(length).max(0);
    let count = end.saturating_sub(start).max(0) as usize;
    text.chars().skip(start as usize).take(count).collect()
}

/// Evaluates `FunctionNodeTrimString`.
#[must_use]
pub fn trim_string(
    text: &str,
    characters: &str,
    whitespace: bool,
    trim_start: bool,
    trim_end: bool,
) -> String {
    let mut chars = characters.to_owned();
    if whitespace {
        chars.push_str(" \t\n\r");
    }
    let pred = |c| chars.contains(c);
    let s = if trim_start {
        text.trim_start_matches(pred)
    } else {
        text
    };
    if trim_end {
        s.trim_end_matches(pred).to_owned()
    } else {
        s.to_owned()
    }
}

/// Evaluates `FunctionNodeReplaceString`.
#[must_use]
pub fn replace_string(text: &str, find: &str, replace: &str) -> String {
    if find.is_empty() {
        text.to_owned()
    } else {
        text.replace(find, replace)
    }
}

/// Color model mode for `FunctionNodeCombineColor` and `FunctionNodeSeparateColor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ColorMode {
    /// Linear RGB + Alpha.
    Rgb,
    /// Hue, Saturation, Value + Alpha.
    Hsv,
    /// Hue, Saturation, Lightness + Alpha.
    Hsl,
}

/// Combines 4 channels into linear RGBA according to `mode`.
#[must_use]
pub fn combine_color(mode: ColorMode, c0: f32, c1: f32, c2: f32, alpha: f32) -> [f32; 4] {
    match mode {
        ColorMode::Rgb => [c0, c1, c2, alpha],
        ColorMode::Hsv => {
            let rgb = hsv_to_rgb(c0, c1, c2);
            [rgb.x, rgb.y, rgb.z, alpha]
        }
        ColorMode::Hsl => {
            let rgb = hsl_to_rgb(c0, c1, c2);
            [rgb.x, rgb.y, rgb.z, alpha]
        }
    }
}

/// Extracts channel `0..=3` from linear RGBA according to `mode`.
#[must_use]
pub fn separate_color(mode: ColorMode, rgba: [f32; 4], channel: u8) -> f32 {
    if channel == 3 {
        return rgba[3];
    }
    let v = match mode {
        ColorMode::Rgb => Vec3::new(rgba[0], rgba[1], rgba[2]),
        ColorMode::Hsv => rgb_to_hsv(Vec3::new(rgba[0], rgba[1], rgba[2])),
        ColorMode::Hsl => rgb_to_hsl(Vec3::new(rgba[0], rgba[1], rgba[2])),
    };
    match channel {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// Converts HSV to RGB matching Blender's `hsv_to_rgb` (`BLI_math_color.h`).
#[must_use]
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Vec3 {
    let nr = ((h * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    let ng = (2.0 - (h * 6.0 - 2.0).abs()).clamp(0.0, 1.0);
    let nb = (2.0 - (h * 6.0 - 4.0).abs()).clamp(0.0, 1.0);
    // Wrap hue into [0, 1) just like Blender's `hsv_to_rgb` (`h = h - floor(h)`).
    let hw = h - h.floor();
    let _ = (nr, ng, nb);
    let h6 = hw * 6.0;
    let i = h6.floor() as i32;
    let f = h6 - (i as f32);
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i.rem_euclid(6) {
        0 => Vec3::new(v, t, p),
        1 => Vec3::new(q, v, p),
        2 => Vec3::new(p, v, t),
        3 => Vec3::new(p, q, v),
        4 => Vec3::new(t, p, v),
        _ => Vec3::new(v, p, q),
    }
}

/// Converts RGB to HSV matching Blender's `rgb_to_hsv` (`BLI_math_color.h`).
#[must_use]
pub fn rgb_to_hsv(rgb: Vec3) -> Vec3 {
    let (r, g, b) = (rgb.x, rgb.y, rgb.z);
    let cmax = r.max(g).max(b);
    let cmin = r.min(g).min(b);
    let cdelta = cmax - cmin;
    let v = cmax;
    let s = if cmax == 0.0 { 0.0 } else { cdelta / cmax };
    let h = if s == 0.0 {
        0.0
    } else {
        let mut h = if r >= g && r >= b {
            (g - b) / cdelta
        } else if g >= b {
            2.0 + (b - r) / cdelta
        } else {
            4.0 + (r - g) / cdelta
        };
        h /= 6.0;
        if h < 0.0 {
            h += 1.0;
        }
        h
    };
    Vec3::new(h, s, v)
}

/// Converts HSL to RGB matching Blender's `hsl_to_rgb` (`BLI_math_color.h`).
#[must_use]
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Vec3 {
    let hw = h - h.floor();
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h6 = hw * 6.0;
    let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
    let m = l - 0.5 * c;
    let (r, g, b) = match (h6.floor() as i32).rem_euclid(6) {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Vec3::new(r + m, g + m, b + m)
}

/// Converts RGB to HSL matching Blender's `rgb_to_hsl` (`BLI_math_color.h`).
#[must_use]
pub fn rgb_to_hsl(rgb: Vec3) -> Vec3 {
    let (r, g, b) = (rgb.x, rgb.y, rgb.z);
    let cmax = r.max(g).max(b);
    let cmin = r.min(g).min(b);
    let l = (cmax + cmin).min(2.0) * 0.5;
    let cdelta = cmax - cmin;
    if cdelta == 0.0 {
        return Vec3::new(0.0, 0.0, l);
    }
    let s = if l <= 0.5 {
        cdelta / (cmax + cmin)
    } else {
        cdelta / (2.0 - cmax - cmin)
    };
    let mut h = if r >= g && r >= b {
        (g - b) / cdelta
    } else if g >= b {
        2.0 + (b - r) / cdelta
    } else {
        4.0 + (r - g) / cdelta
    };
    h /= 6.0;
    if h < 0.0 {
        h += 1.0;
    }
    Vec3::new(h, s, l)
}

/// Applies Blender's `Rotate Instances` transform to one instance matrix `m`.
#[must_use]
pub fn rotate_instance_matrix(m: Mat4, rotation: Quat, pivot: Vec3, local_space: bool) -> Mat4 {
    let (rot_mat, used_pivot) = if local_space {
        let (ex, ey, ez) = rotation.to_euler(EulerRot::XYZ);
        let ax = m.x_axis.truncate().normalize_or_zero();
        let ay = m.y_axis.truncate().normalize_or_zero();
        let az = m.z_axis.truncate().normalize_or_zero();
        let rx = if ax.length_squared() > 0.0 {
            Mat3::from_axis_angle(ax, ex)
        } else {
            Mat3::IDENTITY
        };
        let ry = if ay.length_squared() > 0.0 {
            Mat3::from_axis_angle(ay, ey)
        } else {
            Mat3::IDENTITY
        };
        let rz = if az.length_squared() > 0.0 {
            Mat3::from_axis_angle(az, ez)
        } else {
            Mat3::IDENTITY
        };
        (Mat4::from_mat3(rz * ry * rx), m.transform_point3(pivot))
    } else {
        (Mat4::from_quat(rotation), pivot)
    };
    let mut out = m;
    out.w_axis = (out.w_axis.truncate() - used_pivot).extend(1.0);
    out = rot_mat * out;
    out.w_axis = (out.w_axis.truncate() + used_pivot).extend(1.0);
    out
}

/// Applies Blender's `Scale Instances` transform to one instance matrix `m`.
#[must_use]
pub fn scale_instance_matrix(m: Mat4, scale: Vec3, center: Vec3, local_space: bool) -> Mat4 {
    let rescale = |mut mat: Mat4, s: Vec3| -> Mat4 {
        mat.x_axis *= s.x;
        mat.y_axis *= s.y;
        mat.z_axis *= s.z;
        mat
    };
    if local_space {
        let m1 = m * Mat4::from_translation(center);
        let m2 = rescale(m1, scale);
        m2 * Mat4::from_translation(-center)
    } else {
        let s_mat = rescale(Mat4::from_translation(center), scale) * Mat4::from_translation(-center);
        s_mat * m
    }
}

impl GeoData {
    /// Rotates selected instances around per-instance `pivot` in local or global space
    /// (`GeometryNodeRotateInstances`).
    #[must_use]
    pub fn rotate_instances_with_pivot(
        mut self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        selection: impl Fn(&Self, usize) -> bool,
        rotation: impl Fn(&Self, usize) -> Quat,
        pivot: impl Fn(&Self, usize) -> Vec3,
        local_space: impl Fn(&Self, usize) -> bool,
    ) -> Self {
        let edits: Vec<Option<Mat4>> = (0..self.instances.len())
            .map(|i| {
                selection(&self, i).then(|| {
                    let cur = self.instance_transform(i, collections);
                    rotate_instance_matrix(
                        cur,
                        rotation(&self, i),
                        pivot(&self, i),
                        local_space(&self, i),
                    )
                })
            })
            .collect();
        for (inst, edit) in self.instances.iter_mut().zip(edits) {
            if let Some(m) = edit {
                inst.set_transform(m, collections);
            }
        }
        self
    }

    /// Scales selected instances around per-instance `center` in local or global space
    /// (`GeometryNodeScaleInstances`).
    #[must_use]
    pub fn scale_instances_with_center(
        mut self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        selection: impl Fn(&Self, usize) -> bool,
        scale: impl Fn(&Self, usize) -> Vec3,
        center: impl Fn(&Self, usize) -> Vec3,
        local_space: impl Fn(&Self, usize) -> bool,
    ) -> Self {
        let edits: Vec<Option<Mat4>> = (0..self.instances.len())
            .map(|i| {
                selection(&self, i).then(|| {
                    let cur = self.instance_transform(i, collections);
                    scale_instance_matrix(
                        cur,
                        scale(&self, i),
                        center(&self, i),
                        local_space(&self, i),
                    )
                })
            })
            .collect();
        for (inst, edit) in self.instances.iter_mut().zip(edits) {
            if let Some(m) = edit {
                inst.set_transform(m, collections);
            }
        }
        self
    }

    /// Wraps this geometry as a single inline instance (`GeometryNodeObjectInfo` with `As Instance=true`).
    #[must_use]
    pub fn as_single_instance(self, transform: Option<[f32; 16]>) -> Self {
        let (position_zup, rotation_euler_zup, scale_zup) = match transform {
            Some(cols) => {
                let (t, r, s) = separate_transform(Mat4::from_cols_array(&cols));
                (t, quat_to_euler_xyz(r), s)
            }
            None => (Vec3::ZERO, Vec3::ZERO, Vec3::ONE),
        };
        Self {
            instances: vec![PlacedInstance {
                position_zup,
                rotation_euler_zup,
                scale_zup,
                source: InstanceSource::InlineGeometry(Arc::new(self)),
                attributes: BTreeMap::new(),
            }],
            ..Self::default()
        }
    }
}
