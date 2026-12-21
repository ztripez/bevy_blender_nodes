//! Runtime support for zones, lists, bundles, sparse voxel grids, and dynamic string/tag helpers.

use crate::curves::{EvaluatedCurve, EvaluatedSpline};
use crate::domain::{AttrColumn, AttrValue, GeoData, PointTable};
use crate::primitives::recompute_vertex_normals;
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Runtime storage/socket classification for dynamic values flowing through lists, bundles, and zones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynType {
    /// 32-bit scalar float.
    Float,
    /// 32-bit signed integer.
    Int,
    /// Boolean flag.
    Bool,
    /// 3D vector or color RGB.
    Vec3,
    /// RGBA float color.
    Color,
    /// Unit quaternion rotation.
    Rotation,
    /// 4x4 homogeneous transform matrix.
    Matrix,
    /// UTF-8 string.
    String,
    /// Evaluated geometry set.
    Geometry,
    /// Scene object reference name.
    Object,
    /// Scene collection reference name.
    Collection,
    /// Material slot reference name.
    Material,
    /// Image reference name.
    Image,
    /// Closure value slot.
    Closure,
    /// Heterogeneous key-value bundle.
    Bundle,
    /// Sparse voxel volume grid.
    Grid(GridValueType),
    /// Menu enum integer index.
    Menu,
    /// Homogeneous list of dynamic elements.
    List(Box<DynType>),
}

pub use crate::grid::{GridClass, GridStorage, GridValueType, VolumeGrid};

/// Homogeneous dynamic list value matching Blender's `List` socket data block.
#[derive(Debug, Clone)]
pub struct GeoList {
    /// Declared element type of the list.
    pub elem_type: DynType,
    /// Ordered list elements.
    pub items: Vec<DynamicVal>,
}

impl Default for GeoList {
    fn default() -> Self {
        Self {
            elem_type: DynType::Float,
            items: Vec::new(),
        }
    }
}

impl GeoList {
    /// Returns the number of items in the list as `i32`.
    #[must_use]
    pub fn len_i32(&self) -> i32 {
        i32::try_from(self.items.len()).unwrap_or(i32::MAX)
    }

    /// Samples item at index `idx` (out-of-bounds yields [`DynamicVal::Empty`]).
    #[must_use]
    pub fn get_item(&self, idx: i32) -> DynamicVal {
        usize::try_from(idx)
            .ok()
            .and_then(|i| self.items.get(i))
            .cloned()
            .unwrap_or(DynamicVal::Empty)
    }
}

/// Entry stored inside a [`GeoBundle`].
#[derive(Debug, Clone)]
pub struct GeoBundleEntry {
    /// Value held under this key.
    pub value: DynamicVal,
}

/// Hierarchical string-keyed value container (`NodeCombineBundle` / `NodeStoreBundleItem`).
#[derive(Debug, Clone, Default)]
pub struct GeoBundle {
    /// Child entries indexed by path segment name.
    pub entries: BTreeMap<String, GeoBundleEntry>,
}

impl GeoBundle {
    /// Looks up a nested `/` path inside this bundle.
    #[must_use]
    pub fn get_path(&self, path: &str) -> Option<DynamicVal> {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let mut segments = trimmed.split('/');
        let first = segments.next()?;
        let rest: Vec<&str> = segments.collect();
        let entry = self.entries.get(first)?;
        if rest.is_empty() {
            return Some(entry.value.clone());
        }
        match &entry.value {
            DynamicVal::Bundle(sub) => sub.get_path(&rest.join("/")),
            _ => None,
        }
    }

