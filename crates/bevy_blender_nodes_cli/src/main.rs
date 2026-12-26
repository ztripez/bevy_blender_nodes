//! Command-line compiler, validator, stage inspector, and MaterialX importer for
//! `bevy_blender_nodes` targeting Bevy `0.20.1`.

mod eval;
mod set_inputs;

use anyhow::{Context, bail};
use bevy_blender_nodes_compiler::{StageAnalysisReport, analyze_project, generate_plugin};
use bevy_blender_nodes_ir::{DiagnosticSeverity, ProjectIr};
use clap::{Parser, Subcommand};
use openpbr_core::materialx::{import_materialx_str, list_materialx_materials};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Parser, Debug)]
#[command(
    name = "bevy-blender-nodes",
    version,
    about = "Compile Blender Geometry and Shader Nodes into native Bevy 0.20.1 plugins"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Analyze a `.bbn.json` IR bundle and print the 4-stage execution partition report.
    #[command(visible_alias = "inspect-stages")]
    Inspect {
        /// Path to the extracted `.bbn.json` project bundle.
        ir: PathBuf,
    },
    /// Validate a `.bbn.json` IR bundle against the supported Geometry Nodes and OpenPBR profile.
    Validate {
        /// Path to the extracted `.bbn.json` project bundle.
        ir: PathBuf,
    },
    /// Compile a `.bbn.json` IR bundle into a standalone Bevy `0.20.1` plugin crate.
    Compile {
        /// Path to the extracted `.bbn.json` project bundle.
        ir: PathBuf,
        /// Destination directory for the generated Rust plugin crate.
        #[arg(long)]
        out: PathBuf,
        /// Optional Cargo package name override (defaults to `bevy_<asset>_plugin`).
        #[arg(long)]
        crate_name: Option<String>,
        /// Optional path to the `bevy_blender_nodes` workspace root for local path dependencies.
        #[arg(long)]
        workspace_root: Option<PathBuf>,
    },
    /// Import a MaterialX `1.39` (`open_pbr_surface`) XML document into `openpbr-core`.
    ImportMtlx {
        /// Path to the `.mtlx` document.
        file: PathBuf,
        /// Named material inside the MaterialX document (defaults to the first material).
        #[arg(long)]
        material: Option<String>,
    },
    /// Evaluate a `.bbn.json` Geometry Nodes bundle on CPU and write evaluated geometry as JSON.
    Eval {
        /// Path to the extracted `.bbn.json` project bundle.
        ir: PathBuf,
        /// Destination JSON path for evaluated geometry.
        #[arg(long)]
        out: PathBuf,
        /// Realize remaining instances into mesh geometry (mirrors Blender modifier apply).
        /// Parts of a packed collection become triangles, as in the exported mesh pack.
        #[arg(long)]
        realize_instances: bool,
        /// Use another value for an input, such as `--set "Leaf loss=0.4"`. Repeat for more inputs.
        /// Vectors, rotations (XYZ, in radians) and colors are numbers separated by commas.
        #[arg(long = "set", value_name = "NAME=VALUE")]
        settings: Vec<String>,
        /// Evaluate the mesh in this JSON file in place of the exported object's own. It has the
        /// form of `input_mesh` in the export: Blender's units and axes, with `edges` for every
        /// side of a face.
        #[arg(long, value_name = "FILE")]
        input_mesh: Option<PathBuf>,
        /// Also verify that evaluating the graph region by region, as a plugin does, gives the same.
        #[arg(long)]
        check_regions: bool,
    },
    /// Evaluate lowered shader expressions at probe coordinates and write sampled channels as JSON.
    EvalShader {
        /// Path to the extracted `.bbn.json` project bundle.
        ir: PathBuf,
        /// Path to the input JSON file listing probe coordinates.
        #[arg(long)]
        probes: PathBuf,
        /// Destination JSON path for sampled shader outputs.
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Inspect { ir } => cmd_inspect(&ir),
        Commands::Validate { ir } => cmd_validate(&ir),
        Commands::Compile {
            ir,
            out,
            crate_name,
            workspace_root,
        } => cmd_compile(&ir, &out, crate_name.as_deref(), workspace_root.as_deref()),
        Commands::ImportMtlx { file, material } => cmd_import_mtlx(&file, material.as_deref()),
        Commands::Eval {
            ir,
            out,
            realize_instances,
            settings,
            input_mesh,
            check_regions,
        } => eval::cmd_eval(
            &ir,
            &out,
            realize_instances,
            &settings,
            input_mesh.as_deref(),
            check_regions,
        ),
        Commands::EvalShader { ir, probes, out } => eval::cmd_eval_shader(&ir, &probes, &out),
    }
}

fn cmd_inspect(ir_path: &Path) -> anyhow::Result<()> {
    let proj = ProjectIr::load_json(ir_path)?;
    let bundle = analyze_project(&proj);
    print_stage_report(&bundle.report);
    Ok(())
}

