//! Attribute operations, domain adaptation, blurring, renaming, transfer, and field reductions.

use super::{AttrColumn, AttrDomainIr, AttrValue, EvaluatedCurve, GeoData, PointTable};
use crate::domain::AttributeMap;
use crate::domain::FieldCtx;
use bevy_math::{Mat4, Quat, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Value type descriptor for spatial and field operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldValueType {
    /// Scalar `f32`.
    Float,
    /// Signed 32-bit integer `i32`.
    Int,
    /// Boolean flag `bool`.
    Bool,
    /// 3D vector `Vec3`.
    Vec3,
    /// Linear RGBA color `[f32; 4]`.
    Color,
    /// 4x4 transformation matrix `Mat4`.
    Mat4,
}

/// Output mode for `GeometryNodeAccumulateField`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccumulateMode {
    /// Inclusive prefix accumulation (`Leading`).
    Leading,
    /// Exclusive prefix accumulation (`Trailing`).
    Trailing,
    /// Per-group grand total (`Total`).
    Total,
}

/// Reduction operator for `GeometryNodeFieldAverage`, `FieldMinAndMax`, and `FieldVariance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldStatOp {
    /// Arithmetic mean.
    Mean,
    /// Statistical median.
    Median,
    /// Component-wise minimum.
    Min,
    /// Component-wise maximum.
    Max,
    /// Population standard deviation.
    StdDev,
    /// Population variance.
    Variance,
}

/// Merge mode for `GeometryNodeMergeByDistance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MergeDistanceMode {
    /// Merge any nearby selected vertices or cloud points (`ALL`).
    #[default]
    All,
    /// Merge only mesh vertices connected by edges (`CONNECTED`).
    Connected,
}

/// Pattern mode for `GeometryNodeRenameAttribute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RenameAttrMode {
    /// Rename one exact attribute (`SINGLE`).
    #[default]
    Single,
    /// Rename all attributes sharing a prefix (`PREFIX`).
    Prefix,
}

/// Pattern mode for `GeometryNodeTransferAttributes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TransferPatternMode {
    /// Exact name match (`EXACT`).
    Exact,
    /// Wildcard glob match (`WILDCARD`).
    #[default]
    Wildcard,
}

/// Per-domain index/ID column pair used by `GeometryNodeTransferAttributes`.
#[derive(Debug, Clone, Copy, Default)]
pub struct TransferDomainIds<'a> {
    /// Target element IDs for this domain (`None` = element index `0..n`).
    pub target_ids: Option<&'a [i32]>,
    /// Source element IDs for this domain (`None` = element index `0..n`).
    pub source_ids: Option<&'a [i32]>,
}

/// Specification for filtering attribute names (`GeometryNodeGetAttributeNames`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AttributeFilterSpec {
    /// Enable filtering by attribute storage type.
    pub filter_data_type: bool,
    /// Blender `AttrType` string (e.g. `"FLOAT"`, `"INT"`, `"BOOLEAN"`, `"FLOAT_VECTOR"`).
    pub data_type: Option<String>,
    /// Enable filtering by attribute domain.
    pub filter_domain: bool,
    /// Required domain when `filter_domain` is `true`.
    pub domain: Option<AttrDomainIr>,
}

pub(super) fn canonical_edge(a: u32, b: u32) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

fn corner_face(pt: &PointTable, corner: usize) -> Option<usize> {
    if corner >= pt.face_corners.len() || pt.face_offsets.len() < 2 {
        return None;
    }
    let face = pt
        .face_offsets
        .partition_point(|&off| (off as usize) <= corner)
        .checked_sub(1)?;
    (face < pt.face_count()).then_some(face)
}

pub(super) fn build_edge_lookup(pt: &PointTable) -> BTreeMap<[u32; 2], usize> {
    pt.edges
        .iter()
        .enumerate()
        .map(|(i, &[a, b])| (canonical_edge(a, b), i))
        .collect()
}

pub(super) fn face_edge_indices(
    pt: &PointTable,
    edge_map: &BTreeMap<[u32; 2], usize>,
    face: usize,
) -> Vec<usize> {
    if face >= pt.face_count() {
        return Vec::new();
    }
    let s = pt.face_offsets[face] as usize;
    let e = pt.face_offsets[face + 1] as usize;
    let corners = &pt.face_corners[s..e];
    let n = corners.len();
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let a = corners[k];
        let b = corners[(k + 1) % n];
        if let Some(&edge_idx) = edge_map.get(&canonical_edge(a, b)) {
            out.push(edge_idx);
        }
    }
    out
}

pub(super) fn corner_edge_indices(
    pt: &PointTable,
    edge_map: &BTreeMap<[u32; 2], usize>,
    corner: usize,
) -> Vec<usize> {
    let Some(face) = corner_face(pt, corner) else {
        return Vec::new();
    };
    let s = pt.face_offsets[face] as usize;
    let e = pt.face_offsets[face + 1] as usize;
    let len = e.saturating_sub(s);
    if len < 2 {
        return Vec::new();
    }
    let local = corner - s;
    let prev = s + (local + len - 1) % len;
    let next = s + (local + 1) % len;
    let v_prev = pt.face_corners[prev];
    let v_cur = pt.face_corners[corner];
    let v_next = pt.face_corners[next];
    let mut out = Vec::with_capacity(2);
    if let Some(&e0) = edge_map.get(&canonical_edge(v_cur, v_next)) {
        out.push(e0);
    }
    if let Some(&e1) = edge_map.get(&canonical_edge(v_prev, v_cur)) {
        out.push(e1);
    }
    out
}

fn edge_corner_indices(pt: &PointTable, edge_idx: usize) -> Vec<usize> {
    let Some(&[ea, eb]) = pt.edges.get(edge_idx) else {
        return Vec::new();
    };
    let key = canonical_edge(ea, eb);
    let mut out = Vec::new();
    for f in 0..pt.face_count() {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let len = e.saturating_sub(s);
        for local in 0..len {
            let c0 = s + local;
            let c1 = s + (local + 1) % len;
            if canonical_edge(pt.face_corners[c0], pt.face_corners[c1]) == key {
                out.push(c0);
                out.push(c1);
            }
        }
    }
    out
}

fn edge_face_indices(pt: &PointTable, edge_idx: usize) -> Vec<usize> {
    let Some(&[ea, eb]) = pt.edges.get(edge_idx) else {
        return Vec::new();
    };
    let key = canonical_edge(ea, eb);
    let mut out = Vec::new();
    for f in 0..pt.face_count() {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let len = e.saturating_sub(s);
        for local in 0..len {
            let c0 = pt.face_corners[s + local];
            let c1 = pt.face_corners[s + (local + 1) % len];
            if canonical_edge(c0, c1) == key {
                out.push(f);
                break;
            }
        }
    }
    out
}

/// Interpolates the `incident` elements of `src_domain` into one of `target_domain`.
pub(super) fn adapt_incident(
    src_domain: AttrDomainIr,
    target_domain: AttrDomainIr,
    col: &AttrColumn,
    incident: &[usize],
) -> AttrValue {
    if matches!(col, AttrColumn::Bool(_)) {
        return adapt_bool_mesh(col, src_domain, target_domain, incident);
    }
    if incident.is_empty() {
        return col.zeros_like(1).get(0);
    }
    col.adapted_value(target_domain, incident.iter().copied())
}

pub(super) fn adapt_bool_mesh(
    col: &AttrColumn,
    src_domain: AttrDomainIr,
    target_domain: AttrDomainIr,
    indices: &[usize],
) -> AttrValue {
    if indices.is_empty() {
        return AttrValue::Bool(false);
    }
    let use_all = matches!(
        (src_domain, target_domain),
        (
            AttrDomainIr::Point | AttrDomainIr::Edge | AttrDomainIr::Corner,
            AttrDomainIr::Face
        ) | (
            AttrDomainIr::Point | AttrDomainIr::Corner,
            AttrDomainIr::Edge
        ) | (AttrDomainIr::Edge, AttrDomainIr::Corner)
            | (AttrDomainIr::Corner, AttrDomainIr::Point)
    );
    let mut flags = indices.iter().map(|&i| col.get(i).as_bool());
    let res = if use_all {
        flags.all(std::convert::identity)
    } else {
        flags.any(std::convert::identity)
    };
    AttrValue::Bool(res)
}

impl PointTable {
    /// Reads attribute `name` evaluated on `target_domain` at `idx`, adapting across all
    /// mesh domain pairs (`Point`, `Edge`, `Face`, `Corner`) following Blender's rules.
    pub fn attr_on_domain_full(
        &self,
        target_domain: AttrDomainIr,
        name: &str,
        idx: usize,
    ) -> AttrValue {
        if let Some(col) = self.attributes.column(target_domain, name) {
            return col.get(idx);
        }
        if let Some((&(src_domain, _), col)) = self.attributes.iter().find(|((_, k), _)| k == name)
        {
            return self.adapt_column_at(src_domain, target_domain, col, idx);
        }
        match name {
            "position" => AttrValue::Vec3(self.domain_position(target_domain, idx)),
            "material_index" if !self.is_point_cloud && self.face_count() > 0 => {
                crate::domain::MeshField::MaterialIndex.read(self, target_domain, idx, |_| 0.0)
            }
            "sharp_face" if !self.is_point_cloud && self.face_count() > 0 => {
                if target_domain == AttrDomainIr::Face {
                    AttrValue::Bool(!self.face_smooth.get(idx).copied().unwrap_or(false))
                } else {
                    let col = AttrColumn::Bool(self.face_smooth.iter().map(|&s| !s).collect());
                    self.adapt_column_at(AttrDomainIr::Face, target_domain, &col, idx)
                }
            }
            "radius" if self.is_point_cloud && !self.radii.is_empty() => {
                if target_domain == AttrDomainIr::Point {
                    AttrValue::Float(self.radii.get(idx).copied().unwrap_or(0.01))
                } else {
                    AttrValue::Float(0.0)
                }
            }
            _ => AttrValue::Float(0.0),
        }
    }

    /// Adapts a single element from `col` (stored on `src_domain`) to `target_domain` at `idx`.
    pub fn adapt_column_at(
        &self,
        src_domain: AttrDomainIr,
        target_domain: AttrDomainIr,
        col: &AttrColumn,
        idx: usize,
    ) -> AttrValue {
        if src_domain == target_domain {
            return col.get(idx);
        }
        if idx >= self.domain_len(target_domain) {
            return col.zeros_like(1).get(0);
        }
        if self.is_point_cloud {
            return col.zeros_like(1).get(0);
        }

        let incident = self.incident_domain_indices(src_domain, target_domain, idx);
        adapt_incident(src_domain, target_domain, col, &incident)
    }

    pub(crate) fn incident_domain_indices(
        &self,
        src_domain: AttrDomainIr,
        target_domain: AttrDomainIr,
        idx: usize,
    ) -> Vec<usize> {
        match (src_domain, target_domain) {
            (AttrDomainIr::Point, AttrDomainIr::Edge) => {
                let [a, b] = self.edges[idx];
                vec![a as usize, b as usize]
            }
            (AttrDomainIr::Point, AttrDomainIr::Face) => {
                let s = self.face_offsets[idx] as usize;
                let e = self.face_offsets[idx + 1] as usize;
                self.face_corners[s..e]
                    .iter()
                    .map(|&v| v as usize)
                    .collect()
            }
            (AttrDomainIr::Point, AttrDomainIr::Corner) => {
                vec![self.face_corners[idx] as usize]
            }
            (AttrDomainIr::Edge, AttrDomainIr::Point) => self
                .edges
                .iter()
                .enumerate()
                .filter_map(|(i, e)| e.contains(&(idx as u32)).then_some(i))
                .collect(),
            (AttrDomainIr::Edge, AttrDomainIr::Face) => {
                let map = build_edge_lookup(self);
                face_edge_indices(self, &map, idx)
            }
            (AttrDomainIr::Edge, AttrDomainIr::Corner) => {
                let map = build_edge_lookup(self);
                corner_edge_indices(self, &map, idx)
            }
            (AttrDomainIr::Face, AttrDomainIr::Point) => (0..self.face_count())
                .filter(|&f| {
                    let s = self.face_offsets[f] as usize;
                    let e = self.face_offsets[f + 1] as usize;
                    self.face_corners[s..e].contains(&(idx as u32))
                })
                .collect(),
            (AttrDomainIr::Face, AttrDomainIr::Edge) => edge_face_indices(self, idx),
            (AttrDomainIr::Face, AttrDomainIr::Corner) => {
                corner_face(self, idx).into_iter().collect()
            }
            (AttrDomainIr::Corner, AttrDomainIr::Point) => self
                .face_corners
                .iter()
                .enumerate()
                .filter_map(|(c, &v)| (v as usize == idx).then_some(c))
                .collect(),
            (AttrDomainIr::Corner, AttrDomainIr::Edge) => edge_corner_indices(self, idx),
            (AttrDomainIr::Corner, AttrDomainIr::Face) => {
                let s = self.face_offsets[idx] as usize;
                let e = self.face_offsets[idx + 1] as usize;
                (s..e).collect()
            }
            _ => Vec::new(),
        }
    }
}

