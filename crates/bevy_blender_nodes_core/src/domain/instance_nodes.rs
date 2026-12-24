//! Instance transforms, references and bounds, and whole-component operations.

use super::{
    AttrDomainIr as Domain, AttrValue, DeleteMode, GeoData, GeometryComponent, InstanceSource,
    PlacedInstance, PointTable,
};
use crate::domain::FieldCtx;
use bevy_blender_nodes_ir::{MeshIr, PrototypeCollectionIr, PrototypePivotIr};
use bevy_math::{Mat4, Vec3};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

type Collections = BTreeMap<String, PrototypeCollectionIr>;

/// What makes two instances share one Blender instance reference.
#[derive(PartialEq, Eq)]
enum Reference<'a> {
    Inline(*const GeoData),
    Entry(Option<&'a str>, i32),
}

fn reference_of<'a>(instance: &'a PlacedInstance, collections: &Collections) -> Reference<'a> {
    match &instance.source {
        InstanceSource::InlineGeometry(geometry) => Reference::Inline(Arc::as_ptr(geometry)),
        InstanceSource::CollectionEntry {
            collection,
            entry_index,
            ..
        } => {
            let count = collection
                .as_ref()
                .and_then(|name| collections.get(name))
                .map_or(0, |c| c.entries.len() as i32);
            let entry = if count == 0 {
                *entry_index
            } else {
                entry_index.rem_euclid(count)
            };
            Reference::Entry(collection.as_deref(), entry)
        }
    }
}

impl GeoData {
    /// Whether a non-empty component of this type is present.
    #[must_use]
    pub fn has_component(&self, which: GeometryComponent) -> bool {
        match which {
            GeometryComponent::Mesh => self.mesh_points().is_some_and(|p| !p.is_empty()),
            GeometryComponent::PointCloud => self.cloud_points().is_some_and(|p| !p.is_empty()),
            GeometryComponent::Curve => self.curves.is_some(),
            GeometryComponent::Instances => !self.instances.is_empty(),
        }
    }

    /// The geometry without one component (`Get Geometry Component` with `Remove`).
    #[must_use]
    pub fn without_component(mut self, which: GeometryComponent) -> Self {
        match which {
            GeometryComponent::Mesh => {
                if !self.points.is_point_cloud {
                    self.points = self.point_cloud.take().map(|p| *p).unwrap_or_default();
                }
            }
            GeometryComponent::PointCloud => {
                if self.points.is_point_cloud {
                    self.points = PointTable::default();
                }
                self.point_cloud = None;
            }
            GeometryComponent::Curve => self.curves = None,
            GeometryComponent::Instances => self.instances.clear(),
        }
        self
    }

    /// One component together with the geometry's bundle.
    #[must_use]
    pub fn take_component(&self, which: GeometryComponent) -> Self {
        let mut result = self.component(which);
        result.bundle.clone_from(&self.bundle);
        result
    }

