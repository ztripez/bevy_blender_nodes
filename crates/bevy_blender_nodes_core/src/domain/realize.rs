//! Realize references one level at a time, keeping deeper instances and their local frames.

use super::components::{Member, Placement};
use super::{AttrColumn, AttrDomainIr, AttrValue, Frame, GeoData, InstanceSource, PlacedInstance};
use crate::{euler_xyz_to_mat3, quat_to_euler_xyz};
use bevy_blender_nodes_ir::{MeshIr, PrototypeCollectionIr, PrototypeEntryIr, PrototypePivotIr};
use bevy_math::{Mat4, Vec3};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

type Collections = BTreeMap<String, PrototypeCollectionIr>;

struct Sources<'a> {
    collections: &'a Collections,
    meshes: &'a BTreeMap<String, MeshIr>,
    /// Packed objects converted so far, each once per operation.
    objects: RefCell<BTreeMap<&'a str, Arc<GeoData>>>,
}

/// The contents of one instance on their way into the result.
enum Shape {
    Owned(GeoData),
    /// Shared points and faces that are copied straight into the join.
    Placed {
        source: Arc<GeoData>,
        frames: [Option<Frame>; 2],
        attributes: BTreeMap<String, AttrValue>,
    },
}

impl Shape {
    fn member(&self) -> Member<'_> {
        match self {
            Self::Owned(geometry) => Member {
                geometry,
                placement: None,
            },
            Self::Placed {
                source,
                frames,
                attributes,
            } => Member {
                geometry: source,
                placement: Some(Placement {
                    frames: *frames,
                    attributes,
                }),
            },
        }
    }
}

