//! Blender 5.2.0's `attribute_math::DefaultMixer` for new face corners.
//!
//! Each group lists `(source corner, weight)` pairs. A group with weight `> 0` is the weighted
//! sum times `1.0f / total`. Otherwise it gets the mixer's default. An empty group means a
//! corner with no source face, which Blender fills with the type's default value.

use crate::matrix_ops::normalized_mat3_to_quat_safe;
use bevy_math::{Mat3, Mat4, Quat, Vec3, Vec4};
use std::f32::consts::{PI, TAU};

/// Weighted source corners of each new corner.
pub(super) type Groups = [Vec<(usize, f32)>];

/// `SimpleMixer` (and `ColorGeometry4fMixer` with `fallback` `(0, 0, 0, 1)`).
pub(super) fn mix_simple<T>(v: &[T], groups: &Groups, fallback: T) -> Vec<T>
where
    T: Copy + Default + std::ops::Add<Output = T> + std::ops::Mul<f32, Output = T>,
{
    groups
        .iter()
        .map(|g| {
            if g.is_empty() {
                return T::default();
            }
            let mut sum = T::default();
            let mut total = 0.0f32;
            for &(c, wt) in g {
                sum = sum + v[c] * wt;
                total += wt;
            }
            if total > 0.0 {
                sum * (1.0 / total)
            } else {
                fallback
            }
        })
        .collect()
}

/// `ColorGeometry4fMixer`: like [`mix_simple`] with an opaque black fallback.
pub(super) fn mix_colors(v: &[[f32; 4]], groups: &Groups) -> Vec<[f32; 4]> {
    let as_vec: Vec<Vec4> = v.iter().map(|c| Vec4::from_array(*c)).collect();
    mix_simple(&as_vec, groups, Vec4::new(0.0, 0.0, 0.0, 1.0))
        .into_iter()
        .map(|c| c.to_array())
        .collect()
}

/// Sums `to_acc(v) * weight` and the weights of one group.
fn accumulate<A, T>(v: &[T], g: &[(usize, f32)], to_acc: impl Fn(&T, f32) -> A) -> (A, f32)
where
    A: Default + std::ops::Add<Output = A>,
{
    g.iter()
        .fold((A::default(), 0.0f32), |(acc, total), &(c, wt)| {
            (acc + to_acc(&v[c], wt), total + wt)
        })
}

/// `SimpleMixerWithAccumulationType<int, double>`: the sum is a `double`, rounded half away.
pub(super) fn mix_ints(v: &[i32], groups: &Groups) -> Vec<i32> {
    groups
        .iter()
        .map(|g| {
            let (sum, total) = accumulate(v, g, |&x, wt| f64::from(x) * f64::from(wt));
            if total > 0.0 {
                (sum * f64::from(1.0 / total)).round() as i32
            } else {
                0
            }
        })
        .collect()
}

/// `DefaultMixerStruct<bool>`: the weighted average of 0/1 is true from one half up.
pub(super) fn mix_bools(v: &[bool], groups: &Groups) -> Vec<bool> {
    groups
        .iter()
        .map(|g| {
            let (sum, total) = accumulate(v, g, |&x, wt| if x { wt } else { 0.0 });
            total > 0.0 && sum * (1.0 / total) >= 0.5
        })
        .collect()
}

/// `QuaternionBase::expmap()` through `to_axis_angle`.
fn quat_expmap(q: Quat) -> Vec3 {
    let axis = Vec3::new(q.x, q.y, q.z);
    let sin_half = axis.length();
    if sin_half < 0.0005 {
        return Vec3::ZERO;
    }
    axis / sin_half * (sin_half.atan2(q.w) * 2.0)
}

/// `QuaternionBase::expmap(float3)`: the angle is wrapped to `[-pi, pi]`.
fn quat_from_expmap(e: Vec3) -> Quat {
    let angle = e.length();
    if angle == 0.0 {
        return Quat::IDENTITY;
    }
    let axis = e / angle;
    let wrapped = (angle + PI).rem_euclid(TAU) - PI;
    let (s, c) = (wrapped * 0.5).sin_cos();
    Quat::from_xyzw(axis.x * s, axis.y * s, axis.z * s, c)
}

