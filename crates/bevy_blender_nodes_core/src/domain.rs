//! Multi-domain geometry stream ([`GeoData`]), attribute interpolation across `Point`, `Edge`,
//! `Face`, `Corner`, and `Instance` domains, instancing, separation, and spatial queries.

use crate::{
    EvaluatedCurve, euler_xyz_to_mat3, euler_xyz_to_quat, quat_to_euler_xyz,
    rotations::rotate_rotation,
};
use bevy_blender_nodes_ir::{AttrDomainIr, AttributeValuesIr, MeshIr};
use bevy_math::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Dynamic value read from or written to a named geometry attribute.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum AttrValue {
    /// Scalar `f32`.
    Float(f32),
    /// Signed 32-bit integer `i32`.
    Int(i32),
    /// Boolean flag `bool`.
    Bool(bool),
    /// Three-component `f32` vector.
    Vec3(Vec3),
    /// Four-component linear RGBA color.
    Color([f32; 4]),
}

impl AttrValue {
    /// Coerces this value to a scalar `f32`.
    pub fn as_f32(self) -> f32 {
        match self {
            Self::Float(v) => v,
            Self::Int(i) => i as f32,
            Self::Bool(b) => {
                if b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Vec3(v) => v.x,
            Self::Color(c) => c[0],
        }
    }

    /// Coerces this value to an `i32`.
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Float(v) => v as i32,
            Self::Int(i) => i,
            Self::Bool(b) => i32::from(b),
            Self::Vec3(v) => v.x as i32,
            Self::Color(c) => c[0] as i32,
        }
    }

    /// Coerces this value to a `bool`.
    pub fn as_bool(self) -> bool {
        match self {
            Self::Float(v) => v > 0.0,
            Self::Int(i) => i != 0,
            Self::Bool(b) => b,
            Self::Vec3(v) => v.length_squared() > 0.0,
            Self::Color(c) => c[0] != 0.0 || c[1] != 0.0 || c[2] != 0.0,
        }
    }

    /// Coerces this value to a `Vec3` (broadcasting scalars).
    pub fn as_vec3(self) -> Vec3 {
        match self {
            Self::Float(v) => Vec3::splat(v),
            Self::Int(i) => Vec3::splat(i as f32),
            Self::Bool(b) => Vec3::splat(if b { 1.0 } else { 0.0 }),
            Self::Vec3(v) => v,
            Self::Color(c) => Vec3::new(c[0], c[1], c[2]),
        }
    }
}

/// Homogeneous typed attribute column stored on a geometry domain.
#[derive(Debug, Clone, PartialEq)]
pub enum AttrColumn {
    /// Scalar `f32` column.
    Float(Vec<f32>),
    /// Integer `i32` column.
    Int(Vec<i32>),
    /// Boolean `bool` column.
    Bool(Vec<bool>),
    /// 3D vector `Vec3` column.
    Vec3(Vec<Vec3>),
    /// Linear RGBA `[f32; 4]` column.
    Color(Vec<[f32; 4]>),
}

pub(crate) fn gather_indices<T: Copy + Default>(values: &[T], indices: &[usize]) -> Vec<T> {
    indices
        .iter()
        .map(|&i| values.get(i).copied().unwrap_or_default())
        .collect()
}

impl AttrColumn {
    /// Number of elements in this column.
    pub fn len(&self) -> usize {
        match self {
            Self::Float(v) => v.len(),
            Self::Int(v) => v.len(),
            Self::Bool(v) => v.len(),
            Self::Vec3(v) => v.len(),
            Self::Color(v) => v.len(),
        }
    }

    /// Returns `true` when the column has zero elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads element `idx`, returning a zero default when out of bounds.
    pub fn get(&self, idx: usize) -> AttrValue {
        match self {
            Self::Float(v) => AttrValue::Float(v.get(idx).copied().unwrap_or(0.0)),
            Self::Int(v) => AttrValue::Int(v.get(idx).copied().unwrap_or(0)),
            Self::Bool(v) => AttrValue::Bool(v.get(idx).copied().unwrap_or(false)),
            Self::Vec3(v) => AttrValue::Vec3(v.get(idx).copied().unwrap_or(Vec3::ZERO)),
            Self::Color(v) => AttrValue::Color(v.get(idx).copied().unwrap_or([0.0; 4])),
        }
    }

    pub(crate) fn gather(&self, indices: &[usize]) -> Self {
        match self {
            Self::Float(v) => Self::Float(gather_indices(v, indices)),
            Self::Int(v) => Self::Int(gather_indices(v, indices)),
            Self::Bool(v) => Self::Bool(gather_indices(v, indices)),
            Self::Vec3(v) => Self::Vec3(gather_indices(v, indices)),
            Self::Color(v) => Self::Color(gather_indices(v, indices)),
        }
    }

    /// Allocates a zero-initialized column of length `n` matching this column's storage type.
    #[must_use]
    pub fn zeros_like(&self, n: usize) -> Self {
        match self {
            Self::Float(_) => Self::Float(vec![0.0; n]),
            Self::Int(_) => Self::Int(vec![0; n]),
            Self::Bool(_) => Self::Bool(vec![false; n]),
            Self::Vec3(_) => Self::Vec3(vec![Vec3::ZERO; n]),
            Self::Color(_) => Self::Color(vec![[0.0; 4]; n]),
        }
    }