impl GeoData {
    /// Validates and resolves a signed element index on `domain` (`GeometryNodeFieldAtIndex`).
    pub fn field_at_index_target(&self, domain: AttrDomainIr, raw_idx: i32) -> Option<usize> {
        usize::try_from(raw_idx)
            .ok()
            .filter(|&i| i < self.attribute_domain_len(domain))
    }

    /// Adapts a `Mat4` slice (on `src_domain`) to `dst_domain` at `dst_idx`.
    pub fn adapt_mat4_at(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        vals: &[Mat4],
        dst_idx: usize,
    ) -> Mat4 {
        if src_domain == dst_domain {
            return vals.get(dst_idx).copied().unwrap_or(Mat4::IDENTITY);
        }
        if dst_domain == AttrDomainIr::Instance || src_domain == AttrDomainIr::Instance {
            return Mat4::IDENTITY;
        }
        if self.points.is_empty()
            && let Some(curve) = &self.curves
        {
            match (src_domain, dst_domain) {
                (AttrDomainIr::Curve, AttrDomainIr::Point) => {
                    let mut offset = dst_idx;
                    for (si, sp) in curve.splines.iter().enumerate() {
                        if offset < sp.control_point_count {
                            return vals.get(si).copied().unwrap_or(Mat4::IDENTITY);
                        }
                        offset -= sp.control_point_count;
                    }
                    return Mat4::IDENTITY;
                }
                (AttrDomainIr::Point, AttrDomainIr::Curve) => {
                    let Some(sp) = curve.splines.get(dst_idx) else {
                        return Mat4::IDENTITY;
                    };
                    let start: usize = curve
                        .splines
                        .iter()
                        .take(dst_idx)
                        .map(|s| s.control_point_count)
                        .sum();
                    let range = start..(start + sp.control_point_count);
                    return average_mat4_slice(vals, range);
                }
                _ => return Mat4::IDENTITY,
            }
        }
        if self.points.is_point_cloud || dst_idx >= self.points.domain_len(dst_domain) {
            return Mat4::IDENTITY;
        }
        let incident = self
            .points
            .incident_domain_indices(src_domain, dst_domain, dst_idx);
        average_mat4_slice(vals, incident)
    }

    /// Evaluates `GeometryNodeFieldOnDomain` for `f32` from `src_domain` onto `(dst_domain, dst_idx)`.
    pub fn field_on_domain_f32(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        val_fn: impl Fn(usize) -> f32,
    ) -> f32 {
        if src_domain == dst_domain {
            return val_fn(dst_idx);
        }
        let n = self.attribute_domain_len(src_domain);
        let col = AttrColumn::Float((0..n).map(val_fn).collect());
        self.column_on_domain(src_domain, dst_domain, &col, dst_idx)
            .as_f32()
    }

    /// Evaluates `GeometryNodeFieldOnDomain` for `i32` from `src_domain` onto `(dst_domain, dst_idx)`.
    pub fn field_on_domain_i32(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        val_fn: impl Fn(usize) -> i32,
    ) -> i32 {
        if src_domain == dst_domain {
            return val_fn(dst_idx);
        }
        let n = self.attribute_domain_len(src_domain);
        let col = AttrColumn::Int((0..n).map(val_fn).collect());
        self.column_on_domain(src_domain, dst_domain, &col, dst_idx)
            .as_i32()
    }

    /// Evaluates `GeometryNodeFieldOnDomain` for `bool` from `src_domain` onto `(dst_domain, dst_idx)`.
    pub fn field_on_domain_bool(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        val_fn: impl Fn(usize) -> bool,
    ) -> bool {
        if src_domain == dst_domain {
            return val_fn(dst_idx);
        }
        let n = self.attribute_domain_len(src_domain);
        let col = AttrColumn::Bool((0..n).map(val_fn).collect());
        self.column_on_domain(src_domain, dst_domain, &col, dst_idx)
            .as_bool()
    }

