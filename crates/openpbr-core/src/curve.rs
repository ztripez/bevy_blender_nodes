//! Blender `CurveMapping` lookup, including linear extensions and optional scalar clipping.

use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// Uniform samples of one Blender curve, evaluated by the exporter with the authored handles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurveTable {
    /// Input coordinates of the first and last samples.
    pub range: [f32; 2],
    /// Derivatives below and above the sampled range, zero for horizontal extension.
    pub slopes: [f32; 2],
    /// Optional output bounds used by Float Curve before applying the factor.
    pub clip: Option<[f32; 2]>,
    /// Values including both endpoints. Blender uses 256 intervals.
    pub samples: Vec<f32>,
}

impl CurveTable {
    /// Check table dimensions before emitting indexed Rust or shader expressions.
    pub fn is_valid(&self) -> bool {
        self.range[1] > self.range[0]
            && self.clip.is_none_or(|[lo, hi]| lo <= hi)
            && (2..=257).contains(&self.samples.len())
            && self
                .samples
                .iter()
                .chain(&self.range)
                .chain(&self.slopes)
                .all(|v| v.is_finite())
    }

    /// Interpolate between the original value and the mapped value, using the raw factor.
    pub fn evaluate(&self, factor: f32, value: f32) -> f32 {
        eval_table(
            factor,
            value,
            self.range,
            self.slopes,
            self.clip,
            &self.samples,
        )
    }

    /// Emit a scalar lookup as a splatted vector in the expression backend's register format.
    pub fn emit_wesl(&self, out: &mut String, var: &str, fac: &str, val: &str) {
        if !self.is_valid() {
            let _ = writeln!(out, "    let {var} = vec3<f32>({val});");
            return;
        }
        let [lo, hi] = self.range;
        let [left, right] = self.slopes;
        let n = self.samples.len();
        let end = n - 1;
        let scale = end as f32 / (hi - lo);
        let samples = self
            .samples
            .iter()
            .map(|y| format!("{y:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "    let {var}_lut = array<f32, {n}>({samples});");
        let _ = writeln!(out, "    let {var}_x = {val};");
        let _ = writeln!(
            out,
            "    let {var}_u = clamp(({var}_x - {lo:?}) * {scale:?}, 0.0, {end}.0);"
        );
        let _ = writeln!(out, "    let {var}_i = min(u32({var}_u), {}u);", end - 1);
        let _ = writeln!(
            out,
            "    var {var}_y = mix({var}_lut[{var}_i], {var}_lut[{var}_i + 1u], {var}_u - f32({var}_i));"
        );
        let _ = writeln!(
            out,
            "    {var}_y += min(0.0, {var}_x - {lo:?}) * {left:?} + max(0.0, {var}_x - {hi:?}) * {right:?};"
        );
        if let Some([bottom, top]) = self.clip {
            let _ = writeln!(out, "    {var}_y = clamp({var}_y, {bottom:?}, {top:?});");
        }
        let _ = writeln!(
            out,
            "    let {var} = vec3<f32>(mix({var}_x, {var}_y, {fac}));"
        );
    }
}

/// Lookup for generated Rust. Taking a slice keeps the table in static storage.
pub fn eval_table(
    factor: f32,
    value: f32,
    [lo, hi]: [f32; 2],
    [left, right]: [f32; 2],
    clip: Option<[f32; 2]>,
    samples: &[f32],
) -> f32 {
    if samples.len() < 2 || hi <= lo {
        return value;
    }
    let end = samples.len() - 1;
    let mapped = if value <= lo {
        samples[0] + left * (value - lo)
    } else if value >= hi {
        samples[end] + right * (value - hi)
    } else {
        let u = (value - lo) * (end as f32 / (hi - lo));
        let i = (u as usize).min(end - 1);
        let t = u - i as f32;
        (1.0 - t) * samples[i] + t * samples[i + 1]
    };
    let y = clip.map_or(mapped, |[min, max]| mapped.max(min).min(max));
    (1.0 - factor) * value + factor * y
}