/// `SimpleMixerWithAccumulationType<Quaternion, float3>`: mixes exponential maps.
pub(super) fn mix_quats(v: &[Quat], groups: &Groups) -> Vec<Quat> {
    groups
        .iter()
        .map(|g| {
            let (sum, total) = accumulate(v, g, |&q, wt| quat_expmap(q) * wt);
            if total > 0.0 {
                quat_from_expmap(sum * (1.0 / total))
            } else {
                Quat::IDENTITY
            }
        })
        .collect()
}

/// `normalize_and_get_length` of one column: a zero column stays zero.
fn normalize_col(c: Vec3) -> (Vec3, f32) {
    let len = c.length();
    if len > 0.0 {
        (c / len, len)
    } else {
        (Vec3::ZERO, 0.0)
    }
}

/// `to_loc_rot_scale_safe<true>`: a negative basis flips both rotation and scale.
fn loc_rot_scale(m: Mat4) -> (Vec3, Quat, Vec3) {
    let (x, sx) = normalize_col(m.x_axis.truncate());
    let (y, sy) = normalize_col(m.y_axis.truncate());
    let (z, sz) = normalize_col(m.z_axis.truncate());
    let mut basis = Mat3::from_cols(x, y, z);
    let mut scale = Vec3::new(sx, sy, sz);
    if basis.determinant() < 0.0 {
        basis = -basis;
        scale = -scale;
    }
    (
        m.w_axis.truncate(),
        normalized_mat3_to_quat_safe(basis),
        scale,
    )
}

/// One `float4x4Mixer` accumulation: location, rotation expmap and scale.
#[derive(Clone, Copy, Default)]
struct LocRotScale([Vec3; 3]);

impl std::ops::Add for LocRotScale {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self([self.0[0] + o.0[0], self.0[1] + o.0[1], self.0[2] + o.0[2]])
    }
}

/// `float4x4Mixer`: mixes location, rotation expmap and scale separately.
pub(super) fn mix_mats(v: &[Mat4], groups: &Groups) -> Vec<Mat4> {
    groups
        .iter()
        .map(|g| {
            let (sum, total) = accumulate(v, g, |&m, wt| {
                let (loc, rot, scale) = loc_rot_scale(m);
                LocRotScale([loc * wt, quat_expmap(rot) * wt, scale * wt])
            });
            if total > 0.0 {
                let inv = 1.0 / total;
                let [loc, rot, scale] = sum.0.map(|c| c * inv);
                Mat4::from_scale_rotation_translation(scale, quat_from_expmap(rot), loc)
            } else {
                Mat4::IDENTITY
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bools_take_the_weighted_majority() {
        let v = [true, false, false];
        let groups = vec![
            vec![(0, 0.5), (1, 0.25), (2, 0.25)],
            vec![(0, 0.4), (1, 0.6)],
            vec![],
        ];
        assert_eq!(mix_bools(&v, &groups), vec![true, false, false]);
    }

    #[test]
    fn colors_without_weight_fall_back_to_opaque_black() {
        let v = [[1.0, 1.0, 1.0, 1.0]];
        let groups = vec![vec![(0, 0.0)], vec![]];
        assert_eq!(
            mix_colors(&v, &groups),
            vec![[0.0, 0.0, 0.0, 1.0], [0.0; 4]]
        );
    }

    #[test]
    fn quaternion_expmap_round_trips() {
        let q = Quat::from_axis_angle(Vec3::new(0.0, 0.6, 0.8), 1.2);
        let back = quat_from_expmap(quat_expmap(q));
        assert!(back.abs_diff_eq(q, 1e-6));
        let mixed = mix_quats(&[q], &[vec![(0, 2.0)]]);
        assert!(mixed[0].abs_diff_eq(q, 1e-6));
    }
}