    /// Evaluates `GeometryNodeFieldOnDomain` for `Vec3` from `src_domain` onto `(dst_domain, dst_idx)`.
    pub fn field_on_domain_vec3(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> Vec3 {
        if src_domain == dst_domain {
            return val_fn(dst_idx);
        }
        let n = self.attribute_domain_len(src_domain);
        let col = AttrColumn::Vec3((0..n).map(val_fn).collect());
        self.column_on_domain(src_domain, dst_domain, &col, dst_idx)
            .as_vec3()
    }

    /// Evaluates `GeometryNodeFieldOnDomain` for an RGBA color, interpolating alpha too.
    pub fn field_on_domain_color(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        val_fn: impl Fn(usize) -> Vec4,
    ) -> Vec4 {
        if src_domain == dst_domain {
            return val_fn(dst_idx);
        }
        let n = self.attribute_domain_len(src_domain);
        let col = AttrColumn::Color((0..n).map(|i| val_fn(i).to_array()).collect());
        self.column_on_domain(src_domain, dst_domain, &col, dst_idx)
            .as_color()
    }

    /// Evaluates `GeometryNodeFieldOnDomain` for `Mat4` from `src_domain` onto `(dst_domain, dst_idx)`.
    pub fn field_on_domain_mat4(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        val_fn: impl Fn(usize) -> Mat4,
    ) -> Mat4 {
        if src_domain == dst_domain {
            return val_fn(dst_idx);
        }
        let n = self.attribute_domain_len(src_domain);
        let col = AttrColumn::Mat4((0..n).map(val_fn).collect());
        self.column_on_domain(src_domain, dst_domain, &col, dst_idx)
            .as_mat4()
    }

    /// Evaluates `GeometryNodeAccumulateField` for scalar `f32` values.
    pub fn accumulate_field_f32(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> f32,
    ) -> f32 {
        let col = self.accumulate_column_f32(eval_domain, mode, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_f32()
    }

    /// [`Self::accumulate_field_f32`] for every element of `eval_domain`.
    pub fn accumulate_column_f32(
        &self,
        eval_domain: AttrDomainIr,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> f32,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        AttrColumn::Float(accumulate_slice(
            n,
            mode,
            0.0_f32,
            |a, b| a + b,
            group_fn,
            val_fn,
        ))
    }

    /// Evaluates `GeometryNodeAccumulateField` for integer `i32` values.
    pub fn accumulate_field_i32(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> i32,
    ) -> i32 {
        let col = self.accumulate_column_i32(eval_domain, mode, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_i32()
    }

    /// [`Self::accumulate_field_i32`] for every element of `eval_domain`.
    pub fn accumulate_column_i32(
        &self,
        eval_domain: AttrDomainIr,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> i32,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        AttrColumn::Int(accumulate_slice(
            n,
            mode,
            0_i32,
            i32::wrapping_add,
            group_fn,
            val_fn,
        ))
    }

    /// Evaluates `GeometryNodeAccumulateField` for `Vec3` values.
    pub fn accumulate_field_vec3(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> Vec3 {
        let col = self.accumulate_column_vec3(eval_domain, mode, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_vec3()
    }

    /// [`Self::accumulate_field_vec3`] for every element of `eval_domain`.
    pub fn accumulate_column_vec3(
        &self,
        eval_domain: AttrDomainIr,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        AttrColumn::Vec3(accumulate_slice(
            n,
            mode,
            Vec3::ZERO,
            |a, b| a + b,
            group_fn,
            val_fn,
        ))
    }

    /// Evaluates `GeometryNodeAccumulateField` for `Mat4` transforms.
    pub fn accumulate_field_mat4(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> Mat4,
    ) -> Mat4 {
        let col = self.accumulate_column_mat4(eval_domain, mode, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_mat4()
    }

    /// [`Self::accumulate_field_mat4`] for every element of `eval_domain`.
    pub fn accumulate_column_mat4(
        &self,
        eval_domain: AttrDomainIr,
        mode: AccumulateMode,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> Mat4,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        AttrColumn::Mat4(accumulate_slice(
            n,
            mode,
            Mat4::IDENTITY,
            |a, b| a * b,
            group_fn,
            val_fn,
        ))
    }

    /// Evaluates `FieldAverage`, `FieldMinAndMax`, or `FieldVariance` for `f32`.
    pub fn field_stat_f32(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        op: FieldStatOp,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> f32,
    ) -> f32 {
        let col = self.field_stat_column_f32(eval_domain, op, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_f32()
    }

    /// [`Self::field_stat_f32`] for every element of `eval_domain`.
    pub fn field_stat_column_f32(
        &self,
        eval_domain: AttrDomainIr,
        op: FieldStatOp,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> f32,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        let groups: Vec<i32> = (0..n).map(group_fn).collect();
        let vals: Vec<f32> = (0..n).map(val_fn).collect();
        let per_group = compute_group_stats_f32(&groups, &vals, op);
        AttrColumn::Float(groups.iter().map(|g| per_group[g]).collect())
    }

    /// Evaluates `FieldMinAndMax` (or grouped stat) for `i32`.
    pub fn field_stat_i32(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        op: FieldStatOp,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> i32,
    ) -> i32 {
        let col = self.field_stat_column_i32(eval_domain, op, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_i32()
    }

    /// [`Self::field_stat_i32`] for every element of `eval_domain`.
    pub fn field_stat_column_i32(
        &self,
        eval_domain: AttrDomainIr,
        op: FieldStatOp,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> i32,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        let groups: Vec<i32> = (0..n).map(group_fn).collect();
        let vals: Vec<i32> = (0..n).map(val_fn).collect();
        let per_group = compute_group_stats_i32(&groups, &vals, op);
        AttrColumn::Int(groups.iter().map(|g| per_group[g]).collect())
    }

    /// Evaluates `FieldAverage`, `FieldMinAndMax`, or `FieldVariance` component-wise for `Vec3`.
    pub fn field_stat_vec3(
        &self,
        eval_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        dst_idx: usize,
        op: FieldStatOp,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> Vec3 {
        let col = self.field_stat_column_vec3(eval_domain, op, group_fn, val_fn);
        self.column_on_domain(eval_domain, dst_domain, &col, dst_idx)
            .as_vec3()
    }

    /// [`Self::field_stat_vec3`] for every element of `eval_domain`.
    pub fn field_stat_column_vec3(
        &self,
        eval_domain: AttrDomainIr,
        op: FieldStatOp,
        group_fn: impl Fn(usize) -> i32,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(eval_domain);
        let groups: Vec<i32> = (0..n).map(group_fn).collect();
        let vals: Vec<Vec3> = (0..n).map(val_fn).collect();
        let per_group = compute_group_stats_vec3(&groups, &vals, op);
        AttrColumn::Vec3(groups.iter().map(|g| per_group[g]).collect())
    }
}

pub(super) fn average_mat4_slice(vals: &[Mat4], indices: impl IntoIterator<Item = usize>) -> Mat4 {
    let mut sum = [0.0_f32; 16];
    let mut count = 0_usize;
    for i in indices {
        if let Some(m) = vals.get(i) {
            let cols = m.to_cols_array();
            for (dst, &src) in sum.iter_mut().zip(&cols) {
                *dst += src;
            }
            count += 1;
        }
    }
    if count == 0 {
        return Mat4::IDENTITY;
    }
    let inv = 1.0 / (count as f32);
    for x in &mut sum {
        *x *= inv;
    }
    Mat4::from_cols_array(&sum)
}

fn accumulate_slice<T: Copy>(
    n: usize,
    mode: AccumulateMode,
    init: T,
    combine: impl Fn(T, T) -> T,
    group_fn: impl Fn(usize) -> i32,
    val_fn: impl Fn(usize) -> T,
) -> Vec<T> {
    let mut accum: BTreeMap<i32, T> = BTreeMap::new();
    let mut outs = Vec::with_capacity(n);
    let mut groups = Vec::with_capacity(n);
    for i in 0..n {
        let g = group_fn(i);
        let v = val_fn(i);
        let acc = accum.entry(g).or_insert(init);
        match mode {
            AccumulateMode::Leading => {
                *acc = combine(*acc, v);
                outs.push(*acc);
            }
            AccumulateMode::Trailing | AccumulateMode::Total => {
                outs.push(*acc);
                *acc = combine(*acc, v);
            }
        }
        groups.push(g);
    }
    if mode == AccumulateMode::Total {
        for (o, g) in outs.iter_mut().zip(&groups) {
            *o = accum[g];
        }
    }
    outs
}

fn scalar_stat(slice: &mut [f32], op: FieldStatOp) -> f32 {
    if slice.is_empty() {
        return 0.0;
    }
    match op {
        FieldStatOp::Mean => slice.iter().copied().sum::<f32>() / (slice.len() as f32),
        FieldStatOp::Median => {
            slice.sort_by(f32::total_cmp);
            let mid = slice.len() / 2;
            if slice.len().is_multiple_of(2) {
                f32::midpoint(slice[mid - 1], slice[mid])
            } else {
                slice[mid]
            }
        }
        FieldStatOp::Min => slice.iter().copied().reduce(f32::min).unwrap_or(0.0),
        FieldStatOp::Max => slice.iter().copied().reduce(f32::max).unwrap_or(0.0),
        FieldStatOp::Variance | FieldStatOp::StdDev => {
            let n = slice.len() as f32;
            let mean = slice.iter().copied().sum::<f32>() / n;
            let var = slice.iter().map(|&x| (mean - x) * (mean - x)).sum::<f32>() / n;
            if op == FieldStatOp::StdDev {
                var.sqrt()
            } else {
                var
            }
        }
    }
}

fn compute_group_stats_f32(groups: &[i32], vals: &[f32], op: FieldStatOp) -> BTreeMap<i32, f32> {
    let mut grouped: BTreeMap<i32, Vec<f32>> = BTreeMap::new();
    for (&g, &v) in groups.iter().zip(vals) {
        grouped.entry(g).or_default().push(v);
    }
    grouped
        .into_iter()
        .map(|(g, mut s)| (g, scalar_stat(&mut s, op)))
        .collect()
}

fn compute_group_stats_i32(groups: &[i32], vals: &[i32], op: FieldStatOp) -> BTreeMap<i32, i32> {
    let mut grouped: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for (&g, &v) in groups.iter().zip(vals) {
        grouped.entry(g).or_default().push(v);
    }
    grouped
        .into_iter()
        .map(|(g, mut s)| {
            let out = match op {
                FieldStatOp::Min => s.iter().copied().min().unwrap_or(0),
                FieldStatOp::Max => s.iter().copied().max().unwrap_or(0),
                FieldStatOp::Median => {
                    s.sort_unstable();
                    let mid = s.len() / 2;
                    if s.len().is_multiple_of(2) {
                        i32::midpoint(s[mid - 1], s[mid])
                    } else {
                        s[mid]
                    }
                }
                FieldStatOp::Mean => {
                    (s.iter().map(|&v| i64::from(v)).sum::<i64>() / (s.len() as i64)) as i32
                }
                FieldStatOp::Variance | FieldStatOp::StdDev => {
                    let mut fs: Vec<f32> = s.iter().map(|&v| v as f32).collect();
                    scalar_stat(&mut fs, op).round() as i32
                }
            };
            (g, out)
        })
        .collect()
}

fn compute_group_stats_vec3(groups: &[i32], vals: &[Vec3], op: FieldStatOp) -> BTreeMap<i32, Vec3> {
    let mut grouped: BTreeMap<i32, [Vec<f32>; 3]> = BTreeMap::new();
    for (&g, &v) in groups.iter().zip(vals) {
        let entry = grouped
            .entry(g)
            .or_insert_with(|| [Vec::new(), Vec::new(), Vec::new()]);
        entry[0].push(v.x);
        entry[1].push(v.y);
        entry[2].push(v.z);
    }
    grouped
        .into_iter()
        .map(|(g, [mut xs, mut ys, mut zs])| {
            let out = Vec3::new(
                scalar_stat(&mut xs, op),
                scalar_stat(&mut ys, op),
                scalar_stat(&mut zs, op),
            );
            (g, out)
        })
        .collect()
}

impl GeoData {
    /// Reads attribute `name` evaluated on `domain` at `idx`, performing full Blender-compatible
    /// cross-domain interpolation across all mesh, curve, point-cloud, and instance domains.
    pub fn attr_on_domain_full(&self, domain: AttrDomainIr, name: &str, idx: usize) -> AttrValue {
        if domain == AttrDomainIr::Instance {
            if name == "position" {
                return AttrValue::Vec3(
                    self.instances
                        .get(idx)
                        .map_or(Vec3::ZERO, |item| item.position_zup),
                );
            }
            return self
                .instances
                .get(idx)
                .and_then(|item| item.attributes.get(name).copied())
                .unwrap_or(AttrValue::Float(0.0));
        }
        if domain == AttrDomainIr::Curve
            || (domain == AttrDomainIr::Point && self.points.is_empty() && self.curves.is_some())
        {
            if name == "position" && domain == AttrDomainIr::Point {
                return AttrValue::Vec3(self.domain_position(domain, idx));
            }
            return self.attr_on_domain(domain, name, idx);
        }
        if !self.points.is_empty() {
            return self.points.attr_on_domain_full(domain, name, idx);
        }
        if let Some(cloud) = &self.point_cloud {
            return cloud.attr_on_domain_full(domain, name, idx);
        }
        AttrValue::Float(0.0)
    }

    /// Reads element `dst_idx` of `dst_domain` from a column computed on `src_domain`: zero, or the
    /// identity matrix, when there is no such element.
    pub fn column_on_domain(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        col: &AttrColumn,
        dst_idx: usize,
    ) -> AttrValue {
        if src_domain == dst_domain {
            return col.get(dst_idx);
        }
        if col.is_empty() || dst_idx >= self.attribute_domain_len(dst_domain) {
            return col.zeros_like(1).get(0);
        }
        if let AttrColumn::Mat4(values) = col {
            return AttrValue::Mat4(self.adapt_mat4_at(src_domain, dst_domain, values, dst_idx));
        }
        self.adapt_attr_column_at(src_domain, dst_domain, col, dst_idx)
    }

    /// Adapts a single element from `col` (on `src_domain`) to `dst_domain` at `dst_idx`.
    pub fn adapt_attr_column_at(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        col: &AttrColumn,
        dst_idx: usize,
    ) -> AttrValue {
        if src_domain == dst_domain {
            return col.get(dst_idx);
        }
        if dst_domain == AttrDomainIr::Instance || src_domain == AttrDomainIr::Instance {
            return col.zeros_like(1).get(0);
        }
        if self.points.is_empty()
            && let Some(curve) = &self.curves
        {
            match (src_domain, dst_domain) {
                (AttrDomainIr::Curve, AttrDomainIr::Point) => {
                    let mut offset = dst_idx;
                    for (si, sp) in curve.splines.iter().enumerate() {
                        if offset < sp.control_point_count {
                            return col.get(si);
                        }
                        offset -= sp.control_point_count;
                    }
                    return col.zeros_like(1).get(0);
                }
                (AttrDomainIr::Point, AttrDomainIr::Curve) => {
                    let Some(sp) = curve.splines.get(dst_idx) else {
                        return col.zeros_like(1).get(0);
                    };
                    let start: usize = curve
                        .splines
                        .iter()
                        .take(dst_idx)
                        .map(|s| s.control_point_count)
                        .sum();
                    let range = start..(start + sp.control_point_count);
                    if matches!(col, AttrColumn::Bool(_)) {
                        return AttrValue::Bool(
                            range.clone().all(|i| col.get(i).as_bool()) && !range.is_empty(),
                        );
                    }
                    return col.adapted_value(dst_domain, range);
                }
                _ => return col.zeros_like(1).get(0),
            }
        }
        self.points
            .adapt_column_at(src_domain, dst_domain, col, dst_idx)
    }

    /// Returns `true` if named attribute `name` exists on the component evaluated for `domain`
    /// (`GeometryNodeInputNamedAttribute.Exists`).
    pub fn has_attribute(&self, domain: AttrDomainIr, name: &str) -> bool {
        if name.is_empty()
            || name.starts_with('.')
            || name.starts_with('\0')
            || name.starts_with("_cap_")
        {
            return false;
        }
        if domain == AttrDomainIr::Instance {
            if self.instances.is_empty() {
                return false;
            }
            return matches!(name, "position" | "instance_transform")
                || self
                    .instances
                    .iter()
                    .any(|inst| inst.attributes.contains_key(name));
        }
        if domain == AttrDomainIr::Curve
            || (domain == AttrDomainIr::Point && self.points.is_empty() && self.curves.is_some())
        {
            let Some(curve) = &self.curves else {
                return false;
            };
            if curve.splines.is_empty() {
                return false;
            }
            return name == "position"
                || name == "radius"
                || curve.splines.iter().any(|sp| {
                    sp.attributes.keys().any(|(_, k)| k == name)
                        || (name == "cyclic" && sp.cyclic)
                        || (name == "tilt" && sp.tilts.iter().any(|&t| t != 0.0))
                });
        }
        if self.points.is_empty() {
            return false;
        }
        if name == "position" {
            return !self.points.is_empty();
        }
        if name == "material_index" && self.points.face_materials.iter().any(|&m| m != 0) {
            return true;
        }
        if name == "radius" && self.points.is_point_cloud && !self.points.radii.is_empty() {
            return true;
        }
        self.points.attributes.keys().any(|(_, k)| k == name)
    }

    /// Evaluates `GeometryNodeBlurAttribute` for a scalar `f32` field on `domain` at `idx`.
    pub fn blur_attribute_f32(
        &self,
        domain: AttrDomainIr,
        idx: usize,
        iterations: i32,
        weight_fn: impl Fn(usize) -> f32,
        val_fn: impl Fn(usize) -> f32,
    ) -> f32 {
        self.blur_column_f32(domain, iterations, weight_fn, val_fn)
            .get(idx)
            .as_f32()
    }

    /// [`Self::blur_attribute_f32`] for every element of `domain`.
    pub fn blur_column_f32(
        &self,
        domain: AttrDomainIr,
        iterations: i32,
        weight_fn: impl Fn(usize) -> f32,
        val_fn: impl Fn(usize) -> f32,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(domain);
        let mut src: Vec<f32> = (0..n).map(val_fn).collect();
        if n <= 1 || iterations <= 0 {
            return AttrColumn::Float(src);
        }
        let Some(neighbors) = self.blur_neighbors(domain, n) else {
            return AttrColumn::Float(src);
        };
        let weights: Vec<f32> = (0..n).map(weight_fn).collect();
        let mut dst = vec![0.0_f32; n];
        for _ in 0..iterations {
            for i in 0..n {
                let w = weights[i];
                let nbs = &neighbors[i];
                let denom = 1.0 + w * (nbs.len() as f32);
                if denom == 0.0 {
                    dst[i] = 0.0;
                } else {
                    let sum: f32 = nbs.iter().map(|&nb| src[nb]).sum();
                    dst[i] = (src[i] + w * sum) / denom;
                }
            }
            std::mem::swap(&mut src, &mut dst);
        }
        AttrColumn::Float(src)
    }

    /// Evaluates `GeometryNodeBlurAttribute` for an integer `i32` field on `domain` at `idx`.
    pub fn blur_attribute_i32(
        &self,
        domain: AttrDomainIr,
        idx: usize,
        iterations: i32,
        weight_fn: impl Fn(usize) -> f32,
        val_fn: impl Fn(usize) -> i32,
    ) -> i32 {
        self.blur_column_i32(domain, iterations, weight_fn, val_fn)
            .get(idx)
            .as_i32()
    }

    /// [`Self::blur_attribute_i32`] for every element of `domain`.
    pub fn blur_column_i32(
        &self,
        domain: AttrDomainIr,
        iterations: i32,
        weight_fn: impl Fn(usize) -> f32,
        val_fn: impl Fn(usize) -> i32,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(domain);
        let mut src: Vec<i32> = (0..n).map(val_fn).collect();
        if n <= 1 || iterations <= 0 {
            return AttrColumn::Int(src);
        }
        let Some(neighbors) = self.blur_neighbors(domain, n) else {
            return AttrColumn::Int(src);
        };
        let weights: Vec<f32> = (0..n).map(weight_fn).collect();
        let mut dst = vec![0_i32; n];
        for _ in 0..iterations {
            for i in 0..n {
                let w = f64::from(weights[i]);
                let nbs = &neighbors[i];
                let denom = 1.0 + w * (nbs.len() as f64);
                if denom == 0.0 {
                    dst[i] = 0;
                } else {
                    let sum: f64 = nbs.iter().map(|&nb| f64::from(src[nb])).sum();
                    dst[i] = ((f64::from(src[i]) + w * sum) / denom).round() as i32;
                }
            }
            std::mem::swap(&mut src, &mut dst);
        }
        AttrColumn::Int(src)
    }

    /// Evaluates `GeometryNodeBlurAttribute` for a `Vec3` / color field on `domain` at `idx`.
    pub fn blur_attribute_vec3(
        &self,
        domain: AttrDomainIr,
        idx: usize,
        iterations: i32,
        weight_fn: impl Fn(usize) -> f32,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> Vec3 {
        self.blur_column_vec3(domain, iterations, weight_fn, val_fn)
            .get(idx)
            .as_vec3()
    }

    /// [`Self::blur_attribute_vec3`] for every element of `domain`.
    pub fn blur_column_vec3(
        &self,
        domain: AttrDomainIr,
        iterations: i32,
        weight_fn: impl Fn(usize) -> f32,
        val_fn: impl Fn(usize) -> Vec3,
    ) -> AttrColumn {
        let n = self.attribute_domain_len(domain);
        let mut src: Vec<Vec3> = (0..n).map(val_fn).collect();
        if n <= 1 || iterations <= 0 {
            return AttrColumn::Vec3(src);
        }
        let Some(neighbors) = self.blur_neighbors(domain, n) else {
            return AttrColumn::Vec3(src);
        };
        let weights: Vec<f32> = (0..n).map(weight_fn).collect();
        let mut dst = vec![Vec3::ZERO; n];
        for _ in 0..iterations {
            for i in 0..n {
                let w = weights[i];
                let nbs = &neighbors[i];
                let denom = 1.0 + w * (nbs.len() as f32);
                if denom == 0.0 {
                    dst[i] = Vec3::ZERO;
                } else {
                    let sum: Vec3 = nbs.iter().map(|&nb| src[nb]).sum();
                    dst[i] = (src[i] + sum * w) / denom;
                }
            }
            std::mem::swap(&mut src, &mut dst);
        }
        AttrColumn::Vec3(src)
    }

    fn blur_neighbors(&self, domain: AttrDomainIr, n: usize) -> Option<Vec<Vec<usize>>> {
        if self.points.is_empty()
            && let Some(curve) = &self.curves
        {
            if domain != AttrDomainIr::Point {
                return None;
            }
            let mut neighbors = vec![Vec::new(); n];
            let mut start = 0usize;
            for sp in &curve.splines {
                let count = sp.control_point_count;
                if count > 1 {
                    for local in 0..count {
                        let g = start + local;
                        if local > 0 {
                            neighbors[g].push(g - 1);
                        } else if sp.cyclic {
                            neighbors[g].push(start + count - 1);
                        }
                        if local + 1 < count {
                            neighbors[g].push(g + 1);
                        } else if sp.cyclic {
                            neighbors[g].push(start);
                        }
                    }
                }
                start += count;
            }
            return Some(neighbors);
        }

        if self.points.is_point_cloud {
            return None;
        }
        let pt = &self.points;
        match domain {
            AttrDomainIr::Point => {
                let mut neighbors = vec![Vec::new(); n];
                for &[a, b] in &pt.edges {
                    let (ua, ub) = (a as usize, b as usize);
                    if ua < n && ub < n && ua != ub {
                        neighbors[ua].push(ub);
                        neighbors[ub].push(ua);
                    }
                }
                Some(neighbors)
            }
            AttrDomainIr::Edge => {
                let mut vert_edges = vec![Vec::new(); pt.positions.len()];
                for (ei, &[a, b]) in pt.edges.iter().enumerate() {
                    if let Some(list) = vert_edges.get_mut(a as usize) {
                        list.push(ei);
                    }
                    if let Some(list) = vert_edges.get_mut(b as usize) {
                        list.push(ei);
                    }
                }
                let mut neighbors = vec![Vec::new(); n];
                for (ei, &[a, b]) in pt.edges.iter().enumerate() {
                    for v in [a as usize, b as usize] {
                        if let Some(list) = vert_edges.get(v) {
                            for &other in list {
                                if other != ei {
                                    neighbors[ei].push(other);
                                }
                            }
                        }
                    }
                }
                Some(neighbors)
            }
            AttrDomainIr::Face => {
                let edge_map = build_edge_lookup(pt);
                let mut edge_faces = vec![Vec::new(); pt.edges.len()];
                for f in 0..n {
                    for ei in face_edge_indices(pt, &edge_map, f) {
                        edge_faces[ei].push(f);
                    }
                }
                let mut neighbors = vec![Vec::new(); n];
                for (f, nbrs) in neighbors.iter_mut().enumerate() {
                    for ei in face_edge_indices(pt, &edge_map, f) {
                        for &other in &edge_faces[ei] {
                            if other != f {
                                nbrs.push(other);
                            }
                        }
                    }
                }
                Some(neighbors)
            }
            _ => None,
        }
    }

    /// Renames one or prefix-matched attributes (`GeometryNodeRenameAttribute`).
    #[must_use]
    pub fn rename_attribute(
        self,
        mode: RenameAttrMode,
        old_name: &str,
        new_name: &str,
        overwrite: bool,
    ) -> Self {
        if old_name.is_empty() || old_name == new_name {
            return self;
        }
        let mut out = self.map_inline_geometry(|mut g| {
            g.rename_real_components(mode, old_name, new_name, overwrite);
            g
        });
        rename_instance_attributes(&mut out.instances, mode, old_name, new_name, overwrite);
        out
    }

    fn rename_real_components(
        &mut self,
        mode: RenameAttrMode,
        old_name: &str,
        new_name: &str,
        overwrite: bool,
    ) {
        for table in self.point_tables_mut() {
            rename_point_table_attrs(table, mode, old_name, new_name, overwrite);
        }
        if let Some(curve) = &mut self.curves {
            for sp in &mut Arc::make_mut(curve).splines {
                rename_map_attrs(
                    &mut sp.attributes,
                    mode,
                    old_name,
                    new_name,
                    overwrite,
                    false,
                );
            }
        }
    }

    /// Collects sorted attribute names present on this geometry (`GeometryNodeGetAttributeNames`).
    pub fn attribute_names(&self, filter: &AttributeFilterSpec) -> Vec<String> {
        let mut names = BTreeSet::new();
        for table in self.point_tables() {
            let mut has_pos = false;
            if !table.is_empty() {
                has_pos = true;
            }
            if has_pos && matches_filter(AttrDomainIr::Point, "FLOAT_VECTOR", filter) {
                names.insert("position".to_owned());
            }
            if table.face_materials.iter().any(|&m| m != 0)
                && matches_filter(AttrDomainIr::Face, "INT", filter)
            {
                names.insert("material_index".to_owned());
            }
            if table.is_point_cloud
                && !table.radii.is_empty()
                && matches_filter(AttrDomainIr::Point, "FLOAT", filter)
            {
                names.insert("radius".to_owned());
            }
            for ((dom, name), col) in &table.attributes {
                if !is_public_attr_name(name) {
                    continue;
                }
                if matches_filter(*dom, col_blender_type(col), filter) {
                    names.insert(name.clone());
                }
            }
        }
        if let Some(curve) = &self.curves
            && !curve.splines.is_empty()
        {
            if matches_filter(AttrDomainIr::Point, "FLOAT_VECTOR", filter) {
                names.insert("position".to_owned());
            }
            if matches_filter(AttrDomainIr::Point, "FLOAT", filter) {
                names.insert("radius".to_owned());
            }
            for sp in &curve.splines {
                if sp.cyclic && matches_filter(AttrDomainIr::Curve, "BOOLEAN", filter) {
                    names.insert("cyclic".to_owned());
                }
                for ((dom, name), col) in &sp.attributes {
                    if !is_public_attr_name(name) {
                        continue;
                    }
                    if matches_filter(*dom, col_blender_type(col), filter) {
                        names.insert(name.clone());
                    }
                }
            }
        }
        for inst in &self.instances {
            if matches_filter(AttrDomainIr::Instance, "FLOAT_VECTOR", filter) {
                names.insert("position".to_owned());
            }
            for (name, &val) in &inst.attributes {
                if !is_public_attr_name(name) {
                    continue;
                }
                if matches_filter(AttrDomainIr::Instance, val_blender_type(val), filter) {
                    names.insert(name.clone());
                }
            }
        }
        names.into_iter().collect()
    }

    /// Transfers matching attributes from `source` to `self` (`GeometryNodeTransferAttributes`).
    #[must_use]
    pub fn transfer_attributes(
        mut self,
        source: &Self,
        mode: TransferPatternMode,
        patterns: &[String],
        exclude_names: bool,
        domain_ids: &[TransferDomainIds<'_>; 6],
    ) -> Self {
        if patterns.is_empty() && !exclude_names {
            return self;
        }
        let ids_for = |dom: AttrDomainIr| -> TransferDomainIds<'_> {
            let idx = match dom {
                AttrDomainIr::Point => 0,
                AttrDomainIr::Edge => 1,
                AttrDomainIr::Face => 2,
                AttrDomainIr::Corner => 3,
                AttrDomainIr::Curve => 4,
                AttrDomainIr::Instance => 5,
            };
            domain_ids[idx]
        };

        // Mesh component
        if !self.points.is_point_cloud
            && !self.points.is_empty()
            && !source.points.is_point_cloud
            && !source.points.is_empty()
        {
            transfer_point_table(
                &mut self.points,
                &source.points,
                mode,
                patterns,
                exclude_names,
                &ids_for,
            );
        }

        // Point-cloud component
        let dst_cloud = if self.points.is_point_cloud {
            Some(&mut self.points)
        } else {
            self.point_cloud.as_deref_mut()
        };
        let src_cloud = source.cloud_points();
        if let (Some(dc), Some(sc)) = (dst_cloud, src_cloud)
            && !dc.is_empty()
            && !sc.is_empty()
        {
            transfer_point_table(dc, sc, mode, patterns, exclude_names, &ids_for);
        }

        // Curve component
        if let (Some(dst_curve), Some(src_curve)) = (&mut self.curves, &source.curves) {
            transfer_curves(
                Arc::make_mut(dst_curve),
                src_curve,
                mode,
                patterns,
                exclude_names,
                &ids_for,
            );
        }

        // Instance component
        if !self.instances.is_empty() && !source.instances.is_empty() {
            transfer_instances(
                &mut self.instances,
                &source.instances,
                mode,
                patterns,
                exclude_names,
                ids_for(AttrDomainIr::Instance),
            );
        }

        self
    }

    /// Sets the `id` integer attribute on selected elements across top-level components
    /// (`GeometryNodeSetID`).
    #[must_use]
    pub fn set_id<FSel, FId>(mut self, select: FSel, id_fn: FId) -> Self
    where
        FSel: Fn(&FieldCtx<'_>, AttrDomainIr, usize) -> bool,
        FId: Fn(&FieldCtx<'_>, AttrDomainIr, usize) -> i32,
    {
        let fields = self.fields();
        if !self.instances.is_empty() {
            let new_ids: Vec<i32> = (0..self.instances.len())
                .map(|i| {
                    if select(&fields, AttrDomainIr::Instance, i) {
                        id_fn(&fields, AttrDomainIr::Instance, i)
                    } else {
                        self.instances[i]
                            .attributes
                            .get("id")
                            .map_or(0, |v| v.as_i32())
                    }
                })
                .collect();
            for (inst, id_val) in self.instances.iter_mut().zip(new_ids) {
                inst.attributes
                    .insert("id".to_owned(), AttrValue::Int(id_val));
            }
        }
        if !self.points.is_empty() {
            let snap = Self {
                points: self.points.clone(),
                ..Self::default()
            };
            let ids = eval_point_id_col(&snap, &select, &id_fn);
            self.points.attributes.retain(|(_, k), _| k != "id");
            self.points
                .attributes
                .insert((AttrDomainIr::Point, "id".to_owned()), AttrColumn::Int(ids));
        }
        if let Some(cloud) = &mut self.point_cloud
            && !cloud.is_empty()
        {
            let snap = Self {
                points: (**cloud).clone(),
                ..Self::default()
            };
            let ids = eval_point_id_col(&snap, &select, &id_fn);
            cloud.attributes.retain(|(_, k), _| k != "id");
            cloud
                .attributes
                .insert((AttrDomainIr::Point, "id".to_owned()), AttrColumn::Int(ids));
        }
        if let Some(curve) = &self.curves
            && !curve.splines.is_empty()
        {
            let snap = Self::from_curves(Arc::clone(curve));
            let n = curve.control_point_count();
            let snap_fields = snap.fields();
            let ids: Vec<i32> = (0..n)
                .map(|i| {
                    if select(&snap_fields, AttrDomainIr::Point, i) {
                        id_fn(&snap_fields, AttrDomainIr::Point, i)
                    } else {
                        snap.attr_on_domain(AttrDomainIr::Point, "id", i).as_i32()
                    }
                })
                .collect();
            self.store_spline_attribute(AttrDomainIr::Point, "id", &AttrColumn::Int(ids));
        }
        self
    }

    /// Replaces material slot `old_index` with `new_index` across inline meshes
    /// (`GeometryNodeReplaceMaterial`).
    #[must_use]
    pub fn replace_material(self, old_index: Option<u16>, new_index: u16) -> Self {
        let Some(old) = old_index else {
            return self;
        };
        self.map_inline_geometry(|mut g| {
            for m in &mut g.points.face_materials {
                if *m == old {
                    *m = new_index;
                }
            }
            g
        })
    }
}

fn eval_point_id_col<FSel, FId>(snap: &GeoData, select: &FSel, id_fn: &FId) -> Vec<i32>
where
    FSel: Fn(&FieldCtx<'_>, AttrDomainIr, usize) -> bool,
    FId: Fn(&FieldCtx<'_>, AttrDomainIr, usize) -> i32,
{
    let n = snap.points.len();
    let snap_fields = snap.fields();
    (0..n)
        .map(|i| {
            if select(&snap_fields, AttrDomainIr::Point, i) {
                id_fn(&snap_fields, AttrDomainIr::Point, i)
            } else {
                snap.points
                    .attributes
                    .column(AttrDomainIr::Point, "id")
                    .map_or(0, |c| c.get(i).as_i32())
            }
        })
        .collect()
}

fn is_public_attr_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.starts_with('\0')
        && !name.starts_with("_cap_")
}

fn col_blender_type(col: &AttrColumn) -> &'static str {
    match col {
        AttrColumn::Float(_) => "FLOAT",
        AttrColumn::Int(_) => "INT",
        AttrColumn::Bool(_) => "BOOLEAN",
        AttrColumn::Vec3(_) => "FLOAT_VECTOR",
        AttrColumn::Color(_) => "FLOAT_COLOR",
        AttrColumn::Quat(_) => "QUATERNION",
        AttrColumn::Mat4(_) => "FLOAT4X4",
    }
}

fn val_blender_type(val: AttrValue) -> &'static str {
    match val {
        AttrValue::Float(_) => "FLOAT",
        AttrValue::Int(_) => "INT",
        AttrValue::Bool(_) => "BOOLEAN",
        AttrValue::Vec3(_) => "FLOAT_VECTOR",
        AttrValue::Color(_) => "FLOAT_COLOR",
        AttrValue::Quat(_) => "QUATERNION",
        AttrValue::Mat4(_) => "FLOAT4X4",
    }
}

fn matches_filter(dom: AttrDomainIr, ty: &str, filter: &AttributeFilterSpec) -> bool {
    if filter.filter_domain
        && let Some(expected_dom) = filter.domain
        && expected_dom != dom
    {
        return false;
    }
    if filter.filter_data_type
        && let Some(expected_ty) = &filter.data_type
    {
        let normalized = match expected_ty.as_str() {
            "BYTE_COLOR" => "FLOAT_COLOR",
            "FLOAT2" => "FLOAT_VECTOR",
            other => other,
        };
        let actual = match ty {
            "BYTE_COLOR" => "FLOAT_COLOR",
            "FLOAT2" => "FLOAT_VECTOR",
            other => other,
        };
        if normalized != actual {
            return false;
        }
    }
    true
}

fn mesh_builtin_spec(name: &str) -> Option<(AttrDomainIr, &'static str, bool)> {
    match name {
        "position" => Some((AttrDomainIr::Point, "FLOAT_VECTOR", false)),
        "material_index" => Some((AttrDomainIr::Face, "INT", true)),
        "sharp_face" => Some((AttrDomainIr::Face, "BOOLEAN", true)),
        "sharp_edge" => Some((AttrDomainIr::Edge, "BOOLEAN", true)),
        ".edge_verts" => Some((AttrDomainIr::Edge, "INT2", false)),
        ".corner_vert" | ".corner_edge" => Some((AttrDomainIr::Corner, "INT", false)),
        _ => None,
    }
}

fn rename_point_table_attrs(
    pt: &mut PointTable,
    mode: RenameAttrMode,
    old_name: &str,
    new_name: &str,
    overwrite: bool,
) {
    rename_map_attrs(
        &mut pt.attributes,
        mode,
        old_name,
        new_name,
        overwrite,
        !pt.is_point_cloud,
    );
    // Sync mesh polygon smooth/material fields when sharp_face or material_index was renamed/removed.
    if !pt.is_point_cloud {
        if let Some(AttrColumn::Bool(sharp)) =
            pt.attributes.column(AttrDomainIr::Face, "sharp_face")
        {
            pt.face_smooth = sharp.iter().map(|&s| !s).collect();
        }
        if let Some(AttrColumn::Int(mats)) =
            pt.attributes.column(AttrDomainIr::Face, "material_index")
        {
            pt.face_materials = mats
                .iter()
                .map(|&m| m.clamp(0, i32::from(u16::MAX)) as u16)
                .collect();
        }
    }
}

fn rename_map_attrs(
    attrs: &mut BTreeMap<(AttrDomainIr, String), AttrColumn>,
    mode: RenameAttrMode,
    old_name: &str,
    new_name: &str,
    overwrite: bool,
    check_mesh_builtins: bool,
) {
    let mut plan: Vec<((AttrDomainIr, String), String)> = Vec::new();
    for ((dom, name), col) in attrs.iter() {
        if !is_public_attr_name(name) {
            continue;
        }
        let target = match mode {
            RenameAttrMode::Single if name == old_name => new_name.to_owned(),
            RenameAttrMode::Prefix if name.starts_with(old_name) => {
                format!("{new_name}{}", &name[old_name.len()..])
            }
            _ => continue,
        };
        if target.is_empty() || !is_public_attr_name(&target) {
            continue;
        }
        if check_mesh_builtins {
            if let Some((_, _, deletable)) = mesh_builtin_spec(name)
                && !deletable
            {
                continue;
            }
            if let Some((b_dom, b_ty, _)) = mesh_builtin_spec(&target)
                && (b_dom != *dom || b_ty != col_blender_type(col))
            {
                continue;
            }
        } else if name == "position" || target == "position" {
            continue;
        }
        let target_exists = attrs.keys().any(|(_, k)| k == &target);
        if target_exists && !overwrite {
            continue;
        }
        plan.push(((*dom, name.clone()), target));
    }

    if plan.is_empty() {
        return;
    }

    // Remove destination keys when overwrite is true, then re-insert renamed entries.
    let mut extracted = Vec::with_capacity(plan.len());
    for (old_key, target) in plan {
        if let Some(col) = attrs.remove(&old_key) {
            extracted.push((old_key.0, target, col));
        }
    }
    for (dom, target, col) in extracted {
        if overwrite {
            attrs.retain(|(_, k), _| k != &target);
        }
        attrs.insert((dom, target), col);
    }
}

fn rename_instance_attributes(
    instances: &mut [super::PlacedInstance],
    mode: RenameAttrMode,
    old_name: &str,
    new_name: &str,
    overwrite: bool,
) {
    if instances.is_empty() {
        return;
    }
    for inst in instances {
        let mut plan: Vec<(String, String)> = Vec::new();
        for name in inst.attributes.keys() {
            if !is_public_attr_name(name) || name == "position" || name == "instance_transform" {
                continue;
            }
            let target = match mode {
                RenameAttrMode::Single if name == old_name => new_name.to_owned(),
                RenameAttrMode::Prefix if name.starts_with(old_name) => {
                    format!("{new_name}{}", &name[old_name.len()..])
                }
                _ => continue,
            };
            if target.is_empty()
                || !is_public_attr_name(&target)
                || target == "position"
                || target == "instance_transform"
            {
                continue;
            }
            if inst.attributes.contains_key(&target) && !overwrite {
                continue;
            }
            plan.push((name.clone(), target));
        }
        let mut extracted = Vec::with_capacity(plan.len());
        for (old_key, target) in plan {
            if let Some(val) = inst.attributes.remove(&old_key) {
                extracted.push((target, val));
            }
        }
        for (target, val) in extracted {
            inst.attributes.insert(target, val);
        }
    }
}

pub(crate) fn pattern_matches(mode: TransferPatternMode, pattern: &str, name: &str) -> bool {
    match mode {
        TransferPatternMode::Exact => pattern == name,
        TransferPatternMode::Wildcard => wildcard_match(pattern, name),
    }
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn should_transfer_name(
    mode: TransferPatternMode,
    patterns: &[String],
    exclude_names: bool,
    name: &str,
) -> bool {
    if !is_public_attr_name(name) || matches!(name, ".corner_vert" | ".corner_edge" | ".edge_verts")
    {
        return false;
    }
    let matched = patterns.iter().any(|p| pattern_matches(mode, p, name));
    if exclude_names { !matched } else { matched }
}

fn build_id_mapping(
    dst_len: usize,
    src_len: usize,
    ids: TransferDomainIds<'_>,
) -> Vec<Option<usize>> {
    if matches!((ids.target_ids, ids.source_ids), (None, None)) {
        (0..dst_len).map(|i| (i < src_len).then_some(i)).collect()
    } else {
        let mut src_by_id = BTreeMap::new();
        for s in 0..src_len {
            let id = ids
                .source_ids
                .and_then(|slice| slice.get(s).copied())
                .unwrap_or(s as i32);
            src_by_id.entry(id).or_insert(s);
        }
        (0..dst_len)
            .map(|d| {
                let id = ids
                    .target_ids
                    .and_then(|slice| slice.get(d).copied())
                    .unwrap_or(d as i32);
                src_by_id.get(&id).copied()
            })
            .collect()
    }
}

fn transfer_column_rows(
    src_col: &AttrColumn,
    mapping: &[Option<usize>],
    existing_adapted: Option<&[AttrValue]>,
) -> AttrColumn {
    let default_val = |i: usize| {
        existing_adapted
            .and_then(|vals| vals.get(i).copied())
            .unwrap_or_else(|| src_col.zeros_like(1).get(0))
    };
    match src_col {
        AttrColumn::Float(v) => AttrColumn::Float(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| default_val(i).as_f32())
                })
                .collect(),
        ),
        AttrColumn::Int(v) => AttrColumn::Int(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| default_val(i).as_i32())
                })
                .collect(),
        ),
        AttrColumn::Bool(v) => AttrColumn::Bool(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| default_val(i).as_bool())
                })
                .collect(),
        ),
        AttrColumn::Vec3(v) => AttrColumn::Vec3(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| default_val(i).as_vec3())
                })
                .collect(),
        ),
        AttrColumn::Color(v) => AttrColumn::Color(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| match default_val(i) {
                            AttrValue::Color(c) => c,
                            other => {
                                let vec = other.as_vec3();
                                [vec.x, vec.y, vec.z, 1.0]
                            }
                        })
                })
                .collect(),
        ),
        AttrColumn::Quat(v) => AttrColumn::Quat(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| default_val(i).as_quat())
                })
                .collect(),
        ),
        AttrColumn::Mat4(v) => AttrColumn::Mat4(
            mapping
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    m.and_then(|s| v.get(s).copied())
                        .unwrap_or_else(|| default_val(i).as_mat4())
                })
                .collect(),
        ),
    }
}

