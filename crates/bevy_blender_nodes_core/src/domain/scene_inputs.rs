//! Pure-Rust helpers for string operations, color space conversions, instance pivot
//! transforms, and scene/image/bone inputs.

use bevy_blender_nodes_ir::{ArmatureBoneIr, GeoImageIr, PrototypeCollectionIr, PrototypePivotIr};
use bevy_math::{EulerRot, Mat3, Mat4, Quat, Vec3, Vec4};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use super::{GeoData, InstanceSource, LocalEdit, PlacedInstance};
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

/// Evaluates `FunctionNodeValueToString` element-wise when `dv` is a `List`.
#[must_use]
pub fn eval_value_to_string_maybe_list(
    is_int: bool,
    dv: &DynamicVal,
    av_scalar: i32,
    bv_scalar: i32,
    mut a_at: impl FnMut(&GeoData, usize) -> i32,
    mut b_at: impl FnMut(&GeoData, usize) -> i32,
) -> DynamicVal {
    if let DynamicVal::List(list) = dv {
        let ctx_geo = crate::volume::index_context_geo(list.items.len());
        let items = list
            .items
            .iter()
            .enumerate()
            .map(|(k, item)| {
                DynamicVal::String(crate::volume::eval_value_to_string(
                    is_int,
                    item,
                    a_at(&ctx_geo, k),
                    b_at(&ctx_geo, k),
                ))
            })
            .collect();
        DynamicVal::List(Arc::new(GeoList {
            elem_type: DynType::String,
            items,
        }))
    } else {
        DynamicVal::String(crate::volume::eval_value_to_string(
            is_int, dv, av_scalar, bv_scalar,
        ))
    }
}

/// Evaluates `FunctionNodeFormatString`, lifting element-wise when `tpl_val` or any item is a `List`.
#[must_use]
pub fn eval_format_string_maybe_list(
    tpl_val: &DynamicVal,
    item_names: &[&str],
    item_vals: &[DynamicVal],
    mut tpl_at: impl FnMut(&GeoData, usize) -> String,
    mut item_at: impl FnMut(usize, &GeoData, usize) -> DynamicVal,
) -> DynamicVal {
    let mut list_len: Option<usize> = None;
    if let DynamicVal::List(l) = tpl_val {
        list_len = Some(l.items.len());
    }
    for v in item_vals {
        if let DynamicVal::List(l) = v {
            list_len = Some(list_len.map_or(l.items.len(), |prev| prev.min(l.items.len())));
        }
    }
    let Some(n) = list_len else {
        let pairs: Vec<(&str, &DynamicVal)> =
            item_names.iter().copied().zip(item_vals.iter()).collect();
        return DynamicVal::String(crate::volume::eval_format_string(
            &tpl_val.as_string(),
            &pairs,
        ));
    };
    let ctx_geo = crate::volume::index_context_geo(n);
    let mut items = Vec::with_capacity(n);
    for k in 0..n {
        let tpl = if let DynamicVal::List(l) = tpl_val {
            l.get_item(k as i32).as_string()
        } else {
            tpl_at(&ctx_geo, k)
        };
        let row: Vec<DynamicVal> = item_vals
            .iter()
            .enumerate()
            .map(|(j, v)| {
                if let DynamicVal::List(l) = v {
                    l.get_item(k as i32)
                } else {
                    item_at(j, &ctx_geo, k)
                }
            })
            .collect();
        let pairs: Vec<(&str, &DynamicVal)> = item_names.iter().copied().zip(row.iter()).collect();
        items.push(DynamicVal::String(crate::volume::eval_format_string(
            &tpl, &pairs,
        )));
    }
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::String,
        items,
    }))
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
        let val = if slice
            .as_bytes()
            .first()
            .is_some_and(|b| b.eq_ignore_ascii_case(&b'n'))
        {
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
        let s_mat =
            rescale(Mat4::from_translation(center), scale) * Mat4::from_translation(-center);
        s_mat * m
    }
}

impl GeoData {
    // Evaluate fields before mutating any placement. A packed child's origin
    // can still move when scene assembly evaluates its transform drivers.
    fn apply_instance_edits<T>(
        &mut self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        fields: impl Fn(&Self, usize) -> Option<(T, Vec3, bool)>,
        local_edit: fn(T) -> LocalEdit,
        matrix_edit: fn(Mat4, T, Vec3, bool) -> Mat4,
    ) {
        let edits: Vec<_> = (0..self.instances.len()).map(|i| fields(self, i)).collect();
        for (i, edit) in edits.into_iter().enumerate() {
            let Some((value, origin, local)) = edit else {
                continue;
            };
            if local
                && origin == Vec3::ZERO
                && let Some(edits) = self.instances[i].collection_edits_mut()
            {
                edits.push(local_edit(value));
            } else {
                let current = self.instance_transform(i, collections);
                self.instances[i]
                    .set_transform(matrix_edit(current, value, origin, local), collections);
            }
        }
    }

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
        self.apply_instance_edits(
            collections,
            |g, i| selection(g, i).then(|| (rotation(g, i), pivot(g, i), local_space(g, i))),
            LocalEdit::Rotate,
            rotate_instance_matrix,
        );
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
        self.apply_instance_edits(
            collections,
            |g, i| selection(g, i).then(|| (scale(g, i), center(g, i), local_space(g, i))),
            LocalEdit::Scale,
            scale_instance_matrix,
        );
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