    /// Stores `value` at a `/` path, creating intermediate child bundles when needed.
    pub fn store_path(&mut self, path: &str, value: DynamicVal) {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            return;
        }
        if let Some((head, tail)) = trimmed.split_once('/') {
            let entry = self
                .entries
                .entry(head.to_string())
                .or_insert_with(|| GeoBundleEntry {
                    value: DynamicVal::Bundle(Arc::new(Self::default())),
                });
            let mut sub = match &entry.value {
                DynamicVal::Bundle(existing) => (**existing).clone(),
                _ => Self::default(),
            };
            sub.store_path(tail, value);
            entry.value = DynamicVal::Bundle(Arc::new(sub));
        } else {
            self.entries
                .insert(trimmed.to_string(), GeoBundleEntry { value });
        }
    }

    /// Removes the entry at `path`, returning its prior value if present.
    pub fn remove_path(&mut self, path: &str) -> Option<DynamicVal> {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        if let Some((head, tail)) = trimmed.split_once('/') {
            let entry = self.entries.get_mut(head)?;
            let DynamicVal::Bundle(existing) = &entry.value else {
                return None;
            };
            let mut sub = (**existing).clone();
            let removed = sub.remove_path(tail)?;
            entry.value = DynamicVal::Bundle(Arc::new(sub));
            Some(removed)
        } else {
            self.entries.remove(trimmed).map(|e| e.value)
        }
    }

    /// Joins bundles from back to front or front to back (later entries fill or override missing keys;
    /// nested bundles are preserved with first-entry priority for leaf conflicts, matching Blender's
    /// `Join Bundle`).
    #[must_use]
    pub fn join(bundles: &[&Self]) -> Self {
        let mut merged = Self::default();
        for b in bundles {
            for (k, v) in &b.entries {
                merged.entries.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        merged
    }

    /// Returns all slash-delimited item paths inside this bundle.
    #[must_use]
    pub fn nested_paths(&self, include_bundles: bool) -> Vec<String> {
        fn walk(b: &GeoBundle, prefix: &str, include_bundles: bool, out: &mut Vec<String>) {
            for (k, entry) in &b.entries {
                let full = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}/{k}")
                };
                if let DynamicVal::Bundle(sub) = &entry.value {
                    if include_bundles {
                        out.push(full.clone());
                    }
                    walk(sub, &full, include_bundles, out);
                } else {
                    out.push(full);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, "", include_bundles, &mut out);
        out
    }
}

/// Heterogeneous dynamic runtime value used across zones, lists, bundles, strings, and grids.
#[derive(Debug, Clone, Default)]
pub enum DynamicVal {
    /// No value / default zero state.
    #[default]
    Empty,
    /// Scalar float.
    Float(f32),
    /// Scalar int.
    Int(i32),
    /// Boolean flag.
    Bool(bool),
    /// 3D vector.
    Vec3(Vec3),
    /// RGBA color.
    Color([f32; 4]),
    /// Quaternion rotation.
    Rotation(Quat),
    /// 4x4 transformation matrix.
    Matrix(Mat4),
    /// UTF-8 string.
    String(String),
    /// Evaluated geometry set.
    Geometry(Arc<GeoData>),
    /// Referenced object name.
    Object(Option<String>),
    /// Referenced collection name.
    Collection(Option<String>),
    /// Referenced material name.
    Material(Option<String>),
    /// Referenced image name.
    Image(Option<String>),
    /// Sparse volume grid.
    Grid(Arc<VolumeGrid>),
    /// Dynamic list value.
    List(Arc<GeoList>),
    /// Dynamic bundle value.
    Bundle(Arc<GeoBundle>),
    /// Compiled closure id.
    Closure(Option<u32>),
    /// Enum menu integer.
    Menu(i32),
    /// Anonymous or named attribute field reference propagated across zone/closure borders.
    FieldAttrRef {
        /// Attribute name to look up on downstream geometry.
        name: String,
        /// Optional domain hint when captured (`None` uses evaluation domain).
        domain: Option<AttrDomainIr>,
        /// Scalar fallback when the downstream geometry lacks this attribute.
        fallback: Box<DynamicVal>,
    },
}

impl DynamicVal {
    /// Returns element `idx` when `self` is a `List`, or `Empty` otherwise.
    #[must_use]
    pub fn list_item(&self, idx: usize) -> Self {
        match self {
            Self::List(list) => list.items.get(idx).cloned().unwrap_or(Self::Empty),
            _ => Self::Empty,
        }
    }

    /// Converts any `DynamicVal` (including single-element/first-item list coercion) to `f32`.
    #[must_use]
    pub fn as_f32(&self) -> f32 {
        match self {
            Self::Float(v) => *v,
            Self::Int(i) => *i as f32,
            Self::Bool(b) => f32::from(u8::from(*b)),
            Self::Vec3(v) => (v.x + v.y + v.z) / 3.0,
            Self::Color(c) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2],
            Self::Rotation(q) => q.to_euler(EulerRot::XYZ).0,
            Self::List(l) => l.items.first().map_or(0.0, Self::as_f32),
            Self::FieldAttrRef { fallback, .. } => fallback.as_f32(),
            Self::Menu(m) => *m as f32,
            _ => 0.0,
        }
    }

    /// Converts any `DynamicVal` to `i32`.
    #[must_use]
    pub fn as_i32(&self) -> i32 {
        match self {
            Self::Int(i) => *i,
            Self::Float(f) => *f as i32,
            Self::Bool(b) => i32::from(*b),
            Self::Vec3(v) => ((v.x + v.y + v.z) / 3.0) as i32,
            Self::Menu(m) => *m,
            Self::List(l) => l.items.first().map_or(0, Self::as_i32),
            Self::FieldAttrRef { fallback, .. } => fallback.as_i32(),
            _ => 0,
        }
    }

    /// Converts any `DynamicVal` to `bool`.
    #[must_use]
    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Int(i) => *i != 0,
            Self::Float(f) => *f > 0.0,
            Self::Vec3(v) => v.length_squared() > 0.0,
            Self::Color(c) => c[0] + c[1] + c[2] > 0.0,
            Self::String(s) => !s.is_empty(),
            Self::List(l) => l.items.first().is_some_and(Self::as_bool),
            Self::FieldAttrRef { fallback, .. } => fallback.as_bool(),
            _ => false,
        }
    }

    /// Converts any `DynamicVal` to [`Vec3`].
    #[must_use]
    pub fn as_vec3(&self) -> Vec3 {
        match self {
            Self::Vec3(v) => *v,
            Self::Float(v) => Vec3::splat(*v),
            Self::Int(i) => Vec3::splat(*i as f32),
            Self::Bool(b) => Vec3::splat(f32::from(u8::from(*b))),
            Self::Color(c) => Vec3::new(c[0], c[1], c[2]),
            Self::Rotation(q) => {
                let (x, y, z) = q.to_euler(EulerRot::XYZ);
                Vec3::new(x, y, z)
            }
            Self::List(l) => l.items.first().map_or(Vec3::ZERO, Self::as_vec3),
            Self::FieldAttrRef { fallback, .. } => fallback.as_vec3(),
            _ => Vec3::ZERO,
        }
    }

    /// Converts any `DynamicVal` to an RGBA `[f32; 4]` color.
    #[must_use]
    pub fn as_color(&self) -> [f32; 4] {
        match self {
            Self::Color(c) => *c,
            Self::Vec3(v) => [v.x, v.y, v.z, 1.0],
            Self::Float(v) => [*v, *v, *v, 1.0],
            Self::Int(i) => {
                let f = *i as f32;
                [f, f, f, 1.0]
            }
            Self::Bool(b) => {
                let f = f32::from(u8::from(*b));
                [f, f, f, 1.0]
            }
            Self::List(l) => l.items.first().map_or([0.0, 0.0, 0.0, 1.0], Self::as_color),
            Self::FieldAttrRef { fallback, .. } => fallback.as_color(),
            _ => [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// Converts any `DynamicVal` to [`Quat`].
    #[must_use]
    pub fn as_quat(&self) -> Quat {
        match self {
            Self::Rotation(q) => *q,
            Self::Vec3(v) => Quat::from_euler(EulerRot::XYZ, v.x, v.y, v.z),
            Self::Matrix(m) => Quat::from_mat4(m),
            Self::List(l) => l.items.first().map_or(Quat::IDENTITY, Self::as_quat),
            Self::FieldAttrRef { fallback, .. } => fallback.as_quat(),
            _ => Quat::IDENTITY,
        }
    }

    /// Resolves this dynamic value in the given geometry/domain context (`ZoneExtractItem` helper).
    #[must_use]
    pub fn resolve_in_context(
        &self,
        geo: &GeoData,
        dom: AttrDomainIr,
        idx: usize,
        zone_attr_name: &str,
    ) -> Self {
        if let Self::FieldAttrRef {
            name,
            domain,
            fallback,
        } = self
        {
            if let Some(v) = try_read_geo_attr(geo, dom, idx, name) {
                return v;
            }
            if let Some(d) = domain
                && let Some(v) = try_read_geo_attr(geo, *d, idx, name)
            {
                return v;
            }
            if let Some(v) = try_read_geo_attr(geo, dom, idx, zone_attr_name) {
                return v;
            }
            return (**fallback).clone();
        }
        if !zone_attr_name.is_empty()
            && let Some(v) = try_read_geo_attr(geo, dom, idx, zone_attr_name)
        {
            return v;
        }
        self.clone()
    }

    /// Converts any `DynamicVal` to [`Mat4`].
    #[must_use]
    pub fn as_mat4(&self) -> Mat4 {
        match self {
            Self::Matrix(m) => *m,
            Self::Rotation(q) => Mat4::from_quat(*q),
            Self::Vec3(v) => Mat4::from_translation(*v),
            Self::List(l) => l.items.first().map_or(Mat4::IDENTITY, Self::as_mat4),
            _ => Mat4::IDENTITY,
        }
    }

    /// Converts any `DynamicVal` to a string representation.
    #[must_use]
    pub fn as_string(&self) -> String {
        match self {
            Self::String(s) => s.clone(),
            Self::Float(f) => format!("{f}"),
            Self::Int(i) => format!("{i}"),
            Self::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Self::Vec3(v) => format!("({}, {}, {})", v.x, v.y, v.z),
            Self::Color(c) => format!("({}, {}, {}, {})", c[0], c[1], c[2], c[3]),
            Self::List(l) => l.items.first().map_or_else(String::new, Self::as_string),
            _ => String::new(),
        }
    }

    /// Extracts [`Arc<GeoData>`], defaulting to empty geometry when non-geometry.
    #[must_use]
    pub fn as_geo(&self) -> Arc<GeoData> {
        match self {
            Self::Geometry(g) => Arc::clone(g),
            Self::List(l) => l
                .items
                .first()
                .map_or_else(|| Arc::new(GeoData::default()), Self::as_geo),
            _ => Arc::new(GeoData::default()),
        }
    }

    /// Extracts [`Arc<GeoList>`], defaulting to empty list.
    #[must_use]
    pub fn as_list(&self) -> Arc<GeoList> {
        match self {
            Self::List(l) => Arc::clone(l),
            _ => Arc::new(GeoList::default()),
        }
    }

    /// Extracts [`Arc<GeoBundle>`], defaulting to empty bundle.
    #[must_use]
    pub fn as_bundle(&self) -> Arc<GeoBundle> {
        match self {
            Self::Bundle(b) => Arc::clone(b),
            Self::List(l) => l
                .items
                .first()
                .map_or_else(|| Arc::new(GeoBundle::default()), Self::as_bundle),
            _ => Arc::new(GeoBundle::default()),
        }
    }

    /// Extracts [`Arc<VolumeGrid>`], defaulting to an empty float grid.
    #[must_use]
    pub fn as_grid(&self) -> Arc<VolumeGrid> {
        match self {
            Self::Grid(g) => Arc::clone(g),
            Self::List(l) => l
                .items
                .first()
                .map_or_else(|| Arc::new(VolumeGrid::default()), Self::as_grid),
            _ => Arc::new(VolumeGrid::default()),
        }
    }

    /// Converts to [`AttrValue`] if compatible with attribute columns.
    #[must_use]
    pub fn to_attr_value(&self) -> AttrValue {
        match self {
            Self::Int(i) => AttrValue::Int(*i),
            Self::Bool(b) => AttrValue::Bool(*b),
            Self::Vec3(v) => AttrValue::Vec3(*v),
            Self::Color(c) => AttrValue::Color(*c),
            Self::Rotation(q) => {
                let (x, y, z) = q.to_euler(EulerRot::XYZ);
                AttrValue::Vec3(Vec3::new(x, y, z))
            }
            Self::Matrix(m) => AttrValue::Mat4(*m),
            _ => AttrValue::Float(self.as_f32()),
        }
    }

    /// Converts an [`AttrValue`] into a [`DynamicVal`].
    #[must_use]
    pub const fn from_attr_value(v: AttrValue) -> Self {
        match v {
            AttrValue::Float(f) => Self::Float(f),
            AttrValue::Int(i) => Self::Int(i),
            AttrValue::Bool(b) => Self::Bool(b),
            AttrValue::Vec3(vec) => Self::Vec3(vec),
            AttrValue::Color(c) => Self::Color(c),
            AttrValue::Quat(q) => Self::Rotation(q),
            AttrValue::Mat4(m) => Self::Matrix(m),
        }
    }
}

/// Attempts to read an existing named attribute on `geo` at `(dom, idx)`.
#[must_use]
pub fn try_read_geo_attr(
    geo: &GeoData,
    dom: AttrDomainIr,
    idx: usize,
    name: &str,
) -> Option<DynamicVal> {
    if !has_geo_attr(geo, name) {
        return None;
    }
    Some(DynamicVal::from_attr_value(
        geo.attr_on_domain_full(dom, name, idx),
    ))
}

/// Returns `true` if `geo` currently stores an attribute named `name` on any component/domain.
#[must_use]
pub fn has_geo_attr(geo: &GeoData, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if geo
        .instances
        .iter()
        .any(|inst| inst.attributes.contains_key(name))
    {
        return true;
    }
    if geo.points.attributes.keys().any(|(_, n)| n == name) {
        return true;
    }
    if geo
        .point_cloud
        .as_deref()
        .is_some_and(|pc| pc.attributes.keys().any(|(_, n)| n == name))
    {
        return true;
    }
    geo.curves.as_deref().is_some_and(|c| {
        c.splines
            .iter()
            .any(|s| s.attributes.keys().any(|(_, n)| n == name))
    })
}

/// Builds a filled [`AttrColumn`] from per-element evaluated [`DynamicVal`] items.
#[must_use]
pub fn attr_column_from_dyn(ty: &DynType, values: &[DynamicVal]) -> AttrColumn {
    match ty {
        DynType::Int => AttrColumn::Int(values.iter().map(DynamicVal::as_i32).collect()),
        DynType::Bool => AttrColumn::Bool(values.iter().map(DynamicVal::as_bool).collect()),
        DynType::Vec3 | DynType::Rotation => {
            AttrColumn::Vec3(values.iter().map(DynamicVal::as_vec3).collect())
        }
        DynType::Color => AttrColumn::Color(values.iter().map(DynamicVal::as_color).collect()),
        DynType::Matrix => AttrColumn::Mat4(values.iter().map(DynamicVal::as_mat4).collect()),
        _ => AttrColumn::Float(values.iter().map(DynamicVal::as_f32).collect()),
    }
}

/// Captures a field-state item as an anonymous attribute onto `geo` using domain `dom`.
#[must_use]
pub fn store_zone_field_attr(
    geo: GeoData,
    dom: AttrDomainIr,
    name: &str,
    ty: &DynType,
    eval_elem: impl Fn(usize) -> DynamicVal,
) -> GeoData {
    let n = geo.domain_len(dom);
    if n == 0 {
        return geo;
    }
    let vals: Vec<DynamicVal> = (0..n).map(eval_elem).collect();
    let col = attr_column_from_dyn(ty, &vals);
    geo.store_attribute_on(dom, name, col)
}

/// Blender `FunctionNodeValueToString` implementation matching `SOCK_FLOAT` / `SOCK_INT`.
#[must_use]
pub fn eval_value_to_string(is_int: bool, value: &DynamicVal, a: i32, b: i32) -> String {
    if is_int {
        if !(2..=36).contains(&a) {
            return String::new();
        }
        let base = a as u32;
        let pad = usize::try_from(b.max(0)).unwrap_or(0);
        let iv = value.as_i32();
        let neg = iv < 0;
        let mut mag = iv.unsigned_abs();
        let mut digits = String::new();
        if mag == 0 {
            digits.push('0');
        } else {
            while mag > 0 {
                let d = (mag % base) as u8;
                let ch = if d < 10 {
                    (b'0' + d) as char
                } else {
                    (b'a' + (d - 10)) as char
                };
                digits.push(ch);
                mag /= base;
            }
            digits = digits.chars().rev().collect();
        }
        let mut out = String::new();
        if neg {
            out.push('-');
        }
        let total = usize::from(neg) + digits.len();
        for _ in total..pad {
            out.push('0');
        }
        out.push_str(&digits);
        out
    } else {
        let dec = usize::try_from(a.max(0)).unwrap_or(0);
        format!("{:.dec$}", value.as_f32())
    }
}

/// Blender `FunctionNodeMatchString` (`STARTS_WITH`, `ENDS_WITH`, `CONTAINS`).
#[must_use]
pub fn eval_match_string(op: &str, text: &str, key: &str) -> bool {
    match op {
        "STARTS_WITH" => text.starts_with(key),
        "ENDS_WITH" => text.ends_with(key),
        "CONTAINS" => text.contains(key),
        _ => false,
    }
}

/// Blender `FunctionNodeFormatString` supporting `{}`, `{name}`, `{idx}`, `{{`, `}}`, and `{:...}` specs.
#[must_use]
pub fn eval_format_string(template: &str, args: &[(&str, &DynamicVal)]) -> String {
    let mut out = String::with_capacity(template.len());
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;
    let mut auto_idx = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(rel_end) = chars[i + 1..].iter().position(|&ch| ch == '}') {
                let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                let (key_part, spec_part) = inner.split_once(':').unwrap_or((inner.as_str(), ""));
                let key = key_part.trim();
                let val_opt = if key.is_empty() {
                    let v = args.get(auto_idx).map(|(_, v)| *v);
                    auto_idx += 1;
                    v
                } else if let Ok(pos) = key.parse::<usize>() {
                    args.get(pos).map(|(_, v)| *v)
                } else {
                    args.iter().find(|(n, _)| *n == key).map(|(_, v)| *v)
                };
                if let Some(val) = val_opt {
                    format_arg_with_spec(&mut out, val, spec_part);
                }
                i += rel_end + 2;
                continue;
            }
        } else if c == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
            out.push('}');
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn format_arg_with_spec(out: &mut String, val: &DynamicVal, spec: &str) {
    if spec.is_empty() {
        out.push_str(&val.as_string());
        return;
    }
    let chars: Vec<char> = spec.chars().collect();
    let (fill, align, mut idx) = if chars.len() >= 2 && matches!(chars[1], '<' | '>' | '^') {
        (Some(chars[0]), Some(chars[1]), 2)
    } else if !chars.is_empty() && matches!(chars[0], '<' | '>' | '^') {
        (None, Some(chars[0]), 1)
    } else {
        (None, None, 0)
    };
    if idx < chars.len() && matches!(chars[idx], '+' | '-' | ' ') {
        idx += 1;
    }
    let zero_pad = idx < chars.len() && chars[idx] == '0';
    if zero_pad {
        idx += 1;
    }
    let rest: String = chars[idx..].iter().collect();
    let last = rest.chars().last().unwrap_or('\0');
    let has_type = last.is_ascii_alphabetic();
    let num_part = if has_type {
        &rest[..rest.len() - last.len_utf8()]
    } else {
        rest.as_str()
    };
    let (w_str, p_str) = num_part.split_once('.').unwrap_or((num_part, ""));
    let width: usize = w_str.parse().unwrap_or(0);
    let prec: Option<usize> = if p_str.is_empty() {
        None
    } else {
        p_str.parse().ok()
    };

    let raw = match last {
        'd' | 'b' | 'x' | 'X' | 'o' => {
            let v = val.as_i32();
            match last {
                'b' => format!("{v:b}"),
                'x' => format!("{v:x}"),
                'X' => format!("{v:X}"),
                'o' => format!("{v:o}"),
                _ => format!("{v}"),
            }
        }
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
            let p = prec.unwrap_or(6);
            let f = val.as_f32();
            match last {
                'e' => format!("{f:.p$e}"),
                'E' => format!("{f:.p$E}"),
                _ => format!("{f:.p$}"),
            }
        }
        _ => {
            if let Some(p) = prec {
                format!("{:.p$}", val.as_f32())
            } else {
                val.as_string()
            }
        }
    };
    let raw_len = raw.chars().count();
    if raw_len >= width {
        out.push_str(&raw);
        return;
    }
    let pad = width - raw_len;
    let pad_char = fill.unwrap_or(if zero_pad { '0' } else { ' ' });
    match align {
        Some('<') => {
            out.push_str(&raw);
            for _ in 0..pad {
                out.push(pad_char);
            }
        }
        Some('^') => {
            let left = pad / 2;
            let right = pad - left;
            for _ in 0..left {
                out.push(pad_char);
            }
            out.push_str(&raw);
            for _ in 0..right {
                out.push(pad_char);
            }
        }
        _ => {
            for _ in 0..pad {
                out.push(pad_char);
            }
            out.push_str(&raw);
        }
    }
}

/// Combines translation, rotation, and scale into a TRS [`Mat4`] (`FunctionNodeCombineTransform`).
#[must_use]
pub fn combine_transform_mat4(translation: Vec3, rotation: Quat, scale: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(scale, rotation, translation)
}

/// Decomposes an affine [`Mat4`] into `(translation, rotation, scale)` (`FunctionNodeSeparateTransform`).
#[must_use]
pub fn separate_transform_mat4(mat: Mat4) -> (Vec3, Quat, Vec3) {
    let (scale, rotation, translation) = mat.to_scale_rotation_translation();
    (translation, rotation, scale)
}

/// Placeholder for Blender `GeometryNodeTagFilter` until bundle tag metadata is attached.
#[must_use]
pub fn eval_tag_filter(bundle: Arc<GeoBundle>, _tag: &str) -> Arc<GeoBundle> {
    bundle
}

/// Maps `f` over top-level components participating in `domain` (`Mesh`, `PointCloud`, `Curve`, or
/// `Instances`) without recursing into un-realized inline instance prototypes.
#[must_use]
pub fn foreach_map_components(
    mut geo: GeoData,
    domain: AttrDomainIr,
    mut f: impl FnMut(GeoData) -> GeoData,
) -> GeoData {
    match domain {
        AttrDomainIr::Instance => {
            let insts = std::mem::take(&mut geo.instances);
            let mapped = f(GeoData {
                instances: insts,
                ..GeoData::default()
            });
            geo.instances = mapped.instances;
            geo
        }
        AttrDomainIr::Curve => {
            let gp = geo.grease_pencil.take();
            let curves = geo.curves.take();
            if let Some(c) = curves {
                let mapped = f(GeoData::from_curves(c));
                geo.curves = mapped.curves;
            }
            if let Some(gp) = gp {
                geo.grease_pencil = map_gp_layers(&gp, f);
            }
            geo
        }
        AttrDomainIr::Layer => {
            let Some(gp) = geo.grease_pencil.take() else {
                return geo;
            };
            let mapped = f(GeoData {
                grease_pencil: Some(gp),
                ..GeoData::default()
            });
            geo.grease_pencil = mapped.grease_pencil;
            geo
        }
        AttrDomainIr::Edge | AttrDomainIr::Face | AttrDomainIr::Corner => {
            if geo.points.is_point_cloud || geo.points.is_empty() {
                return geo;
            }
            let pts = std::mem::take(&mut geo.points);
            let mapped = f(GeoData {
                points: pts,
                ..GeoData::default()
            });
            geo.points = mapped.points;
            geo
        }
        AttrDomainIr::Point => foreach_map_point_components(geo, f),
    }
}

fn foreach_map_point_components(
    mut geo: GeoData,
    mut f: impl FnMut(GeoData) -> GeoData,
) -> GeoData {
    let instances = std::mem::take(&mut geo.instances);
    let named_grids = std::mem::take(&mut geo.named_grids);
    let bundle = geo.bundle.take();
    let curves = geo.curves.take();
    let gp = geo.grease_pencil.take();
    let cloud = geo.point_cloud.take();
    let main_pts = std::mem::take(&mut geo.points);

    let mut joined = Vec::new();
    if !main_pts.is_empty() {
        joined.push(f(GeoData {
            points: main_pts,
            ..GeoData::default()
        }));
    }
    if let Some(pc) = cloud {
        joined.push(f(GeoData {
            points: *pc,
            ..GeoData::default()
        }));
    }
    if let Some(c) = curves {
        joined.push(f(GeoData::from_curves(c)));
    }
    let mut out = if joined.is_empty() {
        GeoData::default()
    } else {
        GeoData::join(&joined)
    };
    if let Some(gp) = gp {
        let mapped_gp = map_gp_layers(&gp, f);
        if let Some(existing) = out.grease_pencil.as_deref()
            && let Some(extra) = mapped_gp.as_deref()
        {
            out.grease_pencil = Some(Arc::new(crate::grease_pencil::GreasePencilData::join(&[
                existing, extra,
            ])));
        } else if mapped_gp.is_some() {
            out.grease_pencil = mapped_gp;
        }
    }
    out.instances = instances;
    out.named_grids = named_grids;
    out.bundle = bundle;
    out
}

/// Extracts a single geometry element at `(domain, idx)` for `ForeachGeometryElement`.
#[must_use]
pub fn extract_single_element(geo: &GeoData, domain: AttrDomainIr, idx: usize) -> GeoData {
    match domain {
        AttrDomainIr::Instance => geo
            .instances
            .get(idx)
            .map_or_else(GeoData::default, |inst| GeoData {
                instances: vec![inst.clone()],
                ..GeoData::default()
            }),
        AttrDomainIr::Curve => geo
            .curves
            .as_ref()
            .and_then(|c| c.splines.get(idx))
            .map_or_else(
                || extract_single_gp_curve(geo, idx),
                |sp| {
                    GeoData::from_curves(Arc::new(EvaluatedCurve {
                        splines: vec![sp.clone()],
                    }))
                },
            ),
        AttrDomainIr::Layer => geo
            .grease_pencil
            .as_deref()
            .map_or_else(GeoData::default, |gp| {
                if idx >= gp.layer_count() {
                    GeoData::default()
                } else {
                    GeoData {
                        grease_pencil: Some(Arc::new(gp.gather_layers(&[idx]))),
                        ..GeoData::default()
                    }
                }
            }),
        AttrDomainIr::Edge => extract_single_edge(&geo.points, idx),
        AttrDomainIr::Face => extract_single_face(&geo.points, idx),
        AttrDomainIr::Corner => GeoData::default(),
        AttrDomainIr::Point => extract_single_point(geo, idx),
    }
}

fn gather_table_attrs(
    src: &PointTable,
    vert_idx: &[usize],
    edge_idx: &[usize],
    face_idx: &[usize],
    corner_idx: &[usize],
) -> BTreeMap<(AttrDomainIr, String), AttrColumn> {
    let mut attrs = BTreeMap::new();
    for ((dom, name), col) in &src.attributes {
        let g = match dom {
            AttrDomainIr::Point => col.gather(vert_idx),
            AttrDomainIr::Edge => col.gather(edge_idx),
            AttrDomainIr::Face => col.gather(face_idx),
            AttrDomainIr::Corner => col.gather(corner_idx),
            _ => continue,
        };
        attrs.insert((*dom, name.clone()), g);
    }
    attrs
}

fn extract_single_spline_point(sp: &EvaluatedSpline, pt_idx: usize) -> EvaluatedSpline {
    let sample_idx = if sp.polyline.len() > 1 && sp.control_point_count > 1 {
        (pt_idx * (sp.polyline.len() - 1)) / (sp.control_point_count - 1)
    } else {
        0
    };
    let p = sp.polyline.get(sample_idx).copied().unwrap_or(Vec3::ZERO);
    let r = sp.radii.get(sample_idx).copied().unwrap_or(0.01);
    let t = sp.tilts.get(sample_idx).copied().unwrap_or(0.0);
    let mut single = EvaluatedSpline::from_polyline(vec![p], vec![r], vec![t], false);
    for ((dom, name), col) in &sp.attributes {
        let g = match dom {
            AttrDomainIr::Point => col.gather(&[pt_idx]),
            AttrDomainIr::Curve => col.gather(&[0]),
            _ => continue,
        };
        single.attributes.insert((*dom, name.clone()), g);
    }
    single
}

fn extract_single_gp_point(gp: &crate::grease_pencil::GreasePencilData, idx: usize) -> GeoData {
    let Some((li, sp, pt_idx)) = gp.control_at(idx) else {
        return GeoData::default();
    };
    let single = extract_single_spline_point(sp, pt_idx);
    let strokes = Some(Arc::new(EvaluatedCurve {
        splines: vec![single],
    }));
    GeoData {
        grease_pencil: Some(Arc::new(gp.single_layer_with_strokes(li, strokes))),
        ..GeoData::default()
    }
}

fn extract_single_gp_curve(geo: &GeoData, idx: usize) -> GeoData {
    let Some(gp) = geo.grease_pencil.as_deref() else {
        return GeoData::default();
    };
    let Some((li, sp)) = gp.spline_at(idx) else {
        return GeoData::default();
    };
    let strokes = Some(Arc::new(EvaluatedCurve {
        splines: vec![sp.clone()],
    }));
    GeoData {
        grease_pencil: Some(Arc::new(gp.single_layer_with_strokes(li, strokes))),
        ..GeoData::default()
    }
}

fn map_gp_layers(
    gp: &crate::grease_pencil::GreasePencilData,
    mut f: impl FnMut(GeoData) -> GeoData,
) -> Option<Arc<crate::grease_pencil::GreasePencilData>> {
    let mut out_gps = Vec::new();
    for (li, layer) in gp.layers.iter().enumerate() {
        let single_gp = gp.gather_layers(&[li]);
        let has_pts = layer
            .strokes
            .as_ref()
            .is_some_and(|c| c.control_point_count() > 0);
        let mapped = if has_pts {
            f(GeoData {
                grease_pencil: Some(Arc::new(single_gp)),
                ..GeoData::default()
            })
        } else {
            GeoData {
                grease_pencil: Some(Arc::new(single_gp)),
                ..GeoData::default()
            }
        };
        if let Some(mgp) = mapped.grease_pencil {
            out_gps.push((*mgp).clone());
        }
    }
    let refs: Vec<&crate::grease_pencil::GreasePencilData> = out_gps.iter().collect();
    if refs.is_empty() {
        None
    } else {
        Some(Arc::new(crate::grease_pencil::GreasePencilData::join(
            &refs,
        )))
    }
}

fn extract_single_point(geo: &GeoData, idx: usize) -> GeoData {
    if geo.points.is_empty()
        && let Some(curve) = &geo.curves
    {
        let mut cursor = idx;
        for sp in &curve.splines {
            let n = sp.control_point_count;
            if cursor < n {
                return GeoData::from_curves(Arc::new(EvaluatedCurve {
                    splines: vec![extract_single_spline_point(sp, cursor)],
                }));
            }
            cursor -= n;
        }
        return GeoData::default();
    }
    if geo.points.is_empty()
        && geo.curves.is_none()
        && let Some(gp) = geo.grease_pencil.as_deref()
    {
        return extract_single_gp_point(gp, idx);
    }
    let pt = &geo.points;
    let Some(&pos) = pt.positions.get(idx) else {
        return GeoData::default();
    };
    let norm = pt.normals.get(idx).copied().unwrap_or(Vec3::Z);
    let mut out = PointTable {
        is_point_cloud: pt.is_point_cloud,
        positions: vec![pos],
        normals: vec![norm],
        attributes: gather_table_attrs(pt, &[idx], &[], &[], &[]),
        ..PointTable::default()
    };
    if let Some(&r) = pt.radii.get(idx) {
        out.radii.push(r);
    }
    GeoData {
        points: out,
        ..GeoData::default()
    }
}

fn extract_single_edge(pt: &PointTable, idx: usize) -> GeoData {
    let Some(&[a, b]) = pt.edges.get(idx) else {
        return GeoData::default();
    };
    let (ai, bi) = (a as usize, b as usize);
    let Some(&pa) = pt.positions.get(ai) else {
        return GeoData::default();
    };
    let Some(&pb) = pt.positions.get(bi) else {
        return GeoData::default();
    };
    let na = pt.normals.get(ai).copied().unwrap_or(Vec3::Z);
    let nb = pt.normals.get(bi).copied().unwrap_or(Vec3::Z);
    let out = PointTable {
        positions: vec![pa, pb],
        normals: vec![na, nb],
        edges: vec![[0, 1]],
        attributes: gather_table_attrs(pt, &[ai, bi], &[idx], &[], &[]),
        ..PointTable::default()
    };
    GeoData {
        points: out,
        ..GeoData::default()
    }
}

fn extract_single_face(pt: &PointTable, idx: usize) -> GeoData {
    if idx >= pt.face_count() {
        return GeoData::default();
    }
    let (s, e) = (
        pt.face_offsets[idx] as usize,
        pt.face_offsets[idx + 1] as usize,
    );
    let corners = &pt.face_corners[s..e];
    if corners.is_empty() {
        return GeoData::default();
    }
    let mut vert_remap = BTreeMap::new();
    let mut vert_src = Vec::new();
    let mut new_corners = Vec::with_capacity(corners.len());
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut corner_uvs = Vec::with_capacity(corners.len());
    let mut corner_src = Vec::with_capacity(corners.len());
    for (k, &orig_v) in corners.iter().enumerate() {
        let nv = *vert_remap.entry(orig_v).or_insert_with(|| {
            let i = positions.len() as u32;
            positions.push(
                pt.positions
                    .get(orig_v as usize)
                    .copied()
                    .unwrap_or(Vec3::ZERO),
            );
            normals.push(pt.normals.get(orig_v as usize).copied().unwrap_or(Vec3::Z));
            vert_src.push(orig_v as usize);
            i
        });
        new_corners.push(nv);
        corner_src.push(s + k);
        corner_uvs.push(pt.corner_uvs.get(s + k).copied().unwrap_or([0.0, 0.0]));
    }
    let mut edge_src = Vec::new();
    let mut edge_map = BTreeMap::new();
    for (ei, &[u, v]) in pt.edges.iter().enumerate() {
        edge_map.insert((u.min(v), u.max(v)), ei);
    }
    let mut edges = Vec::with_capacity(corners.len());
    for k in 0..corners.len() {
        let u_old = corners[k];
        let v_old = corners[(k + 1) % corners.len()];
        let u_new = new_corners[k];
        let v_new = new_corners[(k + 1) % corners.len()];
        edges.push([u_new, v_new]);
        if let Some(&ei) = edge_map.get(&(u_old.min(v_old), u_old.max(v_old))) {
            edge_src.push(ei);
        }
    }
    let mut attrs = gather_table_attrs(pt, &vert_src, &[], &[idx], &corner_src);
    if edge_src.len() == edges.len() {
        for ((dom, name), col) in &pt.attributes {
            if *dom == AttrDomainIr::Edge {
                attrs.insert((AttrDomainIr::Edge, name.clone()), col.gather(&edge_src));
            }
        }
    }
    let mut out = PointTable {
        positions,
        normals,
        edges,
        face_offsets: vec![0, new_corners.len() as u32],
        face_corners: new_corners,
        corner_uvs,
        face_materials: vec![pt.face_materials.get(idx).copied().unwrap_or(0)],
        face_smooth: vec![pt.face_smooth.get(idx).copied().unwrap_or(false)],
        attributes: attrs,
        ..PointTable::default()
    };
    recompute_vertex_normals(&mut out);
    GeoData {
        points: out,
        ..GeoData::default()
    }
}

/// Finds the nearest other element (`j != self_idx`) with matching `group_id`.
#[must_use]
pub fn nearest_other_index(
    domain_len: usize,
    self_idx: usize,
    pos: impl Fn(usize) -> Vec3,
    gid: impl Fn(usize) -> i32,
) -> (i32, bool) {
    if domain_len <= 1 || self_idx >= domain_len {
        return (0, false);
    }
    let self_p = pos(self_idx);
    let self_g = gid(self_idx);
    let mut best_idx = 0usize;
    let mut best_d2 = f32::INFINITY;
    let mut found = false;
    for j in 0..domain_len {
        if j == self_idx || gid(j) != self_g {
            continue;
        }
        let d2 = pos(j).distance_squared(self_p);
        if !found || d2 < best_d2 {
            best_d2 = d2;
            best_idx = j;
            found = true;
        }
    }
    (if found { best_idx as i32 } else { 0 }, found)
}

/// Point-cloud context of `n` points at the origin, used to evaluate list fields (Index node etc.).
#[must_use]
pub fn index_context_geo(n: usize) -> GeoData {
    let mut geo = GeoData::default();
    geo.points.is_point_cloud = true;
    geo.points.positions = vec![Vec3::ZERO; n];
    geo.points.normals = vec![Vec3::Z; n];
    geo
}

/// Computes the permutation Blender's `Sort List` applies: selected elements are stably sorted by
/// ascending `(group, weight)` and written back into the slots the selected elements occupied.
#[must_use]
pub fn sort_list_order(n: usize, key: impl Fn(usize) -> Option<(i32, f32)>) -> Vec<usize> {
    let mut selected: Vec<(usize, i32, f32)> = (0..n)
        .filter_map(|i| key(i).map(|(group, weight)| (i, group, weight)))
        .collect();
    let slots: Vec<usize> = selected.iter().map(|x| x.0).collect();
    selected.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or_else(|| a.2.total_cmp(&b.2)))
    });
    let mut order: Vec<usize> = (0..n).collect();
    for (slot, (source, _, _)) in slots.into_iter().zip(selected) {
        order[slot] = source;
    }
    order
}

