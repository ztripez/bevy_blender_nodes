//! Render parity: renders shader parity fixtures with a generated plugin in headless Bevy, for
//! comparison with Blender EEVEE renders of the same scene. See `README.md`.

pub mod delta_e;
pub mod render;
pub mod scene;

pub use render::render;
pub use scene::{MeshData, Scene};

use clap::Parser;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Renders one fixture's material: `render::<Asset>` for a generated plugin's asset type.
pub type RenderFn = fn(&Scene, usize, &Path) -> anyhow::Result<()>;

/// Arguments of a generated fixture harness.
#[derive(Debug, Parser)]
#[command(about = "Render a shader parity fixture's material on the render parity scene")]
struct HarnessArgs {
    /// Fixture id, such as `texture/image`.
    fixture: String,
    /// The shared scene definition.
    #[arg(long)]
    scene: PathBuf,
    /// Material index in the fixture's project.
    #[arg(long, default_value_t = 0)]
    material: usize,
    /// Output PNG.
    #[arg(long)]
    out: PathBuf,
}

/// Entry point of a generated harness binary that links each fixture's plugin.
pub fn harness_main(fixtures: &[(&str, RenderFn)]) -> ExitCode {
    let args = HarnessArgs::parse();
    let Some((_, render)) = fixtures.iter().find(|(id, _)| *id == args.fixture) else {
        eprintln!("unknown fixture {}", args.fixture);
        return ExitCode::FAILURE;
    };
    let result =
        Scene::load(&args.scene).and_then(|scene| render(&scene, args.material, &args.out));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{}: {err:#}", args.fixture);
            ExitCode::FAILURE
        }
    }
}
