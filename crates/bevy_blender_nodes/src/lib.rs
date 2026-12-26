#![doc = include_str!("../README.md")]

pub use bevy_blender_nodes_core as core;
pub use bevy_blender_nodes_core::CODEGEN_VERSION;
pub use bevy_blender_nodes_ir as ir;
pub use openpbr_core as openpbr;

pub mod graph;
mod input_geometry;
pub mod instances;
pub mod mesh;
mod occlusion;
pub mod pack;
mod present;
pub mod rebuild;
pub mod runtime;

pub use graph::{
    AssetInputs, GraphEvaluator, GraphRegion, GraphState, RegionBundle, RegionReads, RegionRun,
    RegionSystems, add_region, evaluate_region,
};
pub use input_geometry::{InputHasInstances, ProceduralInputGeometry};
pub use instances::{
    ManagedProceduralChild, ProceduralInstance, ProceduralInstanceId, ProceduralInstanceKey,
    ProceduralOverride,
};
pub use mesh::{
    ExtraVertexAttrSpec, VertexAttrSource, packed_mesh_to_bevy_mesh,
    specialize_extra_vertex_attributes, triangulated_part_into_bevy_mesh,
    triangulated_part_to_bevy_mesh,
};
pub use pack::{
    AssetPackConfig, EmbeddedBakedImage, EmbeddedMaterialMeta, EmbeddedStaticPayload,
    EmbeddedTextureSlot, EvaluatedMeshSource, EvaluatedPartInstance, EvaluatedSceneOutput,
    LoadedAssetPack, StaticAssetContext, StaticAssets, load_asset_pack_into_world,
};
pub use rebuild::{RebuildMode, RebuildPending};
pub use runtime::{
    CompiledNodeAsset, CompiledNodePlugin, ComputedNodeOutput, ProceduralAssetRebuilt,
    ProceduralSet,
};