    /// Retains only elements where `keep[i]` is `true`.
    #[must_use]
    pub fn filter_keep(&self, keep: &[bool]) -> Self {
        match self {
            Self::Float(v) => Self::Float(filter_slice(v, keep)),
            Self::Int(v) => Self::Int(filter_slice(v, keep)),
            Self::Bool(v) => Self::Bool(filter_slice(v, keep)),
            Self::Vec3(v) => Self::Vec3(filter_slice(v, keep)),
            Self::Color(v) => Self::Color(filter_slice(v, keep)),
        }
    }

    /// Appends `other_len` coerced elements from `other` onto `self`.
    pub fn extend_from(&mut self, other: &Self, other_len: usize) {
        match self {
            Self::Float(dst) => {
                for i in 0..other_len {
                    dst.push(other.get(i).as_f32());
                }
            }
            Self::Int(dst) => {
                for i in 0..other_len {
                    dst.push(other.get(i).as_i32());
                }
            }
            Self::Bool(dst) => {
                for i in 0..other_len {
                    dst.push(other.get(i).as_bool());
                }
            }
            Self::Vec3(dst) => {
                for i in 0..other_len {
                    dst.push(other.get(i).as_vec3());
                }
            }
            Self::Color(dst) => {
                for i in 0..other_len {
                    let v = other.get(i).as_vec3();
                    dst.push([v.x, v.y, v.z, 1.0]);
                }
            }
        }
    }
}

fn filter_slice<T: Copy>(src: &[T], keep: &[bool]) -> Vec<T> {
    src.iter()
        .zip(keep)
        .filter_map(|(&x, &k)| k.then_some(x))
        .collect()
}

/// Summary statistics returned by `GeometryNodeAttributeStatistic`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AttributeStats {
    /// Arithmetic mean.
    pub mean: f32,
    /// Middle value after sorting.
    pub median: f32,
    /// Total sum.
    pub sum: f32,
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// `max - min`.
    pub range: f32,
    /// Sample standard deviation.
    pub standard_deviation: f32,
    /// Sample variance.
    pub variance: f32,
}

/// Polygonal mesh and point-cloud storage supporting multi-domain named attributes.
#[derive(Debug, Clone, Default)]
pub struct PointTable {
    /// Authoring Z-up point positions in meters.
    pub positions: Vec<Vec3>,
    /// Authoring Z-up point normals.
    pub normals: Vec<Vec3>,
    /// Optional point radii (`GeometryNodePoints` / `MeshToPoints`).
    pub radii: Vec<f32>,
    /// Named attributes keyed by `(domain, name)`.
    pub attributes: BTreeMap<(AttrDomainIr, String), AttrColumn>,
    /// Explicit mesh edges `[v0, v1]`.
    pub edges: Vec<[u32; 2]>,
    /// Polygon corner offset table (`face_count + 1` elements when faces exist).
    pub face_offsets: Vec<u32>,
    /// Vertex index for each polygon corner.
    pub face_corners: Vec<u32>,
    /// Primary UV0 for each polygon corner.
    pub corner_uvs: Vec<[f32; 2]>,
    /// Material index for each polygon face.
    pub face_materials: Vec<u16>,
    /// Smooth-shading flag for each polygon face.
    pub face_smooth: Vec<bool>,
}

impl PointTable {
    /// Number of points/vertices (`POINT` domain size).
    pub fn len(&self) -> usize {
        self.positions.len()
    }

    /// Returns `true` when there are zero points.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// Number of polygon faces (`FACE` domain size).
    pub fn face_count(&self) -> usize {
        self.face_offsets.len().saturating_sub(1)
    }

    /// Element count on `domain`.
    pub fn domain_len(&self, domain: AttrDomainIr) -> usize {
        match domain {
            AttrDomainIr::Point => self.positions.len(),
            AttrDomainIr::Edge => self.edges.len(),
            AttrDomainIr::Face => self.face_count(),
            AttrDomainIr::Corner => self.face_corners.len(),
            AttrDomainIr::Instance => 0,
        }
    }

    /// Reads attribute `name` on `AttrDomainIr::Point` (automatically interpolating from `Face`
    /// or `Corner` if stored on another domain).
    pub fn attr(&self, name: &str, idx: usize) -> AttrValue {
        self.attr_on_domain(AttrDomainIr::Point, name, idx)
    }

    /// Reads attribute `name` evaluated on `target_domain` at `idx`, performing Blender-compatible
    /// domain interpolation when the attribute lives on a different topological domain.
    pub fn attr_on_domain(&self, target_domain: AttrDomainIr, name: &str, idx: usize) -> AttrValue {
        let key = (target_domain, name.to_string());
        if let Some(col) = self.attributes.get(&key) {
            return col.get(idx);
        }
        // Automatic cross-domain interpolation:
        if target_domain == AttrDomainIr::Face
            && let Some(pt_col) = self
                .attributes
                .get(&(AttrDomainIr::Point, name.to_string()))
            && idx < self.face_count()
        {
            let s = self.face_offsets[idx] as usize;
            let e = self.face_offsets[idx + 1] as usize;
            let corners = &self.face_corners[s..e];
            if !corners.is_empty() {
                let mut sum = Vec3::ZERO;
                for &vi in corners {
                    sum += pt_col.get(vi as usize).as_vec3();
                }
                return AttrValue::Vec3(sum / (corners.len() as f32));
            }
        }
        if target_domain == AttrDomainIr::Point
            && let Some(face_col) = self.attributes.get(&(AttrDomainIr::Face, name.to_string()))
        {
            let mut sum = Vec3::ZERO;
            let mut hits = 0u32;
            for f in 0..self.face_count() {
                let s = self.face_offsets[f] as usize;
                let e = self.face_offsets[f + 1] as usize;
                if self.face_corners[s..e].contains(&(idx as u32)) {
                    sum += face_col.get(f).as_vec3();
                    hits += 1;
                }
            }
            if hits > 0 {
                return AttrValue::Vec3(sum / (hits as f32));
            }
        }
        if target_domain == AttrDomainIr::Corner
            && let Some(pt_col) = self
                .attributes
                .get(&(AttrDomainIr::Point, name.to_string()))
            && let Some(&vi) = self.face_corners.get(idx)
        {
            return pt_col.get(vi as usize);
        }
        AttrValue::Float(0.0)
    }

