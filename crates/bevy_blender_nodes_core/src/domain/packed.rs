//! Packed collection parts: the frames and weights their drivers give them, and their meshes as
//! geometry.
//!
//! The runtime draws a packed part from its uploaded mesh. A caller without a renderer can turn
//! the parts into geometry instead. Both evaluate the drivers here.

use super::{AttrColumn, CollectionEdits, GeoData, InstanceSource, PointTable};
use crate::{primitives::complete_edges, zup_trs_to_mat4};
use bevy_blender_nodes_ir::{
    AttrDomainIr, MeshIr, ObjectTransformDriverIr, PrototypeCollectionIr, PrototypeEntryIr,
    PrototypePartIr, PrototypePivotIr, ShapeKeyDriverIr, TransformChannelIr,
    pack::{AttributeFormatIr, PackedMesh},
};
use bevy_math::{Mat4, Vec3};
use std::{collections::BTreeMap, sync::Arc};
use thiserror::Error;

/// Reads an asset input as a scalar, by its Blender name.
pub type InputLookup<'a> = &'a dyn Fn(&str) -> f32;

/// The matrix of an object after its transform drivers replaced single channels, or `None` if a
/// driver hides it. Local edits apply to the driven frame.
pub fn driven_matrix(
    drivers: &[ObjectTransformDriverIr],
    [mut location, mut rotation, mut scale]: [[f32; 3]; 3],
    edits: Option<&CollectionEdits>,
    lookup: InputLookup<'_>,
) -> Option<Mat4> {
    for driver in drivers {
        let value = driver.expr.eval_with(&driver.variables, lookup);
        let channel = match driver.channel {
            TransformChannelIr::Location => &mut location,
            TransformChannelIr::RotationEuler => &mut rotation,
            TransformChannelIr::Scale => &mut scale,
            TransformChannelIr::HideViewport if value.abs() >= 0.5 => return None,
            TransformChannelIr::HideViewport => continue,
        };
        if let Some(slot) = channel.get_mut(driver.axis as usize) {
            *slot = value;
        }
    }
    let [location, rotation, scale] = [location, rotation, scale].map(Vec3::from_array);
    Some(match edits {
        Some(edits) => edits.apply(location, rotation, scale),
        None => zup_trs_to_mat4(location, rotation, scale),
    })
}

/// [`driven_matrix`] of a packed part in the frame of its collection entry.
pub fn part_matrix(
    part: &PrototypePartIr,
    edits: Option<&CollectionEdits>,
    lookup: InputLookup<'_>,
) -> Option<Mat4> {
    let authored = [
        part.local_translation,
        part.local_rotation_euler,
        part.local_scale,
    ];
    driven_matrix(&part.transform_drivers, authored, edits, lookup)
}

/// The weight a driver gives its shape key, within the range Blender allows by default.
pub fn shape_key_weight(driver: &ShapeKeyDriverIr, lookup: InputLookup<'_>) -> f32 {
    driver
        .expr
        .eval_with(&driver.variables, lookup)
        .clamp(0.0, 1.0)
}

/// Splits local edits between the frame shared by an entry's parts and each part's driven frame.
pub fn entry_matrix(
    placement: Mat4,
    pivot: Option<PrototypePivotIr>,
    edits: Option<&CollectionEdits>,
) -> (Mat4, Option<&CollectionEdits>) {
    let Some(edits) = edits else {
        return (placement, None);
    };
    match pivot {
        Some(PrototypePivotIr::Object) => (placement, Some(edits)),
        Some(PrototypePivotIr::Collection(origin)) => {
            let p = Vec3::from_array(origin);
            let around_origin = edits.apply(p, Vec3::ZERO, Vec3::ONE) * Mat4::from_translation(-p);
            (placement * around_origin, None)
        }
        None => (
            placement * edits.apply(Vec3::ZERO, Vec3::ZERO, Vec3::ONE),
            None,
        ),
    }
}

/// Everything needed to turn packed parts into geometry.
#[derive(Clone, Copy)]
pub struct PackedLibrary<'a> {
    /// The project's packed collections.
    pub collections: &'a BTreeMap<String, PrototypeCollectionIr>,
    /// Original polygons of single objects, where the project has them.
    pub meshes: &'a BTreeMap<String, MeshIr>,
    /// Meshes of the binary pack by `mesh_id`.
    pub packed: &'a BTreeMap<u32, PackedMesh>,
    /// Values of the inputs read by drivers.
    pub lookup: InputLookup<'a>,
}

