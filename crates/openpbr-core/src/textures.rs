//! One CPU entry point for every procedural texture node, used by the Geometry Nodes kernels.

pub use crate::expr::{
    BlenderNoiseType, VoronoiFeature, VoronoiMetric, VoronoiOutput, WaveBandsDir, WaveKind,
    WaveProfile, WaveRingsDir,
};
pub use crate::patterns::BrickLayout;
use crate::patterns::{BrickParams, GaborParams, brick, gabor_2d, gabor_3d, magic, white_noise};
use crate::procedural::{Bli, eval_blender_noise, eval_blender_voronoi, eval_blender_wave};
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_4, SQRT_2};

/// A texture node together with its non-socket settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TextureKernel {
    /// `ShaderNodeTexNoise`.
    Noise {
        /// `1` to `4`.
        dimensions: u8,
        /// Fractal type.
        noise_type: BlenderNoiseType,
        /// Remap to `[0, 1]`.
        normalize: bool,
    },
    /// `ShaderNodeTexVoronoi`.
    Voronoi {
        /// `1` to `4`.
        dimensions: u8,
        /// Feature.
        feature: VoronoiFeature,
        /// Distance metric.
        metric: VoronoiMetric,
        /// Normalize the distance.
        normalize: bool,
    },
    /// `ShaderNodeTexWave`.
    Wave {
        /// Bands or rings.
        kind: WaveKind,
        /// Direction of bands.
        bands_dir: WaveBandsDir,
        /// Axis of rings.
        rings_dir: WaveRingsDir,
        /// Profile.
        profile: WaveProfile,
    },
    /// `ShaderNodeTexWhiteNoise`.
    WhiteNoise {
        /// `1` to `4`.
        dimensions: u8,
    },
    /// `ShaderNodeTexMagic`.
    Magic {
        /// Turbulence depth.
        depth: u8,
    },
    /// `ShaderNodeTexBrick`.
    Brick {
        /// Offset and squash settings.
        layout: BrickLayout,
    },
    /// `ShaderNodeTexGabor`.
    Gabor {
        /// `3D` instead of `2D`.
        three_d: bool,
    },
}

/// The requested output socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextureOutput {
    /// `Fac`, `Value` or `Distance`, whichever the node calls its first scalar.
    Scalar,
    /// `Color`.
    Color,
    /// Gabor `Phase`.
    Phase,
    /// Gabor `Intensity`.
    Intensity,
    /// Voronoi `Position`.
    Position,
    /// Voronoi `W`.
    W,
    /// Voronoi `Radius`.
    Radius,
}

impl TextureOutput {
    /// `true` for three-channel outputs.
    pub const fn is_vector(self) -> bool {
        matches!(self, Self::Color | Self::Position)
    }
}

/// Type and unlinked default of one input socket.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextureSocket {
    /// Scalar socket.
    Float(f32),
    /// Vector or color socket.
    Vector([f32; 3]),
}

use TextureSocket::{Float, Vector};

const NOISE: &[(&str, TextureSocket)] = &[
    ("W", Float(0.0)),
    ("Scale", Float(5.0)),
    ("Detail", Float(2.0)),
    ("Roughness", Float(0.5)),
    ("Lacunarity", Float(2.0)),
    ("Offset", Float(0.0)),
    ("Gain", Float(1.0)),
    ("Distortion", Float(0.0)),
];
const VORONOI: &[(&str, TextureSocket)] = &[
    ("W", Float(0.0)),
    ("Scale", Float(5.0)),
    ("Detail", Float(0.0)),
    ("Roughness", Float(0.5)),
    ("Lacunarity", Float(2.0)),
    ("Smoothness", Float(1.0)),
    ("Exponent", Float(0.5)),
    ("Randomness", Float(1.0)),
];
const WAVE: &[(&str, TextureSocket)] = &[
    ("Scale", Float(5.0)),
    ("Distortion", Float(0.0)),
    ("Detail", Float(2.0)),
    ("Detail Scale", Float(1.0)),
    ("Detail Roughness", Float(0.5)),
    ("Phase Offset", Float(0.0)),
];
const WHITE_NOISE: &[(&str, TextureSocket)] = &[("W", Float(0.0))];
const MAGIC: &[(&str, TextureSocket)] = &[("Scale", Float(5.0)), ("Distortion", Float(1.0))];
const BRICK: &[(&str, TextureSocket)] = &[
    ("Color1", Vector([0.8; 3])),
    ("Color2", Vector([0.2; 3])),
    ("Mortar", Vector([0.0; 3])),
    ("Scale", Float(5.0)),
    ("Mortar Size", Float(0.02)),
    ("Mortar Smooth", Float(0.1)),
    ("Bias", Float(0.0)),
    ("Brick Width", Float(0.5)),
    ("Row Height", Float(0.25)),
];
const GABOR_2D: &[(&str, TextureSocket)] = &[
    ("Scale", Float(5.0)),
    ("Frequency", Float(2.0)),
    ("Anisotropy", Float(1.0)),
    ("Orientation 2D", Float(FRAC_PI_4)),
];
const GABOR_3D: &[(&str, TextureSocket)] = &[
    ("Scale", Float(5.0)),
    ("Frequency", Float(2.0)),
    ("Anisotropy", Float(1.0)),
    ("Orientation 3D", Vector([SQRT_2, SQRT_2, 0.0])),
];

