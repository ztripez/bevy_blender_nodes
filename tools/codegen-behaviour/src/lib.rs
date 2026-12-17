//! Fixture graphs and the plugins generated from them.
//!
//! The interpreter and the generated code implement Geometry Nodes separately. The tests of this
//! crate run both on the same graph and require identical geometry.

use bevy_blender_nodes::CompiledNodeAsset;
use bevy_blender_nodes_core::GeoData;

pub mod cases;

fn evaluate<A: CompiledNodeAsset + Default>() -> GeoData
where
    A::DynamicParams: Default,
{
    let params = A::default();
    let context = A::static_context();
    let cache = params.evaluate_creation(&context);
    params
        .evaluate_dynamic(&cache, &A::DynamicParams::default(), &context)
        .output_geo
}

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
