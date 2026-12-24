//! Keep independent mesh and cloud attribute domains through joins and field evaluation.

use super::{AttrDomainIr, EvaluatedCurve, GeoData, InstanceSource, PointTable, retain_points};
use crate::domain::FieldCtx;
use bevy_blender_nodes_ir::PrototypeCollectionIr;
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Output component of Blender's Separate Components node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeometryComponent {
    /// Polygon mesh, including loose vertices and edges.
    Mesh,
    /// Point cloud with its own local point indices.
    PointCloud,
    /// Curve splines.
    Curve,
    /// Unexpanded instance references.
    Instances,
}

impl GeoData {
    /// Creates a point cloud with position and radius fields evaluated on local indices.
    #[must_use]
    pub fn from_point_fields(
        count: i32,
        field: impl Fn(&FieldCtx<'_>, usize) -> (Vec3, f32),
    ) -> Self {
        let n = count.clamp(0, 1_000_000) as usize;
        let mut cloud = Self {
            points: PointTable {
                is_point_cloud: true,
                positions: vec![Vec3::ZERO; n],
                normals: vec![Vec3::Z; n],
                ..PointTable::default()
            },
            ..Self::default()
        };
        let cloud_fields = cloud.fields();
        let (positions, radii) = (0..n).map(|i| field(&cloud_fields, i)).unzip();
        cloud.points.positions = positions;
        cloud.points.radii = radii;
        cloud
    }

    /// Returns only mesh data. A cloud without faces is still a cloud.
    pub fn mesh_points(&self) -> Option<&PointTable> {
        (!self.points.is_point_cloud).then_some(&self.points)
    }

    /// Returns only point-cloud data, including on a mixed geometry set.
    pub fn cloud_points(&self) -> Option<&PointTable> {
        if self.points.is_point_cloud {
            Some(&self.points)
        } else {
            self.point_cloud.as_deref()
        }
    }

    pub(super) fn point_tables(&self) -> impl Iterator<Item = &PointTable> {
        std::iter::once(&self.points).chain(self.point_cloud.as_deref())
    }

    pub(super) fn point_tables_mut(&mut self) -> impl Iterator<Item = &mut PointTable> {
        std::iter::once(&mut self.points).chain(self.point_cloud.as_deref_mut())
    }

    /// Extracts a single component without realizing any instances.
    #[must_use]
    pub fn component(&self, which: GeometryComponent) -> Self {
        let mut result = Self::default();
        match which {
            GeometryComponent::Mesh => {
                result.points = self.mesh_points().cloned().unwrap_or_default();
            }
            GeometryComponent::PointCloud => {
                result.points = self.cloud_points().cloned().unwrap_or_default();
                result.points.is_point_cloud = true;
            }
            GeometryComponent::Curve => result.curves.clone_from(&self.curves),
            GeometryComponent::Instances => result.instances.clone_from(&self.instances),
        }
        result
    }

    /// Applies a point-domain operation with a fresh field context per component.
    /// Non-point data is carried by the first call only.
    #[must_use]
    pub fn map_point_components(mut self, mut f: impl FnMut(Self) -> Self) -> Self {
        let Some(cloud) = self.point_cloud.take() else {
            return f(self);
        };
        let mut result = f(self);
        let cloud = f(Self {
            points: *cloud,
            ..Self::default()
        });
        if cloud.point_cloud.is_some()
            || cloud.curves.is_some()
            || !cloud.instances.is_empty()
            || !cloud.points.is_point_cloud
            || result.points.is_point_cloud
        {
            return Self::join(&[result, cloud]);
        }
        if result.points.is_empty() {
            result.points = cloud.points;
        } else if !cloud.points.is_empty() {
            result.point_cloud = Some(Box::new(cloud.points));
        }
        result
    }

    /// Evaluates a read-only operation with per-component indices, avoiding a clone for
    /// the common single-component case.
    #[must_use]
    pub fn map_point_components_ref(&self, mut f: impl FnMut(&Self) -> Self) -> Self {
        if self.point_cloud.is_none() {
            return f(self);
        }
        self.clone().map_point_components(|g| f(&g))
    }

    /// Evaluates `f` on the mesh, the point cloud and the curve separately, each in its own
    /// field context, and joins the results in that order (Instance on Points).
    #[must_use]
    pub fn map_point_and_curve_components_ref(&self, mut f: impl FnMut(&Self) -> Self) -> Self {
        let Some(curves) = &self.curves else {
            return self.map_point_components_ref(f);
        };
        if self.points.is_empty() && self.point_cloud.is_none() {
            return f(self);
        }
        let mut points = self.clone();
        points.curves = None;
        let from_points = points.map_point_components_ref(&mut f);
        let from_curves = f(&Self {
            curves: Some(Arc::clone(curves)),
            ..Self::default()
        });
        Self::join(&[from_points, from_curves])
    }

    /// Splits point fields into per-component evaluations, keeping other domains intact.
    #[must_use]
    pub fn map_components_on(self, domain: AttrDomainIr, mut f: impl FnMut(Self) -> Self) -> Self {
        if domain == AttrDomainIr::Instance {
            return f(self);
        }
        self.map_inline_geometry(|mut g| {
            if domain != AttrDomainIr::Point {
                return f(g);
            }
            let Some(curve) = g.curves.take() else {
                return g.map_point_components(&mut f);
            };
            let mut result = g.map_point_components(&mut f);
            result.curves = f(Self::from_curves(curve)).curves;
            result
        })
    }

    /// Converts selected cloud points to loose vertices in input order, including
    /// the clouds inside inline instances. Mesh and curve components are discarded.
    #[must_use]
    pub fn points_to_vertices(&self, selection: impl Fn(&FieldCtx<'_>, usize) -> bool) -> Self {
        self.points_to_vertices_with_collections(&BTreeMap::new(), selection)
    }

    /// Converts point clouds while preserving the original frames of packed instances.
    #[must_use]
    pub fn points_to_vertices_with_collections(
        &self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
    ) -> Self {
        let mut input = self.component(GeometryComponent::PointCloud);
        input.instances.clone_from(&self.instances);
        input.map_references(
            &mut |mut g| {
                let mut cloud = if g.points.is_point_cloud {
                    g.points
                } else if let Some(cloud) = g.point_cloud.take() {
                    *cloud
                } else {
                    return Self::default();
                };
                let input = Self {
                    points: cloud,
                    ..Self::default()
                };
                let input_fields = input.fields();
                let keep = (0..input.points.len())
                    .map(|i| selection(&input_fields, i))
                    .collect::<Vec<_>>();
                cloud = input.points;
                if keep.contains(&false) {
                    retain_points(&mut cloud, &keep);
                }
                cloud.is_point_cloud = false;
                cloud.radii.clear();
                cloud.normals = cloud
                    .positions
                    .iter()
                    .map(|p| p.normalize_or_zero())
                    .collect();
                cloud
                    .attributes
                    .retain(|(domain, name), _| *domain == AttrDomainIr::Point && name != "radius");
                // A mesh's vertex selection is `.select_vert` (`node_geo_points_to_vertices.cc`).
                if let Some(selection) = cloud
                    .attributes
                    .remove(&(AttrDomainIr::Point, ".selection".to_owned()))
                {
                    cloud
                        .attributes
                        .insert((AttrDomainIr::Point, ".select_vert".to_owned()), selection);
                }
                Self {
                    points: cloud,
                    ..Self::default()
                }
            },
            &mut BTreeMap::new(),
            Some(collections),
        )
    }

    /// Applies a non-instance operation independently to each inline prototype.
    /// The operation receives direct geometry only. Instance transforms, nesting,
    /// attributes and sharing are preserved. Packed collection entries stay opaque.
    #[must_use]
    pub fn map_inline_geometry(self, mut f: impl FnMut(Self) -> Self) -> Self {
        self.map_references(&mut f, &mut BTreeMap::new(), None)
    }

    /// Blender's `foreach_real_geometry`: applies `f` to the real (non-instance) geometry at
    /// every level of inline instance nesting, and joins each result after the instances of its
    /// level, which keeps the existing instances first. Packed collection entries stay opaque.
    #[must_use]
    pub fn map_real_geometry(self, mut f: impl FnMut(&Self) -> Self) -> Self {
        self.map_real_levels(&mut f, &mut BTreeMap::new())
    }

    fn map_real_levels(
        mut self,
        f: &mut impl FnMut(&Self) -> Self,
        converted: &mut BTreeMap<*const Self, Arc<Self>>,
    ) -> Self {
        let mut instances = std::mem::take(&mut self.instances);
        for instance in &mut instances {
            if let InstanceSource::InlineGeometry(child) = &mut instance.source {
                let key = Arc::as_ptr(child);
                if let Some(cached) = converted.get(&key) {
                    Arc::clone_from(child, cached);
                } else {
                    *child = Arc::new((**child).clone().map_real_levels(f, converted));
                    converted.insert(key, Arc::clone(child));
                }
            }
        }
        let real = f(&self);
        if instances.is_empty() {
            return real;
        }
        let existing = Self {
            instances,
            ..Self::default()
        };
        Self::join(&[existing, real])
    }

    fn map_references(
        mut self,
        f: &mut impl FnMut(Self) -> Self,
        converted: &mut BTreeMap<*const Self, Arc<Self>>,
        discard_packed: Option<&BTreeMap<String, PrototypeCollectionIr>>,
    ) -> Self {
        if self.instances.is_empty() {
            return f(self);
        }
        let mut instances = std::mem::take(&mut self.instances);
        let mut result = f(self);
        for instance in &mut instances {
            if let InstanceSource::InlineGeometry(child) = &mut instance.source {
                let key = Arc::as_ptr(child);
                if let Some(cached) = converted.get(&key) {
                    Arc::clone_from(child, cached);
                } else {
                    let mapped = (**child)
                        .clone()
                        .map_references(f, converted, discard_packed);
                    *child = Arc::new(mapped);
                    converted.insert(key, Arc::clone(child));
                }
            } else if let Some(collections) = discard_packed {
                instance.clear_packed_mesh(collections);
            }
        }
        if result.instances.is_empty() {
            result.instances = instances;
        } else {
            result.instances.extend(instances);
        }
        result
    }

    /// Joins corresponding components in input order, preserving local point domains.
    #[must_use]
    pub fn join(inputs: &[Self]) -> Self {
        let meshes = inputs
            .iter()
            .filter_map(Self::mesh_points)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>();
        let clouds = inputs
            .iter()
            .filter_map(Self::cloud_points)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>();
        let mut result = Self::default();
        if meshes.is_empty() {
            result.points = join_tables(&clouds);
        } else {
            result.points = join_tables(&meshes);
            if !clouds.is_empty() {
                result.point_cloud = Some(Box::new(join_tables(&clouds)));
            }
        }
        let mut splines = Vec::new();
        let mut bundles: Vec<&crate::volume::GeoBundle> = Vec::new();
        for input in inputs {
            result.instances.extend_from_slice(&input.instances);
            if let Some(curve) = &input.curves {
                splines.extend_from_slice(&curve.splines);
            }
            for (name, grid) in &input.named_grids {
                result
                    .named_grids
                    .entry(name.clone())
                    .or_insert_with(|| Arc::clone(grid));
            }
            if let Some(bundle) = &input.bundle {
                bundles.push(bundle.as_ref());
            }
        }
        if !splines.is_empty() {
            result.curves = Some(Arc::new(EvaluatedCurve { splines }));
        }
        if !bundles.is_empty() {
            result.bundle = Some(Arc::new(crate::volume::GeoBundle::join(&bundles)));
        }
        result
    }
}

fn join_tables(tables: &[&PointTable]) -> PointTable {
    let Some(first) = tables.first() else {
        return PointTable::default();
    };
    if tables.len() == 1 {
        return (*first).clone();
    }
    let count = tables.iter().map(|t| t.len()).sum();
    let mut joined = PointTable {
        is_point_cloud: first.is_point_cloud,
        positions: Vec::with_capacity(count),
        normals: Vec::with_capacity(count),
        ..PointTable::default()
    };
    let has_radii = tables.iter().any(|t| !t.radii.is_empty());
    for table in tables {
        for (key, col) in &table.attributes {
            joined
                .attributes
                .entry(key.clone())
                .or_insert_with(|| col.zeros_like(0));
        }
    }
    for table in tables {
        let base = joined.len() as u32;
        joined.positions.extend_from_slice(&table.positions);
        joined.normals.extend_from_slice(&table.normals);
        joined.normals.resize(joined.len(), Vec3::Z);
        if has_radii {
            joined.radii.extend_from_slice(&table.radii);
            joined.radii.resize(joined.len(), 1.0);
        }
        for (key, dst) in &mut joined.attributes {
            let len = table.domain_len(key.0);
            if let Some(src) = table.attributes.get(key) {
                dst.extend_from(src, len);
            } else {
                dst.extend_from(&dst.zeros_like(len), len);
            }
        }
        joined
            .edges
            .extend(table.edges.iter().map(|[a, b]| [a + base, b + base]));
        if table.face_count() > 0 {
            let corner_base = joined.face_corners.len() as u32;
            if joined.face_offsets.is_empty() {
                joined.face_offsets.push(0);
            }
            joined
                .face_offsets
                .extend(table.face_offsets[1..].iter().map(|v| v + corner_base));
            joined
                .face_corners
                .extend(table.face_corners.iter().map(|v| v + base));
            // A mesh without UVs joins with zeros, wherever it comes in the join.
            if !table.corner_uvs.is_empty() || !joined.corner_uvs.is_empty() {
                joined.corner_uvs.resize(corner_base as usize, [0.0; 2]);
                joined.corner_uvs.extend_from_slice(&table.corner_uvs);
                joined
                    .corner_uvs
                    .resize(joined.face_corners.len(), [0.0; 2]);
            }
            joined
                .face_materials
                .extend_from_slice(&table.face_materials);
            joined.face_materials.resize(joined.face_count(), 0);
            joined.face_smooth.extend_from_slice(&table.face_smooth);
            joined.face_smooth.resize(joined.face_count(), false);
        }
    }
    joined
}

#[cfg(test)]
mod real_geometry_tests {
    use super::super::PlacedInstance;
    use super::*;

    fn points(xs: &[f32]) -> GeoData {
        let mut geo = GeoData::default();
        geo.points.positions = xs.iter().map(|&x| Vec3::new(x, 0., 0.)).collect();
        geo
    }

    fn inline(child: GeoData) -> PlacedInstance {
        PlacedInstance {
            position_zup: Vec3::ZERO,
            rotation_euler_zup: Vec3::ZERO,
            scale_zup: Vec3::ONE,
            source: InstanceSource::InlineGeometry(Arc::new(child)),
            attributes: BTreeMap::new(),
        }
    }

    /// Blender's `foreach_real_geometry` runs on every level and joins each result after the
    /// instances already on that level.
    #[test]
    fn real_geometry_is_mapped_at_every_level_after_the_instances() {
        let mut nested = points(&[2.]);
        nested.instances.push(inline(points(&[3., 4.])));
        let mut top = points(&[1.]);
        top.instances.push(inline(nested));
        let mut calls = Vec::new();
        let mapped = top.map_real_geometry(|real| {
            calls.push(real.points.positions.len());
            assert!(real.instances.is_empty());
            let mut out = GeoData::default();
            out.instances.push(inline(real.clone()));
            out
        });
        // Innermost first, then outwards; every call sees only its own real points.
        assert_eq!(calls, [2, 1, 1]);
        assert!(mapped.points.positions.is_empty());
        assert_eq!(mapped.instances.len(), 2);
        let InstanceSource::InlineGeometry(first) = &mapped.instances[0].source else {
            panic!("the old instance stays first");
        };
        // The nested level keeps its old instance, then its new one.
        assert_eq!(first.instances.len(), 2);
    }
}
