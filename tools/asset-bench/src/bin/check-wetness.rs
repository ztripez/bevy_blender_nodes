//! Compare the source material's compiled expressions with independent Cycles emission passes.
use anyhow::{Context, Result, ensure};
use bevy_blender_nodes::openpbr::{SurfaceSampleCtx, math::evaluate_openpbr};
use bevy_blender_nodes_compiler::analyze_project;
use bevy_blender_nodes_ir::ProjectIr;
use bevy_math::Vec3;
use clap::Parser;
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Parser)]
struct Args {
    /// Exported Wetness swatch IR.
    ir: PathBuf,
    /// Blender-emitted world positions and surface channels.
    reference: PathBuf,
}

#[derive(Deserialize)]
struct Probe {
    preset: String,
    water: f32,
    beads: f32,
    position: [f32; 3],
    base_color: [f32; 3],
    roughness: f32,
    metallic: f32,
    droplets: f32,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let bundle = analyze_project(&ProjectIr::load_json(&args.ir)?);
    ensure!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let mat = bundle
        .materials
        .first()
        .context("missing swatch material")?;
    let probes: Vec<Probe> = serde_json::from_slice(&fs::read(args.reference)?)?;
    let mut errors = BTreeMap::<String, [f32; 4]>::new();
    let mut counts = BTreeMap::<&str, usize>::new();
    for probe in &probes {
        *counts.entry(&probe.preset).or_default() += 1;
        let ctx = SurfaceSampleCtx {
            world_position: Vec3::from_array(probe.position),
            params: BTreeMap::from([("Water".into(), probe.water), ("Beads".into(), probe.beads)]),
            ..Default::default()
        };
        let sample = evaluate_openpbr(&mat.surface, &mat.expressions, &ctx);
        let channels = [
            (sample.base_color - Vec3::from_array(probe.base_color))
                .abs()
                .max_element(),
            (sample.specular_roughness - probe.roughness).abs(),
            (sample.base_metalness - probe.metallic).abs(),
            (sample.coat_weight - probe.droplets).abs(),
        ];
        let worst = errors.entry(probe.preset.clone()).or_default();
        for (maximum, delta) in worst.iter_mut().zip(channels) {
            ensure!(
                delta.is_finite(),
                "non-finite sample at {:?}",
                probe.position
            );
            *maximum = maximum.max(delta);
        }
    }
    for (preset, worst) in &errors {
        println!(
            "{preset}: maximum absolute error [color, roughness, metallic, droplets] = {worst:?}"
        );
    }
    ensure!(
        ["dry", "dew", "rain", "thaw"]
            .iter()
            .all(|preset| counts.get(preset).is_some_and(|count| *count >= 3)),
        "incomplete weather reference"
    );
    ensure!(
        errors.values().flatten().all(|v| *v <= 0.0001),
        "surface channel differs from the Cycles oracle"
    );
    Ok(())
}
