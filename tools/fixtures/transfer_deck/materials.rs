//! Compare pre-lighting material inputs from independent Blender Cycles samples
//! against the compiled OpenPBR expression graph before Bevy lighting.
use anyhow::{Context, Result, ensure};
use bevy_blender_nodes::{
    ir::ProjectIr,
    openpbr::{SurfaceSampleCtx, math::evaluate_openpbr},
};
use bevy_blender_nodes_compiler::analyze_project;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Serialize, Deserialize)]
struct Record {
    material: String,
    rain: f32,
    rgb: [f32; 3],
    roughness: f32,
    metallic: f32,
    coat: f32,
}

impl Record {
    fn channels(&self) -> [f32; 6] {
        let [r, g, b] = self.rgb;
        [r, g, b, self.roughness, self.metallic, self.coat]
    }
}

pub(super) fn check(ir: &Path, reference: &Path, destination: &Path) -> Result<()> {
    let bundle = analyze_project(&ProjectIr::load_json(ir)?);
    ensure!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let samples: Vec<Record> = serde_json::from_slice(&fs::read(reference)?)?;
    let mut compiled = Vec::new();
    let mut compared = BTreeSet::new();
    let mut maximum = [0.0_f32; 6];
    for sample in &samples {
        let entry = bundle
            .materials
            .iter()
            .find(|m| m.name == sample.material)
            .with_context(|| format!("unbound material {}", sample.material))?;
        let ctx = SurfaceSampleCtx {
            params: BTreeMap::from([("Rain".to_string(), sample.rain)]),
            ..Default::default()
        };
        let eval = evaluate_openpbr(&entry.surface, &entry.expressions, &ctx);
        let measurement = Record {
            material: entry.name.clone(),
            rain: sample.rain,
            rgb: eval.base_color.to_array(),
            roughness: eval.specular_roughness,
            metallic: eval.base_metalness,
            coat: eval.coat_weight,
        };
        ensure!(
            (sample.coat - sample.rain).abs() < 1e-5,
            "invalid reference coat at Rain={}",
            sample.rain
        );
        ensure!(
            compared.insert((entry.name.as_str(), sample.rain.to_bits())),
            "duplicate material sample"
        );
        for (i, (a, b)) in sample
            .channels()
            .into_iter()
            .zip(measurement.channels())
            .enumerate()
        {
            ensure!(a.is_finite() && b.is_finite(), "non-finite sample");
            let error = (a - b).abs();
            ensure!(
                error < 1e-5,
                "{} at Rain={}, channel {i} expected {a}, compiled {b}",
                sample.material,
                sample.rain
            );
            maximum[i] = maximum[i].max(error);
        }
        compiled.push(measurement);
    }
    fs::write(destination, serde_json::to_string_pretty(&compiled)?)?;
    // The unnamed "no material" entry repeats the first finish; it has no samples of its own.
    let finishes: Vec<_> = bundle
        .materials
        .iter()
        .filter(|m| !m.name.is_empty())
        .collect();
    ensure!(
        finishes.len() == 6 && samples.len() == 30,
        "expected five samples per finish"
    );
    for entry in finishes {
        for rain in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            ensure!(
                compared.contains(&(entry.name.as_str(), rain.to_bits())),
                "missing {} at rain {}",
                entry.name,
                rain
            );
        }
    }
    println!(
        "{} evaluated surfaces. Maximum error [R, G, B, roughness, metallic, coat] = {maximum:?}",
        samples.len()
    );
    Ok(())
}