    /// `GeometryNodeSplitToInstances`. One instance per group ID, in ascending order,
    /// each recording its ID in the instance attribute `id_attribute`.
    #[must_use]
    pub fn split_to_instances(
        &self,
        domain: Domain,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
        group_id: impl Fn(&FieldCtx<'_>, usize) -> i32,
        id_attribute: &str,
    ) -> Self {
        use GeometryComponent::{Curve, Instances, Mesh, PointCloud};
        let components: &[GeometryComponent] = match domain {
            Domain::Point => &[Mesh, PointCloud, Curve],
            Domain::Edge | Domain::Face => &[Mesh],
            Domain::Curve => &[Curve],
            Domain::Instance => &[Instances],
            Domain::Corner => &[],
        };
        let mut groups = BTreeMap::<i32, Vec<Self>>::new();
        for &which in components {
            let part = self.component(which);
            let part_fields = part.fields();
            let ids: Vec<Option<i32>> = (0..part.attribute_domain_len(domain))
                .map(|i| selection(&part_fields, i).then(|| group_id(&part_fields, i)))
                .collect();
            for id in ids.iter().flatten().copied().collect::<BTreeSet<_>>() {
                let group = part
                    .clone()
                    .delete_geometry(domain, DeleteMode::All, |_, i| {
                        ids.get(i) != Some(&Some(id))
                    });
                groups.entry(id).or_default().push(group);
            }
        }
        let instances = groups
            .into_iter()
            .map(|(id, parts)| {
                let source = InstanceSource::InlineGeometry(Arc::new(Self::join(&parts)));
                let mut instance = PlacedInstance::identity(source);
                instance
                    .attributes
                    .insert(id_attribute.to_string(), AttrValue::Int(id));
                instance
            })
            .collect();
        Self {
            instances,
            bundle: self.bundle.clone(),
            ..Self::default()
        }
    }

    /// Transform matrix of top-level instance `i` (`GeometryNodeInstanceTransform`).
    #[must_use]
    pub fn instance_transform(&self, i: usize, collections: &Collections) -> Mat4 {
        self.instances.get(i).map_or(Mat4::IDENTITY, |instance| {
            let (rotation, scale) = instance.rotation_scale_zup(collections);
            Mat4::from_scale_rotation_translation(scale, rotation, instance.origin_zup(collections))
        })
    }

    /// Origin (matrix location) of top-level instance `i`: its `Position` field.
    #[must_use]
    pub fn instance_origin(&self, i: usize, collections: &Collections) -> Vec3 {
        self.instances
            .get(i)
            .map_or(Vec3::ZERO, |instance| instance.origin_zup(collections))
    }

    /// `GeometryNodeSetPosition` on the instance domain: sets the translation of each top-level
    /// instance for which `position` returns a value. Rotation, scale and the referenced
    /// geometry are kept. All targets are read before any instance moves.
    #[must_use]
    pub fn set_instance_positions(
        mut self,
        collections: &Collections,
        position: impl Fn(&FieldCtx<'_>, usize) -> Option<Vec3>,
    ) -> Self {
        let fields = self.fields();
        let targets: Vec<Option<Vec3>> = (0..self.instances.len())
            .map(|i| position(&fields, i))
            .collect();
        for (instance, target) in self.instances.iter_mut().zip(targets) {
            if let Some(target) = target {
                // The matrix location is the origin, which moves one for one with the
                // placement whatever the packed child frame is.
                instance.position_zup += target - instance.origin_zup(collections);
            }
        }
        self
    }

    /// `GeometryNodeSetInstanceTransform`. Instances store no shear, so it is dropped.
    #[must_use]
    pub fn set_instance_transforms(
        mut self,
        collections: &Collections,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
        transform: impl Fn(&FieldCtx<'_>, usize) -> Mat4,
    ) -> Self {
        let fields = self.fields();
        let edits: Vec<Option<Mat4>> = (0..self.instances.len())
            .map(|i| selection(&fields, i).then(|| transform(&fields, i)))
            .collect();
        for (instance, edit) in self.instances.iter_mut().zip(edits) {
            if let Some(matrix) = edit {
                instance.set_transform(matrix, collections);
            }
        }
        self
    }

    /// `(Min, Max)` of the geometry referenced by instance `i`, ignoring nested instances.
    #[must_use]
    pub fn instance_bounds(
        &self,
        i: usize,
        use_radius: bool,
        collections: &Collections,
        meshes: &BTreeMap<String, MeshIr>,
    ) -> (Vec3, Vec3) {
        let Some(instance) = self.instances.get(i) else {
            return Default::default();
        };
        let bounds = match &instance.source {
            InstanceSource::InlineGeometry(geometry) => geometry.bounds(use_radius),
            InstanceSource::CollectionEntry { .. } => instance
                .entry(collections)
                .filter(|e| matches!(e.pivot, Some(PrototypePivotIr::Object)))
                .and_then(|e| meshes.get(&e.name))
                .and_then(|mesh| Self::from_mesh_ir(mesh).bounds(false)),
        };
        bounds.unwrap_or_default()
    }

    /// `Reference Index`: instances of the same source share a number. Collection
    /// entries are numbered in collection order, other sources by first appearance.
    #[must_use]
    pub fn instance_reference_index(&self, i: usize, collections: &Collections) -> i32 {
        let key = |instance| reference_of(instance, collections);
        let mut references: Vec<Reference<'_>> = Vec::new();
        for reference in self.instances.iter().map(key) {
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
        // Keep each collection where it first appears and order its entries.
        let group = |reference: &Reference<'_>| {
            references
                .iter()
                .position(|other| match (reference, other) {
                    (Reference::Entry(a, _), Reference::Entry(b, _)) => a == b,
                    _ => reference == other,
                })
        };
        let order = |reference: &Reference<'_>| match reference {
            Reference::Entry(_, entry) => (group(reference), *entry),
            Reference::Inline(_) => (group(reference), 0),
        };
        let Some(own) = self.instances.get(i).map(key) else {
            return 0;
        };
        let own = order(&own);
        references.iter().filter(|r| order(r) < own).count() as i32
    }
}