    /// Reads scalar `f32` attribute `name` at point `idx`.
    pub fn attr_f32(&self, name: &str, idx: usize) -> f32 {
        self.attr(name, idx).as_f32()
    }

    /// Reads integer `i32` attribute `name` at point `idx`.
    pub fn attr_i32(&self, name: &str, idx: usize) -> i32 {
        self.attr(name, idx).as_i32()
    }

    /// Reads boolean attribute `name` at point `idx`.
    pub fn attr_bool(&self, name: &str, idx: usize) -> bool {
        self.attr(name, idx).as_bool()
    }

    /// Reads 3D vector attribute `name` at point `idx`.
    pub fn attr_vec3(&self, name: &str, idx: usize) -> Vec3 {
        self.attr(name, idx).as_vec3()
    }

    /// Centroid position of element `idx` on `domain` (point position or face average).
    pub fn domain_position(&self, domain: AttrDomainIr, idx: usize) -> Vec3 {
        match domain {
            AttrDomainIr::Face if idx < self.face_count() => {
                let s = self.face_offsets[idx] as usize;
                let e = self.face_offsets[idx + 1] as usize;
                let corners = &self.face_corners[s..e];
                if corners.is_empty() {
                    Vec3::ZERO
                } else {
                    let sum: Vec3 = corners
                        .iter()
                        .map(|&vi| {
                            self.positions
                                .get(vi as usize)
                                .copied()
                                .unwrap_or(Vec3::ZERO)
                        })
                        .sum();
                    sum / (corners.len() as f32)
                }
            }
            AttrDomainIr::Corner => self
                .face_corners
                .get(idx)
                .and_then(|&vi| self.positions.get(vi as usize).copied())
                .unwrap_or(Vec3::ZERO),
            _ => self.positions.get(idx).copied().unwrap_or(Vec3::ZERO),
        }
    }
}

/// Backing geometry referenced by a [`PlacedInstance`].
#[derive(Debug, Clone)]
pub enum InstanceSource {
    /// Entry `entry_index` inside a `GeometryNodeCollectionInfo` collection.
    CollectionEntry {
        /// Optional collection datablock name (`None` selects the project's primary collection).
        collection: Option<String>,
        /// Child entry index (`Instance Index` when `Pick Instance` is enabled, else `0`).
        entry_index: i32,
    },
    /// Inline procedural geometry stream passed directly to `InstanceOnPoints.Instance`.
    InlineGeometry(Arc<GeoData>),
}

/// One placed instance emitted by `GeometryNodeInstanceOnPoints`.
#[derive(Debug, Clone)]
pub struct PlacedInstance {
    /// Authoring Z-up translation in meters.
    pub position_zup: Vec3,
    /// Authoring Z-up extrinsic `XYZ` Euler rotation in radians.
    pub rotation_euler_zup: Vec3,
    /// Authoring Z-up scale `[sx, sy, sz]`.
    pub scale_zup: Vec3,
    /// Instanced prototype collection entry or inline procedural geometry.
    pub source: InstanceSource,
    /// Named attributes propagated from the instancing point onto the `INSTANCE` domain.
    pub attributes: BTreeMap<String, AttrValue>,
}

impl PlacedInstance {
    fn identity(source: InstanceSource) -> Self {
        Self {
            position_zup: Vec3::ZERO,
            rotation_euler_zup: Vec3::ZERO,
            scale_zup: Vec3::ONE,
            source,
            attributes: BTreeMap::new(),
        }
    }
}

/// Deletion mode for `GeometryNodeDeleteGeometry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DeleteMode {
    /// Delete vertices/elements and all incident edges/faces (`ALL`).
    #[default]
    All,
    /// Delete only edges and faces (`EDGE_FACE`).
    EdgeFace,
    /// Delete only polygon faces (`ONLY_FACE`).
    OnlyFace,
}

/// Unified geometry value flowing along `NodeSocketGeometry` links (combining mesh/point-cloud,
/// splines, and instances, matching Blender's `GeometrySet`).
#[derive(Debug, Clone, Default)]
pub struct GeoData {
    /// Mesh and point-cloud component.
    pub points: PointTable,
    /// Curve splines component.
    pub curves: Option<Arc<EvaluatedCurve>>,
    /// Placed instances component.
    pub instances: Vec<PlacedInstance>,
}