/// Gathers `list` items in `order` (indices past the end are skipped).
#[must_use]
pub fn gather_list(list: &GeoList, order: &[usize]) -> GeoList {
    GeoList {
        elem_type: list.elem_type.clone(),
        items: order
            .iter()
            .filter_map(|&i| list.items.get(i).cloned())
            .collect(),
    }
}

/// Keeps list items whose `mask` entry equals `keep` (`false` yields Blender's `Inverted` output).
#[must_use]
pub fn filter_list_items(list: &GeoList, mask: &[bool], keep: bool) -> GeoList {
    GeoList {
        elem_type: list.elem_type.clone(),
        items: list
            .items
            .iter()
            .enumerate()
            .filter(|(i, _)| mask.get(*i).copied().unwrap_or(false) == keep)
            .map(|(_, v)| v.clone())
            .collect(),
    }
}

/// Returns item `k` when `v` is a list, otherwise `v` itself (list-or-single operand access).
#[must_use]
pub fn list_or_single_item(v: &DynamicVal, k: usize) -> DynamicVal {
    match v {
        DynamicVal::List(l) => l.get_item(i32::try_from(k).unwrap_or(i32::MAX)),
        other => other.clone(),
    }
}

/// Blender's `tag_filter_matches`: an empty filter matches everything, otherwise any trimmed
/// comma-separated filter entry that is contained in `tags` matches.
#[must_use]
pub fn tag_filter_matches(filter: &str, tags: &[String]) -> bool {
    if filter.is_empty() {
        return true;
    }
    filter
        .split(',')
        .any(|entry| tags.iter().any(|t| t == entry.trim()))
}

