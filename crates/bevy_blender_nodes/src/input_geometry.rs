//! Geometry that a game gives an asset in place of the exported object's own mesh.

use bevy::ecs::component::Component;
use bevy_blender_nodes_core::GeoData;
use bevy_blender_nodes_ir::{InvalidMesh, MeshIr};
use std::{fmt, sync::Arc};

/// The geometry that enters an asset's node graph at its Group Input. Belongs on the asset's root
/// entity, so that each entity can have its own.
///
/// Without this component, or with its default value, an asset uses the mesh of the Blender object
/// it was exported from. Inserting, replacing, changing or removing the component evaluates the
/// nodes that depend on it again, in the entity's [`RebuildMode`](crate::RebuildMode).
///
/// Clones share the geometry, so one value can go on many entities. A new value starts a rebuild
/// even when its geometry equals the old one: keep the value while the geometry stays the same.
#[derive(Component, Clone, Debug, Default)]
pub struct ProceduralInputGeometry(Option<Arc<GeoData>>);

impl ProceduralInputGeometry {
    /// Uses `mesh`, in the units and axes of Blender: metres in object space, with Z up.
    ///
    /// Node graphs read the attributes of `mesh` by name. Leave out `material_slots`, and
    /// `face_materials` counts the asset's materials from 1, where 0 stands for no material. With
    /// slots, it counts the slots from 0. Without `shade_smooth`, faces are flat.
    ///
    /// # Errors
    ///
    /// Returns the first rule of [`MeshIr::validate`] that the mesh breaks.
    pub fn from_mesh_ir(mesh: &MeshIr) -> Result<Self, InvalidMesh> {
        mesh.validate()?;
        Ok(Self(Some(Arc::new(GeoData::from_mesh_ir(mesh)))))
    }

    /// Uses `geometry`, which can hold a mesh, points, curves and volumes. It must be well formed,
    /// as the result of an evaluation is: only its instances are checked.
    ///
    /// # Errors
    ///
    /// Refuses geometry with instances, because a compiled graph expects none at its input. Turn
    /// them into a mesh first.
    pub fn from_geometry(geometry: impl Into<Arc<GeoData>>) -> Result<Self, InputHasInstances> {
        let geometry = geometry.into();
        match geometry.instances.len() {
            0 => Ok(Self(Some(geometry))),
            count => Err(InputHasInstances(count)),
        }
    }

    /// The geometry, or `None` when the asset uses the mesh it was exported with.
    pub const fn geometry(&self) -> Option<&Arc<GeoData>> {
        self.0.as_ref()
    }

    /// Whether both hold the same shared geometry, or none. Does not compare its contents.
    pub fn shares_with(&self, other: &Self) -> bool {
        self.0.as_ref().map(Arc::as_ptr) == other.0.as_ref().map(Arc::as_ptr)
    }
}

/// Why [`ProceduralInputGeometry::from_geometry`] refuses a geometry: it has this many instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputHasInstances(pub usize);

impl fmt::Display for InputHasInstances {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the input geometry has {} instance(s)", self.0)
    }
}

impl std::error::Error for InputHasInstances {}