impl GeoData {
    /// Constructs [`GeoData`] from a serialized [`MeshIr`], preserving full polygon topology and
    /// all multi-domain named attributes.
    pub fn from_mesh_ir(ir: &MeshIr) -> Self {
        let positions: Vec<Vec3> = ir.positions.iter().copied().map(Vec3::from_array).collect();
        let normals = vec![Vec3::Z; positions.len()];
        let mut attributes = BTreeMap::new();
        for attr in &ir.attributes {
            let col = match &attr.values {
                AttributeValuesIr::Float(v) => AttrColumn::Float(v.clone()),
                AttributeValuesIr::Int(v) => AttrColumn::Int(v.clone()),
                AttributeValuesIr::Bool(v) => AttrColumn::Bool(v.clone()),
                AttributeValuesIr::Vec2(v) => AttrColumn::Vec3(
                    v.iter()
                        .copied()
                        .map(|[x, y]| Vec3::new(x, y, 0.0))
                        .collect(),
                ),
                AttributeValuesIr::Vec3(v) => {
                    AttrColumn::Vec3(v.iter().copied().map(Vec3::from_array).collect())
                }
                AttributeValuesIr::Color(v) => AttrColumn::Color(v.clone()),
            };
            attributes.insert((attr.domain, attr.name.clone()), col);
        }
        let face_count = ir.face_offsets.len().saturating_sub(1);
        let face_materials = if ir.face_materials.len() == face_count {
            ir.face_materials.clone()
        } else {
            vec![0; face_count]
        };
        let face_smooth = if ir.shade_smooth.len() == face_count {
            ir.shade_smooth.clone()
        } else {
            vec![false; face_count]
        };
        let mut pt = PointTable {
            positions,
            normals,
            radii: Vec::new(),
            attributes,
            edges: ir.edges.clone(),
            face_offsets: ir.face_offsets.clone(),
            face_corners: ir.face_corners.clone(),
            corner_uvs: ir.corner_uvs.clone(),
            face_materials,
            face_smooth,
        };
        if pt.face_count() > 0 {
            crate::primitives::recompute_vertex_normals(&mut pt);
        }
        Self {
            points: pt,
            curves: None,
            instances: Vec::new(),
        }
    }

    /// Wraps an [`EvaluatedCurve`] into a [`GeoData`] stream.
    pub fn from_curves(curve: Arc<EvaluatedCurve>) -> Self {
        Self {
            points: PointTable::default(),
            curves: Some(curve),
            instances: Vec::new(),
        }
    }

    /// One packed entry from a collection.
    pub fn from_collection_ref(collection_name: impl Into<String>) -> Self {
        Self::from_collection(&collection_name.into(), 1, true)
    }

    /// Build either a single grouped collection instance or one instance for each exported child.
    pub fn from_collection(name: &str, entries: usize, separate_children: bool) -> Self {
        let instances = (0..entries)
            .map(|i| {
                PlacedInstance::identity(InstanceSource::CollectionEntry {
                    collection: Some(name.to_string()),
                    entry_index: i as i32,
                })
            })
            .collect();
        let children = Self {
            instances,
            ..Self::default()
        };
        if separate_children {
            children
        } else {
            Self {
                instances: vec![PlacedInstance::identity(InstanceSource::InlineGeometry(
                    Arc::new(children),
                ))],
                ..Self::default()
            }
        }
    }

    /// Element count on `domain` (`GeometryNodeDomainSize`).
    pub fn domain_len(&self, domain: AttrDomainIr) -> usize {
        if domain == AttrDomainIr::Instance {
            self.instances.len()
        } else {
            self.points.domain_len(domain)
        }
    }

    /// Computes summary statistics over a selected scalar slice (`GeometryNodeAttributeStatistic`).
    pub fn compute_statistics(values: &[f32]) -> AttributeStats {
        if values.is_empty() {
            return AttributeStats::default();
        }
        let mut sorted: Vec<f32> = values.to_vec();
        sorted.sort_by(f32::total_cmp);
        let n = sorted.len() as f32;
        let sum: f32 = sorted.iter().sum();
        let mean = sum / n;
        let min = sorted[0];
        let max = sorted[sorted.len() - 1];
        let mid = sorted.len() / 2;
        let median = if sorted.len() % 2 == 1 {
            sorted[mid]
        } else {
            f32::midpoint(sorted[mid - 1], sorted[mid])
        };
        let variance = sorted.iter().map(|&x| (x - mean).powi(2)).sum::<f32>() / n;
        AttributeStats {
            mean,
            median,
            sum,
            min,
            max,
            range: max - min,
            standard_deviation: variance.sqrt(),
            variance,
        }
    }

    /// Finds the index of the nearest point to `query` (`GeometryNodeSampleNearest`).
    pub fn sample_nearest_point(&self, query: Vec3) -> i32 {
        let mut best_idx = 0i32;
        let mut best_d2 = f32::MAX;
        for (i, &p) in self.points.positions.iter().enumerate() {
            let d2 = p.distance_squared(query);
            if d2 < best_d2 {
                best_d2 = d2;
                best_idx = i as i32;
            }
        }
        best_idx
    }

