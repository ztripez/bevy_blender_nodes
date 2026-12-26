//! Fixture graphs and the plugins generated from them.
//!
//! The interpreter and the generated code implement Geometry Nodes separately. The tests of this
//! crate run both on the same graph and require identical geometry.

use bevy::app::Plugin;
use bevy_blender_nodes::{CompiledNodeAsset, ProceduralInputGeometry};
use bevy_blender_nodes_core::GeoData;
use std::sync::Arc;

pub mod cases;

/// A check that applies to the generated plugin of any fixture.
pub trait PluginVisitor {
    /// What the check returns.
    type Output;

    /// Checks the asset `A`, which `plugin` adds to an app.
    fn visit<A: CompiledNodeAsset>(self, plugin: impl Plugin) -> Self::Output;
}

/// Evaluates an asset with its default parameters and this input geometry.
struct Evaluate<'a>(&'a ProceduralInputGeometry);

impl PluginVisitor for Evaluate<'_> {
    type Output = GeoData;

    fn visit<A: CompiledNodeAsset>(self, _: impl Plugin) -> GeoData {
        let scene = A::default().evaluate_with_input(&A::DynamicParams::default(), self.0);
        Arc::unwrap_or_clone(scene.output_geo)
    }
}

/// Evaluates the generated plugin for fixture `name`.
pub fn generated(name: &str) -> Option<GeoData> {
    generated_with_input(name, &ProceduralInputGeometry::default())
}

/// As [`generated`], with another input geometry than the exported one.
pub fn generated_with_input(name: &str, input: &ProceduralInputGeometry) -> Option<GeoData> {
    visit(name, Evaluate(input))
}

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
