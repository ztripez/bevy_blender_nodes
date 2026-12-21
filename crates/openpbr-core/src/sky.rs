//! Cycles-exact `ShaderNodeTexSky` models: Preetham (1999), Hosek-Wilkie (2012/2013),
//! and Nishita single/multiple atmospheric scattering.

use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Precomputed parameters for [`crate::expr::ExprNode::SkyTexture`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SkyModelParams {
    /// Preetham 1999 analytical Perez sky dome (`PREETHAM`).
    Preetham {
        /// Solar azimuth angle in radians.
        sunphi: f32,
        /// Solar zenith angle in radians.
        suntheta: f32,
        /// Zenith `(Y, x, y)` normalization factors.
        radiance: [f32; 3],
        /// Perez `Y` luminance coefficients.
        config_x: [f32; 5],
        /// Perez `x` chromaticity coefficients.
        config_y: [f32; 5],
        /// Perez `y` chromaticity coefficients.
        config_z: [f32; 5],
    },
    /// Hosek-Wilkie 2012/2013 CIE XYZ sky dome (`HOSEK_WILKIE`).
    HosekWilkie {
        /// Solar azimuth angle in radians.
        sunphi: f32,
        /// Clamped solar zenith angle `[0, pi/2]`.
        suntheta: f32,
        /// Precomputed XYZ channel radiances.
        radiance: [f32; 3],
        /// 9-term Hosek configuration for CIE `X`.
        config_x: [f32; 9],
        /// 9-term Hosek configuration for CIE `Y`.
        config_y: [f32; 9],
        /// 9-term Hosek configuration for CIE `Z`.
        config_z: [f32; 9],
    },
    /// Nishita physical Earth atmosphere (`SINGLE_SCATTERING` / `MULTIPLE_SCATTERING`).
    Nishita(crate::sky_nishita::NishitaParams),
}

/// Converts CIE 1931 D65 XYZ to clamped non-negative Linear Rec.709 RGB matching Blender 5.2 OCIO.
#[inline]
pub fn xyz_to_rgb_clamped(xyz: Vec3) -> Vec3 {
    let r = Vec3::new(3.240_97, -1.537_383_2, -0.498_610_8).dot(xyz);
    let g = Vec3::new(-0.969_243_6, 1.875_967_5, 0.041_555_1).dot(xyz);
    let b = Vec3::new(0.055_630_1, -0.203_977, 1.056_971_5).dot(xyz);
    Vec3::new(r.max(0.0), g.max(0.0), b.max(0.0))
}

#[inline]
pub(crate) fn direction_to_spherical(dir: Vec3) -> Vec2 {
    Vec2::new(dir.z.clamp(-1.0, 1.0).acos(), dir.y.atan2(dir.x))
}

#[inline]
fn sky_spherical_sun(dir: Vec3) -> Vec2 {
    Vec2::new(dir.z.clamp(-1.0, 1.0).acos(), dir.x.atan2(dir.y))
}

#[inline]
fn sky_angle_between(thetav: f32, phiv: f32, theta: f32, phi: f32) -> f32 {
    let cospsi = thetav.sin() * theta.sin() * (phi - phiv).cos() + thetav.cos() * theta.cos();
    cospsi.clamp(-1.0, 1.0).acos()
}

#[inline]
fn perez_fn(lam: &[f32; 5], theta: f32, gamma: f32) -> f32 {
    let ctheta = theta.cos();
    let cgamma = gamma.cos();
    (1.0 + lam[0] * (lam[1] / ctheta).exp())
        * (1.0 + lam[2] * (lam[3] * gamma).exp() + lam[4] * cgamma * cgamma)
}

#[inline]
fn hosek_fn(cfg: &[f32; 9], theta: f32, gamma: f32) -> f32 {
    let ctheta = theta.cos();
    let cgamma = gamma.cos();
    let exp_m = (cfg[4] * gamma).exp();
    let ray_m = cgamma * cgamma;
    let denom = (1.0 + cfg[8] * cfg[8] - 2.0 * cfg[8] * cgamma).max(1e-12);
    let mie_m = (1.0 + ray_m) / (denom * denom.sqrt());
    let zenith = ctheta.max(0.0).sqrt();
    (1.0 + cfg[0] * (cfg[1] / (ctheta + 0.01)).exp())
        * (cfg[2] + cfg[3] * exp_m + cfg[5] * ray_m + cfg[6] * mie_m + cfg[7] * zenith)
}

fn cook_hosek_poly(slice: &[f64], stride: usize, idx: usize, s: f64) -> f64 {
    let u = 1.0 - s;
    let s2 = s * s;
    let s3 = s2 * s;
    let u2 = u * u;
    let u3 = u2 * u;
    (u3 * u2) * slice[idx]
        + 5.0 * (u2 * u2) * s * slice[idx + stride]
        + 10.0 * u3 * s2 * slice[idx + 2 * stride]
        + 10.0 * u2 * s3 * slice[idx + 3 * stride]
        + 5.0 * u * (s2 * s2) * slice[idx + 4 * stride]
        + (s3 * s2) * slice[idx + 5 * stride]
}

fn cook_hosek_config(dataset: &[f64; 1080], turb: f64, albedo: f64, elevation: f64) -> [f32; 9] {
    let int_t = (turb as usize).clamp(1, 10);
    let rem = turb - (int_t as f64);
    let s = (elevation / (std::f64::consts::PI * 0.5)).cbrt();
    let mut cfg = [0.0_f64; 9];
    let low0 = 54 * (int_t - 1);
    let low1 = 540 + 54 * (int_t - 1);
    for (i, slot) in cfg.iter_mut().enumerate() {
        *slot = (1.0 - albedo) * (1.0 - rem) * cook_hosek_poly(&dataset[low0..], 9, i, s)
            + albedo * (1.0 - rem) * cook_hosek_poly(&dataset[low1..], 9, i, s);
    }
    if int_t < 10 {
        let hi0 = 54 * int_t;
        let hi1 = 540 + 54 * int_t;
        for (i, slot) in cfg.iter_mut().enumerate() {
            *slot += (1.0 - albedo) * rem * cook_hosek_poly(&dataset[hi0..], 9, i, s)
                + albedo * rem * cook_hosek_poly(&dataset[hi1..], 9, i, s);
        }
    }
    cfg.map(|v| v as f32)
}

fn cook_hosek_rad(dataset: &[f64; 120], turb: f64, albedo: f64, elevation: f64) -> f32 {
    let int_t = (turb as usize).clamp(1, 10);
    let rem = turb - (int_t as f64);
    let s = (elevation / (std::f64::consts::PI * 0.5)).cbrt();
    let low0 = 6 * (int_t - 1);
    let low1 = 60 + 6 * (int_t - 1);
    let mut res = (1.0 - albedo) * (1.0 - rem) * cook_hosek_poly(&dataset[low0..], 1, 0, s)
        + albedo * (1.0 - rem) * cook_hosek_poly(&dataset[low1..], 1, 0, s);
    if int_t < 10 {
        let hi0 = 6 * int_t;
        let hi1 = 60 + 6 * int_t;
        res += (1.0 - albedo) * rem * cook_hosek_poly(&dataset[hi0..], 1, 0, s)
            + albedo * rem * cook_hosek_poly(&dataset[hi1..], 1, 0, s);
    }
    res as f32
}

impl SkyModelParams {
    /// Precomputes Cycles `sky_texture_precompute_preetham` parameters.
    pub fn preetham(sun_dir: [f32; 3], turbidity: f32) -> Self {
        let sph = sky_spherical_sun(Vec3::from_array(sun_dir));
        let (theta, phi) = (sph.x, sph.y);
        let theta2 = theta * theta;
        let theta3 = theta2 * theta;
        let t = turbidity;
        let t2 = t * t;
        let chi = (4.0 / 9.0 - t / 120.0) * (PI - 2.0 * theta);
        let mut rad_x = ((4.0453 * t - 4.9710) * chi.tan() - 0.2155 * t + 2.4192) * 0.06;
        let mut rad_y = (0.00166 * theta3 - 0.00375 * theta2 + 0.00209 * theta) * t2
            + (-0.02903 * theta3 + 0.06377 * theta2 - 0.03202 * theta + 0.00394) * t
            + (0.11693 * theta3 - 0.21196 * theta2 + 0.06052 * theta + 0.25886);
        let mut rad_z = (0.00275 * theta3 - 0.00610 * theta2 + 0.00317 * theta) * t2
            + (-0.04214 * theta3 + 0.08970 * theta2 - 0.04153 * theta + 0.00516) * t
            + (0.15346 * theta3 - 0.26756 * theta2 + 0.06670 * theta + 0.26688);
        let config_x = [
            0.1787 * t - 1.4630,
            -0.3554 * t + 0.4275,
            -0.0227 * t + 5.3251,
            0.1206 * t - 2.5771,
            -0.0670 * t + 0.3703,
        ];
        let config_y = [
            -0.0193 * t - 0.2592,
            -0.0665 * t + 0.0008,
            -0.0004 * t + 0.2125,
            -0.0641 * t - 0.8989,
            -0.0033 * t + 0.0452,
        ];
        let config_z = [
            -0.0167 * t - 0.2608,
            -0.0950 * t + 0.0092,
            -0.0079 * t + 0.2102,
            -0.0441 * t - 1.6537,
            -0.0109 * t + 0.0529,
        ];
        rad_x /= perez_fn(&config_x, 0.0, theta);
        rad_y /= perez_fn(&config_y, 0.0, theta);
        rad_z /= perez_fn(&config_z, 0.0, theta);
        Self::Preetham {
            sunphi: phi,
            suntheta: theta,
            radiance: [rad_x, rad_y, rad_z],
            config_x,
            config_y,
            config_z,
        }
    }

    /// Precomputes Cycles `sky_texture_precompute_hosek` parameters.
    pub fn hosek_wilkie(sun_dir: [f32; 3], turbidity: f32, ground_albedo: f32) -> Self {
        let sph = sky_spherical_sun(Vec3::from_array(sun_dir));
        let theta = sph.x.clamp(0.0, FRAC_PI_2);
        let phi = sph.y;
        let turb = f64::from(turbidity.clamp(1.0, 10.0));
        let alb = f64::from(ground_albedo.clamp(0.0, 1.0));
        let elev = f64::from((FRAC_PI_2 - theta).max(0.0));
        let datasets = crate::sky_hosek_data::DATASETS_XYZ;
        let rad_sets = crate::sky_hosek_data::DATASETS_XYZ_RAD;
        Self::HosekWilkie {
            sunphi: phi,
            suntheta: theta,
            radiance: [
                cook_hosek_rad(rad_sets[0], turb, alb, elev),
                cook_hosek_rad(rad_sets[1], turb, alb, elev),
                cook_hosek_rad(rad_sets[2], turb, alb, elev),
            ],
            config_x: cook_hosek_config(datasets[0], turb, alb, elev),
            config_y: cook_hosek_config(datasets[1], turb, alb, elev),
            config_z: cook_hosek_config(datasets[2], turb, alb, elev),
        }
    }

    /// Evaluates the precomputed sky model at direction/coordinate `dir` in Linear Rec.709 RGB.
    pub fn eval(&self, dir: Vec3) -> Vec3 {
        match self {
            Self::Preetham {
                sunphi,
                suntheta,
                radiance,
                config_x,
                config_y,
                config_z,
            } => {
                let sph = direction_to_spherical(dir);
                let mut theta = sph.x;
                let phi = -sph.y + FRAC_PI_2;
                let gamma = sky_angle_between(theta, phi, *suntheta, *sunphi);
                theta = theta.min(FRAC_PI_2 - 0.001);
                let x = radiance[1] * perez_fn(config_y, theta, gamma);
                let y = radiance[2] * perez_fn(config_z, theta, gamma);
                let big_y = radiance[0] * perez_fn(config_x, theta, gamma);
                let xyz = if y.abs() > 0.0 {
                    let big_x = (x / y) * big_y;
                    let big_z = if big_y.abs() > 0.0 {
                        ((1.0 - x - y) / y) * big_y
                    } else {
                        0.0
                    };
                    Vec3::new(big_x, big_y, big_z)
                } else {
                    Vec3::new(0.0, big_y, 0.0)
                };
                xyz_to_rgb_clamped(xyz)
            }
            Self::HosekWilkie {
                sunphi,
                suntheta,
                radiance,
                config_x,
                config_y,
                config_z,
            } => {
                let sph = direction_to_spherical(dir);
                let mut theta = sph.x;
                let phi = -sph.y + FRAC_PI_2;
                let gamma = sky_angle_between(theta, phi, *suntheta, *sunphi);
                theta = theta.min(FRAC_PI_2 - 0.001);
                let xyz = Vec3::new(
                    hosek_fn(config_x, theta, gamma) * radiance[0],
                    hosek_fn(config_y, theta, gamma) * radiance[1],
                    hosek_fn(config_z, theta, gamma) * radiance[2],
                );
                xyz_to_rgb_clamped(xyz) * (TAU / 683.0)
            }
            Self::Nishita(params) => params.eval(dir),
        }
    }
}