/// A part refers to a mesh that the binary pack does not hold.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no packed mesh {mesh_id} for `{part}`")]
pub struct MissingPackedMesh {
    /// Object name of the part.
    pub part: String,
    /// The mesh it refers to.
    pub mesh_id: u32,
}

impl GeoData {
    /// A packed mesh as geometry, with its shape keys applied at the given weights.
    ///
    /// The pack holds what the runtime draws: triangles with one vertex for each face corner, and
    /// attributes as floats on those vertices. Vertices are not merged again, because two that
    /// meet in one place can be separate in Blender too.
    #[must_use]
    pub fn from_packed_mesh(
        mesh: &PackedMesh,
        material_index: u16,
        weight: impl Fn(&str) -> f32,
    ) -> Self {
        let mut positions: Vec<Vec3> = mesh.positions.iter().map(|&p| p.into()).collect();
        for key in &mesh.morph_targets {
            let weight = weight(&key.name);
            if weight != 0.0 {
                for (position, &delta) in positions.iter_mut().zip(&key.position_deltas) {
                    *position += Vec3::from_array(delta) * weight;
                }
            }
        }
        let attributes = mesh
            .custom_attributes
            .iter()
            // The exporter's occlusion bake is no attribute of the artist's mesh.
            .filter(|attribute| !attribute.name.starts_with("_bbn_"))
            .map(|attribute| {
                let values = attribute.data.chunks_exact(attribute.format.components());
                let column = match attribute.format {
                    AttributeFormatIr::Float32 => AttrColumn::Float(attribute.data.clone()),
                    AttributeFormatIr::Float32x2 => {
                        AttrColumn::Vec3(values.map(|v| Vec3::new(v[0], v[1], 0.0)).collect())
                    }
                    AttributeFormatIr::Float32x3 => {
                        AttrColumn::Vec3(values.map(Vec3::from_slice).collect())
                    }
                    AttributeFormatIr::Float32x4 => {
                        AttrColumn::Color(values.map(|v| [v[0], v[1], v[2], v[3]]).collect())
                    }
                };
                ((AttrDomainIr::Point, attribute.name.clone()), column)
            })
            .collect();
        let normal = |corner: u32| mesh.normals.get(corner as usize);
        let mut points = PointTable {
            positions,
            normals: mesh.normals.iter().map(|&n| n.into()).collect(),
            attributes,
            face_offsets: (0..=mesh.indices.len() as u32).step_by(3).collect(),
            face_corners: mesh.indices.clone(),
            corner_uvs: mesh
                .indices
                .iter()
                .filter_map(|&corner| mesh.uv0.get(corner as usize).copied())
                .collect(),
            material_slots: vec![material_index],
            face_materials: vec![0; mesh.triangle_count()],
            // A flat face has the same normal in all its corners.
            face_smooth: mesh
                .indices
                .chunks_exact(3)
                .map(|face| {
                    normal(face[0]) != normal(face[1]) || normal(face[1]) != normal(face[2])
                })
                .collect(),
            ..PointTable::default()
        };
        complete_edges(&mut points);
        Self {
            points,
            ..Self::default()
        }
    }

    /// Replaces references to packed collections by the meshes of their parts, posed by their
    /// drivers as in the runtime, so that [`Self::realize_instances`] can realize them.
    ///
    /// Undriven objects whose original polygons are known stay references. Realizing those gives
    /// the polygons of the artist's mesh instead of triangles.
    ///
    /// # Errors
    ///
    /// Returns [`MissingPackedMesh`] for a part whose mesh is not in the pack.
    pub fn unpack_instances(
        mut self,
        library: &PackedLibrary<'_>,
    ) -> Result<Self, MissingPackedMesh> {
        let mut unpacker = Unpacker {
            library,
            entries: Vec::new(),
            inline: BTreeMap::new(),
        };
        unpacker.unpack(&mut self)?;
        Ok(self)
    }
}

/// One converted collection entry with the local edits of the instances that share it.
struct UnpackedEntry<'a> {
    entry: &'a PrototypeEntryIr,
    edits: Option<Arc<CollectionEdits>>,
    geometry: Arc<GeoData>,
}

