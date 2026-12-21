//! Nishita 4-wavelength Earth atmospheric scattering (`SINGLE_SCATTERING` / `MULTIPLE_SCATTERING`)
//! ported from Blender 5.2 `intern/sky/source/sky_multiple_scattering.cpp` and `intern/cycles/kernel/svm/sky.h`.

use crate::sky::{direction_to_spherical, xyz_to_rgb_clamped};
use bevy_math::{Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_1_PI, FRAC_PI_2, PI, TAU};

const EARTH_RADIUS_KM: f32 = 6371.0;
const ATMOS_THICKNESS_KM: f32 = 100.0;
const ATMOS_RADIUS_KM: f32 = EARTH_RADIUS_KM + ATMOS_THICKNESS_KM;
const PHASE_ISOTROPIC: f32 = 0.25 * FRAC_1_PI;
const RAYLEIGH_PHASE_SCALE: f32 = (3.0 / 16.0) * FRAC_1_PI;
const MIE_G: f32 = 0.8;
const SQR_G: f32 = MIE_G * MIE_G;
const SUN_IRRADIANCE: Vec4 = Vec4::new(1.679, 1.828, 1.986, 1.307);
const MOL_SCATTER_BASE: Vec4 = Vec4::new(6.605e-3, 1.067e-2, 1.842e-2, 3.156e-2);
const OZONE_CROSS_SEC: Vec4 = Vec4::new(3.472e-25, 3.914e-25, 1.349e-25, 11.03e-27);
const OZONE_MEAN_DOBSON: f32 = 334.5;
const AEROSOL_ABS_CS: Vec4 = Vec4::new(2.8722e-24, 4.6168e-24, 7.9706e-24, 1.3578e-23);
const AEROSOL_SCAT_CS: Vec4 = Vec4::new(1.5908e-22, 1.7711e-22, 2.0942e-22, 2.4033e-22);
const AEROSOL_BASE_DENSITY: f32 = 1.3681e20;
const AEROSOL_BG_RATIO: f32 = 2e6 / 1.3681e20;
const AEROSOL_HEIGHT_SCALE: f32 = 0.73;

const SPECTRAL_XYZ: [Vec3; 4] = [
    Vec3::new(53.386_917, 22.981_337, 0.0),
    Vec3::new(43.904_846, 71.347_79, 0.102_506_87),
    Vec3::new(1.613_727_8, 18.422_96, 31.742_922),
    Vec3::new(20.762_669, 2.361_421_3, 110.480_1),
];

/// Precomputed parameters for Nishita atmospheric sky evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NishitaParams {
    /// Include multiple-scattering and ground bounce approximation.
    pub multiple_scattering: bool,
    /// Wrapped solar elevation angle in `[-pi/2, pi/2]`.
    pub sun_elevation: f32,
    /// Wrapped solar rotation angle in `[0, 2*pi]`.
    pub sun_rotation: f32,
    /// Solar disc angular diameter in radians (`-1.0` when `sun_disc == false`).
    pub angular_diameter: f32,
    /// Solar disc intensity multiplier.
    pub sun_intensity: f32,
    /// Negative horizon angle (`-earth_intersection_angle`).
    pub earth_intersection_angle: f32,
    /// Precomputed CIE XYZ radiance at the bottom of the solar disc.
    pub pixel_bottom: [f32; 3],
    /// Precomputed CIE XYZ radiance at the top of the solar disc.
    pub pixel_top: [f32; 3],
    /// Observer altitude in kilometers (`[0.001, 99.999]`).
    pub altitude_km: f32,
    /// Relative molecular air density.
    pub air_density: f32,
    /// Relative aerosol dust density.
    pub aerosol_density: f32,
    /// Relative stratospheric ozone density.
    pub ozone_density: f32,
}