    /// Sets positions on points, curves, point clouds, and instances (`GeometryNodeSetPosition`),
    /// evaluating fields on `AttrDomainIr::Point` for point/curve components and
    /// `AttrDomainIr::Instance` for instances (without recursing into inline instance geometry).
    #[must_use]
    pub fn set_position_with_domain_fields(
        self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        field: impl Fn(&Self, bevy_blender_nodes_ir::AttrDomainIr, usize) -> Vec3,
    ) -> Self {
        let mut out = self.map_point_components(|mut g| {
            g.points.positions = (0..g.points.len())
                .map(|i| field(&g, bevy_blender_nodes_ir::AttrDomainIr::Point, i))
                .collect();
            if g.points.face_count() > 0 {
                crate::primitives::recompute_vertex_normals(&mut g.points);
            }
            if g.curves.is_some() {
                g = crate::curves::ops::set_curve_positions(g, &|cg, i| {
                    field(cg, bevy_blender_nodes_ir::AttrDomainIr::Point, i)
                });
            }
            g
        });
        if !out.instances.is_empty() {
            let new_positions: Vec<Vec3> = (0..out.instances.len())
                .map(|i| field(&out, bevy_blender_nodes_ir::AttrDomainIr::Instance, i))
                .collect();
            for (i, new_pos) in new_positions.into_iter().enumerate() {
                let mut m = out.instance_transform(i, collections);
                m.w_axis = new_pos.extend(1.0);
                out.instances[i].set_transform(m, collections);
            }
        }
        out
    }

    /// Converts curve components (including curves inside inline instances) to meshes
    /// (`GeometryNodeCurveToMesh`, matching Blender's `foreach_real_geometry`).
    #[must_use]
    pub fn curve_to_mesh_in_instances(
        self,
        profile: Option<&crate::curves::EvaluatedCurve>,
        scale_mul: f32,
        fill_caps: bool,
    ) -> Self {
        self.map_inline_geometry(|g| {
            g.curves.as_deref().map_or_else(Self::default, |c| {
                crate::curve_to_mesh(c, profile, scale_mul, fill_caps)
            })
        })
    }
}

/// Interpolation mode for `GeometryNodeImageTexture`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ImageInterp {
    /// Nearest-neighbor lookup (`Closest`).
    Closest,
    /// Bilinear interpolation (`Linear`).
    Linear,
    /// Bicubic B-spline interpolation (`Cubic` / `Smart`).
    Cubic,
}

/// Extension / wrap mode for `GeometryNodeImageTexture`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ImageExtension {
    /// Periodic tile wrap (`REPEAT`).
    Repeat,
    /// Clamp to edge texels (`EXTEND`).
    Extend,
    /// Transparent black outside `[0, 1]` (`CLIP`).
    Clip,
    /// Mirrored repeat (`MIRROR`).
    Mirror,
}

fn wrap_periodic(x: i32, width: i32) -> i32 {
    x.rem_euclid(width)
}

fn wrap_clamp(x: i32, width: i32) -> i32 {
    x.clamp(0, width - 1)
}

fn wrap_mirror(x: i32, width: i32) -> i32 {
    let m = (x + i32::from(x < 0)).abs() % (2 * width);
    if m >= width { 2 * width - m - 1 } else { m }
}

fn pixel_lookup(img: &GeoImageIr, px: i32, py: i32) -> Vec4 {
    let w = img.width as i32;
    let h = img.height as i32;
    if px < 0 || py < 0 || px >= w || py >= h {
        return Vec4::ZERO;
    }
    let base = ((py as usize) * (img.width as usize) + (px as usize)) * 4;
    if base + 4 > img.pixels_rgba.len() {
        return Vec4::ZERO;
    }
    Vec4::new(
        img.pixels_rgba[base],
        img.pixels_rgba[base + 1],
        img.pixels_rgba[base + 2],
        img.pixels_rgba[base + 3],
    )
}

fn frac_i32(x: f32) -> (i32, f32) {
    let i = x.floor() as i32;
    (i, x - (i as f32))
}