fn transfer_point_table<'a>(
    dst: &mut PointTable,
    src: &PointTable,
    mode: TransferPatternMode,
    patterns: &[String],
    exclude_names: bool,
    ids_for: &impl Fn(AttrDomainIr) -> TransferDomainIds<'a>,
) {
    let mut items: Vec<(AttrDomainIr, String, AttrColumn)> = Vec::new();
    for ((dom, name), col) in &src.attributes {
        if dst.is_point_cloud && *dom != AttrDomainIr::Point {
            continue;
        }
        if should_transfer_name(mode, patterns, exclude_names, name) {
            items.push((*dom, name.clone(), col.clone()));
        }
    }
    if should_transfer_name(mode, patterns, exclude_names, "position") {
        items.push((
            AttrDomainIr::Point,
            "position".to_owned(),
            AttrColumn::Vec3(src.positions.clone()),
        ));
    }

    let mut mappings: BTreeMap<AttrDomainIr, Vec<Option<usize>>> = BTreeMap::new();
    for (dom, name, src_col) in items {
        let dst_len = dst.domain_len(dom);
        let src_len = src.domain_len(dom);
        if dst_len == 0 {
            continue;
        }
        let mapping = mappings
            .entry(dom)
            .or_insert_with(|| build_id_mapping(dst_len, src_len, ids_for(dom)));
        if name == "position" {
            for (d, m) in mapping.iter().enumerate() {
                if let Some(s) = m
                    && let Some(&pos) = src.positions.get(*s)
                {
                    dst.positions[d] = pos;
                }
            }
            continue;
        }
        let has_existing = dst.attributes.keys().any(|(_, k)| k == &name);
        let existing_adapted = has_existing.then(|| {
            (0..dst_len)
                .map(|i| dst.attr_on_domain_full(dom, &name, i))
                .collect::<Vec<_>>()
        });
        let new_col = transfer_column_rows(&src_col, mapping, existing_adapted.as_deref());
        dst.attributes.retain(|(_, k), _| k != &name);
        dst.attributes.insert((dom, name), new_col);
    }
}