    /// Updates point positions (`GeometryNodeSetPosition`).
    #[must_use]
    #[allow(clippy::needless_pass_by_value)]
    pub fn set_position<FSel, FPos, FOff>(
        mut self,
        selection: FSel,
        position: Option<FPos>,
        offset: Option<FOff>,
    ) -> Self
    where
        FSel: Fn(&PointTable, usize) -> bool,
        FPos: Fn(&PointTable, usize) -> Vec3,
        FOff: Fn(&PointTable, usize) -> Vec3,
    {
        let n = self.points.len();
        let mut new_pos = self.points.positions.clone();
        for (i, dst) in new_pos.iter_mut().enumerate().take(n) {
            if !selection(&self.points, i) {
                continue;
            }
            let mut p = position.as_ref().map_or(*dst, |pfn| pfn(&self.points, i));
            if let Some(ref ofn) = offset {
                p += ofn(&self.points, i);
            }
            *dst = p;
        }
        self.points.positions = new_pos;
        if self.points.face_count() > 0 {
            crate::primitives::recompute_vertex_normals(&mut self.points);
        }
        self
    }

    /// Applies an affine transform to points, curves, and instances (`GeometryNodeTransform`).
    #[must_use]
    pub fn transform_geometry(
        mut self,
        translation: Vec3,
        rotation_euler_xyz: Vec3,
        scale: Vec3,
    ) -> Self {
        let rot_m = euler_xyz_to_mat3(rotation_euler_xyz);
        for p in &mut self.points.positions {
            *p = translation + rot_m * (*p * scale);
        }
        if self.points.face_count() > 0 {
            crate::primitives::recompute_vertex_normals(&mut self.points);
        } else {
            for n in &mut self.points.normals {
                *n = (rot_m * *n).normalize_or_zero();
            }
        }
        if let Some(curve) = &self.curves {
            let splines = curve
                .splines
                .iter()
                .map(|sp| {
                    let pts = sp
                        .polyline
                        .iter()
                        .map(|&p| translation + rot_m * (p * scale))
                        .collect();
                    crate::curves::EvaluatedSpline::from_polyline(
                        pts,
                        sp.radii.clone(),
                        sp.tilts.clone(),
                        sp.cyclic,
                    )
                })
                .collect();
            self.curves = Some(Arc::new(EvaluatedCurve { splines }));
        }
        let rq = euler_xyz_to_quat(rotation_euler_xyz);
        for inst in &mut self.instances {
            inst.position_zup = translation + rot_m * (inst.position_zup * scale);
            let cur_q = euler_xyz_to_quat(inst.rotation_euler_zup);
            inst.rotation_euler_zup = quat_to_euler_xyz(rq * cur_q);
            inst.scale_zup *= scale;
        }
        self
    }

    /// Stores `col` on `AttrDomainIr::Point` under `name`.
    #[must_use]
    pub fn store_attribute(self, name: impl Into<String>, col: AttrColumn) -> Self {
        self.store_attribute_on(AttrDomainIr::Point, name, col)
    }

    /// Stores `col` on `domain` under `name` (`GeometryNodeStoreNamedAttribute`).
    #[must_use]
    pub fn store_attribute_on(
        mut self,
        domain: AttrDomainIr,
        name: impl Into<String>,
        col: AttrColumn,
    ) -> Self {
        let name_s = name.into();
        if domain == AttrDomainIr::Instance {
            for (i, inst) in self.instances.iter_mut().enumerate() {
                inst.attributes.insert(name_s.clone(), col.get(i));
            }
        } else {
            self.points.attributes.insert((domain, name_s), col);
        }
        self
    }

    /// Removes all attributes named `name` across every domain (`GeometryNodeRemoveNamedAttribute`).
    #[must_use]
    pub fn remove_attribute(mut self, name: &str) -> Self {
        self.points.attributes.retain(|(_, k), _| k != name);
        for inst in &mut self.instances {
            inst.attributes.remove(name);
        }
        self
    }

    /// Deletes points where `delete_mask(&points, i)` is `true` (`GeometryNodeDeleteGeometry` on `POINT`).
    #[must_use]
    pub fn delete_points<FMask>(self, delete_mask: FMask) -> Self
    where
        FMask: Fn(&PointTable, usize) -> bool,
    {
        self.delete_geometry(AttrDomainIr::Point, DeleteMode::All, |g, i| {
            delete_mask(&g.points, i)
        })
    }

    /// Deletes elements on `domain` where `delete_mask(self, i)` is `true` (`GeometryNodeDeleteGeometry`).
    #[must_use]
    pub fn delete_geometry<FMask>(
        mut self,
        domain: AttrDomainIr,
        _mode: DeleteMode,
        delete_mask: FMask,
    ) -> Self
    where
        FMask: Fn(&Self, usize) -> bool,
    {
        match domain {
            AttrDomainIr::Instance => {
                let keep: Vec<bool> = (0..self.instances.len())
                    .map(|i| !delete_mask(&self, i))
                    .collect();
                self.instances = self
                    .instances
                    .into_iter()
                    .zip(keep)
                    .filter_map(|(inst, k)| k.then_some(inst))
                    .collect();
                self
            }
            AttrDomainIr::Face => {
                let fc = self.points.face_count();
                let keep: Vec<bool> = (0..fc).map(|f| !delete_mask(&self, f)).collect();
                retain_faces(&mut self.points, &keep);
                self
            }
            _ => {
                let n = self.points.len();
                let keep: Vec<bool> = (0..n).map(|i| !delete_mask(&self, i)).collect();
                retain_points(&mut self.points, &keep);
                self
            }
        }
    }