#[inline]
fn spectral_to_xyz(spec: Vec4) -> Vec3 {
    SPECTRAL_XYZ[0] * spec.x
        + SPECTRAL_XYZ[1] * spec.y
        + SPECTRAL_XYZ[2] * spec.z
        + SPECTRAL_XYZ[3] * spec.w
}

#[inline]
fn ray_sphere_intersect(pos: Vec3, dir: Vec3, radius: f32) -> f32 {
    let b = pos.dot(dir);
    let c = pos.length_squared() - radius * radius;
    if c > 0.0 && b > 0.0 {
        return -1.0;
    }
    let d = b * b - c;
    if d < 0.0 {
        return -1.0;
    }
    let sd = d.sqrt();
    if d >= b * b { -b + sd } else { -b - sd }
}

#[inline]
fn collision_coeffs(h_km: f32, air: f32, aerosol: f32, ozone: f32) -> (Vec4, Vec4, Vec4) {
    let aer_d =
        AEROSOL_BASE_DENSITY * ((-h_km / AEROSOL_HEIGHT_SCALE).exp() + AEROSOL_BG_RATIO) * aerosol;
    let aer_abs = AEROSOL_ABS_CS * aer_d;
    let aer_scat = AEROSOL_SCAT_CS * aer_d;
    let log_h = h_km.max(1e-4).ln();
    let d_oz = 3.785_474e20 * (-(log_h - 3.22261).powi(2) * 5.555_555_3 - log_h).exp();
    let mol_abs = OZONE_CROSS_SEC * (OZONE_MEAN_DOBSON * d_oz * ozone);
    let mol_scat = MOL_SCATTER_BASE * (-0.077_719_71 * h_km.max(0.0).powf(1.163_642_4)).exp() * air;
    (mol_scat, aer_scat, aer_abs + aer_scat + mol_abs + mol_scat)
}

fn sun_transmittance(cos_theta: f32, norm_alt: f32, air: f32, aerosol: f32, ozone: f32) -> Vec4 {
    let sin_t = (1.0 - (cos_theta * cos_theta).min(1.0)).sqrt();
    let sun_dir = Vec3::new(-sin_t, 0.0, cos_theta);
    let r = EARTH_RADIUS_KM + ATMOS_THICKNESS_KM * norm_alt.clamp(0.0, 1.0);
    let origin = Vec3::new(0.0, 0.0, r);
    let t_d = ray_sphere_intersect(origin, sun_dir, ATMOS_RADIUS_KM);
    if t_d <= 0.0 {
        return Vec4::ZERO;
    }
    let steps = 16;
    let dt = t_d / (steps as f32);
    let mut acc = Vec4::ZERO;
    for s in 0..steps {
        let t = (s as f32 + 0.5) * dt;
        let alt = ((origin + sun_dir * t).length() - EARTH_RADIUS_KM).max(0.0);
        let (_, _, ext) = collision_coeffs(alt, air, aerosol, ozone);
        acc += ext * dt;
    }
    Vec4::new(
        (-acc.x).exp(),
        (-acc.y).exp(),
        (-acc.z).exp(),
        (-acc.w).exp(),
    )
}

#[inline]
fn simplify_sun_angles(mut elev: f32, mut rot: f32) -> (f32, f32) {
    elev %= TAU;
    if elev.abs() >= PI {
        elev -= 2.0_f32.copysign(elev) * PI;
    }
    if elev >= FRAC_PI_2 || elev <= -FRAC_PI_2 {
        elev = PI.copysign(elev) - elev;
        rot += PI;
    }
    rot %= TAU;
    if rot < 0.0 {
        rot += TAU;
    }
    (elev, TAU - rot)
}