fn transfer_curves<'a>(
    dst: &mut EvaluatedCurve,
    src: &EvaluatedCurve,
    mode: TransferPatternMode,
    patterns: &[String],
    exclude_names: bool,
    ids_for: &impl Fn(AttrDomainIr) -> TransferDomainIds<'a>,
) {
    let dst_geo = GeoData::from_curves(Arc::new(dst.clone()));
    let src_geo = GeoData::from_curves(Arc::new(src.clone()));
    let dst_points = dst_geo.attribute_domain_len(AttrDomainIr::Point);
    let src_points = src_geo.attribute_domain_len(AttrDomainIr::Point);
    let dst_curves = dst_geo.attribute_domain_len(AttrDomainIr::Curve);
    let src_curves = src_geo.attribute_domain_len(AttrDomainIr::Curve);

    let mut seen: BTreeMap<String, AttrDomainIr> = BTreeMap::new();
    for sp in &src.splines {
        for (dom, name) in sp.attributes.keys() {
            if should_transfer_name(mode, patterns, exclude_names, name) {
                seen.entry(name.clone()).or_insert(*dom);
            }
        }
    }
    if seen.is_empty() {
        return;
    }
    let pt_map = build_id_mapping(dst_points, src_points, ids_for(AttrDomainIr::Point));
    let crv_map = build_id_mapping(dst_curves, src_curves, ids_for(AttrDomainIr::Curve));
    let mut out_geo = dst_geo;
    for (name, dom) in seen {
        let (dst_len, src_len, mapping) = match dom {
            AttrDomainIr::Curve => (dst_curves, src_curves, &crv_map),
            _ => (dst_points, src_points, &pt_map),
        };
        if dst_len == 0 || src_len == 0 {
            continue;
        }
        let template = src
            .splines
            .iter()
            .find_map(|sp| sp.attributes.column(dom, name.as_str()))
            .cloned();
        let Some(template_col) = template else {
            continue;
        };
        let mut src_values = Vec::with_capacity(src_len);
        for i in 0..src_len {
            src_values.push(src_geo.attr_on_domain(dom, &name, i));
        }
        let full_src = column_from_values(&template_col, &src_values);
        let existing_adapted: Vec<AttrValue> = (0..dst_len)
            .map(|i| out_geo.attr_on_domain(dom, &name, i))
            .collect();
        let new_col = transfer_column_rows(&full_src, mapping, Some(&existing_adapted));
        out_geo.store_spline_attribute(dom, &name, &new_col);
    }
    if let Some(updated) = out_geo.curves {
        *dst = (*updated).clone();
    }
}

