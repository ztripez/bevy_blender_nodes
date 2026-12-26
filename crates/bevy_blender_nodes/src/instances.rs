//! The child entities of an asset: one for each part, matched by identity from one evaluation to
//! the next, so that they keep what a game attaches to them.

use crate::{
    pack::{EvaluatedPartInstance, LoadedAssetPack},
    present::{
        AssetExtendedMaterial, MaterialBindings, PendingScene, ProceduralMeshes, ReadyScene,
        material_key, part_mesh,
    },
    runtime::{CompiledNodeAsset, ComputedNodeOutput, ProceduralAssetRebuilt},
};
use bevy::prelude::*;
use bevy_blender_nodes_core::AttrValue;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

/// Names a part within its asset. The part's child entity stays the same as long as evaluations
/// produce a part with this identity.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ProceduralInstanceId {
    /// The part's id or name.
    pub key: ProceduralInstanceKey,
    /// Counts the parts with the same key, from 0, in the order in which the graph places them.
    pub ordinal: usize,
}

/// What a [`ProceduralInstanceId`] is made from.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum ProceduralInstanceKey {
    /// The integer instance attribute `id`, as Blender's Set ID node and the point distribution
    /// nodes write it.
    Authored(i32),
    /// The name of the part, when its instance has no such attribute.
    Part(Arc<str>),
}

impl ProceduralInstanceId {
    /// The first part with this `id`, or else with this `name`.
    pub fn first(name: Arc<str>, id: Option<i32>) -> Self {
        Self {
            key: id.map_or(ProceduralInstanceKey::Part(name), |id| {
                ProceduralInstanceKey::Authored(id)
            }),
            ordinal: 0,
        }
    }

    /// The identity of a part, before [`Self::number`].
    pub(crate) fn of(name: &Arc<str>, attributes: &BTreeMap<String, AttrValue>) -> Self {
        let id = match attributes.get("id") {
            Some(AttrValue::Int(id)) => Some(*id),
            _ => None,
        };
        Self::first(Arc::clone(name), id)
    }

    /// Sets the ordinals of all parts of an asset, so that every identity occurs once.
    pub fn number(parts: &mut [EvaluatedPartInstance]) {
        let mut seen: HashMap<ProceduralInstanceKey, usize> = HashMap::new();
        for part in parts {
            let count = seen.entry(part.id.key.clone()).or_default();
            part.id.ordinal = *count;
            *count += 1;
        }
    }
}

/// Marks the child entity of a part, which [`CompiledNodePlugin`](crate::CompiledNodePlugin)
/// manages.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagedProceduralChild {
    /// Zero-based index into [`ComputedNodeOutput::placed_parts`].
    pub part_slot: usize,
    /// Active material index.
    pub material_index: u32,
    /// Active mesh triangle count.
    pub triangle_count: usize,
}

/// What the graph says about a part, on the part's child entity. The plugin writes it, for a game
/// to read: change the pose with [`ProceduralOverride`] instead.
#[derive(Component, Clone, PartialEq, Debug)]
pub struct ProceduralInstance {
    /// Tells the part from the others of the same asset.
    pub id: ProceduralInstanceId,
    /// Name of the part. For an object of a collection, this is the name of the object.
    pub name: Arc<str>,
    /// Attributes of the instance that placed the part.
    pub attributes: Arc<BTreeMap<String, AttrValue>>,
    /// The generated transform, relative to the root.
    pub transform: Transform,
    /// The generated visibility.
    pub visibility: Visibility,
}

/// Replaces the pose of a part, on the part's child entity. It stays in place when the asset is
/// evaluated again. Fields that are `None`, and removing the component, give the generated values
/// back.
#[derive(Component, Reflect, Default, Clone, Copy, Debug, PartialEq)]
#[reflect(Component, Default, no_auto_register)]
pub struct ProceduralOverride {
    /// Transform relative to the root.
    pub transform: Option<Transform>,
    /// Visibility of the part.
    pub visibility: Option<Visibility>,
}

/// Gives parts their overridden or generated pose, whenever one of the two changed.
#[allow(clippy::type_complexity)]
pub(crate) fn pose_instances(
    changed: Query<Entity, Or<(Changed<ProceduralInstance>, Changed<ProceduralOverride>)>>,
    mut released: RemovedComponents<ProceduralOverride>,
    mut parts: Query<(
        &ProceduralInstance,
        Option<&ProceduralOverride>,
        &mut Transform,
        &mut Visibility,
    )>,
) {
    for entity in changed.iter().chain(released.read()) {
        if let Ok((part, edits, mut transform, mut visibility)) = parts.get_mut(entity) {
            let edits = edits.copied().unwrap_or_default();
            transform.set_if_neq(edits.transform.unwrap_or(part.transform));
            visibility.set_if_neq(edits.visibility.unwrap_or(part.visibility));
        }
    }
}

