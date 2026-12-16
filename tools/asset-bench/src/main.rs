//! Generate a fresh plugin consumer and compare its ECS output with Blender's evaluated asset.

use anyhow::{Context, Result, ensure};
use bevy_blender_nodes_compiler::{
    CompiledAssetBundle, analyze_project, codegen::generate_plugin, to_pascal_case,
};
use bevy_blender_nodes_ir::{ExecStage, ProjectIr, ValueType};
use clap::Parser;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

#[derive(Parser)]
struct Args {
    /// Current-schema Lingonberry project exported from the master .blend.
    ir: PathBuf,
    /// Blender socket snapshots for seeds 47, 703 and 47 in that order.
    reference: PathBuf,
    /// A new output directory for the generated plugin and consumer.
    #[arg(long)]
    out: PathBuf,
    /// Optional GLB for file-size, mesh accessor and embedded PNG decoding measurements.
    #[arg(long)]
    glb: Option<PathBuf>,
    /// Build and run the generated consumer with optimizations for timing comparisons.
    #[arg(long)]
    release: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let reference = args
        .reference
        .canonicalize()
        .context("locating Blender reference")?;
    let ir_path = args.ir.canonicalize().context("locating exported asset")?;
    let pack = ir_path.parent().context("locating asset pack directory")?;
    let project = ProjectIr::load_json(&ir_path)?;
    let bundle = analyze_project(&project);
    let harness = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = harness.ancestors().nth(2).context("locating workspace")?;
    let generated = generate_plugin(
        &bundle,
        "lingonberry_candidate",
        Some(workspace),
        Some(pack),
    )?;
    let consumer = consumer_source(&bundle)?;
    fs::create_dir(&args.out)
        .with_context(|| format!("create a new output directory at {}", args.out.display()))?;
    generated.write_to_dir(&args.out.join("plugin"))?;
    fs::create_dir(args.out.join("src"))?;
    let harness_path = serde_json::to_string(harness)?;
    let manifest = format!(
        r#"[package]
name = "lingonberry-parity-consumer"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
lingonberry_candidate = {{ path = "plugin" }}
asset-bench = {{ path = {harness_path} }}
"#
    );
    fs::write(args.out.join("Cargo.toml"), manifest)?;
    fs::write(args.out.join("src/main.rs"), consumer)?;
    fs::copy(workspace.join("Cargo.lock"), args.out.join("Cargo.lock"))?;
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo.current_dir(&args.out).arg("run");
    if args.release {
        cargo.arg("--release");
    }
    let status = cargo.arg("--").arg(reference).status()?;
    ensure!(status.success(), "generated consumer failed with {status}");
    if let Some(glb) = args.glb {
        inspect_glb(&glb)?;
    }
    Ok(())
}

fn parameter_field(bundle: &CompiledAssetBundle, name: &str, ty: ValueType) -> Result<String> {
    let param = bundle
        .report
        .inputs
        .iter()
        .find(|p| p.input.name == name)
        .with_context(|| format!("asset must expose {name:?}"))?;
    ensure!(
        param.input.value_type == ty,
        "expected {ty:?} input for {name}"
    );
    let target = if param.primary_stage == ExecStage::CpuCreation {
        "creation"
    } else {
        "dynamic"
    };
    Ok(format!("{target}.{}", param.input.rust_ident))
}

fn consumer_source(bundle: &CompiledAssetBundle) -> Result<String> {
    let ty = to_pascal_case(&bundle.project.asset_name);
    let seed = parameter_field(bundle, "Seed", ValueType::Int)?;
    let sockets = parameter_field(bundle, "Export sockets", ValueType::Bool)?;
    let bend = parameter_field(bundle, "Bend", ValueType::Float)?;
    let wilt = parameter_field(bundle, "Wilt", ValueType::Float)?;
    ensure!(
        bend.starts_with("dynamic.") && wilt.starts_with("dynamic."),
        "Bend and Wilt must be dynamic"
    );
    Ok(format!(
        r#"use lingonberry_candidate::{{{ty}CreationParams, {ty}Plugin}};

fn main() -> Result<(), Box<dyn std::error::Error>> {{
    let mut args = std::env::args_os().skip(1);
    let reference = std::path::PathBuf::from(args.next().ok_or("missing reference path")?);
    asset_bench::check_ecs::<{ty}CreationParams>(
        {ty}Plugin::default(), &reference, |creation, dynamic, value| {{
            {seed} = value;
            {sockets} = true;
        }}, |dynamic, bend, wilt| {{
            {bend} = bend;
            {wilt} = wilt;
        }},
    )?;
    Ok(())
}}
"#
    ))
}

fn inspect_glb(path: &Path) -> Result<()> {
    let bytes = fs::read(path)?;
    let start = Instant::now();
    let glb = gltf::Gltf::from_slice_without_validation(&bytes)?;
    let parse_time = start.elapsed();
    let blob = glb
        .blob
        .as_deref()
        .context("expected a binary GLB container")?;
    let mesh_start = Instant::now();
    let mut triangles = 0;
    for primitive in glb.meshes().flat_map(|mesh| mesh.primitives()) {
        ensure!(
            primitive.mode() == gltf::mesh::Mode::Triangles,
            "expected triangle GLB primitives"
        );
        let reader = primitive.reader(|buffer| (buffer.index() == 0).then_some(blob));
        let positions: Vec<_> = reader
            .read_positions()
            .context("missing GLB positions")?
            .collect();
        let indices = reader
            .read_indices()
            .map(|i| i.into_u32().collect::<Vec<_>>());
        triangles += indices.as_ref().map_or(positions.len(), Vec::len) / 3;
        let normals = reader.read_normals().map(Iterator::collect::<Vec<_>>);
        let tangents = reader.read_tangents().map(Iterator::collect::<Vec<_>>);
        let uvs = reader
            .read_tex_coords(0)
            .map(|uv| uv.into_f32().collect::<Vec<_>>());
        std::hint::black_box((positions, indices, normals, tangents, uvs));
    }
    let mesh_time = mesh_start.elapsed();
    let image_start = Instant::now();
    for img in glb.images() {
        let gltf::image::Source::View { view, mime_type } = img.source() else {
            anyhow::bail!("expected an embedded GLB image");
        };
        ensure!(
            view.buffer().index() == 0 && mime_type == "image/png",
            "expected embedded PNG images"
        );
        let end = view
            .offset()
            .checked_add(view.length())
            .context("GLB image extent overflow")?;
        let png = blob
            .get(view.offset()..end)
            .context("invalid GLB image extent")?;
        std::hint::black_box(
            image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgba8(),
        );
    }
    let image_time = image_start.elapsed();
    println!(
        "GLB: {} bytes, {} meshes, {triangles} triangles across all LODs, {} embedded PNG images. Container parse {parse_time:?}, standard mesh accessors {mesh_time:?}, RGBA image decode {image_time:?}.",
        bytes.len(),
        glb.meshes().count(),
        glb.images().count()
    );
    Ok(())
}
