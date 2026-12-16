//! Compare matched Lingonberry studio captures against Cycles, including snow distribution.

use anyhow::{Context, Result, ensure};
use clap::Parser;
use image::{Rgb, RgbImage};
use std::path::{Path, PathBuf};

#[derive(Parser)]
struct Args {
    /// Cycles plates from `blender_studio.py`.
    reference: PathBuf,
    /// Generated Bevy plugin plates from `render_reference.rs`.
    candidate: PathBuf,
    /// Also require identical dry, dew and rain RGB pixels from this same-adapter baseline.
    #[arg(long)]
    unchanged: Option<PathBuf>,
}

struct Comparison {
    mae: f64,
    overlap: f64,
    reference_white: u32,
    candidate_white: u32,
    tile_error: u32,
}

fn plate(dir: &Path, preset: &str) -> Result<RgbImage> {
    let path = dir.join(format!("{preset}.png"));
    let image = image::open(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(image.into_rgb8())
}

fn foreground(pixel: Rgb<u8>, background: Rgb<u8>) -> bool {
    pixel
        .0
        .into_iter()
        .zip(background.0)
        .any(|(x, y)| x.abs_diff(y) > 8)
}

fn compare(reference: &RgbImage, candidate: &RgbImage) -> Result<Comparison> {
    const TILE: u32 = 24;
    let (width, height) = reference.dimensions();
    ensure!(
        candidate.dimensions() == (width, height) && width > 0 && height > 0,
        "capture size mismatch or empty image"
    );
    let cols = width.div_ceil(TILE);
    let mut tiles = vec![0_i32; (cols * height.div_ceil(TILE)) as usize];
    let (mut reference_white, mut candidate_white) = (0, 0);
    let (mut union, mut intersection, mut delta) = (0_u64, 0_u64, 0_u64);
    for (x, y, a) in reference.enumerate_pixels() {
        let b = candidate[(x, y)];
        let r = foreground(*a, reference[(0, 0)]);
        let c = foreground(b, candidate[(0, 0)]);
        if !r && !c {
            continue;
        }
        union += 1;
        intersection += u64::from(r && c);
        for (u, v) in a.0.into_iter().zip(b.0) {
            delta += u64::from(u.abs_diff(v));
        }
        let tile = &mut tiles[((y / TILE) * cols + x / TILE) as usize];
        if r && a.0.into_iter().all(|v| v > 200) {
            reference_white += 1;
            *tile += 1;
        }
        if c && b.0.into_iter().all(|v| v > 200) {
            candidate_white += 1;
            *tile -= 1;
        }
    }
    ensure!(union > 0, "empty foreground");
    Ok(Comparison {
        mae: delta as f64 / (3 * union) as f64,
        overlap: intersection as f64 / union as f64,
        reference_white,
        candidate_white,
        tile_error: tiles.into_iter().map(i32::unsigned_abs).sum(),
    })
}

impl Comparison {
    fn check_thaw(&self) -> Result<()> {
        ensure!(
            self.reference_white > 0,
            "the reference has no thaw highlights"
        );
        let expected = f64::from(self.reference_white);
        ensure!(
            f64::from(self.reference_white.abs_diff(self.candidate_white)) <= 0.25 * expected,
            "thaw white coverage differs by more than 25%"
        );
        ensure!(
            f64::from(self.tile_error) <= 0.75 * expected,
            "thaw highlights differ too much across 24 px tiles"
        );
        Ok(())
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    for preset in ["dry", "dew", "rain", "thaw"] {
        let reference = plate(&args.reference, preset)?;
        let candidate = plate(&args.candidate, preset)?;
        ensure!(
            reference.dimensions() == (900, 600),
            "expected a 900 × 600 studio reference"
        );
        let metrics = compare(&reference, &candidate)?;
        println!(
            "{preset}  RGB MAE {:.3}  foreground IoU {:.4}  white {} → {}  tile error {}",
            metrics.mae,
            metrics.overlap,
            metrics.reference_white,
            metrics.candidate_white,
            metrics.tile_error
        );
        if preset == "thaw" {
            metrics.check_thaw()?;
        } else if let Some(dir) = &args.unchanged {
            ensure!(
                plate(dir, preset)? == candidate,
                "{preset} changed from the same-adapter baseline"
            );
        }
        ensure!(
            metrics.overlap >= 0.82 && metrics.mae <= 30.,
            "{preset} framing or color mismatch"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_totals_cannot_hide_misplaced_highlights() -> Result<()> {
        let mut original = RgbImage::new(48, 24);
        original[(2, 3)] = Rgb([201; 3]);
        original[(30, 3)] = Rgb([170; 3]);
        compare(&original, &original)?.check_thaw()?;
        let mut moved = original.clone();
        moved[(2, 3)] = Rgb([170; 3]);
        moved[(30, 3)] = Rgb([201; 3]);
        let result = compare(&original, &moved)?;
        assert_eq!(result.reference_white, result.candidate_white);
        assert!(result.check_thaw().is_err());
        moved[(2, 3)] = Rgb([201; 3]);
        assert!(compare(&original, &moved)?.check_thaw().is_err());
        Ok(())
    }
}
