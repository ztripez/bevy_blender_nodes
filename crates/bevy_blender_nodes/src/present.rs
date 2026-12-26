//! From a finished evaluation to mesh, material and visibility assets.

use crate::{
    graph::GraphState,
    instances::ManagedProceduralChild,
    pack::{EvaluatedMeshSource, EvaluatedPartInstance, LoadedAssetPack},
    runtime::{CompiledNodeAsset, ComputedNodeOutput},
};
use bevy::{
    asset::{Assets, Handle},
    mesh::{Mesh, MeshTag},
    pbr::{ExtendedMaterial, StandardMaterial},
    prelude::*,
};
use bevy_blender_nodes_core::GeoData;
use bevy_math::Mat3A;
use std::{
    collections::{BTreeMap, BTreeSet},
    marker::PhantomData,
    sync::Arc,
};

pub(crate) type AssetExtendedMaterial<A> =
    ExtendedMaterial<StandardMaterial, <A as CompiledNodeAsset>::MaterialExt>;

/// Material slot and quantized morph weights. Parts with the same key share a material.
pub(crate) type MaterialKey = (u32, [u32; 4]);

/// What an evaluation produced, ready to be shown.
pub(crate) struct ReadyScene {
    /// Meshes to upload and their triangle counts, indexed by
    /// [`EvaluatedMeshSource::ProceduralMesh`]. `None` keeps the mesh that is on show, or stands
    /// for no mesh in an app without a mesh store.
    pub meshes: Vec<(Option<Mesh>, usize)>,
    pub placed_parts: Vec<EvaluatedPartInstance>,
    pub output_geo: Arc<GeoData>,
    pub creation_us: Option<u128>,
    pub dynamic_us: u128,
}

/// Passes a [`ReadyScene`] through the systems of a frame.
#[derive(Component)]
pub(crate) struct PendingScene<A: CompiledNodeAsset>(
    pub Option<ReadyScene>,
    PhantomData<fn() -> A>,
);

impl<A: CompiledNodeAsset> Default for PendingScene<A> {
    fn default() -> Self {
        Self(None, PhantomData)
    }
}

/// The uploaded procedural meshes of an asset and their triangle counts.
#[derive(Component, Default)]
pub(crate) struct ProceduralMeshes(pub Vec<(Handle<Mesh>, usize)>);

/// The materials of an asset, and the parameters they were written for.
#[derive(Component)]
pub(crate) struct MaterialBindings<A: CompiledNodeAsset> {
    pub handles: BTreeMap<MaterialKey, Handle<AssetExtendedMaterial<A>>>,
    written: Option<(A, A::DynamicParams)>,
}

impl<A: CompiledNodeAsset> Default for MaterialBindings<A> {
    fn default() -> Self {
        Self {
            handles: BTreeMap::new(),
            written: None,
        }
    }
}

pub(crate) fn material_key(part: &EvaluatedPartInstance) -> MaterialKey {
    let weights = part
        .morph_weights
        .map(|w| (w.clamp(0.0, 1.0) * 10_000.0).round() as u32);
    (part.material_index, weights)
}

fn morph_weights((_, quantized): MaterialKey) -> [f32; 4] {
    quantized.map(|v| (v as f32) / 10_000.0)
}

/// Drops the new meshes that equal the ones on show, so that those are not uploaded again.
#[allow(clippy::type_complexity, clippy::needless_pass_by_value)]
pub(crate) fn skip_unchanged_meshes<A: CompiledNodeAsset>(
    mut roots: Query<(&mut PendingScene<A>, &ProceduralMeshes), Changed<PendingScene<A>>>,
    meshes: Option<Res<Assets<Mesh>>>,
) {
    let Some(meshes) = meshes else { return };
    roots.par_iter_mut().for_each(|(mut pending, shown)| {
        let Some(scene) = &mut pending.bypass_change_detection().0 else {
            return;
        };
        for ((mesh, _), (handle, _)) in scene.meshes.iter_mut().zip(&shown.0) {
            if mesh.is_some() && mesh.as_ref() == meshes.get(handle) {
                *mesh = None;
            }
        }
    });
}

#[allow(clippy::type_complexity)]
pub(crate) fn upload_meshes<A: CompiledNodeAsset>(
    mut roots: Query<(&mut PendingScene<A>, &mut ProceduralMeshes), Changed<PendingScene<A>>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
) {
    for (mut pending, mut shown) in &mut roots {
        let Some(scene) = &mut pending.bypass_change_detection().0 else {
            continue;
        };
        shown.0.resize(scene.meshes.len(), (Handle::default(), 0));
        for ((mesh, triangles), slot) in scene.meshes.drain(..).zip(&mut shown.0) {
            if let (Some(mesh), Some(meshes)) = (mesh, &mut meshes) {
                slot.0 = meshes.add(mesh);
            }
            slot.1 = triangles;
        }
    }
}

