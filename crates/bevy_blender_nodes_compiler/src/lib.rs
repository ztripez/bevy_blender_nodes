#![doc = include_str!("../README.md")]

pub mod analysis;
pub mod codegen;
mod curves;
pub mod geo_lower;
mod map_range;
pub mod interpreter;
pub mod shader_lower;
mod mix;
mod sockets;

pub use analysis::{
    CompiledAssetBundle, CompiledMaterialEntry, GpuShaderLayout, InputClassification,
    MaterialTextureBindings, ResolvedTexSlot, StageAnalysisReport, analyze_project,
    can_lower_geo_field_to_wgsl, default_param_map,
};
pub use codegen::{
    GeneratedCrateFiles, generate_bevy_plugin_crate, generate_plugin, to_pascal_case,
};
pub use interpreter::{eval_creation_boundary, eval_dynamic_from_boundary, eval_full_geometry};
pub use shader_lower::{CompiledBakedTexture, LoweredBlenderMaterial, lower_blender_material};
