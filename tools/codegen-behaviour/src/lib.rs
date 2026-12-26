//! Fixture graphs and the plugins generated from them.
//!
//! The interpreter and the generated code implement Geometry Nodes separately. The tests of this
//! crate run both on the same graph and require identical geometry.

use bevy_blender_nodes::{CompiledNodeAsset, ProceduralInputGeometry};
use bevy_blender_nodes_core::GeoData;
use std::sync::Arc;

pub mod cases;

fn evaluate<A: CompiledNodeAsset>(input: &ProceduralInputGeometry) -> GeoData {
    let scene = A::default().evaluate_with_input(&A::DynamicParams::default(), input);
    Arc::unwrap_or_clone(scene.output_geo)
}

/// Runs both evaluation stages of the generated plugin for fixture `name`.
pub fn generated(name: &str) -> Option<GeoData> {
    generated_with_input(name, &ProceduralInputGeometry::default())
}

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