impl NishitaParams {
    /// Precomputes Cycles Nishita sun disc and atmospheric parameters.
    #[expect(
        clippy::too_many_arguments,
        reason = "matches Blender ShaderNodeTexSky RNA property list"
    )]
    pub fn precompute(
        multiple_scattering: bool,
        sun_disc: bool,
        sun_size: f32,
        sun_intensity: f32,
        sun_elevation: f32,
        sun_rotation: f32,
        altitude_m: f32,
        air_density: f32,
        aerosol_density: f32,
        ozone_density: f32,
    ) -> Self {
        let (elev, rot) = simplify_sun_angles(sun_elevation, sun_rotation);
        let alt_km = altitude_m.clamp(1.0, 99_999.0) * 0.001;
        let ang_diam = sun_size.max(0.0005);
        let half_ang = ang_diam * 0.5;
        let solid_angle = (TAU * (1.0 - half_ang.cos())).max(1e-8);
        let norm_alt = alt_km / ATMOS_THICKNESS_KM;
        let sun_xyz = |el: f32| {
            if !multiple_scattering && el <= 0.0 {
                return [0.0; 3];
            }
            let cos_z = (FRAC_PI_2 - el).cos();
            let tr =
                sun_transmittance(cos_z, norm_alt, air_density, aerosol_density, ozone_density);
            spectral_to_xyz(SUN_IRRADIANCE * tr / solid_angle).to_array()
        };
        let earth_angle = FRAC_PI_2
            - (EARTH_RADIUS_KM / (EARTH_RADIUS_KM + alt_km))
                .clamp(-1.0, 1.0)
                .asin();
        Self {
            multiple_scattering,
            sun_elevation: elev,
            sun_rotation: rot,
            angular_diameter: if sun_disc { ang_diam } else { -1.0 },
            sun_intensity,
            earth_intersection_angle: -earth_angle,
            pixel_bottom: sun_xyz(elev - half_ang),
            pixel_top: sun_xyz(elev + half_ang),
            altitude_km: alt_km,
            air_density,
            aerosol_density,
            ozone_density,
        }
    }

    fn eval_sky_inscattering(&self, azimuth: f32, elev: f32) -> Vec3 {
        let ray_dir = Vec3::new(
            elev.cos() * azimuth.cos(),
            elev.cos() * azimuth.sin(),
            elev.sin(),
        );
        let cos_sun_z = (FRAC_PI_2 - self.sun_elevation).cos();
        let sin_sun_z = (1.0 - (cos_sun_z * cos_sun_z).min(1.0)).sqrt();
        let sun_dir = Vec3::new(-sin_sun_z, 0.0, cos_sun_z);
        let origin = Vec3::new(0.0, 0.0, EARTH_RADIUS_KM + self.altitude_km);
        let atmos_d = ray_sphere_intersect(origin, ray_dir, ATMOS_RADIUS_KM);
        let ground_d = ray_sphere_intersect(origin, ray_dir, EARTH_RADIUS_KM);
        let t_d = if ground_d < 0.0 { atmos_d } else { ground_d };
        if t_d <= 0.0 {
            return Vec3::ZERO;
        }
        let cos_theta = (-ray_dir).dot(sun_dir);
        let mol_phase = RAYLEIGH_PHASE_SCALE * (1.0 + cos_theta * cos_theta);
        let den = 1.0 + SQR_G + 2.0 * MIE_G * cos_theta;
        let aer_phase = PHASE_ISOTROPIC * (1.0 - SQR_G) / (den * den.max(1e-8).sqrt());
        let steps = 16;
        let dt = t_d / (steps as f32);
        let mut l_acc = Vec4::ZERO;
        let mut tr = Vec4::ONE;
        let t_zenith0 = if self.multiple_scattering {
            sun_transmittance(
                1.0,
                0.0,
                self.air_density,
                self.aerosol_density,
                self.ozone_density,
            )
        } else {
            Vec4::ZERO
        };
        for i in 0..steps {
            let x_t = origin + ray_dir * ((i as f32 + 0.5) * dt);
            let d = x_t.length();
            let alt = (d - EARTH_RADIUS_KM).max(0.0);
            let norm_h = (alt / ATMOS_THICKNESS_KM).clamp(0.0, 1.0);
            let s_cos = (x_t / d).dot(sun_dir);
            let (mol_s, aer_s, ext) = collision_coeffs(
                alt,
                self.air_density,
                self.aerosol_density,
                self.ozone_density,
            );
            let t_sun = sun_transmittance(
                s_cos,
                norm_h,
                self.air_density,
                self.aerosol_density,
                self.ozone_density,
            );
            let ms = if self.multiple_scattering {
                let ratio = (EARTH_RADIUS_KM / d).min(1.0);
                let omega = TAU * (1.0 - (1.0 - ratio * ratio).max(0.0).sqrt());
                let t_gnd = sun_transmittance(
                    s_cos,
                    0.0,
                    self.air_density,
                    self.aerosol_density,
                    self.ozone_density,
                );
                let t_zen_h = sun_transmittance(
                    1.0,
                    norm_h,
                    self.air_density,
                    self.aerosol_density,
                    self.ozone_density,
                )
                .max(Vec4::splat(1e-6));
                let l_gnd = PHASE_ISOTROPIC
                    * omega
                    * (0.3 * FRAC_1_PI)
                    * t_gnd
                    * (t_zenith0 / t_zen_h)
                    * s_cos.max(0.0);
                let l_ms = 0.02
                    * Vec4::new(0.217, 0.347, 0.594, 1.0)
                    * (1.0 / (1.0 + 5.0 * (-17.92 * s_cos).exp()));
                l_ms + l_gnd
            } else {
                Vec4::ZERO
            };
            let s_rad = SUN_IRRADIANCE
                * (mol_s * (mol_phase * t_sun + ms) + aer_s * (aer_phase * t_sun + ms));
            let step_tr = Vec4::new(
                (-dt * ext.x).exp(),
                (-dt * ext.y).exp(),
                (-dt * ext.z).exp(),
                (-dt * ext.w).exp(),
            );
            let s_int = (s_rad - s_rad * step_tr) / ext.max(Vec4::splat(1e-7));
            l_acc += tr * s_int;
            tr *= step_tr;
        }
        spectral_to_xyz(l_acc)
    }

    /// Evaluates Cycles `sky_radiance_nishita` at direction `dir` in Linear Rec.709 RGB.
    pub fn eval(&self, dir: Vec3) -> Vec3 {
        let sph = direction_to_spherical(dir);
        let dir_elev = FRAC_PI_2 - sph.x;
        let mut xyz = Vec3::ZERO;
        if self.angular_diameter >= 0.0 && dir_elev > self.earth_intersection_angle {
            let st = self.sun_elevation - FRAC_PI_2;
            let sp = self.sun_rotation - FRAC_PI_2;
            let sun_dir = Vec3::new(st.sin() * sp.cos(), st.sin() * sp.sin(), st.cos());
            let unit_dir = dir.try_normalize().unwrap_or(Vec3::Z);
            let sun_angle = 2.0 * ((unit_dir - sun_dir).length() * 0.5).clamp(0.0, 1.0).asin();
            let half_ang = self.angular_diameter * 0.5;
            if sun_angle < half_ang {
                let y = ((dir_elev - self.sun_elevation) / self.angular_diameter) + 0.5;
                let ratio = (sun_angle / half_ang).clamp(0.0, 1.0);
                let limb = 1.0 - 0.6 * (1.0 - (1.0 - ratio * ratio).sqrt());
                let bot = Vec3::from_array(self.pixel_bottom);
                let top = Vec3::from_array(self.pixel_top);
                xyz = bot.lerp(top, y) * (self.sun_intensity * limb);
            }
        }
        let u = ((-sph.y - FRAC_PI_2 + self.sun_rotation) / TAU).rem_euclid(1.0);
        let u_mirror = if u > 0.5 { 1.0 - u } else { u };
        let azimuth = TAU * u_mirror;
        xyz += self.eval_sky_inscattering(azimuth, dir_elev);
        xyz_to_rgb_clamped(xyz)
    }
}