type Child<A> = (
    &'static mut ManagedProceduralChild,
    &'static mut ProceduralInstance,
    Option<&'static mut Mesh3d>,
    Option<&'static mut MeshMaterial3d<AssetExtendedMaterial<A>>>,
);

/// Matches the parts of new scenes with the children of their assets.
#[allow(clippy::type_complexity, clippy::needless_pass_by_value)]
pub(crate) fn reconcile_children<A: CompiledNodeAsset>(
    mut commands: Commands,
    mut roots: Query<
        (
            Entity,
            &mut PendingScene<A>,
            &ProceduralMeshes,
            &MaterialBindings<A>,
            &mut ComputedNodeOutput,
            Option<&Children>,
        ),
        Changed<PendingScene<A>>,
    >,
    pack: Res<LoadedAssetPack<A>>,
    mut managed: Query<Child<A>>,
) {
    for (root, mut pending, meshes, materials, mut output, children) in &mut roots {
        let Some(scene) = pending.bypass_change_detection().0.take() else {
            continue;
        };
        let mut existing: HashMap<ProceduralInstanceId, Entity> = children
            .into_iter()
            .flat_map(RelationshipTarget::iter)
            .filter_map(|child| Some((managed.get(child).ok()?.1.id.clone(), child)))
            .collect();
        let mut active = 0;
        let mut active_triangles = 0;
        for (part_slot, part) in scene.placed_parts.iter().enumerate() {
            let (mesh, triangle_count) = part_mesh(part.mesh_source, &pack, meshes);
            let material = materials.handles.get(&material_key(part));
            let mesh = mesh.map(Mesh3d);
            let material = material
                .filter(|_| mesh.is_some())
                .map(|handle| MeshMaterial3d(handle.clone()));
            if part.visibility != Visibility::Hidden {
                active += 1;
                active_triangles += triangle_count;
            }
            let meta = ManagedProceduralChild {
                part_slot,
                material_index: part.material_index,
                triangle_count,
            };
            let instance = ProceduralInstance {
                id: part.id.clone(),
                name: Arc::clone(&part.name),
                attributes: Arc::clone(&part.instance_attributes),
                transform: part.transform,
                visibility: part.visibility,
            };
            if let Some(child) = existing.remove(&part.id)
                && let Ok((mut old_meta, mut old_instance, old_mesh, old_material)) =
                    managed.get_mut(child)
            {
                old_meta.set_if_neq(meta);
                old_instance.set_if_neq(instance);
                replace(&mut commands, child, old_mesh, mesh);
                replace(&mut commands, child, old_material, material);
            } else {
                let mut child = commands.spawn((
                    ChildOf(root),
                    meta,
                    instance,
                    part.transform,
                    part.visibility,
                ));
                if let Some(mesh) = mesh {
                    child.insert(mesh);
                }
                if let Some(material) = material {
                    child.insert(material);
                }
            }
        }
        for child in existing.into_values() {
            commands.entity(child).try_despawn();
        }
        show_output(
            &mut commands,
            root,
            &mut output,
            scene,
            [active, active_triangles],
        );
    }
}

/// Sets, adds or removes component `C` of `entity`, and leaves an equal one unchanged.
fn replace<C: Component<Mutability = bevy::ecs::component::Mutable> + PartialEq>(
    commands: &mut Commands,
    entity: Entity,
    old: Option<Mut<C>>,
    new: Option<C>,
) {
    match (old, new) {
        (Some(mut old), Some(new)) => {
            old.set_if_neq(new);
        }
        (None, Some(new)) => {
            commands.entity(entity).try_insert(new);
        }
        (Some(_), None) => {
            commands.entity(entity).try_remove::<C>();
        }
        (None, None) => {}
    }
}

fn show_output(
    commands: &mut Commands,
    root: Entity,
    output: &mut ComputedNodeOutput,
    scene: ReadyScene,
    [active_part_entities, active_triangles]: [usize; 2],
) {
    let part_count = scene.placed_parts.len();
    output.placed_parts = scene.placed_parts;
    output.output_geo = scene.output_geo;
    output.active_part_entities = active_part_entities;
    output.active_triangles = active_triangles;
    output.dynamic_eval_us = scene.dynamic_us;
    if let Some(creation_eval_us) = scene.creation_us {
        output.creation_eval_us = creation_eval_us;
        output.generation_count += 1;
        commands.trigger(ProceduralAssetRebuilt {
            entity: root,
            part_count,
            active_triangles,
            creation_eval_us,
        });
    }
}