// Source identity excludes the placement, edits and per-instance attributes.
// An object and a collection may have the same Blender name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Prototype<'a> {
    Inline(*const GeoData),
    Object(&'a str),
    Collection(&'a str),
}

type EditableCache<'a> = BTreeMap<Prototype<'a>, Option<Arc<GeoData>>>;

impl GeoData {
    /// Makes static packed meshes editable without realizing any instances.
    ///
    /// Each distinct source is converted once per call. Repeated placements
    /// retain separate frames and attributes but share the same inline geometry.
    /// The compiler checks for complete, undriven sources before calling this.
    /// Unavailable references supplied by direct callers remain packed.
    #[must_use]
    pub fn editable_instances(
        mut self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        meshes: &BTreeMap<String, MeshIr>,
    ) -> Self {
        let sources = Sources::new(collections, meshes);
        let mut cache = EditableCache::new();
        for instance in &mut self.instances {
            sources.make_editable(instance, &mut cache);
        }
        self
    }

    /// Realize all inline geometry while keeping references to external collections intact.
    #[must_use]
    pub fn realize_inline_instances(self) -> Self {
        let (collections, meshes) = (BTreeMap::new(), BTreeMap::new());
        Sources::new(&collections, &meshes).expand(self, &|_| usize::MAX)
    }

    /// Evaluate the depth field once per original instance. `None` realizes every
    /// level and a nonpositive depth keeps the instance. New children inherit the
    /// remaining depth, never a new evaluation of the parent's fields.
    ///
    /// Meshes use their original polygons, not split render vertices. Unavailable
    /// external references stay packed. The compiler checks source availability
    /// for each reachable level before it emits a call to this method.
    #[must_use]
    pub fn realize_instances(
        self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        meshes: &BTreeMap<String, MeshIr>,
        depth: impl Fn(usize) -> Option<i32>,
    ) -> Self {
        Sources::new(collections, meshes).expand(self, &|index| {
            depth(index).map_or(usize::MAX, |v| v.max(0) as usize)
        })
    }

    fn inherit(&mut self, attrs: &BTreeMap<String, AttrValue>) {
        for child in &mut self.instances {
            for (name, value) in attrs {
                child.attributes.entry(name.clone()).or_insert(*value);
            }
        }
        for table in self.point_tables_mut() {
            let count = table.len();
            if count == 0 {
                continue;
            }
            for (name, value) in attrs {
                if let Some(&(domain, _)) = table.attributes.keys().find(|(_, k)| k == name) {
                    // The instance attribute lands on the point domain, which outranks the
                    // edge and face domains (`attribute_domain_highest_priority`); the mesh's
                    // own values still win, read on the point domain.
                    if matches!(domain, AttrDomainIr::Edge | AttrDomainIr::Face)
                        && let Some((_, col)) =
                            table.attributes_adapted_to_points(|k| k == name).pop()
                    {
                        table.attributes.remove(&(domain, name.clone()));
                        table
                            .attributes
                            .insert((AttrDomainIr::Point, name.clone()), col);
                    }
                    continue;
                }
                table.attributes.insert(
                    (AttrDomainIr::Point, name.clone()),
                    AttrColumn::filled(*value, count),
                );
            }
        }
    }
}

impl PlacedInstance {
    pub(super) fn entry<'a>(&self, collections: &'a Collections) -> Option<&'a PrototypeEntryIr> {
        let InstanceSource::CollectionEntry {
            collection,
            entry_index,
            ..
        } = &self.source
        else {
            return None;
        };
        let entries = &collections.get(collection.as_ref()?)?.entries;
        (!entries.is_empty())
            .then(|| &entries[entry_index.rem_euclid(entries.len() as i32) as usize])
    }

    // Child collections have their own offset, while a direct mesh uses the
    // object's frame. Material slots on a single mesh all share that frame.
    fn local_frame(&self, entry: &PrototypeEntryIr) -> Option<(Vec3, Vec3, Vec3)> {
        let (p, r, s) = match entry.pivot? {
            PrototypePivotIr::Collection(origin) => {
                (Vec3::from_array(origin), Vec3::ZERO, Vec3::ONE)
            }
            PrototypePivotIr::Object => {
                let part = entry.parts.first()?;
                (
                    Vec3::from_array(part.local_translation),
                    Vec3::from_array(part.local_rotation_euler),
                    Vec3::from_array(part.local_scale),
                )
            }
        };
        if let InstanceSource::CollectionEntry {
            local_edits: Some(edits),
            ..
        } = &self.source
        {
            let (p, q, s) = edits.components(p, r, s);
            return Some((p, quat_to_euler_xyz(q), s));
        }
        Some((p, r, s))
    }

    fn fold_local_frame(&mut self, local: (Vec3, Vec3, Vec3)) {
        let outer = (self.position_zup, self.rotation_euler_zup, self.scale_zup);
        (self.position_zup, self.rotation_euler_zup, self.scale_zup) = local;
        self.place_in(outer.0, outer.1, outer.2);
    }

    pub(super) fn clear_packed_mesh(&mut self, collections: &Collections) {
        if let Some(frame) = self.entry(collections).and_then(|e| self.local_frame(e)) {
            self.fold_local_frame(frame);
        }
        self.source = InstanceSource::InlineGeometry(Arc::default());
    }

    /// Rotation and signed scale of the instance including its packed child transform.
    /// Blender assigns the determinant sign to all three scale components.
    pub fn rotation_scale_zup(
        &self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
    ) -> (bevy_math::Quat, Vec3) {
        let mut basis = euler_xyz_to_mat3(self.rotation_euler_zup)
            * bevy_math::Mat3::from_diagonal(self.scale_zup);
        if let Some((_, rotation, scale)) =
            self.entry(collections).and_then(|e| self.local_frame(e))
        {
            basis *= euler_xyz_to_mat3(rotation) * bevy_math::Mat3::from_diagonal(scale);
        }
        rotation_and_scale(basis)
    }

    /// Makes the instance's full transform equal `matrix`, apart from shear.
    pub(super) fn set_transform(&mut self, matrix: Mat4, collections: &Collections) {
        let local = self
            .entry(collections)
            .and_then(|e| self.local_frame(e))
            .map(|(p, r, s)| {
                Mat4::from_translation(p)
                    * Mat4::from_mat3(euler_xyz_to_mat3(r))
                    * Mat4::from_scale(s)
            })
            .filter(|local| local.determinant() != 0.0);
        let placement = local.map_or(matrix, |local| matrix * local.inverse());
        let (rotation, scale) = rotation_and_scale(bevy_math::Mat3::from_mat4(placement));
        self.position_zup = placement.w_axis.truncate();
        self.rotation_euler_zup = quat_to_euler_xyz(rotation);
        self.scale_zup = scale;
    }

    /// Position of this instance's origin including the packed child frame.
    pub fn origin_zup(&self, collections: &BTreeMap<String, PrototypeCollectionIr>) -> Vec3 {
        let Some((origin, _, _)) = self.entry(collections).and_then(|e| self.local_frame(e)) else {
            return self.position_zup;
        };
        self.position_zup + euler_xyz_to_mat3(self.rotation_euler_zup) * (origin * self.scale_zup)
    }
}

