//! Rotation, vector-alignment, and Blender right-handed Z-up to Bevy right-handed Y-up
//! coordinate conversions preserving determinant `+1` and outward triangle winding.

use bevy_math::{EulerRot, Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// Primary or pivot axis selector for `FunctionNodeAlignRotationToVector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AlignAxis {
    /// `+X` axis.
    X,
    /// `+Y` axis.
    Y,
    /// `+Z` axis.
    #[default]
    Z,
}

impl AlignAxis {
    /// Parses a Blender axis identifier (`"X"`, `"Y"`, `"Z"`).
    pub fn from_blender_str(s: &str) -> Self {
        match s {
            "X" => Self::X,
            "Y" => Self::Y,
            _ => Self::Z,
        }
    }

    /// Returns the unit basis vector for this axis.
    pub const fn unit_vec(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

/// Constructs a rotation from two axis directions, giving priority to the primary
/// direction. Degenerate inputs use Blender's deterministic perpendicular choices.
pub fn axes_to_rotation(
    primary_axis: AlignAxis,
    secondary_axis: AlignAxis,
    primary: Vec3,
    secondary: Vec3,
) -> Quat {
    // Blender compares these components exactly.
    #[allow(clippy::float_cmp)]
    fn perpendicular(v: Vec3) -> Vec3 {
        if v.x != -v.y {
            Vec3::new(-v.y, v.x, 0.)
        } else if v.x != -v.z {
            Vec3::new(-v.z, 0., v.x)
        } else {
            Vec3::new(0., -v.z, v.y)
        }
    }

    if primary_axis == secondary_axis {
        return Quat::IDENTITY;
    }
    let mut p = primary.normalize_or_zero();
    let mut s = secondary;
    let t = match (p == Vec3::ZERO, s == Vec3::ZERO) {
        (true, true) => return Quat::IDENTITY,
        (true, false) => {
            s = s.normalize_or_zero();
            p = perpendicular(s).normalize_or_zero();
            p.cross(s)
        }
        (false, true) => {
            s = perpendicular(p).normalize_or_zero();
            p.cross(s)
        }
        (false, false) => {
            let cross = p.cross(s);
            let normal = if cross == Vec3::ZERO {
                perpendicular(p)
            } else {
                cross
            }
            .normalize_or_zero();
            s = normal.cross(p);
            normal
        }
    };
    let a = primary_axis as usize;
    let b = secondary_axis as usize;
    let mut axes = [Vec3::ZERO; 3];
    axes[a] = p;
    axes[b] = s;
    axes[3 - a - b] = if (b + 1) % 3 == a { -t } else { t };
    Quat::from_mat3(&Mat3::from_cols(axes[0], axes[1], axes[2])).normalize()
}

/// Pivot axis constraint for `FunctionNodeAlignRotationToVector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AlignPivot {
    /// Shortest-arc geodesic alignment (`AUTO`).
    #[default]
    Auto,
    /// Constrain rotation around local `X`.
    X,
    /// Constrain rotation around local `Y`.
    Y,
    /// Constrain rotation around local `Z`.
    Z,
}

impl AlignPivot {
    /// Parses a Blender pivot-axis identifier (`"AUTO"`, `"X"`, `"Y"`, `"Z"`).
    pub fn from_blender_str(s: &str) -> Self {
        match s {
            "X" => Self::X,
            "Y" => Self::Y,
            "Z" => Self::Z,
            _ => Self::Auto,
        }
    }
}

/// Rotation mode for `ShaderNodeVectorRotate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VectorRotateMode {
    /// Arbitrary axis + angle (`AXIS_ANGLE`).
    #[default]
    AxisAngle,
    /// Rotation around `+X` (`X_AXIS`).
    XAxis,
    /// Rotation around `+Y` (`Y_AXIS`).
    YAxis,
    /// Rotation around `+Z` (`Z_AXIS`).
    ZAxis,
    /// Extrinsic `XYZ` Euler angles (`EULER_XYZ`).
    EulerXyz,
}