fn wrap_coord(v: i32, size: i32, ext: ImageExtension) -> i32 {
    match ext {
        ImageExtension::Repeat => wrap_periodic(v, size),
        ImageExtension::Extend => wrap_clamp(v, size),
        ImageExtension::Mirror => wrap_mirror(v, size),
        ImageExtension::Clip => v,
    }
}

fn sample_closest(img: &GeoImageIr, px: f32, py: f32, ext: ImageExtension) -> Vec4 {
    let (w, h) = (img.width as i32, img.height as i32);
    let (ix, tx) = frac_i32(px * (w as f32));
    let (iy, ty) = frac_i32(py * (h as f32));
    if ext == ImageExtension::Clip
        && (tx < 0.0 || ty < 0.0 || tx > 1.0 || ty > 1.0 || ix < 0 || iy < 0 || ix >= w || iy >= h)
    {
        return Vec4::ZERO;
    }
    pixel_lookup(img, wrap_coord(ix, w, ext), wrap_coord(iy, h, ext))
}

fn sample_linear(img: &GeoImageIr, px: f32, py: f32, ext: ImageExtension) -> Vec4 {
    let (w, h) = (img.width as i32, img.height as i32);
    let (pix, nfx) = frac_i32(px * (w as f32) - 0.5);
    let (piy, nfy) = frac_i32(py * (h as f32) - 0.5);
    let nix = wrap_coord(pix + 1, w, ext);
    let niy = wrap_coord(piy + 1, h, ext);
    let pix = wrap_coord(pix, w, ext);
    let piy = wrap_coord(piy, h, ext);
    let ptx = 1.0 - nfx;
    let pty = 1.0 - nfy;
    pixel_lookup(img, pix, piy) * (ptx * pty)
        + pixel_lookup(img, nix, piy) * (nfx * pty)
        + pixel_lookup(img, pix, niy) * (ptx * nfy)
        + pixel_lookup(img, nix, niy) * (nfx * nfy)
}

fn sample_cubic(img: &GeoImageIr, px: f32, py: f32, ext: ImageExtension) -> Vec4 {
    let (w, h) = (img.width as i32, img.height as i32);
    let (pix0, tx) = frac_i32(px * (w as f32) - 0.5);
    let (piy0, ty) = frac_i32(py * (h as f32) - 0.5);
    let xc = [
        wrap_coord(pix0 - 1, w, ext),
        wrap_coord(pix0, w, ext),
        wrap_coord(pix0 + 1, w, ext),
        wrap_coord(pix0 + 2, w, ext),
    ];
    let yc = [
        wrap_coord(piy0 - 1, h, ext),
        wrap_coord(piy0, h, ext),
        wrap_coord(piy0 + 1, h, ext),
        wrap_coord(piy0 + 2, h, ext),
    ];
    let bspline = |t: f32| -> [f32; 4] {
        [
            (((-1.0 / 6.0) * t + 0.5) * t - 0.5) * t + (1.0 / 6.0),
            ((0.5 * t - 1.0) * t) * t + (2.0 / 3.0),
            ((-0.5 * t + 0.5) * t + 0.5) * t + (1.0 / 6.0),
            (1.0 / 6.0) * t * t * t,
        ]
    };
    let u = bspline(tx);
    let v = bspline(ty);
    let mut sum = Vec4::ZERO;
    for (yi, &wy) in v.iter().enumerate() {
        let mut row = Vec4::ZERO;
        for (xi, &wx) in u.iter().enumerate() {
            row += pixel_lookup(img, xc[xi], yc[yi]) * wx;
        }
        sum += row * wy;
    }
    sum
}

/// Samples a [`GeoImageIr`] at `uv` matching Blender 5.2's `GeometryNodeImageTexture`.
#[must_use]
pub fn sample_image_texture(
    img: &GeoImageIr,
    uv: Vec3,
    interp: ImageInterp,
    ext: ImageExtension,
) -> [f32; 4] {
    if img.width == 0 || img.height == 0 || img.pixels_rgba.is_empty() {
        return [0.0; 4];
    }
    let mut c = match interp {
        ImageInterp::Closest => sample_closest(img, uv.x, uv.y, ext),
        ImageInterp::Linear => sample_linear(img, uv.x, uv.y, ext),
        ImageInterp::Cubic => sample_cubic(img, uv.x, uv.y, ext),
    };
    if !img.is_data {
        match img.alpha_mode.as_str() {
            "STRAIGHT" => {
                c.x *= c.w;
                c.y *= c.w;
                c.z *= c.w;
            }
            "NONE" => {
                c.w = 1.0;
            }
            _ => {}
        }
    }
    c.to_array()
}

