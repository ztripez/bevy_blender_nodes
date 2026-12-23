//! `render-parity`: writes the scene meshes for the Blender worker and compares renders.

use anyhow::Context;
use clap::{Parser, Subcommand};
use render_parity::{
    Scene,
    delta_e::{Rgba8, compare},
};
use std::path::{Path, PathBuf};

#[derive(Debug, Parser)]
#[command(about = "Render parity scene meshes and CIEDE2000 comparison")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Writes the scene's meshes as JSON, in Blender axes, for the EEVEE worker.
    Mesh {
        /// The shared scene definition.
        #[arg(long)]
        scene: PathBuf,
        /// Output JSON.
        #[arg(long)]
        out: PathBuf,
    },
    /// Prints CIEDE2000 statistics of a Bevy render against a Blender render as JSON.
    Compare {
        /// The Bevy render.
        bevy: PathBuf,
        /// The Blender render.
        blender: PathBuf,
        /// Optional ΔE heatmap PNG.
        #[arg(long)]
        heatmap: Option<PathBuf>,
    },
}

fn read_rgba(path: &Path) -> anyhow::Result<image::RgbaImage> {
    Ok(image::open(path)
        .with_context(|| format!("reading {}", path.display()))?
        .to_rgba8())
}

fn view(img: &image::RgbaImage) -> Rgba8<'_> {
    Rgba8 {
        width: img.width() as usize,
        height: img.height() as usize,
        data: img.as_raw(),
    }
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Mesh { scene, out } => {
            let meshes = Scene::load(&scene)?.meshes();
            std::fs::write(&out, serde_json::to_string(&meshes)?)
                .with_context(|| format!("writing {}", out.display()))?;
        }
        Command::Compare {
            bevy,
            blender,
            heatmap,
        } => {
            let (a, b) = (read_rgba(&bevy)?, read_rgba(&blender)?);
            let mut map = heatmap.as_ref().map(|_| Vec::new());
            let stats = compare(&view(&a), &view(&b), map.as_mut())?;
            if let (Some(path), Some(map)) = (heatmap, map) {
                image::RgbaImage::from_raw(a.width(), a.height(), map)
                    .context("heatmap size")?
                    .save(&path)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            println!("{}", serde_json::to_string(&stats)?);
        }
    }
    Ok(())
}