impl VectorRotateMode {
    /// Parses a Blender `ShaderNodeVectorRotate.rotation_type` string.
    pub fn from_blender_str(s: &str) -> Self {
        match s {
            "X_AXIS" => Self::XAxis,
            "Y_AXIS" => Self::YAxis,
            "Z_AXIS" => Self::ZAxis,
            "EULER_XYZ" => Self::EulerXyz,
            _ => Self::AxisAngle,
        }
    }
}

/// Converts a position vector from Blender Z-up `(x, y, z)` to Bevy/glTF Y-up `(x, z, -y)`.
#[inline]
pub const fn blender_pos_to_bevy(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

/// Converts a position vector from Bevy/glTF Y-up `(x, y, z)` back to Blender Z-up `(x, -z, y)`.
#[inline]
pub const fn bevy_pos_to_blender(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.z, v.y)
}

/// Converts a direction or normal vector from Blender Z-up `(x, y, z)` to Bevy/glTF Y-up `(x, z, -y)`.
#[inline]
pub const fn blender_dir_to_bevy(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

/// Orthogonal basis matrix `B` mapping Blender Z-up to Bevy Y-up (`det(B) = +1`).
#[inline]
pub fn basis_blender_to_bevy() -> Mat3 {
    Mat3::from_cols(Vec3::X, Vec3::NEG_Z, Vec3::Y)
}

/// Converts a Blender extrinsic `XYZ` Euler `(rx, ry, rz)` (`R = Rz * Ry * Rx`) into a `Mat3`.
#[inline]
pub fn euler_xyz_to_mat3(euler_xyz: Vec3) -> Mat3 {
    Mat3::from_euler(EulerRot::ZYX, euler_xyz.z, euler_xyz.y, euler_xyz.x)
}

/// Converts a Blender extrinsic `XYZ` Euler `(rx, ry, rz)` into a normalized `Quat`.
#[inline]
pub fn euler_xyz_to_quat(euler_xyz: Vec3) -> Quat {
    Quat::from_euler(EulerRot::ZYX, euler_xyz.z, euler_xyz.y, euler_xyz.x).normalize()
}

/// Exact port of Blender `ShaderNodeVectorRotate` (`rotation_type = "EULER_XYZ"`, `center = 0`).
#[inline]
pub fn vector_rotate_euler_xyz(vec: Vec3, euler_xyz: Vec3) -> Vec3 {
    euler_xyz_to_mat3(euler_xyz) * vec
}

/// Full port of Blender `ShaderNodeVectorRotate` across all 5 rotation modes and `invert`.
pub fn vector_rotate(
    mode: VectorRotateMode,
    vec: Vec3,
    center: Vec3,
    axis: Vec3,
    angle: f32,
    euler_xyz: Vec3,
    invert: bool,
) -> Vec3 {
    let rel = vec - center;
    let signed_angle = if invert { -angle } else { angle };
    let rotated = match mode {
        VectorRotateMode::AxisAngle => {
            if axis.length_squared() < 1e-16 {
                rel
            } else {
                Quat::from_axis_angle(axis.normalize(), signed_angle) * rel
            }
        }
        VectorRotateMode::XAxis => Quat::from_rotation_x(signed_angle) * rel,
        VectorRotateMode::YAxis => Quat::from_rotation_y(signed_angle) * rel,
        VectorRotateMode::ZAxis => Quat::from_rotation_z(signed_angle) * rel,
        VectorRotateMode::EulerXyz => {
            let m = euler_xyz_to_mat3(euler_xyz);
            if invert { m.transpose() * rel } else { m * rel }
        }
    };
    center + rotated
}

/// Exact port of Blender `FunctionNodeAlignRotationToVector` (`axis = "Z"`, `pivot_axis = "AUTO"`).
#[inline]
pub fn align_rotation_to_vector_z_auto(vec: Vec3) -> Quat {
    let len_sq = vec.length_squared();
    if len_sq < 1e-20 {
        return Quat::IDENTITY;
    }
    let dir = vec / len_sq.sqrt();
    if dir.z < -0.999_999 {
        Quat::from_rotation_y(-PI)
    } else if dir.z > 0.999_999 {
        Quat::IDENTITY
    } else {
        Quat::from_rotation_arc(Vec3::Z, dir)
    }
}

/// General port of Blender `FunctionNodeAlignRotationToVector` supporting arbitrary primary axis,
/// pivot constraint (`AUTO`, `X`, `Y`, `Z`), initial `base_rotation`, and `factor` interpolation.
pub fn align_rotation_to_vector(
    axis: AlignAxis,
    pivot: AlignPivot,
    base_rotation: Quat,
    factor: f32,
    target_vec: Vec3,
) -> Quat {
    if target_vec.length_squared() < 1e-20 {
        return base_rotation;
    }
    if axis == AlignAxis::Z && pivot == AlignPivot::Auto && base_rotation == Quat::IDENTITY {
        let full = align_rotation_to_vector_z_auto(target_vec);
        return if (factor - 1.0).abs() < 1e-6 {
            full
        } else {
            Quat::IDENTITY.slerp(full, factor.clamp(0.0, 1.0))
        };
    }

    let target_dir = target_vec.normalize();
    let cur_main = (base_rotation * axis.unit_vec()).normalize_or_zero();
    let delta = match pivot {
        AlignPivot::Auto => {
            let d = cur_main.dot(target_dir);
            if d > 0.999_999 {
                Quat::IDENTITY
            } else if d < -0.999_999 {
                let ortho = if cur_main.z.abs() > 0.9 {
                    Vec3::Y
                } else {
                    Vec3::Z
                };
                let rot_axis = cur_main.cross(ortho).normalize_or_zero();
                Quat::from_axis_angle(rot_axis, -PI)
            } else {
                Quat::from_rotation_arc(cur_main, target_dir)
            }
        }
        AlignPivot::X | AlignPivot::Y | AlignPivot::Z => {
            let piv_local = match pivot {
                AlignPivot::X => Vec3::X,
                AlignPivot::Y => Vec3::Y,
                AlignPivot::Z | AlignPivot::Auto => Vec3::Z,
            };
            let piv_world = (base_rotation * piv_local).normalize_or_zero();
            let a_proj = (cur_main - piv_world * cur_main.dot(piv_world)).normalize_or_zero();
            let b_proj = (target_dir - piv_world * target_dir.dot(piv_world)).normalize_or_zero();
            if a_proj.length_squared() < 1e-12 || b_proj.length_squared() < 1e-12 {
                Quat::IDENTITY
            } else {
                let sin_a = a_proj.cross(b_proj).dot(piv_world);
                let cos_a = a_proj.dot(b_proj);
                Quat::from_axis_angle(piv_world, sin_a.atan2(cos_a))
            }
        }
    };
    let full = (delta * base_rotation).normalize();
    base_rotation
        .slerp(full, factor.clamp(0.0, 1.0))
        .normalize()
}

/// Composes two rotations (`FunctionNodeRotateRotation`) in global or local space.
#[inline]
pub fn rotate_rotation(rot: Quat, rotate_by: Quat, local_space: bool) -> Quat {
    if local_space {
        (rot * rotate_by).normalize()
    } else {
        (rotate_by * rot).normalize()
    }
}

/// Exact port of Blender `FunctionNodeRotationToEuler` (`BLI_math_rotation::mat3_normalized_to_eul`,
/// extrinsic `XYZ` Euler `(rx, ry, rz)` selecting the candidate with smaller L1 norm).
#[inline]
pub fn quat_to_euler_xyz(q: Quat) -> Vec3 {
    let m = Mat3::from_quat(q.normalize());
    let c0 = m.x_axis;
    let c1 = m.y_axis;
    let c2 = m.z_axis;
    let cy = c0.x.hypot(c0.y);
    if cy > 16.0 * f32::EPSILON {
        let eul1 = Vec3::new(c1.z.atan2(c2.z), (-c0.z).atan2(cy), c0.y.atan2(c0.x));
        let eul2 = Vec3::new(
            (-c1.z).atan2(-c2.z),
            (-c0.z).atan2(-cy),
            (-c0.y).atan2(-c0.x),
        );
        let l1_a = eul1.x.abs() + eul1.y.abs() + eul1.z.abs();
        let l1_b = eul2.x.abs() + eul2.y.abs() + eul2.z.abs();
        if l1_a > l1_b { eul2 } else { eul1 }
    } else {
        Vec3::new((-c2.y).atan2(c1.y), (-c0.z).atan2(cy), 0.0)
    }
}

/// Conjugates a Blender Z-up affine transform `(translation_zup, euler_xyz_zup, scale_zup)`
/// into Bevy Y-up `(translation_yup, rotation_yup, scale_yup)` for a mesh whose rest vertices
/// were converted via [`blender_pos_to_bevy`].
#[inline]
pub fn blender_matrix_to_bevy_transform(
    translation_zup: Vec3,
    euler_xyz_zup: Vec3,
    scale_zup: Vec3,
) -> (Vec3, Quat, Vec3) {
    let b = basis_blender_to_bevy();
    let r_blend = euler_xyz_to_mat3(euler_xyz_zup);
    let r_bevy = b * r_blend * b.transpose();
    let q_bevy = Quat::from_mat3(&r_bevy).normalize();
    let s_bevy = Vec3::new(scale_zup.x, scale_zup.z, scale_zup.y);
    let t_bevy = blender_pos_to_bevy(translation_zup);
    (t_bevy, q_bevy, s_bevy)
}

/// Builds a 4×4 authoring Z-up affine matrix from `(translation_zup, euler_xyz_zup, scale_zup)`.
#[inline]
pub fn zup_trs_to_mat4(translation_zup: Vec3, euler_xyz_zup: Vec3, scale_zup: Vec3) -> Mat4 {
    let r = euler_xyz_to_mat3(euler_xyz_zup);
    let m3 = Mat3::from_cols(
        r.x_axis * scale_zup.x,
        r.y_axis * scale_zup.y,
        r.z_axis * scale_zup.z,
    );
    Mat4::from_mat3_translation(m3, translation_zup)
}

/// Conjugates a composed 4×4 authoring Z-up affine matrix into Bevy Y-up
/// `(translation_yup, rotation_yup, scale_yup)`, returning `None` when the scale collapses to zero
/// (indicating an invisible/degenerate zero-sized instance).
#[inline]
pub fn blender_mat4_to_bevy_trs(mat_zup: Mat4) -> Option<(Vec3, Quat, Vec3)> {
    let b = basis_blender_to_bevy();
    let a_zup = Mat3::from_mat4(mat_zup);
    let t_zup = mat_zup.w_axis.truncate();
    let a_bevy = b * a_zup * b.transpose();
    let t_bevy = blender_pos_to_bevy(t_zup);

    let sx = a_bevy.x_axis.length();
    let sy = a_bevy.y_axis.length();
    let sz = a_bevy.z_axis.length();
    if sx < 1e-7 || sy < 1e-7 || sz < 1e-7 {
        return None;
    }
    let sign = if a_bevy.determinant() < 0.0 {
        -1.0
    } else {
        1.0
    };
    let s_bevy = Vec3::new(sign * sx, sy, sz);
    let r_bevy = Mat3::from_cols(
        a_bevy.x_axis / s_bevy.x,
        a_bevy.y_axis / s_bevy.y,
        a_bevy.z_axis / s_bevy.z,
    );
    let q_bevy = Quat::from_mat3(&r_bevy).normalize();
    Some((t_bevy, q_bevy, s_bevy))
}