fn column_from_values(template: &AttrColumn, vals: &[AttrValue]) -> AttrColumn {
    match template {
        AttrColumn::Float(_) => AttrColumn::Float(vals.iter().map(|v| v.as_f32()).collect()),
        AttrColumn::Int(_) => AttrColumn::Int(vals.iter().map(|v| v.as_i32()).collect()),
        AttrColumn::Bool(_) => AttrColumn::Bool(vals.iter().map(|v| v.as_bool()).collect()),
        AttrColumn::Vec3(_) => AttrColumn::Vec3(vals.iter().map(|v| v.as_vec3()).collect()),
        AttrColumn::Color(_) => AttrColumn::Color(
            vals.iter()
                .map(|v| match *v {
                    AttrValue::Color(c) => c,
                    other => {
                        let vec = other.as_vec3();
                        [vec.x, vec.y, vec.z, 1.0]
                    }
                })
                .collect(),
        ),
        AttrColumn::Quat(_) => AttrColumn::Quat(vals.iter().map(|v| v.as_quat()).collect()),
        AttrColumn::Mat4(_) => AttrColumn::Mat4(vals.iter().map(|v| v.as_mat4()).collect()),
    }
}

fn transfer_instances(
    dst: &mut [super::PlacedInstance],
    src: &[super::PlacedInstance],
    mode: TransferPatternMode,
    patterns: &[String],
    exclude_names: bool,
    ids: TransferDomainIds<'_>,
) {
    let mapping = build_id_mapping(dst.len(), src.len(), ids);
    let mut names = BTreeSet::new();
    for inst in src {
        for name in inst.attributes.keys() {
            if should_transfer_name(mode, patterns, exclude_names, name) {
                names.insert(name.clone());
            }
        }
    }
    for name in names {
        let fallback = src
            .iter()
            .find_map(|inst| inst.attributes.get(&name).copied())
            .map_or(AttrValue::Float(0.0), zero_like_val);
        for (d, m) in mapping.iter().enumerate() {
            if let Some(s) = m {
                let val = src[*s].attributes.get(&name).copied().unwrap_or(fallback);
                dst[d].attributes.insert(name.clone(), val);
            } else {
                dst[d].attributes.entry(name.clone()).or_insert(fallback);
            }
        }
    }
}

fn zero_like_val(v: AttrValue) -> AttrValue {
    match v {
        AttrValue::Float(_) => AttrValue::Float(0.0),
        AttrValue::Int(_) => AttrValue::Int(0),
        AttrValue::Bool(_) => AttrValue::Bool(false),
        AttrValue::Vec3(_) => AttrValue::Vec3(Vec3::ZERO),
        AttrValue::Color(_) => AttrValue::Color([0.0; 4]),
        AttrValue::Quat(_) => AttrValue::Quat(Quat::IDENTITY),
        AttrValue::Mat4(_) => AttrValue::Mat4(Mat4::IDENTITY),
    }
}

