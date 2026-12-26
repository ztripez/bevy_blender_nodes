//! Reconcile root-local identities without replacing unrelated gameplay state.
use super::{
    AssetExtendedMaterial, CompiledNodeAsset, ComputedNodeOutput, Evaluation, LoadedAssetPack,
    ManagedProceduralChild, MaterialBindings, ProceduralAssetRebuilt, ProceduralMeshes,
    quantize_morph, resolve_part_mesh,
};
use bevy::prelude::*;
use bevy_blender_nodes_core::AttrValue;
use std::collections::BTreeMap;

/// Stable within a root for authored integer IDs. Unidentified parts use placement order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ProceduralInstanceId {
    /// Blender id plus the ordinal of this part among placements with that id.
    Authored(i32, usize),
    /// Position in the evaluated output when no integer id is available.
    Slot(usize),
}

/// Generated placement and attributes. Read these values to drive gameplay.
#[derive(Component, Clone, PartialEq, Debug)]
pub struct ProceduralInstance {
    /// Root-local key used to preserve child identity across rebuilds.
    pub id: ProceduralInstanceId,
    /// Source name from the generated scene.
    pub prototype: String,
    /// Propagated attributes from the instance domain.
    pub attributes: BTreeMap<String, AttrValue>,
    /// Unmodified local transform.
    pub transform: Transform,
    /// Unmodified visibility.
    pub visibility: Visibility,
}

/// Gameplay-owned local values. Removing the component restores the current generated pose.
#[derive(Component, Default, Clone, Debug)]
pub struct ProceduralOverride {
    /// Replace the generated local transform.
    pub transform: Option<Transform>,
    /// Replace the generated visibility.
    pub visibility: Option<Visibility>,
}

#[derive(Component, Default)]
pub(super) struct PartEntities(pub BTreeMap<ProceduralInstanceId, (usize, Entity)>);

#[allow(clippy::type_complexity)]
pub(super) fn sync_overrides(
    changed: Query<Entity, Or<(Changed<ProceduralInstance>, Changed<ProceduralOverride>)>>,
    mut poses: Query<(
        &ProceduralInstance,
        Option<&ProceduralOverride>,
        &mut Transform,
        &mut Visibility,
    )>,
    mut removed: RemovedComponents<ProceduralOverride>,
) {
    for entity in changed.iter().chain(removed.read()) {
        let Ok((base, edits, mut transform, mut visibility)) = poses.get_mut(entity) else {
            continue;
        };
        transform.set_if_neq(edits.and_then(|x| x.transform).unwrap_or(base.transform));
        visibility.set_if_neq(edits.and_then(|x| x.visibility).unwrap_or(base.visibility));
    }
}

#[allow(
    clippy::type_complexity,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)]
pub(super) fn reconcile<A: CompiledNodeAsset>(
    mut commands: Commands,
    mut roots: Query<
        (
            Entity,
            &mut Evaluation<A>,
            &ProceduralMeshes,
            &MaterialBindings<A>,
            &mut PartEntities,
            &mut ComputedNodeOutput,
        ),
        Changed<Evaluation<A>>,
    >,
    pack: Res<LoadedAssetPack<A>>,
    mut children: Query<(
        &mut ManagedProceduralChild,
        &mut ProceduralInstance,
        Option<&Mesh3d>,
        Option<&MeshMaterial3d<AssetExtendedMaterial<A>>>,
    )>,
) {
    for (root, mut pending, meshes, materials, mut entities, mut output) in &mut roots {
        let Some(scene) = pending.bypass_change_detection().scene.take() else {
            continue;
        };
        let mut old = std::mem::take(&mut entities.0);
        let mut occurrences = BTreeMap::new();
        let mut visible = 0;
        let mut triangles = 0;
        for (slot, part) in scene.placed_parts.iter().enumerate() {
            let id = if let Some(AttrValue::Int(value)) = part.instance_attributes.get("id") {
                let ordinal = occurrences.entry(*value).or_insert(0);
                let key = ProceduralInstanceId::Authored(*value, *ordinal);
                *ordinal += 1;
                key
            } else {
                ProceduralInstanceId::Slot(slot)
            };
            let (mesh, count) = resolve_part_mesh::<A>(part.mesh_source, &pack, &meshes.handles);
            let mesh = mesh.filter(|h| *h != Handle::default());
            let material = mesh.as_ref().and_then(|_| {
                materials
                    .0
                    .get(&(part.material_index, quantize_morph(part.morph_weights)))
            });
            let meta = ManagedProceduralChild {
                part_slot: slot,
                material_index: part.material_index,
                triangle_count: count,
            };
            let instance = ProceduralInstance {
                id,
                prototype: part.name.clone(),
                attributes: part.instance_attributes.clone(),
                transform: part.transform,
                visibility: part.visibility,
            };
            if part.visibility != Visibility::Hidden {
                visible += 1;
                triangles += count;
            }
            let entity = if let Some((_, child)) = old.remove(&id)
                && let Ok((mut prior, mut base, old_mesh, old_material)) = children.get_mut(child)
            {
                prior.set_if_neq(meta);
                base.set_if_neq(instance);
                if old_mesh.map(|m| &m.0) != mesh.as_ref() {
                    if let Some(handle) = mesh {
                        commands.entity(child).insert(Mesh3d(handle));
                    } else {
                        commands.entity(child).remove::<Mesh3d>();
                    }
                }
                if old_material.map(|m| &m.0) != material {
                    if let Some(handle) = material {
                        commands
                            .entity(child)
                            .insert(MeshMaterial3d(handle.clone()));
                    } else {
                        commands
                            .entity(child)
                            .remove::<MeshMaterial3d<AssetExtendedMaterial<A>>>();
                    }
                }
                child
            } else {
                let mut child = commands.spawn((
                    ChildOf(root),
                    meta,
                    instance,
                    part.transform,
                    part.visibility,
                ));
                if let Some(handle) = mesh {
                    child.insert(Mesh3d(handle));
                }
                if let Some(handle) = material {
                    child.insert(MeshMaterial3d(handle.clone()));
                }
                child.id()
            };
            entities.0.insert(id, (slot, entity));
        }
        for (_, child) in old.into_values() {
            if children.contains(child) {
                commands.entity(child).despawn();
            }
        }
        output.placed_parts = scene.placed_parts;
        output.output_geo = scene.output_geo;
        output.active_part_entities = visible;
        output.active_triangles = triangles;
        output.dynamic_eval_us = pending.dynamic_us;
        if let Some(creation_eval_us) = pending.creation_us {
            output.generation_count += 1;
            output.creation_eval_us = creation_eval_us;
            commands.trigger(ProceduralAssetRebuilt {
                entity: root,
                part_count: output.placed_parts.len(),
                active_triangles: triangles,
                creation_eval_us,
            });
        }
    }
}
