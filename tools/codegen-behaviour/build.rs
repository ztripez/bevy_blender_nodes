//! Generates one plugin per fixture graph into `OUT_DIR`, so that the test build compiles the
//! generated code and the tests can run it.

use anyhow::{Context, Result};
use bevy_blender_nodes_compiler::{analyze_project, generate_plugin, to_pascal_case};
use std::{env, fmt::Write, fs, path::PathBuf};

#[path = "src/cases/mod.rs"]
mod cases;

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=src/cases");
    let out = PathBuf::from(env::var_os("OUT_DIR").context("OUT_DIR is not set")?);
    let mut modules = String::new();
    let mut arms = String::new();
    for case in cases::all() {
        let name = case.project.asset_name.clone();
        let bundle = analyze_project(&case.project);
        anyhow::ensure!(
            !bundle.report.has_errors(),
            "fixture {name} does not lower: {:?}",
            bundle.report.diagnostics
        );
        let dir = out.join(&name);
        generate_plugin(&bundle, &name, None, None)?.write_to_dir(&dir)?;
        let path = dir.join("src/lib.rs");
        let lib = path.to_str().context("OUT_DIR is not valid UTF-8")?;
        let pascal = to_pascal_case(&name);
        writeln!(
            modules,
            "/// Plugin generated from the fixture of this name.\n#[allow(warnings, clippy::all, clippy::pedantic, clippy::expect_used, clippy::unwrap_used)]\n#[path = {lib:?}]\npub mod {name};"
        )?;
        writeln!(
            arms,
            "{name:?} => Some(evaluate::<{name}::{pascal}CreationParams>(input)),"
        )?;
    }
    fs::write(
        out.join("generated.rs"),
        format!(
            "{modules}\n/// As [`generated`], with another input geometry than the exported one.\npub fn generated_with_input(name: &str, input: &ProceduralInputGeometry) -> Option<GeoData> {{ match name {{ {arms} _ => None }} }}\n"
        ),
    )?;
    Ok(())
}