/// Splits a shear-free basis. Blender gives the determinant sign to every scale.
fn rotation_and_scale(basis: bevy_math::Mat3) -> (bevy_math::Quat, Vec3) {
    let sign = if basis.determinant() < 0.0 { -1. } else { 1. };
    let scale = sign
        * Vec3::new(
            basis.x_axis.length(),
            basis.y_axis.length(),
            basis.z_axis.length(),
        );
    let rotation = if scale.abs().min_element() == 0. {
        bevy_math::Quat::IDENTITY
    } else {
        bevy_math::Quat::from_mat3(&(basis * bevy_math::Mat3::from_diagonal(scale.recip())))
            .normalize()
    };
    (rotation, scale)
}

impl<'a> Sources<'a> {
    fn new(collections: &'a Collections, meshes: &'a BTreeMap<String, MeshIr>) -> Self {
        Self {
            collections,
            meshes,
            objects: RefCell::default(),
        }
    }

    /// The packed object `name` as geometry.
    fn object(&self, name: &str) -> Option<Arc<GeoData>> {
        let (name, mesh) = self.meshes.get_key_value(name)?;
        let mut objects = self.objects.borrow_mut();
        let geometry = objects
            .entry(name)
            .or_insert_with(|| Arc::new(GeoData::from_mesh_ir(mesh)));
        Some(Arc::clone(geometry))
    }

    /// The contents of `instance` and their frame, when they can be placed while joining: points
    /// and faces only, without an attribute that the instance would move to another domain.
    fn direct(&self, instance: &PlacedInstance) -> Option<(Arc<GeoData>, Option<Frame>)> {
        let (source, frame) = match &instance.source {
            InstanceSource::InlineGeometry(geo) => (Arc::clone(geo), None),
            InstanceSource::CollectionEntry { .. } => {
                let entry = instance.entry(self.collections)?;
                let (position, rotation, scale) = instance.local_frame(entry)?;
                if entry.pivot != Some(PrototypePivotIr::Object) {
                    return None;
                }
                let frame = Frame::new(position, rotation, scale);
                (self.object(&entry.name)?, Some(frame))
            }
        };
        let points_only = source.instances.is_empty()
            && source.curves.is_none()
            && source.named_grids.is_empty()
            && source.bundle.is_none();
        let keeps_domains = source.point_tables().all(|table| {
            !table.attributes.keys().any(|(domain, name)| {
                matches!(domain, AttrDomainIr::Edge | AttrDomainIr::Face)
                    && instance.attributes.contains_key(name)
            })
        });
        (points_only && keeps_domains).then_some((source, frame))
    }

    fn make_editable(&self, instance: &mut PlacedInstance, cache: &mut EditableCache<'a>) {
        let (key, frame) = match &instance.source {
            InstanceSource::InlineGeometry(child) => {
                if child.instances.is_empty() {
                    return;
                }
                (Prototype::Inline(Arc::as_ptr(child)), None)
            }
            InstanceSource::CollectionEntry { .. } => {
                let Some(entry) = instance.entry(self.collections) else {
                    return;
                };
                let Some(frame) = instance.local_frame(entry) else {
                    return;
                };
                let key = match entry.pivot {
                    Some(PrototypePivotIr::Collection(_)) => Prototype::Collection(&entry.name),
                    Some(PrototypePivotIr::Object) => Prototype::Object(&entry.name),
                    None => return,
                };
                (key, Some(frame))
            }
        };
        let source = if let Some(cached) = cache.get(&key) {
            // A missing value marks an in-progress reference in a cyclic input.
            let Some(source) = cached else { return };
            Arc::clone(source)
        } else {
            let mut geometry = match key {
                Prototype::Object(name) => {
                    let Some(mesh) = self.meshes.get(name) else {
                        return;
                    };
                    GeoData::from_mesh_ir(mesh)
                }
                Prototype::Collection(name) => {
                    let Some(child) = self.collections.get(name) else {
                        return;
                    };
                    GeoData::from_collection(name, child.entries.len(), true)
                }
                Prototype::Inline(_) => {
                    let InstanceSource::InlineGeometry(child) = &instance.source else {
                        return;
                    };
                    (**child).clone()
                }
            };
            cache.insert(key, None);
            for child in &mut geometry.instances {
                self.make_editable(child, cache);
            }
            let source = Arc::new(geometry);
            cache.insert(key, Some(Arc::clone(&source)));
            source
        };
        if let Some(frame) = frame {
            instance.fold_local_frame(frame);
        }
        instance.source = InstanceSource::InlineGeometry(source);
    }