/// Writes changed parameters to the materials, also while the geometry waits for a background
/// evaluation, and gives a new scene the materials it uses.
#[allow(clippy::type_complexity, clippy::needless_pass_by_value)]
pub(crate) fn update_materials<A: CompiledNodeAsset>(
    mut roots: Query<
        (
            &GraphState<A>,
            &A::DynamicParams,
            &PendingScene<A>,
            &mut MaterialBindings<A>,
        ),
        Or<(
            Changed<GraphState<A>>,
            Changed<A::DynamicParams>,
            Changed<PendingScene<A>>,
        )>,
    >,
    pack: Res<LoadedAssetPack<A>>,
    materials: Option<ResMut<Assets<AssetExtendedMaterial<A>>>>,
) {
    let Some(mut materials) = materials else {
        return;
    };
    let no_textures = BTreeMap::new();
    let textures = |slot: u32| {
        let textures = pack.extra_textures.get(slot as usize);
        textures.unwrap_or(&no_textures)
    };
    for (state, dynamic, pending, mut bindings) in &mut roots {
        let Some(creation) = state.shown.as_ref().map(|shown| &shown.creation) else {
            continue;
        };
        let bindings = &mut *bindings;
        let build = |key: MaterialKey| {
            creation.build_material_ext(dynamic, key.0, morph_weights(key), textures(key.0))
        };

        if let Some(scene) = &pending.0 {
            let used: BTreeSet<_> = scene.placed_parts.iter().map(material_key).collect();
            bindings.handles.retain(|key, _| used.contains(key));
        }
        if let Some((old, old_dynamic)) = &bindings.written {
            for (&key, handle) in &bindings.handles {
                if A::material_changed(key.0, (old, old_dynamic), (creation, dynamic))
                    && let Some(mut material) = materials.get_mut(handle)
                {
                    material.extension = build(key);
                }
            }
        }
        if let Some(scene) = &pending.0 {
            for part in &scene.placed_parts {
                let key = material_key(part);
                bindings.handles.entry(key).or_insert_with(|| {
                    let base = pack.base_materials.get(key.0 as usize);
                    let base = base.or_else(|| pack.base_materials.first());
                    materials.add(ExtendedMaterial {
                        base: base.cloned().unwrap_or_default(),
                        extension: build(key),
                    })
                });
            }
        }
        if bindings
            .written
            .as_ref()
            .is_none_or(|(old, old_dynamic)| old != creation || old_dynamic != dynamic)
        {
            bindings.written = Some((creation.clone(), dynamic.clone()));
        }
    }
}

/// The mesh of a part and its triangle count. The handle is `None` in an app without meshes.
pub(crate) fn part_mesh<A: CompiledNodeAsset>(
    source: EvaluatedMeshSource,
    pack: &LoadedAssetPack<A>,
    procedural: &ProceduralMeshes,
) -> (Option<Handle<Mesh>>, usize) {
    let mesh = match source {
        EvaluatedMeshSource::PackedMesh(id) => pack.meshes_by_id.get(&id),
        EvaluatedMeshSource::ProceduralMesh(index) => procedural.0.get(index),
    };
    mesh.map_or((None, 0), |(handle, triangles)| {
        let handle = Some(handle).filter(|h| **h != Handle::default());
        (handle.cloned(), *triangles)
    })
}

/// The ambient visibility of each part, for the rotation and scale of the root it was traced for.
#[derive(Component, Default)]
pub(crate) struct OcclusionTags {
    basis: Option<Mat3A>,
    tags: Vec<u32>,
}

#[allow(clippy::type_complexity, clippy::needless_pass_by_value)]
pub(crate) fn trace_occlusion<A: CompiledNodeAsset>(
    pack: Res<LoadedAssetPack<A>>,
    meshes: Res<Assets<Mesh>>,
    mut roots: Query<
        (
            Ref<ComputedNodeOutput>,
            &GlobalTransform,
            &ProceduralMeshes,
            &mut OcclusionTags,
        ),
        (
            With<A>,
            Or<(Changed<ComputedNodeOutput>, Changed<GlobalTransform>)>,
        ),
    >,
) {
    let Some(data) = &pack.occlusion else { return };
    for (output, transform, procedural, mut occlusion) in &mut roots {
        let basis = transform.affine().matrix3;
        if output.is_changed() || occlusion.basis != Some(basis) {
            *occlusion = OcclusionTags {
                basis: Some(basis),
                tags: data.tags(
                    &output.placed_parts,
                    basis,
                    procedural.0.iter().map(|(handle, _)| meshes.get(handle)),
                ),
            };
        }
    }
}

#[allow(clippy::type_complexity)]
pub(crate) fn tag_occlusion<A: CompiledNodeAsset>(
    mut commands: Commands,
    roots: Query<(&Children, &OcclusionTags), (With<A>, Changed<OcclusionTags>)>,
    parts: Query<(&ManagedProceduralChild, Option<&MeshTag>)>,
) {
    for (children, occlusion) in &roots {
        for child in children {
            if let Ok((part, previous)) = parts.get(*child) {
                let tag = occlusion.tags.get(part.part_slot).copied();
                let tag = tag.unwrap_or_default();
                if previous.map_or(0, |p| p.value) != tag {
                    commands
                        .entity(*child)
                        .try_insert(MeshTag::with_type::<A>(tag));
                }
            }
        }
    }
}