/// Returns `true` when the runtime variant of `v` corresponds to `ty` (bundle data type filters).
#[must_use]
pub fn dyn_value_has_type(v: &DynamicVal, ty: &DynType) -> bool {
    matches!(
        (v, ty),
        (DynamicVal::Float(_), DynType::Float)
            | (DynamicVal::Int(_), DynType::Int)
            | (DynamicVal::Bool(_), DynType::Bool)
            | (DynamicVal::Vec3(_), DynType::Vec3)
            | (DynamicVal::Color(_), DynType::Color)
            | (DynamicVal::Rotation(_), DynType::Rotation)
            | (DynamicVal::Matrix(_), DynType::Matrix)
            | (DynamicVal::String(_), DynType::String)
            | (DynamicVal::Geometry(_), DynType::Geometry)
            | (DynamicVal::Object(_), DynType::Object)
            | (DynamicVal::Collection(_), DynType::Collection)
            | (DynamicVal::Material(_), DynType::Material)
            | (DynamicVal::Image(_), DynType::Image)
            | (DynamicVal::Bundle(_), DynType::Bundle)
            | (DynamicVal::Closure(_), DynType::Closure)
    )
}

fn is_skipped_prop_attr(name: &str) -> bool {
    name == "position"
        || name.starts_with('.')
        || matches!(name, "sharp_face" | "sharp_edge" | "material_index")
}