fn print_stage_report(report: &StageAnalysisReport) {
    println!(
        "=== bevy_blender_nodes 4-Stage Execution Partition: `{}` ===",
        report.asset_name
    );
    println!(
        "CompileTime: {} splines, {} collection entries, {} baked UV textures, {} OpenPBR materials",
        report.compile_time_curves,
        report.compile_time_collection_entries,
        report.compile_time_baked_textures,
        report.compile_time_materials
    );
    println!(
        "Geometry:    {} regions, each evaluated again when one of its inputs changes (hoisted GpuVertex SetPosition: {})",
        report.regions.len(),
        report.hoisted_gpu_vertex_set_position
    );
    for region in &report.regions {
        let geometry = region.reads_input_geometry.then_some("input geometry");
        let params = region.params.iter().map(String::as_str);
        let inputs: Vec<_> = geometry.into_iter().chain(params).collect();
        println!(
            "  {:>5} operations on {}",
            region.operations,
            if inputs.is_empty() {
                "no input".into()
            } else {
                inputs.join(", ")
            }
        );
    }
    println!(
        "\n{:<24} {:<15} {:<8} {:<8} {:<8}",
        "Input", "PrimaryStage", "CpuGen", "GpuVtx", "GpuFrag"
    );
    println!("{}", "-".repeat(68));
    for c in &report.inputs {
        println!(
            "{:<24} {:<15?} {:<8} {:<8} {:<8}",
            c.input.name,
            c.primary_stage,
            c.affects_cpu_creation,
            c.affects_gpu_vertex,
            c.affects_gpu_fragment
        );
    }
    if !report.diagnostics.is_empty() {
        println!("\nDiagnostics:");
        for d in &report.diagnostics {
            println!(
                "  [{:?}] {}::{} ({}): {}",
                d.severity, d.tree, d.node, d.bl_idname, d.message
            );
        }
    }
}

fn cmd_validate(ir_path: &Path) -> anyhow::Result<()> {
    let proj = ProjectIr::load_json(ir_path)?;
    let bundle = analyze_project(&proj);
    let mut errors = 0usize;
    for d in &bundle.report.diagnostics {
        println!(
            "[{:?}] {}::{} ({}): {}",
            d.severity, d.tree, d.node, d.bl_idname, d.message
        );
        if d.severity == DiagnosticSeverity::Error {
            errors += 1;
        }
    }
    if errors > 0 {
        bail!("validation failed with {errors} error(s)");
    }
    println!(
        "Validation OK: `{}` ({} inputs, {} OpenPBR materials, {} baked UV textures)",
        bundle.report.asset_name,
        bundle.report.inputs.len(),
        bundle.report.compile_time_materials,
        bundle.report.compile_time_baked_textures
    );
    Ok(())
}

fn cmd_compile(
    ir_path: &Path,
    out_dir: &Path,
    crate_name: Option<&str>,
    workspace_root: Option<&Path>,
) -> anyhow::Result<()> {
    let proj = ProjectIr::load_json(ir_path)?;
    let bundle = analyze_project(&proj);
    if bundle.report.has_errors() {
        for d in &bundle.report.diagnostics {
            if d.severity == DiagnosticSeverity::Error {
                eprintln!(
                    "[Error] {}::{} ({}): {}",
                    d.tree, d.node, d.bl_idname, d.message
                );
            }
        }
        bail!(
            "cannot compile `{}` due to diagnostic error(s)",
            proj.asset_name
        );
    }
    let sanitized_name: String = proj
        .asset_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let default_pkg = format!("bevy_{}_plugin", sanitized_name.trim_matches('_'));
    let pkg = crate_name.unwrap_or(&default_pkg);

    let source_dir = ir_path.canonicalize()?;
    let generated = generate_plugin(&bundle, pkg, workspace_root, source_dir.parent())?;
    generated.write_to_dir(out_dir)?;
    println!(
        "Generated Bevy 0.20.1 plugin crate `{}` at {} ({} baked textures)",
        generated.crate_name,
        out_dir.display(),
        generated.baked_png_files.len()
    );
    Ok(())
}

fn cmd_import_mtlx(file: &Path, material: Option<&str>) -> anyhow::Result<()> {
    let xml = fs::read_to_string(file)
        .with_context(|| format!("reading MaterialX file {}", file.display()))?;
    let names = list_materialx_materials(&xml)?;
    let Some(mat_name) = material
        .map(str::to_owned)
        .or_else(|| names.first().cloned())
    else {
        bail!("no materials found in {}", file.display());
    };
    let imported = import_materialx_str(&xml, &mat_name)?;
    println!(
        "Imported MaterialX `{}` (OpenPBR {}) with {} expression nodes:",
        imported.material_name,
        imported.source_openpbr_version,
        imported.expressions.nodes.len()
    );
    println!("  base_color:         {:?}", imported.surface.base_color);
    println!(
        "  specular_roughness: {:?}",
        imported.surface.specular_roughness
    );
    println!(
        "  base_metalness:     {:?}",
        imported.surface.base_metalness
    );
    println!("  coat_weight:        {:?}", imported.surface.coat_weight);
    println!("  fuzz_weight:        {:?}", imported.surface.fuzz_weight);
    println!(
        "  thin_film_weight:   {:?}",
        imported.surface.thin_film_weight
    );
    Ok(())
}