impl GeoData {
    /// Deletes or filters elements across all geometry domains and deletion modes
    /// (`GeometryNodeDeleteGeometry` and `GeometryNodeSeparateGeometry`).
    #[must_use]
    pub fn filter_geometry<FMask>(
        mut self,
        domain: AttrDomainIr,
        mode: super::DeleteMode,
        delete_mask: FMask,
    ) -> Self
    where
        FMask: Fn(&FieldCtx<'_>, usize) -> bool,
    {
        let fields = self.fields();
        match domain {
            AttrDomainIr::Instance => {
                let keep: Vec<bool> = (0..self.instances.len())
                    .map(|i| !delete_mask(&fields, i))
                    .collect();
                self.instances = self
                    .instances
                    .into_iter()
                    .zip(keep)
                    .filter_map(|(inst, k)| k.then_some(inst))
                    .collect();
                self
            }
            AttrDomainIr::Curve => self.map_inline_geometry(|mut g| {
                if let Some(curve) = g.curves.take() {
                    let curve_snap = Self::from_curves(Arc::clone(&curve));
                    let curve_snap_fields = curve_snap.fields();
                    let kept: Vec<_> = curve
                        .splines
                        .iter()
                        .enumerate()
                        .filter(|&(i, _)| !delete_mask(&curve_snap_fields, i))
                        .map(|(_, s)| s.clone())
                        .collect();
                    if !kept.is_empty() {
                        g.curves = Some(Arc::new(super::EvaluatedCurve { splines: kept }));
                    }
                }
                g
            }),
            AttrDomainIr::Point => self.map_inline_geometry(|root| {
                // Curves ignore the mesh-only delete mode: Blender removes the points and
                // keeps each curve that still has any.
                let root = crate::curves::ops::delete_curve_points(root, &delete_mask);
                root.map_point_components(|mut g| {
                    let g_fields = g.fields();
                    if g.points.is_point_cloud {
                        if mode == super::DeleteMode::All {
                            let keep = (0..g.points.len())
                                .map(|i| !delete_mask(&g_fields, i))
                                .collect::<Vec<_>>();
                            filter_cloud_points(&mut g.points, &keep);
                        }
                    } else {
                        filter_mesh_by_point_mask(&mut g, mode, &delete_mask);
                    }
                    g
                })
            }),
            AttrDomainIr::Edge => self.map_inline_geometry(|mut g| {
                if !g.points.is_point_cloud {
                    filter_mesh_by_edge_mask(&mut g, mode, &delete_mask);
                }
                g
            }),
            AttrDomainIr::Face => self.map_inline_geometry(|mut g| {
                if !g.points.is_point_cloud {
                    filter_mesh_by_face_mask(&mut g, mode, &delete_mask);
                }
                g
            }),
            AttrDomainIr::Corner => self,
        }
    }

    /// Merges selected points that share the same integer `Merge ID` (`GeometryNodeMergePoints`).
    #[must_use]
    pub fn merge_points<FSel, FId>(self, selection: FSel, merge_id: FId) -> Self
    where
        FSel: Fn(&FieldCtx<'_>, usize) -> bool,
        FId: Fn(&FieldCtx<'_>, usize) -> i32,
    {
        self.map_inline_geometry(|root| {
            root.map_point_components(|mut g| {
                let n = g.points.len();
                if n == 0 {
                    return g;
                }
                let mut id_groups: BTreeMap<i32, usize> = BTreeMap::new();
                let mut clusters = Vec::with_capacity(n);
                let mut next_singleton = n;
                let g_fields = g.fields();
                for i in 0..n {
                    if selection(&g_fields, i) {
                        let gid = merge_id(&g_fields, i);
                        let c = *id_groups.entry(gid).or_insert(i);
                        clusters.push(c);
                    } else {
                        clusters.push(next_singleton);
                        next_singleton += 1;
                    }
                }
                merge_point_table_clusters(&mut g.points, &clusters);
                g
            })
        })
    }

    /// Merges selected points within `distance` (`GeometryNodeMergeByDistance`), supporting both
    /// `All` (mesh + point cloud) and `Connected` (mesh edges only) modes.
    #[must_use]
    pub fn merge_by_distance_with_mode<FSel>(
        self,
        mode: super::MergeDistanceMode,
        distance: f32,
        selection: FSel,
    ) -> Self
    where
        FSel: Fn(&FieldCtx<'_>, usize) -> bool,
    {
        let dist = distance.max(0.0);
        match mode {
            super::MergeDistanceMode::All => self.map_inline_geometry(|root| {
                root.map_point_components(|mut g| {
                    let n = g.points.len();
                    if n <= 1 {
                        return g;
                    }
                    let g_fields = g.fields();
                    let sel: Vec<bool> = (0..n).map(|i| selection(&g_fields, i)).collect();
                    let raw = cluster_indices_by_distance(&g.points.positions, &sel, dist);
                    let clusters: Vec<usize> = raw.into_iter().map(|v| v.max(0) as usize).collect();
                    merge_point_table_clusters(&mut g.points, &clusters);
                    g
                })
            }),
            super::MergeDistanceMode::Connected => self.map_inline_geometry(|mut g| {
                if g.points.is_point_cloud || g.points.len() <= 1 || g.points.edges.is_empty() {
                    return g;
                }
                let n = g.points.len();
                let g_fields = g.fields();
                let sel: Vec<bool> = (0..n).map(|i| selection(&g_fields, i)).collect();
                let clusters =
                    connected_distance_clusters(&g.points.positions, &g.points.edges, &sel, dist);
                merge_point_table_clusters(&mut g.points, &clusters);
                g
            }),
        }
    }
}

fn filter_cloud_points(pt: &mut PointTable, keep: &[bool]) {
    if !keep.contains(&false) {
        return;
    }
    pt.positions = pt
        .positions
        .iter()
        .zip(keep)
        .filter_map(|(&p, &k)| k.then_some(p))
        .collect();
    pt.normals = pt
        .normals
        .iter()
        .zip(keep)
        .filter_map(|(&n, &k)| k.then_some(n))
        .collect();
    if !pt.radii.is_empty() {
        pt.radii = pt
            .radii
            .iter()
            .zip(keep)
            .filter_map(|(&r, &k)| k.then_some(r))
            .collect();
    }
    let mut new_attrs = BTreeMap::new();
    for ((dom, name), col) in &pt.attributes {
        if *dom == AttrDomainIr::Point {
            new_attrs.insert((*dom, name.clone()), col.filter_keep(keep));
        }
    }
    pt.attributes = new_attrs;
}

fn filter_mesh_by_point_mask<FMask>(g: &mut GeoData, mode: super::DeleteMode, mask: &FMask)
where
    FMask: Fn(&FieldCtx<'_>, usize) -> bool,
{
    let g_fields = g.fields();
    let n = g.points.len();
    let mut keep_v: Vec<bool> = (0..n).map(|i| !mask(&g_fields, i)).collect();
    let mut keep_e: Vec<bool> = g
        .points
        .edges
        .iter()
        .map(|&[a, b]| keep_v[a as usize] && keep_v[b as usize])
        .collect();
    let keep_f: Vec<bool> = (0..g.points.face_count())
        .map(|f| {
            let s = g.points.face_offsets[f] as usize;
            let e = g.points.face_offsets[f + 1] as usize;
            g.points.face_corners[s..e]
                .iter()
                .all(|&v| keep_v[v as usize])
        })
        .collect();
    apply_delete_mode_overrides(mode, &mut keep_v, &mut keep_e);
    retain_mesh_elements(&mut g.points, &keep_v, &keep_e, &keep_f);
}

fn filter_mesh_by_edge_mask<FMask>(g: &mut GeoData, mode: super::DeleteMode, mask: &FMask)
where
    FMask: Fn(&FieldCtx<'_>, usize) -> bool,
{
    let g_fields = g.fields();
    let pt = &g.points;
    let mut keep_e: Vec<bool> = (0..pt.edges.len()).map(|i| !mask(&g_fields, i)).collect();
    let mut edge_map = BTreeMap::new();
    for (ei, &[a, b]) in pt.edges.iter().enumerate() {
        edge_map.insert((a.min(b), a.max(b)), keep_e[ei]);
    }
    let mut keep_v = vec![false; pt.len()];
    for (ei, &[a, b]) in pt.edges.iter().enumerate() {
        if keep_e[ei] {
            keep_v[a as usize] = true;
            keep_v[b as usize] = true;
        }
    }
    let keep_f: Vec<bool> = (0..pt.face_count())
        .map(|f| {
            let s = pt.face_offsets[f] as usize;
            let e = pt.face_offsets[f + 1] as usize;
            let c = &pt.face_corners[s..e];
            (0..c.len()).all(|k| {
                let va = c[k];
                let vb = c[(k + 1) % c.len()];
                edge_map
                    .get(&(va.min(vb), va.max(vb)))
                    .copied()
                    .unwrap_or(true)
            })
        })
        .collect();
    apply_delete_mode_overrides(mode, &mut keep_v, &mut keep_e);
    retain_mesh_elements(&mut g.points, &keep_v, &keep_e, &keep_f);
}

fn filter_mesh_by_face_mask<FMask>(g: &mut GeoData, mode: super::DeleteMode, mask: &FMask)
where
    FMask: Fn(&FieldCtx<'_>, usize) -> bool,
{
    let g_fields = g.fields();
    let pt = &g.points;
    let keep_f: Vec<bool> = (0..pt.face_count()).map(|f| !mask(&g_fields, f)).collect();
    let mut kept_poly_edges = std::collections::BTreeSet::new();
    let mut keep_v = vec![false; pt.len()];
    for (f, &kf) in keep_f.iter().enumerate() {
        if !kf {
            continue;
        }
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let c = &pt.face_corners[s..e];
        for k in 0..c.len() {
            let va = c[k];
            let vb = c[(k + 1) % c.len()];
            keep_v[va as usize] = true;
            kept_poly_edges.insert((va.min(vb), va.max(vb)));
        }
    }
    let mut keep_e: Vec<bool> = pt
        .edges
        .iter()
        .map(|&[a, b]| kept_poly_edges.contains(&(a.min(b), a.max(b))))
        .collect();
    apply_delete_mode_overrides(mode, &mut keep_v, &mut keep_e);
    retain_mesh_elements(&mut g.points, &keep_v, &keep_e, &keep_f);
}

fn apply_delete_mode_overrides(mode: super::DeleteMode, keep_v: &mut [bool], keep_e: &mut [bool]) {
    match mode {
        super::DeleteMode::All => {}
        super::DeleteMode::EdgeFace => keep_v.fill(true),
        super::DeleteMode::OnlyFace => {
            keep_v.fill(true);
            keep_e.fill(true);
        }
    }
}

fn retain_mesh_elements(pt: &mut PointTable, keep_v: &[bool], keep_e: &[bool], keep_f: &[bool]) {
    let mut v_remap = vec![u32::MAX; pt.len()];
    let mut new_idx = 0u32;
    for (i, &k) in keep_v.iter().enumerate() {
        if k {
            v_remap[i] = new_idx;
            new_idx += 1;
        }
    }
    pt.positions = pt
        .positions
        .iter()
        .zip(keep_v)
        .filter_map(|(&p, &k)| k.then_some(p))
        .collect();
    pt.normals = pt
        .normals
        .iter()
        .zip(keep_v)
        .filter_map(|(&n, &k)| k.then_some(n))
        .collect();
    if !pt.radii.is_empty() {
        pt.radii = pt
            .radii
            .iter()
            .zip(keep_v)
            .filter_map(|(&r, &k)| k.then_some(r))
            .collect();
    }
    pt.edges = pt
        .edges
        .iter()
        .zip(keep_e)
        .filter(|(_, ke)| **ke)
        .map(|(&[a, b], _)| [v_remap[a as usize], v_remap[b as usize]])
        .collect();

    let old_fc = pt.face_count();
    let old_corners = std::mem::take(&mut pt.face_corners);
    let old_offsets = std::mem::take(&mut pt.face_offsets);
    let old_uvs = std::mem::take(&mut pt.corner_uvs);
    let mut keep_corner = vec![false; old_corners.len()];
    let mut new_offsets = Vec::with_capacity(old_fc + 1);
    let mut new_corners = Vec::new();
    let mut new_uvs = Vec::new();
    new_offsets.push(0);
    for (f, &kf) in keep_f.iter().enumerate().take(old_fc) {
        if !kf {
            continue;
        }
        let s = old_offsets[f] as usize;
        let e = old_offsets[f + 1] as usize;
        for c in s..e {
            keep_corner[c] = true;
            new_corners.push(v_remap[old_corners[c] as usize]);
            if let Some(&uv) = old_uvs.get(c) {
                new_uvs.push(uv);
            }
        }
        new_offsets.push(new_corners.len() as u32);
    }
    if new_offsets.len() > 1 {
        pt.face_offsets = new_offsets;
    }
    pt.face_corners = new_corners;
    pt.corner_uvs = new_uvs;
    pt.face_materials = pt
        .face_materials
        .iter()
        .zip(keep_f)
        .filter_map(|(&m, &kf)| kf.then_some(m))
        .collect();
    pt.face_smooth = pt
        .face_smooth
        .iter()
        .zip(keep_f)
        .filter_map(|(&sm, &kf)| kf.then_some(sm))
        .collect();

    let mut new_attrs = BTreeMap::new();
    for ((dom, name), col) in &pt.attributes {
        let mask = match dom {
            AttrDomainIr::Point => keep_v,
            AttrDomainIr::Edge => keep_e,
            AttrDomainIr::Face => keep_f,
            AttrDomainIr::Corner => &keep_corner,
            AttrDomainIr::Instance | AttrDomainIr::Curve => continue,
        };
        new_attrs.insert((*dom, name.clone()), col.filter_keep(mask));
    }
    pt.attributes = new_attrs;
    if pt.face_count() > 0 {
        crate::primitives::recompute_vertex_normals(pt);
    }
}

/// Clusters selected positions within `distance` matching Blender's greedy `kdtree_calc_duplicates_fast`
/// (`-1` unresolved converted to `i as i32` for singletons and unselected elements).
pub(crate) fn cluster_indices_by_distance(
    positions: &[Vec3],
    selected: &[bool],
    distance: f32,
) -> Vec<i32> {
    let n = positions.len();
    let mut target = vec![-1_i32; n];
    let dist = distance.max(0.0);
    if dist == 0.0 {
        let mut exact: BTreeMap<[u32; 3], i32> = BTreeMap::new();
        for i in 0..n {
            if !selected.get(i).copied().unwrap_or(true) {
                target[i] = i as i32;
                continue;
            }
            let p = positions[i];
            let norm = |f: f32| {
                if f == 0.0 {
                    0.0_f32.to_bits()
                } else {
                    f.to_bits()
                }
            };
            let key = [norm(p.x), norm(p.y), norm(p.z)];
            let root = *exact.entry(key).or_insert(i as i32);
            target[i] = root;
        }
        return target;
    }

    let inv_cell = 1.0 / dist;
    let d2 = dist * dist;
    let mut grid: std::collections::HashMap<[i64; 3], Vec<usize>> =
        std::collections::HashMap::with_capacity(n);
    for (i, &p) in positions.iter().enumerate() {
        if !selected.get(i).copied().unwrap_or(true) {
            target[i] = i as i32;
            continue;
        }
        let cell = [
            (p.x * inv_cell).floor() as i64,
            (p.y * inv_cell).floor() as i64,
            (p.z * inv_cell).floor() as i64,
        ];
        grid.entry(cell).or_default().push(i);
    }
    for i in 0..n {
        if target[i] != -1 {
            continue;
        }
        target[i] = i as i32;
        let pi = positions[i];
        let base = [
            (pi.x * inv_cell).floor() as i64,
            (pi.y * inv_cell).floor() as i64,
            (pi.z * inv_cell).floor() as i64,
        ];
        for dx in -1_i64..=1 {
            for dy in -1_i64..=1 {
                for dz in -1_i64..=1 {
                    let key = [base[0] + dx, base[1] + dy, base[2] + dz];
                    if let Some(bucket) = grid.get(&key) {
                        for &j in bucket {
                            if j > i && target[j] == -1 && pi.distance_squared(positions[j]) <= d2 {
                                target[j] = i as i32;
                            }
                        }
                    }
                }
            }
        }
    }
    target
}

fn find_root_disjoint(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn connected_distance_clusters(
    positions: &[Vec3],
    edges: &[[u32; 2]],
    selected: &[bool],
    distance: f32,
) -> Vec<usize> {
    let n = positions.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut center: Vec<Vec3> = positions.to_vec();
    let mut size: Vec<usize> = vec![1; n];
    for &[a, b] in edges {
        let (ia, ib) = (a as usize, b as usize);
        if !selected.get(ia).copied().unwrap_or(false)
            || !selected.get(ib).copied().unwrap_or(false)
        {
            continue;
        }
        let ra = find_root_disjoint(&mut parent, ia);
        let rb = find_root_disjoint(&mut parent, ib);
        if ra == rb {
            continue;
        }
        if center[ra].distance(center[rb]) <= distance {
            let (keep, drop) = if ra < rb { (ra, rb) } else { (rb, ra) };
            let total = size[keep] + size[drop];
            center[keep] = (center[keep] * size[keep] as f32 + center[drop] * size[drop] as f32)
                / total as f32;
            size[keep] = total;
            parent[drop] = keep;
        }
    }
    (0..n).map(|i| find_root_disjoint(&mut parent, i)).collect()
}

/// Merges points sharing each key in `cluster_id_per_vert` (`MergePoints` and `MergeByDistance`).
pub(crate) fn merge_point_table_clusters(pt: &mut PointTable, cluster_id_per_vert: &[usize]) {
    let n = pt.len();
    if n == 0 || cluster_id_per_vert.len() != n {
        return;
    }
    let mut cid_to_new: std::collections::HashMap<usize, usize> =
        std::collections::HashMap::with_capacity(n);
    let mut members: Vec<Vec<usize>> = Vec::with_capacity(n);
    let mut v_remap = vec![0usize; n];
    for (v, &cid) in cluster_id_per_vert.iter().enumerate() {
        let new_v = if let Some(&existing) = cid_to_new.get(&cid) {
            existing
        } else {
            let idx = members.len();
            cid_to_new.insert(cid, idx);
            members.push(Vec::new());
            idx
        };
        v_remap[v] = new_v;
        members[new_v].push(v);
    }
    if members.len() == n {
        return;
    }

    pt.positions = members
        .iter()
        .map(|grp| grp.iter().map(|&v| pt.positions[v]).sum::<Vec3>() / grp.len() as f32)
        .collect();
    pt.normals = members
        .iter()
        .map(|grp| {
            let s: Vec3 = grp.iter().filter_map(|&v| pt.normals.get(v).copied()).sum();
            if s.length_squared() > 1e-12 {
                s.normalize()
            } else {
                Vec3::Z
            }
        })
        .collect();
    if !pt.radii.is_empty() {
        pt.radii = members
            .iter()
            .map(|grp| {
                grp.iter()
                    .map(|&v| pt.radii.get(v).copied().unwrap_or(1.0))
                    .sum::<f32>()
                    / grp.len() as f32
            })
            .collect();
    }

    let old_attrs = std::mem::take(&mut pt.attributes);
    for ((dom, name), col) in &old_attrs {
        if *dom == AttrDomainIr::Point {
            pt.attributes
                .insert((*dom, name.clone()), average_attr_groups(col, &members));
        }
    }
    if pt.is_point_cloud {
        return;
    }

    let (new_edges, edge_groups) = remap_edges_grouped(&pt.edges, &v_remap);
    pt.edges = new_edges;
    for ((dom, name), col) in &old_attrs {
        if *dom == AttrDomainIr::Edge {
            pt.attributes
                .insert((*dom, name.clone()), average_attr_groups(col, &edge_groups));
        }
    }

    let (kept_faces, kept_corners) = remap_faces_dedup(pt, &v_remap);
    for ((dom, name), col) in &old_attrs {
        if *dom == AttrDomainIr::Face {
            pt.attributes
                .insert((*dom, name.clone()), col.gather(&kept_faces));
        } else if *dom == AttrDomainIr::Corner {
            pt.attributes
                .insert((*dom, name.clone()), col.gather(&kept_corners));
        }
    }
    if pt.face_count() > 0 {
        crate::primitives::recompute_vertex_normals(pt);
    }
}

fn remap_edges_grouped(edges: &[[u32; 2]], v_remap: &[usize]) -> (Vec<[u32; 2]>, Vec<Vec<usize>>) {
    let mut new_edges = Vec::new();
    let mut edge_groups: Vec<Vec<usize>> = Vec::new();
    let mut seen: std::collections::HashMap<(u32, u32), usize> =
        std::collections::HashMap::with_capacity(edges.len());
    for (ei, &[a, b]) in edges.iter().enumerate() {
        let na = v_remap[a as usize] as u32;
        let nb = v_remap[b as usize] as u32;
        if na == nb {
            continue;
        }
        let key = (na.min(nb), na.max(nb));
        if let Some(&slot) = seen.get(&key) {
            edge_groups[slot].push(ei);
        } else {
            let slot = new_edges.len();
            seen.insert(key, slot);
            new_edges.push([na, nb]);
            edge_groups.push(vec![ei]);
        }
    }
    (new_edges, edge_groups)
}

fn remap_faces_dedup(pt: &mut PointTable, v_remap: &[usize]) -> (Vec<usize>, Vec<usize>) {
    let old_fc = pt.face_count();
    let old_offsets = std::mem::take(&mut pt.face_offsets);
    let old_corners = std::mem::take(&mut pt.face_corners);
    let old_uvs = std::mem::take(&mut pt.corner_uvs);
    let old_mats = std::mem::take(&mut pt.face_materials);
    let old_smooth = std::mem::take(&mut pt.face_smooth);

    let mut kept_faces = Vec::new();
    let mut kept_corners = Vec::new();
    let mut new_offsets = Vec::with_capacity(old_fc + 1);
    new_offsets.push(0);
    let mut ring: Vec<(usize, u32)> = Vec::new();

    for f in 0..old_fc {
        ring.clear();
        let s = old_offsets[f] as usize;
        let e = old_offsets[f + 1] as usize;
        for c in s..e {
            let nv = v_remap[old_corners[c] as usize] as u32;
            if ring.last().is_none_or(|&(_, prev)| prev != nv) {
                ring.push((c, nv));
            }
        }
        if ring.len() > 1 && ring.first().map(|x| x.1) == ring.last().map(|x| x.1) {
            ring.pop();
        }
        if ring.len() < 3 {
            continue;
        }
        kept_faces.push(f);
        pt.face_materials
            .push(old_mats.get(f).copied().unwrap_or(0));
        pt.face_smooth
            .push(old_smooth.get(f).copied().unwrap_or(false));
        for &(old_c, nv) in &ring {
            kept_corners.push(old_c);
            pt.face_corners.push(nv);
            if let Some(&uv) = old_uvs.get(old_c) {
                pt.corner_uvs.push(uv);
            }
        }
        new_offsets.push(pt.face_corners.len() as u32);
    }
    if new_offsets.len() > 1 {
        pt.face_offsets = new_offsets;
    }
    (kept_faces, kept_corners)
}

fn average_attr_groups(col: &AttrColumn, groups: &[Vec<usize>]) -> AttrColumn {
    match col {
        AttrColumn::Float(v) => AttrColumn::Float(
            groups
                .iter()
                .map(|g| {
                    g.iter().filter_map(|&i| v.get(i).copied()).sum::<f32>() / g.len().max(1) as f32
                })
                .collect(),
        ),
        AttrColumn::Int(v) => AttrColumn::Int(
            groups
                .iter()
                .map(|g| {
                    (g.iter()
                        .filter_map(|&i| v.get(i).copied())
                        .map(|x| x as f32)
                        .sum::<f32>()
                        / g.len().max(1) as f32)
                        .round() as i32
                })
                .collect(),
        ),
        AttrColumn::Bool(v) => AttrColumn::Bool(
            groups
                .iter()
                .map(|g| {
                    let trues = g
                        .iter()
                        .filter(|&&i| v.get(i).copied().unwrap_or(false))
                        .count();
                    trues * 2 >= g.len()
                })
                .collect(),
        ),
        AttrColumn::Vec3(v) => AttrColumn::Vec3(
            groups
                .iter()
                .map(|g| {
                    g.iter().filter_map(|&i| v.get(i).copied()).sum::<Vec3>()
                        / g.len().max(1) as f32
                })
                .collect(),
        ),
        AttrColumn::Color(v) => AttrColumn::Color(
            groups
                .iter()
                .map(|g| {
                    let denom = g.len().max(1) as f32;
                    let mut sum = [0.0_f32; 4];
                    for &i in g {
                        if let Some(c) = v.get(i) {
                            for j in 0..4 {
                                sum[j] += c[j];
                            }
                        }
                    }
                    std::array::from_fn(|j| sum[j] / denom)
                })
                .collect(),
        ),
        // Rotations and transforms share the domain-interpolation rule.
        AttrColumn::Quat(_) => AttrColumn::Quat(
            groups
                .iter()
                .map(|g| {
                    col.adapted_value(AttrDomainIr::Point, g.iter().copied())
                        .as_quat()
                })
                .collect(),
        ),
        AttrColumn::Mat4(_) => AttrColumn::Mat4(
            groups
                .iter()
                .map(|g| {
                    col.adapted_value(AttrDomainIr::Point, g.iter().copied())
                        .as_mat4()
                })
                .collect(),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DistClusterKey {
    cache_key: u64,
    dom: u8,
    geo_ptr: usize,
    n: usize,
}

#[derive(Default)]
struct DistClusterCache {
    /// Clusters depend on positions, so they are valid for one geometry step only.
    epoch: (u64, u64),
    map: std::collections::HashMap<DistClusterKey, Vec<i32>>,
}

thread_local! {
    static DIST_CLUSTER_CACHE: std::cell::RefCell<DistClusterCache> =
        std::cell::RefCell::new(DistClusterCache::default());
}

const fn dom_tag(dom: AttrDomainIr) -> u8 {
    match dom {
        AttrDomainIr::Point => 0,
        AttrDomainIr::Edge => 1,
        AttrDomainIr::Face => 2,
        AttrDomainIr::Corner => 3,
        AttrDomainIr::Curve => 4,
        AttrDomainIr::Instance => 5,
    }
}

impl GeoData {
    /// Evaluates `GeometryNodeClusterByDistance` on `domain` at `idx` (cached per `cache_key`).
    #[allow(clippy::too_many_arguments)]
    pub fn cluster_by_distance(
        &self,
        domain: AttrDomainIr,
        idx: usize,
        cache_key: u64,
        distance: f32,
        sel_fn: impl Fn(usize) -> bool,
        group_fn: impl Fn(usize) -> i32,
        pos_fn: impl Fn(usize) -> Vec3,
    ) -> i32 {
        let n = self.attribute_domain_len(domain);
        if n == 0 || idx >= n {
            return idx as i32;
        }
        let epoch = super::cache_identity::cache_generation();
        let key = DistClusterKey {
            cache_key,
            dom: dom_tag(domain),
            geo_ptr: std::ptr::from_ref::<Self>(self).addr(),
            n,
        };
        let cached = DIST_CLUSTER_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.epoch != epoch {
                cache.epoch = epoch;
                cache.map.clear();
            }
            cache.map.get(&key).and_then(|v| v.get(idx).copied())
        });
        if let Some(val) = cached {
            return val;
        }

        let ids = compute_distance_clusters(n, distance, &sel_fn, &group_fn, &pos_fn);
        let out = ids.get(idx).copied().unwrap_or(idx as i32);
        DIST_CLUSTER_CACHE.with(|cell| {
            cell.borrow_mut().map.insert(key, ids);
        });
        out
    }
}

fn compute_distance_clusters(
    n: usize,
    distance: f32,
    sel_fn: &impl Fn(usize) -> bool,
    group_fn: &impl Fn(usize) -> i32,
    pos_fn: &impl Fn(usize) -> Vec3,
) -> Vec<i32> {
    let mut ids: Vec<i32> = (0..n as i32).collect();
    let mut by_group: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        if sel_fn(i) {
            by_group.entry(group_fn(i)).or_default().push(i);
        }
    }
    for (_, group) in by_group {
        if group.len() <= 1 {
            continue;
        }
        let pos: Vec<Vec3> = group.iter().map(|&i| pos_fn(i)).collect();
        let sel = vec![true; group.len()];
        let local = cluster_indices_by_distance(&pos, &sel, distance);
        for (k, &orig_i) in group.iter().enumerate() {
            let root_local = local[k].max(0) as usize;
            ids[orig_i] = group[root_local] as i32;
        }
    }
    ids
}
