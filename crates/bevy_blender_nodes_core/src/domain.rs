//! Multi-domain geometry stream ([`GeoData`]), attribute interpolation across `Point`, `Edge`,
//! `Face`, `Corner`, and `Instance` domains, instancing, separation, and spatial queries.

use crate::{
    EvaluatedCurve, euler_xyz_to_mat3, euler_xyz_to_quat, quat_to_euler_xyz,
    rotations::rotate_rotation,
};
use bevy_blender_nodes_ir::{AttrDomainIr, AttributeValuesIr, MeshIr};
use bevy_math::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

mod adaptation;
mod components;
pub mod convex_hull;
mod curve_fields;
mod curve_nodes;
pub use curve_nodes::HandleSides;
mod duplicate;
pub mod fields_ops;
mod instance_nodes;
mod interpolate_curves;
pub mod mesh_bevel;
pub mod mesh_boolean;
mod mesh_fields;
pub use mesh_fields::MeshField;
pub mod mesh_normals;
pub mod mesh_ops;
pub mod mesh_topology;
mod point_fields;
mod realize;
pub mod scene_inputs;
mod sort;
pub mod spatial;
mod splines;
pub mod text_curves;
pub mod uv_ops;

pub use components::GeometryComponent;
pub use convex_hull::{convex_hull, convex_hull_points};
pub use fields_ops::{
    AccumulateMode, AttributeFilterSpec, FieldStatOp, FieldValueType, MergeDistanceMode,
    RenameAttrMode, TransferDomainIds, TransferPatternMode,
};
pub use mesh_normals::{
    set_mesh_normal_free, set_mesh_normal_sharpness, set_mesh_normal_tangent_space,
};
pub use spatial::{
    BaryMix, ProximityOutput, ProximityResult, ProximityTarget, RaycastHit, RaycastInterp,
    RaycastOutput,
};
pub use uv_ops::{UvPackMethod, UvTangentMethod, UvUnwrapMethod};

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
    /// Quaternion rotation (`wxyz` stored via `Quat`).
    Quat(Quat),
    /// Column-major 4x4 transformation matrix.
    Mat4(Mat4),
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
            Self::Quat(q) => q.x,
            Self::Mat4(m) => m.x_axis.x,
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
            Self::Quat(q) => q.x as i32,
            Self::Mat4(m) => m.x_axis.x as i32,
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
            Self::Quat(_) | Self::Mat4(_) => true,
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
            Self::Quat(q) => quat_to_euler_xyz(q),
            Self::Mat4(m) => m.w_axis.truncate(),
        }
    }

    /// Coerces this value to a `Quat` rotation.
    pub fn as_quat(self) -> Quat {
        match self {
            Self::Quat(q) => q,
            Self::Vec3(v) => euler_xyz_to_quat(v),
            Self::Mat4(m) => crate::matrix_ops::separate_transform(m).1,
            _ => Quat::IDENTITY,
        }
    }

    /// Coerces this value to a column-major `Mat4` (identity when unset).
    pub fn as_mat4(self) -> Mat4 {
        match self {
            Self::Mat4(m) => m,
            _ => Mat4::IDENTITY,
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
    /// Quaternion rotation column.
    Quat(Vec<Quat>),
    /// 4x4 matrix column.
    Mat4(Vec<Mat4>),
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
            Self::Quat(v) => v.len(),
            Self::Mat4(v) => v.len(),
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
            Self::Quat(v) => AttrValue::Quat(v.get(idx).copied().unwrap_or(Quat::IDENTITY)),
            Self::Mat4(v) => AttrValue::Mat4(v.get(idx).copied().unwrap_or(Mat4::IDENTITY)),
        }
    }

    pub(crate) fn gather(&self, indices: &[usize]) -> Self {
        match self {
            Self::Float(v) => Self::Float(gather_indices(v, indices)),
            Self::Int(v) => Self::Int(gather_indices(v, indices)),
            Self::Bool(v) => Self::Bool(gather_indices(v, indices)),
            Self::Vec3(v) => Self::Vec3(gather_indices(v, indices)),
            Self::Color(v) => Self::Color(gather_indices(v, indices)),
            Self::Quat(v) => Self::Quat(gather_indices(v, indices)),
            Self::Mat4(v) => Self::Mat4(gather_indices(v, indices)),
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
            Self::Quat(_) => Self::Quat(vec![Quat::IDENTITY; n]),
            Self::Mat4(_) => Self::Mat4(vec![Mat4::IDENTITY; n]),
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
            Self::Quat(v) => Self::Quat(filter_slice(v, keep)),
            Self::Mat4(v) => Self::Mat4(filter_slice(v, keep)),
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
                    dst.push(match other.get(i) {
                        AttrValue::Color(rgba) => rgba,
                        value => {
                            let v = value.as_vec3();
                            [v.x, v.y, v.z, 1.0]
                        }
                    });
                }
            }
            Self::Quat(dst) => {
                for i in 0..other_len {
                    dst.push(other.get(i).as_quat());
                }
            }
            Self::Mat4(dst) => {
                for i in 0..other_len {
                    dst.push(other.get(i).as_mat4());
                }
            }
        }
    }

    /// Appends each coerced [`AttrValue`] from `vals` onto `self`.
    pub fn extend_values(&mut self, vals: &[AttrValue]) {
        match self {
            Self::Float(dst) => dst.extend(vals.iter().map(|v| v.as_f32())),
            Self::Int(dst) => dst.extend(vals.iter().map(|v| v.as_i32())),
            Self::Bool(dst) => dst.extend(vals.iter().map(|v| v.as_bool())),
            Self::Vec3(dst) => dst.extend(vals.iter().map(|v| v.as_vec3())),
            Self::Color(dst) => dst.extend(vals.iter().map(|v| match *v {
                AttrValue::Color(rgba) => rgba,
                other => {
                    let rgb = other.as_vec3();
                    [rgb.x, rgb.y, rgb.z, 1.0]
                }
            })),
            Self::Quat(dst) => dst.extend(vals.iter().map(|v| v.as_quat())),
            Self::Mat4(dst) => dst.extend(vals.iter().map(|v| v.as_mat4())),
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
    /// Distinguishes a point cloud from a mesh, including a mesh of loose vertices.
    pub is_point_cloud: bool,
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
            AttrDomainIr::Instance | AttrDomainIr::Curve | AttrDomainIr::Layer => 0,
        }
    }

    /// Reads a point attribute, interpolating incident edges or faces when needed.
    pub fn attr(&self, name: &str, idx: usize) -> AttrValue {
        self.attr_on_domain(AttrDomainIr::Point, name, idx)
    }

    /// Reads attribute `name` evaluated on `target_domain` at `idx`, performing Blender-compatible
    /// domain interpolation when the attribute lives on a different topological domain.
    pub fn attr_on_domain(&self, target_domain: AttrDomainIr, name: &str, idx: usize) -> AttrValue {
        let lookup = |domain| self.attributes.get(&(domain, name.to_owned()));
        if let Some(col) = lookup(target_domain) {
            return col.get(idx);
        }
        if target_domain == AttrDomainIr::Point {
            if let Some(edges) = lookup(AttrDomainIr::Edge) {
                let incident = self
                    .edges
                    .iter()
                    .enumerate()
                    .filter_map(|(i, edge)| edge.contains(&(idx as u32)).then_some(i));
                return edges.adapted_value(target_domain, incident);
            }
            if let Some(faces) = lookup(AttrDomainIr::Face) {
                let incident = self
                    .face_offsets
                    .windows(2)
                    .enumerate()
                    .filter_map(|(i, range)| {
                        self.face_corners[range[0] as usize..range[1] as usize]
                            .contains(&(idx as u32))
                            .then_some(i)
                    });
                return faces.adapted_value(target_domain, incident);
            }
            return AttrValue::Float(0.0);
        }
        let Some(points) = lookup(AttrDomainIr::Point) else {
            return AttrValue::Float(0.0);
        };
        match target_domain {
            AttrDomainIr::Edge if idx < self.edges.len() => {
                let [a, b] = self.edges[idx];
                points.adapted_value(target_domain, [a as usize, b as usize].into_iter())
            }
            AttrDomainIr::Face if idx < self.face_count() => {
                let start = self.face_offsets[idx] as usize;
                let end = self.face_offsets[idx + 1] as usize;
                points.adapted_value(
                    target_domain,
                    self.face_corners[start..end].iter().map(|&v| v as usize),
                )
            }
            AttrDomainIr::Corner if idx < self.face_corners.len() => {
                points.get(self.face_corners[idx] as usize)
            }
            _ => mesh_topology::adapt_attr_on_domain(self, target_domain, name, idx),
        }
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

    /// Point position, edge midpoint, face centroid or corner position.
    pub fn domain_position(&self, domain: AttrDomainIr, idx: usize) -> Vec3 {
        match domain {
            AttrDomainIr::Edge if idx < self.edges.len() => {
                let [a, b] = self.edges[idx];
                let vertex = |i: u32| self.positions.get(i as usize).copied().unwrap_or_default();
                (vertex(a) + vertex(b)) * 0.5
            }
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

/// Ordered local edits to a packed child whose transform may be driven at runtime.
#[derive(Debug, Clone, Default)]
pub struct CollectionEdits(Vec<LocalEdit>);

#[derive(Debug, Clone, Copy)]
enum LocalEdit {
    Translate(Vec3),
    Rotate(Quat),
    Scale(Vec3),
}

impl CollectionEdits {
    /// Apply local edits in the current child frame, preserving scale axes on rotation.
    pub fn apply(&self, position: Vec3, euler: Vec3, scale: Vec3) -> Mat4 {
        let (position, rotation, scale) = self.components(position, euler, scale);
        Mat4::from_scale_rotation_translation(scale, rotation, position)
    }

    fn components(&self, mut position: Vec3, euler: Vec3, mut scale: Vec3) -> (Vec3, Quat, Vec3) {
        let mut rotation = euler_xyz_to_quat(euler);
        for edit in &self.0 {
            match *edit {
                LocalEdit::Translate(delta) => position += rotation * (delta * scale),
                LocalEdit::Rotate(by) => rotation = rotate_rotation(rotation, by, true),
                LocalEdit::Scale(factor) => scale *= factor,
            }
        }
        (position, rotation, scale)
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
        /// Local edits made about the child pivot, resolved after object drivers run.
        local_edits: Option<Arc<CollectionEdits>>,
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
    fn place_in(&mut self, translation: Vec3, euler: Vec3, mut scale: Vec3) {
        self.position_zup = if self.position_zup == Vec3::ZERO {
            translation
        } else {
            translation + euler_xyz_to_mat3(euler) * (self.position_zup * scale)
        };
        if self.rotation_euler_zup != Vec3::ZERO && scale != Vec3::splat(scale.x) {
            // The parent's scale acts on the rotated child axes. Their lengths
            // give the local scale, exact for orthogonal frames. A TRS cannot
            // preserve shear. Conjugate the rotation by any axis reflections.
            let basis = euler_xyz_to_mat3(self.rotation_euler_zup);
            let sign = scale.signum();
            scale = sign
                * Vec3::new(
                    (scale * basis.x_axis).length(),
                    (scale * basis.y_axis).length(),
                    (scale * basis.z_axis).length(),
                );
            self.rotation_euler_zup *= sign * (sign.x * sign.y * sign.z);
        }
        if self.rotation_euler_zup == Vec3::ZERO {
            self.rotation_euler_zup = euler;
        } else if euler != Vec3::ZERO {
            self.rotation_euler_zup = quat_to_euler_xyz(
                euler_xyz_to_quat(euler) * euler_xyz_to_quat(self.rotation_euler_zup),
            );
        }
        self.scale_zup *= scale;
    }

    // Keep edits in the child's frame separate from placement in the parent.
    // Pick Instance can share the same child across many different points.
    fn collection_edits_mut(&mut self) -> Option<&mut Vec<LocalEdit>> {
        let InstanceSource::CollectionEntry { local_edits, .. } = &mut self.source else {
            return None;
        };
        Some(&mut Arc::make_mut(local_edits.get_or_insert_with(Arc::default)).0)
    }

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
    /// Mesh, or the point cloud when no mesh is present.
    pub points: PointTable,
    /// Separate point cloud when a mesh is also present.
    pub point_cloud: Option<Box<PointTable>>,
    /// Curve splines component.
    pub curves: Option<Arc<EvaluatedCurve>>,
    /// Placed instances component.
    pub instances: Vec<PlacedInstance>,
    /// Grease Pencil layers and drawings component.
    pub grease_pencil: Option<Arc<crate::grease_pencil::GreasePencilData>>,
    /// Named sparse voxel volume grids (`GeometryNodeStoreNamedGrid` / `MeshToVolume`).
    pub named_grids: BTreeMap<String, Arc<crate::volume::VolumeGrid>>,
    /// Optional geometry bundle payload (`GeometryNodeSetGeometryBundle`).
    pub bundle: Option<Arc<crate::volume::GeoBundle>>,
    /// Optional geometry set name (`GeometryNodeSetGeometryName` / Grease Pencil layer name).
    pub name: String,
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
            is_point_cloud: false,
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
            ..Self::default()
        }
    }

    /// Wraps an [`EvaluatedCurve`] into a [`GeoData`] stream.
    pub fn from_curves(curve: Arc<EvaluatedCurve>) -> Self {
        Self {
            curves: Some(curve),
            ..Self::default()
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
                    local_edits: None,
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

    /// Element count on `domain` (`GeometryNodeAttributeDomainSize`).
    pub fn domain_len(&self, domain: AttrDomainIr) -> usize {
        if domain == AttrDomainIr::Instance {
            self.instances.len()
        } else if domain == AttrDomainIr::Curve {
            if let Some(curve) = &self.curves {
                curve.splines.len()
            } else {
                self.grease_pencil
                    .as_deref()
                    .map_or(0, super::grease_pencil::GreasePencilData::spline_count)
            }
        } else if domain == AttrDomainIr::Layer {
            self.grease_pencil
                .as_deref()
                .map_or(0, super::grease_pencil::GreasePencilData::layer_count)
        } else {
            self.points.domain_len(domain)
        }
    }

    /// Resolve a Sample Index request, including Blender's optional Clamp setting.
    pub fn sample_domain_index(
        &self,
        domain: AttrDomainIr,
        index: i32,
        clamp: bool,
    ) -> Option<usize> {
        let len = self.attribute_domain_len(domain);
        let last = len.checked_sub(1)?;
        if clamp {
            Some((index.max(0) as usize).min(last))
        } else {
            usize::try_from(index).ok().filter(|&i| i <= last)
        }
    }

    /// Look up the spline for a curve-domain index or a point-domain control point.
    pub fn spline_at(&self, domain: AttrDomainIr, index: usize) -> Option<&crate::EvaluatedSpline> {
        let curve = self.curves.as_ref()?;
        match domain {
            AttrDomainIr::Curve => curve.splines.get(index),
            AttrDomainIr::Point if self.points.is_empty() => {
                let mut offset = index;
                curve.splines.iter().find(|s| {
                    if offset < s.control_point_count {
                        return true;
                    }
                    offset -= s.control_point_count;
                    false
                })
            }
            _ => None,
        }
    }

    /// Apply the source-to-host matrix for a mesh or curve read in relative space.
    /// Retaining the complete matrix preserves shear from differently scaled parents.
    #[must_use]
    pub fn in_object_space(mut self, columns: [f32; 16]) -> Self {
        let matrix = Mat4::from_cols_array(&columns);
        if matrix == Mat4::IDENTITY {
            return self;
        }
        for table in self.point_tables_mut() {
            for position in &mut table.positions {
                *position = matrix.transform_point3(*position);
            }
            if table.face_count() > 0 {
                crate::primitives::recompute_vertex_normals(table);
            }
        }
        if let Some(curve) = &mut self.curves {
            for spline in &mut Arc::make_mut(curve).splines {
                *spline = spline.transformed(matrix);
            }
        }
        if let Some(gp) = &self.grease_pencil {
            self.grease_pencil = Some(Arc::new(gp.transformed(matrix)));
        }
        self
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
        self,
        selection: FSel,
        position: Option<FPos>,
        offset: Option<FOff>,
    ) -> Self
    where
        FSel: Fn(&PointTable, usize) -> bool,
        FPos: Fn(&PointTable, usize) -> Vec3,
        FOff: Fn(&PointTable, usize) -> Vec3,
    {
        self.set_position_with_fields(|geo, i| {
            let pt = &geo.points;
            if !selection(pt, i) {
                return pt.positions[i];
            }
            position.as_ref().map_or(pt.positions[i], |f| f(pt, i))
                + offset.as_ref().map_or(Vec3::ZERO, |f| f(pt, i))
        })
    }

    /// Updates mesh, cloud, and curve positions using the original geometry as field context.
    #[must_use]
    pub fn set_position_with_fields(self, field: impl Fn(&Self, usize) -> Vec3) -> Self {
        self.map_inline_geometry(|root| {
            root.map_point_components(|mut g| {
                g.points.positions = (0..g.points.len()).map(|i| field(&g, i)).collect();
                if g.points.face_count() > 0 {
                    crate::primitives::recompute_vertex_normals(&mut g.points);
                }
                if g.curves.is_some() {
                    g = crate::curves::ops::set_curve_positions(g, &field);
                }
                if let Some(gp) = &g.grease_pencil {
                    g.grease_pencil = Some(Arc::new(gp.set_positions(&field)));
                }
                g
            })
        })
    }

    /// Evaluates the built-in `Normal` vector on a mesh, cloud, or curve element.
    pub fn domain_normal(&self, domain: AttrDomainIr, i: usize) -> Vec3 {
        let is_mesh = !self.points.is_point_cloud
            && (!self.points.face_offsets.is_empty() || !self.points.edges.is_empty());
        if is_mesh && domain != AttrDomainIr::Curve {
            return mesh_topology::domain_normal(&self.points, domain, i);
        }
        match domain {
            AttrDomainIr::Face if i < self.points.face_count() => {
                let (s, e) = (
                    self.points.face_offsets[i] as usize,
                    self.points.face_offsets[i + 1] as usize,
                );
                crate::primitives::polygon_normal(
                    &self.points.positions,
                    &self.points.face_corners[s..e],
                )
            }
            AttrDomainIr::Curve => self.spline_at(domain, i).map_or(Vec3::Z, |sp| {
                let n = sp.control_point_count.max(1);
                let sum: Vec3 = (0..sp.control_point_count)
                    .map(|j| crate::curves::ops::curve_normal_point_domain(sp, j))
                    .sum();
                (sum / n as f32).normalize_or(Vec3::Z)
            }),
            AttrDomainIr::Point if self.points.is_empty() && self.curves.is_some() => {
                self.control_at(i).map_or(Vec3::Z, |(sp, j)| {
                    crate::curves::ops::curve_normal_point_domain(sp, j)
                })
            }
            _ => self.points.normals.get(i).copied().unwrap_or(Vec3::Z),
        }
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
        for table in self.point_tables_mut() {
            for p in &mut table.positions {
                *p = translation + rot_m * (*p * scale);
            }
            if table.face_count() > 0 {
                crate::primitives::recompute_vertex_normals(table);
            } else {
                for n in &mut table.normals {
                    *n = (rot_m * *n).normalize_or_zero();
                }
            }
        }
        if let Some(curve) = &self.curves {
            let mat = Mat4::from_scale_rotation_translation(
                scale,
                euler_xyz_to_quat(rotation_euler_xyz),
                translation,
            );
            let splines = curve.splines.iter().map(|sp| sp.transformed(mat)).collect();
            self.curves = Some(Arc::new(EvaluatedCurve { splines }));
        }
        if let Some(gp) = &self.grease_pencil {
            let mat = Mat4::from_scale_rotation_translation(
                scale,
                euler_xyz_to_quat(rotation_euler_xyz),
                translation,
            );
            self.grease_pencil = Some(Arc::new(gp.transformed(mat)));
        }
        for inst in &mut self.instances {
            inst.place_in(translation, rotation_euler_xyz, scale);
        }
        self
    }

    /// Applies an arbitrary 4x4 transform matrix (`GeometryNodeTransform` with `Mode = Matrix`).
    #[must_use]
    pub fn transform_geometry_mat4(mut self, matrix: Mat4) -> Self {
        if matrix == Mat4::IDENTITY {
            return self;
        }
        let m3 = bevy_math::Mat3::from_mat4(matrix);
        let normal_mat = if m3.determinant().abs() > 1e-12 {
            m3.inverse().transpose()
        } else {
            m3
        };
        for table in self.point_tables_mut() {
            for p in &mut table.positions {
                *p = matrix.transform_point3(*p);
            }
            if table.face_count() > 0 {
                crate::primitives::recompute_vertex_normals(table);
            } else {
                for n in &mut table.normals {
                    *n = (normal_mat * *n).normalize_or_zero();
                }
            }
        }
        for grid in self.named_grids.values_mut() {
            let grid = Arc::make_mut(grid);
            grid.transform = matrix.as_dmat4() * grid.transform;
        }
        if let Some(curve) = &self.curves {
            let splines = curve
                .splines
                .iter()
                .map(|sp| sp.transformed(matrix))
                .collect();
            self.curves = Some(Arc::new(EvaluatedCurve { splines }));
        }
        if let Some(gp) = &self.grease_pencil {
            self.grease_pencil = Some(Arc::new(gp.transformed(matrix)));
        }
        let (translation, mut rotation, mut scale) = crate::matrix_ops::separate_transform(matrix);
        if m3.determinant() < 0.0 {
            let c0 = -m3.x_axis.normalize_or_zero();
            let c1 = m3.y_axis.normalize_or_zero();
            let c2 = m3.z_axis.normalize_or_zero();
            rotation = crate::matrix_ops::normalized_mat3_to_quat_safe(bevy_math::Mat3::from_cols(
                c0, c1, c2,
            ));
            scale.x = -scale.x;
        }
        let euler = quat_to_euler_xyz(rotation);
        for inst in &mut self.instances {
            inst.place_in(translation, euler, scale);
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
        } else if domain == AttrDomainIr::Layer {
            if let Some(gp) = self.grease_pencil.as_mut() {
                Arc::make_mut(gp).store_layer_attr(name_s, col);
            }
        } else if domain == AttrDomainIr::Curve
            || (domain == AttrDomainIr::Point && self.points.is_empty() && self.curves.is_some())
        {
            if self.curves.is_some() {
                self.store_spline_attribute(domain, &name_s, &col);
            } else if let Some(gp) = self.grease_pencil.as_mut() {
                Arc::make_mut(gp).store_drawing_attr(domain, &name_s, &col);
            }
        } else if domain == AttrDomainIr::Point
            && self.points.is_empty()
            && self.curves.is_none()
            && self.grease_pencil.is_some()
        {
            if let Some(gp) = self.grease_pencil.as_mut() {
                Arc::make_mut(gp).store_drawing_attr(domain, &name_s, &col);
            }
        } else {
            self.points.attributes.insert((domain, name_s), col);
        }
        self
    }

    /// Removes the exact named attribute from every domain.
    #[must_use]
    pub fn remove_attribute(self, name: &str) -> Self {
        self.remove_attribute_pattern(name, false)
    }

    /// Applies Blender's exact or single-star pattern to named attributes, including inline instances.
    #[must_use]
    pub fn remove_attribute_pattern(mut self, name: &str, wildcard: bool) -> Self {
        let pattern = if wildcard { name.split_once('*') } else { None };
        let matches = |key: &str| {
            !key.starts_with('\0')
                && !key.starts_with("_cap_")
                && !key.starts_with(".a_")
                && !key.starts_with('\0')
                && pattern.map_or_else(
                    || key == name,
                    |(prefix, suffix)| key.starts_with(prefix) && key.ends_with(suffix),
                )
        };
        self.remove_matching_attributes(&matches);
        self
    }

    fn remove_matching_attributes(&mut self, matches: &impl Fn(&str) -> bool) {
        if let Some(curve) = &mut self.curves {
            for spline in &mut Arc::make_mut(curve).splines {
                spline.attributes.retain(|(_, k), _| !matches(k));
                if matches("radius") {
                    spline.radii.fill(0.01);
                }
            }
        }
        for table in self.point_tables_mut() {
            table.attributes.retain(|(_, k), _| !matches(k));
            if table.is_point_cloud && matches("radius") {
                table.radii.clear();
            }
        }
        if let Some(gp) = &mut self.grease_pencil {
            let gp_mut = Arc::make_mut(gp);
            gp_mut.attributes.retain(|k, _| !matches(k));
            for layer in &mut gp_mut.layers {
                if let Some(strokes) = &mut layer.strokes {
                    for spline in &mut Arc::make_mut(strokes).splines {
                        spline.attributes.retain(|(_, k), _| !matches(k));
                    }
                }
            }
        }
        for inst in &mut self.instances {
            inst.attributes.retain(|k, _| !matches(k));
            if let InstanceSource::InlineGeometry(geometry) = &mut inst.source {
                Arc::make_mut(geometry).remove_matching_attributes(matches);
            }
        }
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
        self,
        domain: AttrDomainIr,
        mode: DeleteMode,
        delete_mask: FMask,
    ) -> Self
    where
        FMask: Fn(&Self, usize) -> bool,
    {
        self.filter_geometry(domain, mode, delete_mask)
    }

    /// Splits geometry into `(selected, inverted)` streams (`GeometryNodeSeparateGeometry`).
    pub fn separate_geometry<FSel>(&self, domain: AttrDomainIr, selection: FSel) -> (Self, Self)
    where
        FSel: Fn(&Self, usize) -> bool,
    {
        let selected = self
            .clone()
            .delete_geometry(domain, DeleteMode::All, |g, i| !selection(g, i));
        let inverted = self
            .clone()
            .delete_geometry(domain, DeleteMode::All, selection);
        (selected, inverted)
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
        // Picking reuses the selected reference and its transform. Introducing an
        // extra inline wrapper here would change the depth at which it realizes.
        let group = if pick_instance && !prototype.instances.is_empty() {
            None
        } else {
            let contents = if pick_instance {
                Self::default()
            } else {
                prototype.clone()
            };
            Some(PlacedInstance::identity(InstanceSource::InlineGeometry(
                Arc::new(contents),
            )))
        };
        let mut instances = Vec::new();
        for points in self.point_tables() {
            for i in 0..points.len() {
                if !selection(points, i) {
                    continue;
                }
                let mut placed = group
                    .as_ref()
                    .unwrap_or_else(|| {
                        let idx = instance_index(points, i)
                            .rem_euclid(prototype.instances.len() as i32)
                            as usize;
                        &prototype.instances[idx]
                    })
                    .clone();
                placed.place_in(
                    points.positions[i],
                    rotation_euler(points, i),
                    scale(points, i),
                );
                for (dom, name) in points.attributes.keys() {
                    if matches!(
                        name.as_str(),
                        "position"
                            | ".reference_index"
                            | "material_index"
                            | "sharp_face"
                            | "sharp_edge"
                            | ".sculpt_face_set"
                            | ".sculpt_mask"
                            | ".hide_vert"
                            | ".hide_edge"
                            | ".hide_poly"
                    ) {
                        continue;
                    }
                    let val = if *dom == AttrDomainIr::Point {
                        points.attributes[&(*dom, name.clone())].get(i)
                    } else {
                        points.attr_on_domain_full(AttrDomainIr::Point, name, i)
                    };
                    placed.attributes.insert(name.clone(), val);
                }
                instances.push(placed);
            }
        }
        if self.points.is_empty()
            && self.point_cloud.is_none()
            && (self.curves.is_some() || self.grease_pencil.is_some())
        {
            instances.extend(self.collect_spline_instances(
                prototype,
                group.as_ref(),
                &selection,
                &instance_index,
                &rotation_euler,
                &scale,
            ));
        }
        Self {
            instances,
            ..Self::default()
        }
    }

    fn collect_spline_instances<FSel, FIdx, FRot, FScale>(
        &self,
        prototype: &Self,
        group: Option<&PlacedInstance>,
        selection: &FSel,
        instance_index: &FIdx,
        rotation_euler: &FRot,
        scale: &FScale,
    ) -> Vec<PlacedInstance>
    where
        FSel: Fn(&PointTable, usize) -> bool,
        FIdx: Fn(&PointTable, usize) -> i32,
        FRot: Fn(&PointTable, usize) -> Vec3,
        FScale: Fn(&PointTable, usize) -> Vec3,
    {
        let mut instances = Vec::new();
        let mut idx = 0usize;
        let push_pt = |pos: Vec3,
                       pt_attrs: Vec<(String, AttrValue)>,
                       i: usize,
                       out: &mut Vec<PlacedInstance>| {
            if !selection(&self.points, i) {
                return;
            }
            let mut placed = group
                .unwrap_or_else(|| {
                    let pick = instance_index(&self.points, i)
                        .rem_euclid(prototype.instances.len() as i32)
                        as usize;
                    &prototype.instances[pick]
                })
                .clone();
            placed.place_in(pos, rotation_euler(&self.points, i), scale(&self.points, i));
            for (k, v) in pt_attrs {
                placed.attributes.insert(k, v);
            }
            out.push(placed);
        };
        if let Some(curve) = &self.curves {
            for sp in &curve.splines {
                for j in 0..sp.control_point_count {
                    let pos = self.domain_position(AttrDomainIr::Point, idx);
                    let mut attrs = Vec::new();
                    for ((d, name), col) in &sp.attributes {
                        match d {
                            AttrDomainIr::Point => attrs.push((name.clone(), col.get(j))),
                            AttrDomainIr::Curve => attrs.push((name.clone(), col.get(0))),
                            _ => {}
                        }
                    }
                    push_pt(pos, attrs, idx, &mut instances);
                    idx += 1;
                }
            }
        } else if let Some(gp) = &self.grease_pencil {
            for (li, layer) in gp.layers.iter().enumerate() {
                let Some(strokes) = &layer.strokes else {
                    continue;
                };
                for sp in &strokes.splines {
                    for j in 0..sp.control_point_count {
                        let pos = gp
                            .domain_position(AttrDomainIr::Point, idx)
                            .unwrap_or(Vec3::ZERO);
                        let mut attrs = Vec::new();
                        for (name, col) in &gp.attributes {
                            attrs.push((name.clone(), col.get(li)));
                        }
                        for ((d, name), col) in &sp.attributes {
                            match d {
                                AttrDomainIr::Curve => attrs.push((name.clone(), col.get(0))),
                                AttrDomainIr::Point => attrs.push((name.clone(), col.get(j))),
                                _ => {}
                            }
                        }
                        push_pt(pos, attrs, idx, &mut instances);
                        idx += 1;
                    }
                }
            }
        }
        instances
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
            if local_space && let Some(edits) = inst.collection_edits_mut() {
                edits.push(LocalEdit::Translate(delta));
            } else if local_space {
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
            let by = euler_xyz_to_quat(rotation_euler(i));
            if local_space && let Some(edits) = inst.collection_edits_mut() {
                edits.push(LocalEdit::Rotate(by));
                continue;
            }
            let cur = euler_xyz_to_quat(inst.rotation_euler_zup);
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
            if !selection(i) {
                continue;
            }
            if let Some(edits) = inst.collection_edits_mut() {
                edits.push(LocalEdit::Scale(scale(i)));
            } else {
                inst.scale_zup *= scale(i);
            }
        }
        self
    }

    /// Creates one identity instance per input, preserving empty and repeated inputs.
    pub fn geometry_to_instances(inputs: impl IntoIterator<Item = Arc<Self>>) -> Self {
        Self {
            instances: inputs
                .into_iter()
                .map(|source| PlacedInstance {
                    position_zup: Vec3::ZERO,
                    rotation_euler_zup: Vec3::ZERO,
                    scale_zup: Vec3::ONE,
                    source: InstanceSource::InlineGeometry(source),
                    attributes: BTreeMap::new(),
                })
                .collect(),
            ..Self::default()
        }
    }

    /// Bounds of realized components. Instance origins do not contribute to Min and Max.
    pub fn bounds(&self, use_radius: bool) -> Option<(Vec3, Vec3)> {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        let mut include =
            |positions: &[Vec3],
             radii: &[f32],
             enabled: bool,
             attrs: &BTreeMap<(AttrDomainIr, String), AttrColumn>| {
                let radii = if enabled && use_radius {
                    Some(match attrs.get(&(AttrDomainIr::Point, "radius".into())) {
                        Some(AttrColumn::Float(values)) => values.as_slice(),
                        _ => radii,
                    })
                } else {
                    None
                };
                for (i, &p) in positions.iter().enumerate() {
                    let r = radii.map_or(0.0, |v| v.get(i).copied().unwrap_or(0.01));
                    lo = lo.min(p - Vec3::splat(r));
                    hi = hi.max(p + Vec3::splat(r));
                }
            };
        for table in self.point_tables() {
            include(
                &table.positions,
                &table.radii,
                table.is_point_cloud,
                &table.attributes,
            );
        }
        if let Some(c) = &self.curves {
            for sp in &c.splines {
                include(&sp.polyline, &sp.radii, true, &sp.attributes);
            }
        }
        lo.is_finite().then_some((lo, hi))
    }

    /// Computes a box without padding points by their radii.
    pub fn bounding_box(&self) -> (Self, Vec3, Vec3) {
        self.bounding_box_with_radius(false)
    }

    /// Generates a cuboid per realized geometry set and preserves inline instance transforms.
    pub fn bounding_box_with_radius(&self, use_radius: bool) -> (Self, Vec3, Vec3) {
        let bounds = self.bounds(use_radius);
        let mesh = self.clone().map_inline_geometry(|geometry| {
            let Some((lo, hi)) = geometry.bounds(use_radius) else {
                return Self::default();
            };
            let size = hi - lo;
            crate::primitives::mesh_cube(size, 2, 2, 2).transform_geometry(
                lo + size * 0.5,
                Vec3::ZERO,
                Vec3::ONE,
            )
        });
        let (lo, hi) = bounds.unwrap_or_default();
        (mesh, lo, hi)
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

#[allow(dead_code)]
const fn _quat_identity() -> Quat {
    Quat::IDENTITY
}