    fn expand(&self, mut output: GeoData, depth: &dyn Fn(usize) -> usize) -> GeoData {
        let mut shapes = Vec::new();
        let mut promoted = Vec::new();
        for (i, instance) in std::mem::take(&mut output.instances)
            .into_iter()
            .enumerate()
        {
            let levels = depth(i);
            if levels > 0
                && let Some((source, local)) = self.direct(&instance)
            {
                if !source.points.is_empty() || source.point_cloud.is_some() {
                    let placed = Frame::new(
                        instance.position_zup,
                        instance.rotation_euler_zup,
                        instance.scale_zup,
                    );
                    shapes.push(Shape::Placed {
                        source,
                        frames: [local, Some(placed)],
                        attributes: instance.attributes,
                    });
                }
                continue;
            }
            let Some(mut contents) = levels
                .checked_sub(1)
                .and_then(|n| self.contents(&instance, n))
            else {
                output.instances.push(instance);
                continue;
            };
            contents = contents.transform_geometry(
                instance.position_zup,
                instance.rotation_euler_zup,
                instance.scale_zup,
            );
            promoted.append(&mut contents.instances);
            if !contents.points.is_empty()
                || contents.point_cloud.is_some()
                || contents.curves.is_some()
            {
                shapes.push(Shape::Owned(contents));
            }
        }
        // Blender keeps the unselected (including depth-zero) instances first.
        output.instances.append(&mut promoted);
        if shapes.is_empty() {
            return output;
        }
        // A chain of single-child wrappers needs no mesh copies between levels.
        if output.points.is_empty()
            && output.point_cloud.is_none()
            && output.curves.is_none()
            && let [shape] = shapes.as_mut_slice()
        {
            let mut shape = match shape {
                Shape::Owned(geometry) => std::mem::take(geometry),
                Shape::Placed { .. } => GeoData::join_members(&[shape.member()]),
            };
            output.points = std::mem::take(&mut shape.points);
            output.point_cloud = shape.point_cloud.take();
            output.curves = shape.curves.take();
            return output;
        }
        shapes.insert(0, Shape::Owned(output));
        let members: Vec<_> = shapes.iter().map(Shape::member).collect();
        GeoData::join_members(&members)
    }

    fn contents(&self, instance: &PlacedInstance, remaining: usize) -> Option<GeoData> {
        let descend = |mut geo: GeoData| {
            // Resolve inherited values before joining siblings. Otherwise one
            // child's override would zero-fill that attribute on the others.
            geo.inherit(&instance.attributes);
            if remaining == 0 || geo.instances.is_empty() {
                geo
            } else {
                self.expand(geo, &|_| remaining)
            }
        };
        if let InstanceSource::InlineGeometry(geo) = &instance.source {
            return Some(descend((**geo).clone()));
        }
        let entry = instance.entry(self.collections)?;
        let (position, rotation, scale) = instance.local_frame(entry)?;
        let geo = match entry.pivot? {
            PrototypePivotIr::Collection(_) => {
                let child = self.collections.get(&entry.name)?;
                GeoData::from_collection(&entry.name, child.entries.len(), true)
            }
            PrototypePivotIr::Object => Arc::unwrap_or_clone(self.object(&entry.name)?),
        };
        Some(descend(geo).transform_geometry(position, rotation, scale))
    }
}
