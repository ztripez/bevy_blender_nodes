//! Runtime support for zones, lists, bundles, sparse voxel grids, and dynamic string/tag helpers.

use crate::domain::{AttrColumn, AttrValue, GeoData, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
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

/// Element storage type for a [`VolumeGrid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridValueType {
    /// Scalar `f32` voxel values.
    Float,
    /// Signed `i32` voxel values.
    Int,
    /// Boolean voxel mask values.
    Bool,
    /// 3D `Vec3` voxel values.
    Vec3,
}

/// Semantic class of a [`VolumeGrid`] matching `OpenVDB` / Blender grid conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GridClass {
    /// Unclassified generic grid.
    #[default]
    Unknown,
    /// Fog / density scalar field.
    FogVolume,
    /// Signed distance field (negative inside, positive outside).
    LevelSet,
}

/// Sparse voxel storage backing a [`VolumeGrid`].
#[derive(Debug, Clone)]
pub enum GridStorage {
    /// Scalar float voxels keyed by `(ix, iy, iz)`.
    Float(BTreeMap<[i32; 3], f32>, f32),
    /// Integer voxels keyed by `(ix, iy, iz)`.
    Int(BTreeMap<[i32; 3], i32>, i32),
    /// Boolean voxels keyed by `(ix, iy, iz)`.
    Bool(BTreeMap<[i32; 3], bool>, bool),
    /// Vector voxels keyed by `(ix, iy, iz)`.
    Vec3(BTreeMap<[i32; 3], Vec3>, Vec3),
}

impl Default for GridStorage {
    fn default() -> Self {
        Self::Float(BTreeMap::new(), 0.0)
    }
}

/// Sparse OpenVDB-style voxel grid with index-to-object affine transform and background value.
#[derive(Debug, Clone)]
pub struct VolumeGrid {
    /// Semantic class (`FogVolume`, `LevelSet`, or `Unknown`).
    pub class: GridClass,
    /// Index-to-object affine transform matrix (rows/cols in Blender index units).
    pub transform: Mat4,
    /// Active voxels and background value.
    pub data: GridStorage,
}

impl Default for VolumeGrid {
    fn default() -> Self {
        Self::new_float(Mat4::IDENTITY, 0.0, GridClass::Unknown)
    }
}

impl VolumeGrid {
    /// Constructs an empty float grid with the given transform, background value, and class.
    #[must_use]
    pub fn new_float(transform: Mat4, background: f32, class: GridClass) -> Self {
        Self {
            class,
            transform,
            data: GridStorage::Float(BTreeMap::new(), background),
        }
    }

    /// Returns the grid's voxel value type.
    #[must_use]
    pub const fn value_type(&self) -> GridValueType {
        match self.data {
            GridStorage::Float(..) => GridValueType::Float,
            GridStorage::Int(..) => GridValueType::Int,
            GridStorage::Bool(..) => GridValueType::Bool,
            GridStorage::Vec3(..) => GridValueType::Vec3,
        }
    }

    /// Returns the number of active voxels stored in this grid.
    #[must_use]
    pub fn active_voxel_count(&self) -> usize {
        match &self.data {
            GridStorage::Float(m, _) => m.len(),
            GridStorage::Int(m, _) => m.len(),
            GridStorage::Bool(m, _) => m.len(),
            GridStorage::Vec3(m, _) => m.len(),
        }
    }

    /// Returns the background value of this grid wrapped as [`DynamicVal`].
    #[must_use]
    pub fn background_dyn(&self) -> DynamicVal {
        match &self.data {
            GridStorage::Float(_, bg) => DynamicVal::Float(*bg),
            GridStorage::Int(_, bg) => DynamicVal::Int(*bg),
            GridStorage::Bool(_, bg) => DynamicVal::Bool(*bg),
            GridStorage::Vec3(_, bg) => DynamicVal::Vec3(*bg),
        }
    }
}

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
                merged
                    .entries
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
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
            Self::Float(f) => Arc::new(VolumeGrid::new_float(Mat4::IDENTITY, *f, GridClass::Unknown)),
            Self::Int(i) => Arc::new(VolumeGrid {
                class: GridClass::Unknown,
                transform: Mat4::IDENTITY,
                data: GridStorage::Int(BTreeMap::new(), *i),
            }),
            Self::Bool(b) => Arc::new(VolumeGrid {
                class: GridClass::Unknown,
                transform: Mat4::IDENTITY,
                data: GridStorage::Bool(BTreeMap::new(), *b),
            }),
            Self::Vec3(v) => Arc::new(VolumeGrid {
                class: GridClass::Unknown,
                transform: Mat4::IDENTITY,
                data: GridStorage::Vec3(BTreeMap::new(), *v),
            }),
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
    if name.is_empty() {
        return None;
    }
    if dom == AttrDomainIr::Instance
        && let Some(val) = geo.instances.get(idx).and_then(|inst| inst.attributes.get(name))
    {
        return Some(DynamicVal::from_attr_value(*val));
    }
    let pt: &PointTable = if geo.points.is_point_cloud {
        geo.point_cloud.as_deref().unwrap_or(&geo.points)
    } else {
        &geo.points
    };
    if pt.attributes.contains_key(&(dom, name.to_string()))
        || pt.attributes.keys().any(|(_, n)| n == name)
    {
        return Some(DynamicVal::from_attr_value(pt.attr_on_domain(dom, name, idx)));
    }
    None
}

/// Returns `true` if `geo` currently stores an attribute named `name` on any domain or instance.
#[must_use]
pub fn has_geo_attr(geo: &GeoData, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if geo.instances.iter().any(|inst| inst.attributes.contains_key(name)) {
        return true;
    }
    if geo.points.attributes.keys().any(|(_, n)| n == name) {
        return true;
    }
    geo.point_cloud
        .as_deref()
        .is_some_and(|pc| pc.attributes.keys().any(|(_, n)| n == name))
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
        let base = a.clamp(2, 36) as u32;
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
    let zero_pad = spec.starts_with('0');
    let last = spec.chars().last().unwrap_or('\0');
    let width: usize = spec
        .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.')
        .split('.')
        .next()
        .and_then(|w| w.trim_start_matches(['<', '>', '^', '+', '-', ' ', '0']).parse().ok())
        .unwrap_or(0);
    let prec: Option<usize> = spec
        .split_once('.')
        .and_then(|(_, p)| p.trim_end_matches(char::is_alphabetic).parse().ok());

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
    if raw.len() < width {
        let pad_char = if zero_pad { '0' } else { ' ' };
        for _ in raw.len()..width {
            out.push(pad_char);
        }
    }
    let _ = write!(out, "{raw}");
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