fn collect_src_foreach_attrs(
    src: &GeoData,
    src_domain: AttrDomainIr,
    elem_idx: usize,
) -> Vec<(String, AttrValue)> {
    let mut names = BTreeSet::new();
    for (_, name) in src.points.attributes.keys() {
        if !is_skipped_prop_attr(name) {
            names.insert(name.clone());
        }
    }
    if let Some(pc) = &src.point_cloud {
        for (_, name) in pc.attributes.keys() {
            if !is_skipped_prop_attr(name) {
                names.insert(name.clone());
            }
        }
    }
    if let Some(c) = &src.curves {
        for sp in &c.splines {
            for (_, name) in sp.attributes.keys() {
                if !is_skipped_prop_attr(name) {
                    names.insert(name.clone());
                }
            }
        }
    }
    if let Some(gp) = src.grease_pencil.as_deref() {
        for name in gp.attributes.keys() {
            if !is_skipped_prop_attr(name) {
                names.insert(name.clone());
            }
        }
        for layer in &gp.layers {
            if let Some(st) = &layer.strokes {
                for sp in &st.splines {
                    for (_, name) in sp.attributes.keys() {
                        if !is_skipped_prop_attr(name) {
                            names.insert(name.clone());
                        }
                    }
                }
            }
        }
    }
    if src_domain == AttrDomainIr::Instance
        && let Some(inst) = src.instances.get(elem_idx)
    {
        for name in inst.attributes.keys() {
            if !is_skipped_prop_attr(name) {
                names.insert(name.clone());
            }
        }
    }
    names
        .into_iter()
        .map(|name| {
            let val = src.attr_on_domain_full(src_domain, &name, elem_idx);
            (name, val)
        })
        .collect()
}