    /// Splits geometry into `(selected, inverted)` streams (`GeometryNodeSeparateGeometry`).
    pub fn separate_geometry<FSel>(&self, domain: AttrDomainIr, selection: FSel) -> (Self, Self)
    where
        FSel: Fn(&Self, usize) -> bool,
    {
        let len = self.domain_len(domain);
        let mask: Vec<bool> = (0..len).map(|i| selection(self, i)).collect();
        let selected = self
            .clone()
            .delete_geometry(domain, DeleteMode::All, |_, i| !mask[i]);
        let inverted = self
            .clone()
            .delete_geometry(domain, DeleteMode::All, |_, i| mask[i]);
        (selected, inverted)
    }

    /// Joins multiple geometry streams (`GeometryNodeJoinGeometry`), preserving exact link order.
    pub fn join(inputs: &[Self]) -> Self {
        let total_pts: usize = inputs.iter().map(|g| g.points.len()).sum();
        let mut positions = Vec::with_capacity(total_pts);
        let mut normals = Vec::with_capacity(total_pts);
        let mut proto_attrs: BTreeMap<(AttrDomainIr, String), AttrColumn> = BTreeMap::new();
        for g in inputs {
            for (k, col) in &g.points.attributes {
                proto_attrs
                    .entry(k.clone())
                    .or_insert_with(|| col.zeros_like(0));
            }
        }
        let mut attributes = proto_attrs;
        let mut instances = Vec::new();
        let mut edges = Vec::new();
        let mut face_offsets = Vec::new();
        let mut face_corners = Vec::new();
        let mut corner_uvs = Vec::new();
        let mut face_materials = Vec::new();
        let mut face_smooth = Vec::new();
        let mut curves_splines = Vec::new();

        for g in inputs {
            append_single_geo_into_join(
                g,
                &mut positions,
                &mut normals,
                &mut attributes,
                &mut edges,
                &mut face_offsets,
                &mut face_corners,
                &mut corner_uvs,
                &mut face_materials,
                &mut face_smooth,
                &mut instances,
                &mut curves_splines,
            );
        }

        let curves = if curves_splines.is_empty() {
            None
        } else {
            Some(Arc::new(EvaluatedCurve {
                splines: curves_splines,
            }))
        };

        Self {
            points: PointTable {
                positions,
                normals,
                radii: Vec::new(),
                attributes,
                edges,
                face_offsets,
                face_corners,
                corner_uvs,
                face_materials,
                face_smooth,
            },
            curves,
            instances,
        }
    }

    /// Spawns instances on selected points (`GeometryNodeInstanceOnPoints`), supporting both
    /// `CollectionInfo` prototype references and inline procedural geometry passed via `instance_geo`.
    #[must_use]
    pub fn instance_on_points<FSel, FIdx, FRot, FScale>(
        &self,
        instance_geo: Option<&Self>,
        selection: FSel,
        pick_instance: bool,
        instance_index: FIdx,
        rotation_euler: FRot,
        scale: FScale,
    ) -> Self
    where
        FSel: Fn(&PointTable, usize) -> bool,
        FIdx: Fn(&PointTable, usize) -> i32,
        FRot: Fn(&PointTable, usize) -> Vec3,
        FScale: Fn(&PointTable, usize) -> Vec3,
    {
        let Some(prototype) = instance_geo else {
            return Self::default();
        };
        let sources: Vec<_> = if pick_instance {
            prototype
                .instances
                .iter()
                .map(|instance| {
                    if instance.position_zup == Vec3::ZERO
                        && instance.rotation_euler_zup == Vec3::ZERO
                        && instance.scale_zup == Vec3::ONE
                        && instance.attributes.is_empty()
                    {
                        instance.source.clone()
                    } else {
                        InstanceSource::InlineGeometry(Arc::new(Self {
                            instances: vec![instance.clone()],
                            ..Self::default()
                        }))
                    }
                })
                .collect()
        } else {
            vec![InstanceSource::InlineGeometry(Arc::new(prototype.clone()))]
        };
        if sources.is_empty() {
            return Self::default();
        }

        let mut instances = Vec::new();
        for i in 0..self.points.len() {
            if !selection(&self.points, i) {
                continue;
            }
            let proto = if pick_instance {
                instance_index(&self.points, i)
            } else {
                0
            };
            let source = sources[proto.rem_euclid(sources.len() as i32) as usize].clone();
            let mut pt_attrs = BTreeMap::new();
            for ((dom, name), col) in &self.points.attributes {
                if *dom == AttrDomainIr::Point {
                    pt_attrs.insert(name.clone(), col.get(i));
                }
            }
            instances.push(PlacedInstance {
                position_zup: self.points.positions[i],
                rotation_euler_zup: rotation_euler(&self.points, i),
                scale_zup: scale(&self.points, i),
                source,
                attributes: pt_attrs,
            });
        }
        Self {
            points: PointTable::default(),
            curves: None,
            instances,
        }
    }

    /// Translates selected instances in local or global space (`GeometryNodeTranslateInstances`).
    #[must_use]
    pub fn translate_instances<FSel, FTrans>(
        mut self,
        selection: FSel,
        translation: FTrans,
        local_space: bool,
    ) -> Self
    where
        FSel: Fn(usize) -> bool,
        FTrans: Fn(usize) -> Vec3,
    {
        for (i, inst) in self.instances.iter_mut().enumerate() {
            if !selection(i) {
                continue;
            }
            let delta = translation(i);
            if local_space {
                let m = euler_xyz_to_mat3(inst.rotation_euler_zup);
                inst.position_zup += m * (delta * inst.scale_zup);
            } else {
                inst.position_zup += delta;
            }
        }
        self
    }