impl TextureKernel {
    /// Input sockets other than `Vector`, in the order [`Self::evaluate`] reads them.
    pub const fn sockets(self) -> &'static [(&'static str, TextureSocket)] {
        match self {
            Self::Noise { .. } => NOISE,
            Self::Voronoi { .. } => VORONOI,
            Self::Wave { .. } => WAVE,
            Self::WhiteNoise { .. } => WHITE_NOISE,
            Self::Magic { .. } => MAGIC,
            Self::Brick { .. } => BRICK,
            Self::Gabor { three_d: false } => GABOR_2D,
            Self::Gabor { three_d: true } => GABOR_3D,
        }
    }

    /// Evaluates `output` at `vector`. Scalar sockets are read from `x`, and scalar outputs
    /// are splatted across the result.
    pub fn evaluate(self, vector: Vec3, inputs: &[Vec3], output: TextureOutput) -> Vec3 {
        let v = |i: usize| inputs.get(i).copied().unwrap_or_default();
        let f = |i: usize| v(i).x;
        match self {
            Self::Noise {
                dimensions,
                noise_type,
                normalize,
            } => eval_blender_noise::<Bli>(
                vector,
                f(0),
                f(1),
                f(2),
                f(3),
                f(4),
                f(5),
                f(6),
                f(7),
                dimensions,
                noise_type,
                normalize,
                output == TextureOutput::Color,
            ),
            Self::Voronoi {
                dimensions,
                feature,
                metric,
                normalize,
            } => eval_blender_voronoi(
                vector,
                f(0),
                f(1),
                f(2),
                f(3),
                f(4),
                f(5),
                f(6),
                f(7),
                dimensions,
                feature,
                metric,
                normalize,
                match output {
                    TextureOutput::Color => VoronoiOutput::Color,
                    TextureOutput::Position => VoronoiOutput::Position,
                    TextureOutput::W => VoronoiOutput::W,
                    TextureOutput::Radius => VoronoiOutput::Radius,
                    _ => VoronoiOutput::Distance,
                },
            ),
            Self::Wave {
                kind,
                bands_dir,
                rings_dir,
                profile,
            } => Vec3::splat(eval_blender_wave(
                vector,
                f(0),
                f(1),
                f(2),
                f(3),
                f(4),
                f(5),
                kind,
                bands_dir,
                rings_dir,
                profile,
            )),
            other => other.evaluate_pattern(vector, inputs, output),
        }
    }

    fn evaluate_pattern(self, vector: Vec3, inputs: &[Vec3], output: TextureOutput) -> Vec3 {
        let v = |i: usize| inputs.get(i).copied().unwrap_or_default();
        let f = |i: usize| v(i).x;
        let color = output == TextureOutput::Color;
        match self {
            Self::WhiteNoise { dimensions } => {
                let out = white_noise(vector.extend(f(0)), dimensions);
                if color {
                    out.color
                } else {
                    Vec3::splat(out.value)
                }
            }
            Self::Magic { depth } => {
                let out = magic(vector, f(0), f(1), depth);
                if color {
                    out
                } else {
                    Vec3::splat((out.x + out.y + out.z) / 3.0)
                }
            }
            Self::Brick { layout } => {
                let params = BrickParams {
                    color1: v(0),
                    color2: v(1),
                    mortar: v(2),
                    scale: f(3),
                    mortar_size: f(4),
                    mortar_smooth: f(5),
                    bias: f(6),
                    brick_width: f(7),
                    row_height: f(8),
                };
                let out = brick(vector, &params, layout);
                if color {
                    out.color
                } else {
                    Vec3::splat(out.fac)
                }
            }
            Self::Gabor { three_d } => {
                let params = GaborParams {
                    scale: f(0),
                    frequency: f(1),
                    anisotropy: f(2),
                    orientation: v(3),
                };
                let out = if three_d {
                    gabor_3d(vector, &params)
                } else {
                    gabor_2d(vector, &params)
                };
                Vec3::splat(match output {
                    TextureOutput::Phase => out.phase,
                    TextureOutput::Intensity => out.intensity,
                    _ => out.value,
                })
            }
            Self::Noise { .. } | Self::Voronoi { .. } | Self::Wave { .. } => Vec3::ZERO,
        }
    }

    /// Rust source that rebuilds this kernel in a module importing `openpbr_core::textures`.
    pub fn rust_literal(self) -> String {
        const P: &str = "textures::";
        match self {
            Self::Noise {
                dimensions,
                noise_type,
                normalize,
            } => format!(
                "{P}TextureKernel::Noise {{ dimensions: {dimensions}, noise_type: {P}BlenderNoiseType::{noise_type:?}, normalize: {normalize} }}"
            ),
            Self::Voronoi {
                dimensions,
                feature,
                metric,
                normalize,
            } => format!(
                "{P}TextureKernel::Voronoi {{ dimensions: {dimensions}, feature: {P}VoronoiFeature::{feature:?}, metric: {P}VoronoiMetric::{metric:?}, normalize: {normalize} }}"
            ),
            Self::Wave {
                kind,
                bands_dir,
                rings_dir,
                profile,
            } => format!(
                "{P}TextureKernel::Wave {{ kind: {P}WaveKind::{kind:?}, bands_dir: {P}WaveBandsDir::{bands_dir:?}, rings_dir: {P}WaveRingsDir::{rings_dir:?}, profile: {P}WaveProfile::{profile:?} }}"
            ),
            Self::WhiteNoise { dimensions } => {
                format!("{P}TextureKernel::WhiteNoise {{ dimensions: {dimensions} }}")
            }
            Self::Magic { depth } => format!("{P}TextureKernel::Magic {{ depth: {depth} }}"),
            Self::Brick { layout } => format!(
                "{P}TextureKernel::Brick {{ layout: {P}BrickLayout {{ offset: {:?}_f32, offset_frequency: {}, squash: {:?}_f32, squash_frequency: {} }} }}",
                layout.offset, layout.offset_frequency, layout.squash, layout.squash_frequency
            ),
            Self::Gabor { three_d } => {
                format!("{P}TextureKernel::Gabor {{ three_d: {three_d} }}")
            }
        }
    }
}