fn fill_const_col(val: AttrValue, n: usize) -> AttrColumn {
    match val {
        AttrValue::Float(v) => AttrColumn::Float(vec![v; n]),
        AttrValue::Int(v) => AttrColumn::Int(vec![v; n]),
        AttrValue::Bool(v) => AttrColumn::Bool(vec![v; n]),
        AttrValue::Vec3(v) => AttrColumn::Vec3(vec![v; n]),
        AttrValue::Color(v) => AttrColumn::Color(vec![v; n]),
        AttrValue::Quat(v) => AttrColumn::Quat(vec![v; n]),
        AttrValue::Mat4(v) => AttrColumn::Mat4(vec![v; n]),
    }
}

/// Propagates element attributes from `src` (`src_domain`, `elem_idx`) onto newly generated
/// top-level components of `dst`, matching Blender's Foreach Zone generation propagation.
#[must_use]
pub fn propagate_foreach_attributes(
    src: &GeoData,
    src_domain: AttrDomainIr,
    elem_idx: usize,
    mut dst: GeoData,
) -> GeoData {
    let items = collect_src_foreach_attrs(src, src_domain, elem_idx);
    if items.is_empty() {
        return dst;
    }
    if !dst.points.is_empty() {
        let n = dst.points.len();
        for (name, val) in &items {
            if !dst.points.attributes.keys().any(|(_, k)| k == name) {
                dst.points
                    .attributes
                    .insert((AttrDomainIr::Point, name.clone()), fill_const_col(*val, n));
            }
        }
    }
    if let Some(pc) = dst.point_cloud.as_mut() {
        let n = pc.len();
        for (name, val) in &items {
            if !pc.attributes.keys().any(|(_, k)| k == name) {
                pc.attributes
                    .insert((AttrDomainIr::Point, name.clone()), fill_const_col(*val, n));
            }
        }
    }
    if let Some(curves) = dst.curves.as_mut() {
        for sp in &mut Arc::make_mut(curves).splines {
            for (name, val) in &items {
                if !sp.attributes.keys().any(|(_, k)| k == name) {
                    sp.attributes
                        .insert((AttrDomainIr::Curve, name.clone()), fill_const_col(*val, 1));
                }
            }
        }
    }
    if let Some(gp) = dst.grease_pencil.as_mut() {
        let gp_mut = Arc::make_mut(gp);
        let n = gp_mut.layer_count();
        for (name, val) in &items {
            let has_in_strokes = gp_mut.layers.iter().any(|l| {
                l.strokes.as_ref().is_some_and(|c| {
                    c.splines
                        .iter()
                        .any(|s| s.attributes.keys().any(|(_, k)| k == name))
                })
            });
            if !gp_mut.has_layer_attr(name) && !has_in_strokes {
                gp_mut.store_layer_attr(name.clone(), fill_const_col(*val, n));
            }
        }
    }
    for inst in &mut dst.instances {
        for (name, val) in &items {
            inst.attributes.entry(name.clone()).or_insert(*val);
        }
    }
    dst
}