/// Output selector for `GeometryNodeBoneInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BoneInfoOut {
    /// Evaluated bone pose matrix (`Pose`).
    Pose,
    /// Difference between pose and rest pose relative to parent (`Local Pose`).
    LocalPose,
    /// Local bone transform properties matrix (`Transform Pose`).
    TransformPose,
    /// Original rest pose matrix (`Rest Pose`).
    RestPose,
    /// Original rest bone length (`Rest Length`).
    RestLength,
    /// Whether the bone exists (`Exists`).
    Exists,
}

/// Evaluates one of the matrix outputs of `GeometryNodeBoneInfo`.
#[must_use]
pub fn eval_bone_info_mat(
    armature: Option<&BTreeMap<String, ArmatureBoneIr>>,
    bone_name: &str,
    geom_transform: [f32; 16],
    out: BoneInfoOut,
) -> Mat4 {
    let Some(bone) = armature.and_then(|bones| bones.get(bone_name)) else {
        return Mat4::IDENTITY;
    };
    let g = Mat4::from_cols_array(&geom_transform);
    let pose = g * Mat4::from_cols_array(&bone.pose_mat);
    let rest_pose = g * Mat4::from_cols_array(&bone.rest_mat);
    match out {
        BoneInfoOut::Pose => pose,
        BoneInfoOut::RestPose => rest_pose,
        BoneInfoOut::TransformPose => Mat4::from_cols_array(&bone.transform_pose),
        BoneInfoOut::LocalPose => {
            let parent_pose = Mat4::from_cols_array(&bone.parent_pose_mat);
            let parent_rest = Mat4::from_cols_array(&bone.parent_rest_mat);
            rest_pose.inverse() * parent_rest * parent_pose.inverse() * pose
        }
        BoneInfoOut::RestLength | BoneInfoOut::Exists => Mat4::IDENTITY,
    }
}

/// Evaluates `Rest Length` of `GeometryNodeBoneInfo`.
#[must_use]
pub fn eval_bone_info_length(
    armature: Option<&BTreeMap<String, ArmatureBoneIr>>,
    bone_name: &str,
) -> f32 {
    armature
        .and_then(|bones| bones.get(bone_name))
        .map_or(0.0, |b| b.rest_length)
}

/// Evaluates `Exists` of `GeometryNodeBoneInfo`.
#[must_use]
pub fn eval_bone_info_exists(
    armature: Option<&BTreeMap<String, ArmatureBoneIr>>,
    bone_name: &str,
) -> bool {
    !bone_name.is_empty() && armature.is_some_and(|bones| bones.contains_key(bone_name))
}

fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = &a[si..i].trim_start_matches('0');
            let nb = &b[sj..j].trim_start_matches('0');
            let ord = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

/// Evaluates `GeometryNodeCollectionChildren` (`Collections` or `Objects` list).
#[must_use]
pub fn collection_children_list(
    collections: &BTreeMap<String, PrototypeCollectionIr>,
    name: &str,
    recursive: bool,
    want_objects: bool,
) -> GeoList {
    let Some(root) = collections.get(name) else {
        return GeoList {
            elem_type: if want_objects {
                DynType::Object
            } else {
                DynType::Collection
            },
            items: Vec::new(),
        };
    };
    let mut child_cols = Vec::new();
    let mut visited = BTreeSet::new();
    visited.insert(name.to_owned());
    let mut stack = vec![root];
    while let Some(col) = stack.pop() {
        for entry in &col.entries {
            if matches!(entry.pivot, Some(PrototypePivotIr::Collection(_)))
                && visited.insert(entry.name.clone())
            {
                child_cols.push(entry.name.clone());
                if recursive && let Some(sub) = collections.get(&entry.name) {
                    stack.push(sub);
                }
            }
        }
        if !recursive {
            break;
        }
    }
    child_cols.sort_by(|a, b| natural_cmp(a, b));
    if !want_objects {
        return GeoList {
            elem_type: DynType::Collection,
            items: child_cols
                .into_iter()
                .map(|c| DynamicVal::Collection(Some(c)))
                .collect(),
        };
    }
    let mut obj_seen = BTreeSet::new();
    let mut objs = Vec::new();
    let mut search_cols = vec![name.to_owned()];
    if recursive {
        search_cols.extend(child_cols);
    }
    for cname in &search_cols {
        if let Some(col) = collections.get(cname) {
            for entry in &col.entries {
                if !matches!(entry.pivot, Some(PrototypePivotIr::Collection(_)))
                    && obj_seen.insert(entry.name.clone())
                {
                    objs.push(entry.name.clone());
                }
            }
        }
    }
    objs.sort_by(|a, b| natural_cmp(a, b));
    GeoList {
        elem_type: DynType::Object,
        items: objs
            .into_iter()
            .map(|o| DynamicVal::Object(Some(o)))
            .collect(),
    }
}