struct Unpacker<'a> {
    library: &'a PackedLibrary<'a>,
    entries: Vec<UnpackedEntry<'a>>,
    /// Converted inline geometry by the address of its source. Holding on to the source keeps
    /// that address from being used again.
    inline: BTreeMap<*const GeoData, (Arc<GeoData>, Arc<GeoData>)>,
}

impl<'a> Unpacker<'a> {
    fn unpack(&mut self, geometry: &mut GeoData) -> Result<(), MissingPackedMesh> {
        for instance in &mut geometry.instances {
            let unpacked = match &instance.source {
                InstanceSource::InlineGeometry(child) => {
                    if child.instances.is_empty() {
                        continue;
                    }
                    if let Some((_, unpacked)) = self.inline.get(&Arc::as_ptr(child)) {
                        Arc::clone(unpacked)
                    } else {
                        let source = Arc::clone(child);
                        let mut copy = (*source).clone();
                        self.unpack(&mut copy)?;
                        let copy = Arc::new(copy);
                        self.inline
                            .insert(Arc::as_ptr(&source), (source, Arc::clone(&copy)));
                        copy
                    }
                }
                InstanceSource::CollectionEntry { local_edits, .. } => {
                    let Some(entry) = instance.entry(self.library.collections) else {
                        continue;
                    };
                    if self.has_polygons(entry) {
                        continue;
                    }
                    self.entry(entry, local_edits.as_ref())?
                }
            };
            instance.source = InstanceSource::InlineGeometry(unpacked);
        }
        Ok(())
    }

    /// Whether realization can use the artist's own polygons for all of `entry`.
    fn has_polygons(&self, entry: &PrototypeEntryIr) -> bool {
        let undriven = |part: &PrototypePartIr| {
            part.transform_drivers.is_empty() && part.shape_key_drivers.is_empty()
        };
        entry.parts.iter().all(undriven)
            && match entry.pivot {
                Some(PrototypePivotIr::Object) => self.library.meshes.contains_key(&entry.name),
                Some(PrototypePivotIr::Collection(_)) => self
                    .library
                    .collections
                    .get(&entry.name)
                    .is_some_and(|child| child.entries.iter().all(|e| self.has_polygons(e))),
                None => false,
            }
    }

    fn entry(
        &mut self,
        entry: &'a PrototypeEntryIr,
        edits: Option<&Arc<CollectionEdits>>,
    ) -> Result<Arc<GeoData>, MissingPackedMesh> {
        let edit_address = |edits: Option<&Arc<CollectionEdits>>| edits.map(Arc::as_ptr);
        if let Some(known) = self.entries.iter().find(|known| {
            std::ptr::eq(known.entry, entry)
                && edit_address(known.edits.as_ref()) == edit_address(edits)
        }) {
            return Ok(Arc::clone(&known.geometry));
        }
        let lookup = self.library.lookup;
        let (frame, object_edits) =
            entry_matrix(Mat4::IDENTITY, entry.pivot, edits.map(Arc::as_ref));
        let mut parts = Vec::with_capacity(entry.parts.len());
        for part in &entry.parts {
            let Some(matrix) = part_matrix(part, object_edits, lookup) else {
                continue;
            };
            let mesh = self
                .library
                .packed
                .get(&part.mesh_id)
                .ok_or_else(|| MissingPackedMesh {
                    part: part.name.clone(),
                    mesh_id: part.mesh_id,
                })?;
            let weight = |key: &str| {
                let driver = part.shape_key_drivers.iter();
                driver
                    .rev()
                    .find(|driver| driver.shape_key_name == key)
                    .map_or(0.0, |driver| shape_key_weight(driver, lookup))
            };
            let material = u16::try_from(part.material_index).unwrap_or(u16::MAX);
            parts.push(
                GeoData::from_packed_mesh(mesh, material, weight)
                    .transform_geometry_mat4(frame * matrix),
            );
        }
        let geometry = Arc::new(GeoData::join(&parts));
        self.entries.push(UnpackedEntry {
            entry,
            edits: edits.cloned(),
            geometry: Arc::clone(&geometry),
        });
        Ok(geometry)
    }
}