    /// Rotates selected instances in local or global space (`GeometryNodeRotateInstances`).
    #[must_use]
    pub fn rotate_instances<FSel, FRot>(
        mut self,
        selection: FSel,
        rotation_euler: FRot,
        local_space: bool,
    ) -> Self
    where
        FSel: Fn(usize) -> bool,
        FRot: Fn(usize) -> Vec3,
    {
        for (i, inst) in self.instances.iter_mut().enumerate() {
            if !selection(i) {
                continue;
            }
            let cur = euler_xyz_to_quat(inst.rotation_euler_zup);
            let by = euler_xyz_to_quat(rotation_euler(i));
            let next = rotate_rotation(cur, by, local_space);
            inst.rotation_euler_zup = quat_to_euler_xyz(next);
        }
        self
    }

    /// Scales selected instances (`GeometryNodeScaleInstances`).
    #[must_use]
    pub fn scale_instances<FSel, FScale>(mut self, selection: FSel, scale: FScale) -> Self
    where
        FSel: Fn(usize) -> bool,
        FScale: Fn(usize) -> Vec3,
    {
        for (i, inst) in self.instances.iter_mut().enumerate() {
            if selection(i) {
                inst.scale_zup *= scale(i);
            }
        }
        self
    }

    /// Realizes inline procedural instances into concrete mesh geometry (`GeometryNodeRealizeInstances`).
    #[must_use]
    pub fn realize_inline_instances(self) -> Self {
        if self.instances.is_empty() {
            return self;
        }
        let mut realized_parts = Vec::new();
        if !self.points.is_empty() || self.curves.is_some() {
            realized_parts.push(Self {
                points: self.points,
                curves: self.curves,
                instances: Vec::new(),
            });
        }
        let mut remaining_collection_instances = Vec::new();
        for inst in self.instances {
            match &inst.source {
                InstanceSource::InlineGeometry(sub) => {
                    let mut transformed = (**sub)
                        .clone()
                        .realize_inline_instances()
                        .transform_geometry(
                            inst.position_zup,
                            inst.rotation_euler_zup,
                            inst.scale_zup,
                        );
                    let n = transformed.points.len();
                    for (name, value) in inst.attributes {
                        if !transformed
                            .points
                            .attributes
                            .keys()
                            .any(|(_, k)| k == &name)
                        {
                            let col = match value {
                                AttrValue::Float(v) => AttrColumn::Float(vec![v; n]),
                                AttrValue::Int(v) => AttrColumn::Int(vec![v; n]),
                                AttrValue::Bool(v) => AttrColumn::Bool(vec![v; n]),
                                AttrValue::Vec3(v) => AttrColumn::Vec3(vec![v; n]),
                                AttrValue::Color(v) => AttrColumn::Color(vec![v; n]),
                            };
                            transformed
                                .points
                                .attributes
                                .insert((AttrDomainIr::Point, name), col);
                        }
                    }
                    realized_parts.push(transformed);
                }
                InstanceSource::CollectionEntry { .. } => {
                    remaining_collection_instances.push(inst);
                }
            }
        }
        let mut joined = if realized_parts.is_empty() {
            Self::default()
        } else {
            Self::join(&realized_parts)
        };
        joined.instances.extend(remaining_collection_instances);
        joined
    }

    /// Computes the axis-aligned bounding box `(box_mesh, min_corner, max_corner)` (`GeometryNodeBoundingBox`).
    pub fn bounding_box(&self) -> (Self, Vec3, Vec3) {
        let mut min_v = Vec3::splat(f32::INFINITY);
        let mut max_v = Vec3::splat(f32::NEG_INFINITY);
        for &p in &self.points.positions {
            min_v = min_v.min(p);
            max_v = max_v.max(p);
        }
        if let Some(c) = &self.curves {
            for sp in &c.splines {
                for &p in &sp.polyline {
                    min_v = min_v.min(p);
                    max_v = max_v.max(p);
                }
            }
        }
        for inst in &self.instances {
            min_v = min_v.min(inst.position_zup);
            max_v = max_v.max(inst.position_zup);
        }
        if !min_v.is_finite() {
            min_v = Vec3::ZERO;
            max_v = Vec3::ZERO;
        }
        let size = (max_v - min_v).max(Vec3::ZERO);
        let center = (min_v + max_v) * 0.5;
        let box_mesh = crate::primitives::mesh_cube(size, 2, 2, 2).transform_geometry(
            center,
            Vec3::ZERO,
            Vec3::ONE,
        );
        (box_mesh, min_v, max_v)
    }
}

