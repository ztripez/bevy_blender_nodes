#![doc = include_str!("../README.md")]

pub mod analysis;
pub mod codegen;
mod curves;
mod driver_names;
pub mod geo_lower;
pub mod interpreter;
mod map_range;
mod mix;
mod old_exports;
pub mod regions;
pub mod shader_lower;
mod sockets;
mod textures;

pub use analysis::{
    CompiledAssetBundle, CompiledMaterialEntry, GpuShaderLayout, InputClassification,
    MaterialTextureBindings, RegionReport, ResolvedTexSlot, StageAnalysisReport, analyze_project,
    can_lower_geo_field_to_wgsl, default_param_map,
};
pub use codegen::{
    GeneratedCrateFiles, generate_bevy_plugin_crate, generate_plugin, menu_items, to_pascal_case,
};
pub use interpreter::{RegionCache, eval_full_geometry, eval_regions};
pub use shader_lower::{CompiledBakedTexture, LoweredBlenderMaterial, lower_blender_material};