fn retain_points(pt: &mut PointTable, keep: &[bool]) {
    let mut remap = vec![None; keep.len()];
    let mut next_idx = 0u32;
    for (i, &k) in keep.iter().enumerate() {
        if k {
            remap[i] = Some(next_idx);
            next_idx += 1;
        }
    }
    pt.positions = filter_slice(&pt.positions, keep);
    if pt.normals.len() == keep.len() {
        pt.normals = filter_slice(&pt.normals, keep);
    }
    if pt.radii.len() == keep.len() {
        pt.radii = filter_slice(&pt.radii, keep);
    }

    let face_keep = pt
        .face_offsets
        .windows(2)
        .map(|ends| {
            pt.face_corners[ends[0] as usize..ends[1] as usize]
                .iter()
                .all(|&vertex| keep.get(vertex as usize) == Some(&true))
        })
        .collect::<Vec<_>>();
    retain_faces(pt, &face_keep);
    for vertex in &mut pt.face_corners {
        if let Some(new_index) = remap[*vertex as usize] {
            *vertex = new_index;
        }
    }

    let edge_keep = pt
        .edges
        .iter()
        .map(|&[a, b]| keep.get(a as usize) == Some(&true) && keep.get(b as usize) == Some(&true))
        .collect::<Vec<_>>();
    pt.edges = pt
        .edges
        .iter()
        .filter_map(|&[a, b]| {
            Some([
                remap.get(a as usize).copied().flatten()?,
                remap.get(b as usize).copied().flatten()?,
            ])
        })
        .collect();

    for ((domain, _), col) in &mut pt.attributes {
        match domain {
            AttrDomainIr::Point => *col = col.filter_keep(keep),
            AttrDomainIr::Edge => *col = col.filter_keep(&edge_keep),
            _ => {}
        }
    }
}

fn retain_faces(pt: &mut PointTable, keep_face: &[bool]) {
    let fc = pt.face_count();
    if fc == 0 {
        return;
    }
    let mut corner_keep = vec![false; pt.face_corners.len()];
    let mut new_offsets = vec![0u32];
    let mut new_corners = Vec::new();
    let mut new_uvs = Vec::new();
    let mut new_mats = Vec::new();
    let mut new_smooth = Vec::new();
    for (f, &keep) in keep_face.iter().enumerate().take(fc) {
        if !keep {
            continue;
        }
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        corner_keep[s..e].fill(true);
        new_corners.extend_from_slice(&pt.face_corners[s..e]);
        if pt.corner_uvs.len() >= e {
            new_uvs.extend_from_slice(&pt.corner_uvs[s..e]);
        } else {
            new_uvs.extend(std::iter::repeat_n([0.0, 0.0], e - s));
        }
        new_offsets.push(new_corners.len() as u32);
        new_mats.push(pt.face_materials.get(f).copied().unwrap_or(0));
        new_smooth.push(pt.face_smooth.get(f).copied().unwrap_or(false));
    }
    if new_offsets.len() <= 1 {
        new_offsets.clear();
    }
    pt.face_offsets = new_offsets;
    pt.face_corners = new_corners;
    pt.corner_uvs = new_uvs;
    pt.face_materials = new_mats;
    pt.face_smooth = new_smooth;
    for ((dom, _), col) in &mut pt.attributes {
        match dom {
            AttrDomainIr::Face => *col = col.filter_keep(keep_face),
            AttrDomainIr::Corner => *col = col.filter_keep(&corner_keep),
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_single_geo_into_join(
    g: &GeoData,
    positions: &mut Vec<Vec3>,
    normals: &mut Vec<Vec3>,
    attributes: &mut BTreeMap<(AttrDomainIr, String), AttrColumn>,
    edges: &mut Vec<[u32; 2]>,
    face_offsets: &mut Vec<u32>,
    face_corners: &mut Vec<u32>,
    corner_uvs: &mut Vec<[f32; 2]>,
    face_materials: &mut Vec<u16>,
    face_smooth: &mut Vec<bool>,
    instances: &mut Vec<PlacedInstance>,
    curves_splines: &mut Vec<crate::curves::EvaluatedSpline>,
) {
    let base_v = positions.len() as u32;
    let n = g.points.len();
    positions.extend_from_slice(&g.points.positions);
    if g.points.normals.len() == n {
        normals.extend_from_slice(&g.points.normals);
    } else {
        normals.extend(std::iter::repeat_n(Vec3::Z, n));
    }
    for (key, dst_col) in attributes {
        let dom_len = g.points.domain_len(key.0);
        if let Some(src_col) = g.points.attributes.get(key) {
            dst_col.extend_from(src_col, dom_len);
        } else {
            let zeros = dst_col.zeros_like(dom_len);
            dst_col.extend_from(&zeros, dom_len);
        }
    }
    for &[a, b] in &g.points.edges {
        edges.push([a + base_v, b + base_v]);
    }
    if g.points.face_count() > 0 {
        let corner_base = face_corners.len() as u32;
        let fc = g.points.face_count();
        if face_offsets.is_empty() {
            face_offsets.push(0);
        }
        for f in 0..fc {
            face_offsets.push(corner_base + g.points.face_offsets[f + 1]);
        }
        for &c in &g.points.face_corners {
            face_corners.push(c + base_v);
        }
        if g.points.corner_uvs.len() == g.points.face_corners.len() {
            corner_uvs.extend_from_slice(&g.points.corner_uvs);
        } else {
            corner_uvs.extend(std::iter::repeat_n([0.0, 0.0], g.points.face_corners.len()));
        }
        face_materials
            .extend((0..fc).map(|f| g.points.face_materials.get(f).copied().unwrap_or(0)));
        face_smooth.extend((0..fc).map(|f| g.points.face_smooth.get(f).copied().unwrap_or(false)));
    }
    if let Some(c) = &g.curves {
        curves_splines.extend_from_slice(&c.splines);
    }
    instances.extend_from_slice(&g.instances);
}

#[allow(dead_code)]
const fn _quat_identity() -> Quat {
    Quat::IDENTITY
}
