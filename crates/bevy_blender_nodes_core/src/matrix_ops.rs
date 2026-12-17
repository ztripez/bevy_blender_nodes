//! Runtime helpers for 4x4 matrices (`float4x4`), transforms, rotations, textures, and strings.

use crate::blender_hash::{hash_uint, hash_uint2, hash_uint3, hash_uint4};
use crate::rotations::{euler_xyz_to_mat3, euler_xyz_to_quat};
use bevy_math::{DVec3, Mat3, Mat4, Quat, Vec3, Vec4};
use std::f64::consts::{PI, TAU};

/// Builds a column-major 4x4 matrix from 16 scalars (`Column 1 Row 1..4` .. `Column 4 Row 1..4`).
#[must_use]
pub const fn combine_matrix(elements: [f32; 16]) -> Mat4 {
    Mat4::from_cols_array(&elements)
}

/// Reads a single element `(col, row)` (`0..4`) from `matrix` (`FunctionNodeSeparateMatrix`).
#[must_use]
pub fn separate_matrix_element(matrix: Mat4, col: usize, row: usize) -> f32 {
    if col < 4 && row < 4 {
        matrix.col(col)[row]
    } else {
        0.0
    }
}

/// Builds a 4x4 affine transform matrix from translation, rotation quaternion, and scale
/// (`FunctionNodeCombineTransform`).
#[must_use]
pub fn combine_transform(translation: Vec3, rotation: Quat, scale: Vec3) -> Mat4 {
    let q = if rotation.length_squared() > 0.0 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    };
    Mat4::from_scale_rotation_translation(scale, q, translation)
}

/// Converts a normalized 3x3 column basis into a quaternion using Blender's
/// `normalized_to_quaternion_safe` convention (XYZ Euler decomposition -> quaternion).
#[must_use]
pub fn normalized_mat3_to_quat_safe(m: Mat3) -> Quat {
    let c0 = m.x_axis;
    let c1 = m.y_axis;
    let c2 = m.z_axis;
    let cy = c0.x.hypot(c0.y);
    let euler = if cy > 16.0 * f32::EPSILON {
        Vec3::new(c1.z.atan2(c2.z), (-c0.z).atan2(cy), c0.y.atan2(c0.x))
    } else {
        Vec3::new((-c2.y).atan2(c1.y), (-c0.z).atan2(cy), 0.0)
    };
    euler_xyz_to_quat(euler)
}

/// Decomposes a 4x4 matrix into `(translation, rotation, unsigned_scale)`
/// (`FunctionNodeSeparateTransform`).
#[must_use]
pub fn separate_transform(matrix: Mat4) -> (Vec3, Quat, Vec3) {
    let translation = matrix.w_axis.truncate();
    let c0 = matrix.x_axis.truncate();
    let c1 = matrix.y_axis.truncate();
    let c2 = matrix.z_axis.truncate();
    let sx = c0.length();
    let sy = c1.length();
    let sz = c2.length();
    let scale = Vec3::new(sx, sy, sz);
    let norm_mat = Mat3::from_cols(
        if sx > 0.0 { c0 / sx } else { Vec3::ZERO },
        if sy > 0.0 { c1 / sy } else { Vec3::ZERO },
        if sz > 0.0 { c2 / sz } else { Vec3::ZERO },
    );
    let rotation = normalized_mat3_to_quat_safe(norm_mat);
    (translation, rotation, scale)
}

/// Multiplies two 4x4 matrices (`FunctionNodeMatrixMultiply`).
#[must_use]
pub fn matrix_multiply(a: Mat4, b: Mat4) -> Mat4 {
    a * b
}

/// Returns the transpose of `matrix` (`FunctionNodeTransposeMatrix`).
#[must_use]
pub fn transpose_matrix(matrix: Mat4) -> Mat4 {
    matrix.transpose()
}

/// Computes the 4x4 determinant in `f64` and returns it as `f32` (`FunctionNodeMatrixDeterminant`).
#[must_use]
pub fn matrix_determinant(matrix: Mat4) -> f32 {
    let (_, det) = adjugate_and_det_f64(matrix);
    det as f32
}

/// Computes the inverse of `matrix` in `f64` precision (`FunctionNodeInvertMatrix`).
///
/// Returns `(Mat4::IDENTITY, false)` when singular (`det == 0` or non-finite).
#[must_use]
pub fn invert_matrix(matrix: Mat4) -> (Mat4, bool) {
    let (adj, det) = adjugate_and_det_f64(matrix);
    if det == 0.0 || !det.is_finite() {
        return (Mat4::IDENTITY, false);
    }
    let inv_det = 1.0_f64 / det;
    let mut cols = [0.0_f32; 16];
    for (dst, val) in cols.iter_mut().zip(adj) {
        let f = (val * inv_det) as f32;
        if !f.is_finite() {
            return (Mat4::IDENTITY, false);
        }
        *dst = f;
    }
    (Mat4::from_cols_array(&cols), true)
}

/// Computes `(U, S, V)` SVD of the upper-left 3x3 submatrix of `matrix` (`FunctionNodeMatrixSVD`).
///
/// Uses two-sided Kogbetliantz / Jacobi sweeps matching Blender's `BLI_svd_m3`, returning
/// orthogonal 4x4 matrices `U`, `V` (with identity 4th row/col) and descending `S >= 0`
/// such that `M_3x3 = U_3x3 * diag(S) * V_3x3^T`.
#[must_use]
pub fn matrix_svd(matrix: Mat4) -> (Mat4, Vec3, Mat4) {
    let mut a = [[0.0_f64; 3]; 3];
    let mut scale = 0.0_f64;
    for (c, col_vec) in [matrix.x_axis, matrix.y_axis, matrix.z_axis]
        .into_iter()
        .enumerate()
    {
        for r in 0..3 {
            let v = f64::from(col_vec[r]);
            if !v.is_finite() {
                return (Mat4::IDENTITY, Vec3::ZERO, Mat4::IDENTITY);
            }
            a[r][c] = v;
            scale = scale.max(v.abs());
        }
    }
    if scale == 0.0 {
        return (Mat4::IDENTITY, Vec3::ZERO, Mat4::IDENTITY);
    }
    let inv_scale = 1.0 / scale;
    for row in &mut a {
        for val in row {
            *val *= inv_scale;
        }
    }

    let mut u = [[1.0_f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut v = [[1.0_f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    for _ in 0..32 {
        let mut changed = false;
        for (p, q) in [(1usize, 0usize), (2, 0), (2, 1)] {
            if jacobi_svd_step_2x2(&mut a, &mut u, &mut v, p, q) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut s = [a[0][0], a[1][1], a[2][2]];
    for (i, si) in s.iter_mut().enumerate() {
        if *si < 0.0 {
            *si = -*si;
            for row in &mut u {
                row[i] = -row[i];
            }
        }
    }

    let mut order = [0usize, 1, 2];
    if s[order[0]] < s[order[1]] {
        order.swap(0, 1);
    }
    if s[order[1]] < s[order[2]] {
        order.swap(1, 2);
    }
    if s[order[0]] < s[order[1]] {
        order.swap(0, 1);
    }

    let s_out = Vec3::new(
        (s[order[0]] * scale) as f32,
        (s[order[1]] * scale) as f32,
        (s[order[2]] * scale) as f32,
    );
    (
        mat3_cols_to_mat4(&u, order),
        s_out,
        mat3_cols_to_mat4(&v, order),
    )
}

/// Transforms a 3D point by `matrix` (`FunctionNodeTransformPoint`).
#[must_use]
pub fn transform_point(point: Vec3, matrix: Mat4) -> Vec3 {
    matrix.transform_point3(point)
}

/// Transforms a 3D direction vector using the upper-left 3x3 of `matrix`
/// (`FunctionNodeTransformDirection`).
#[must_use]
pub fn transform_direction(direction: Vec3, matrix: Mat4) -> Vec3 {
    matrix.transform_vector3(direction)
}

/// Projects a 3D point with perspective divide by `w` (`FunctionNodeProjectPoint`).
#[must_use]
pub fn project_point(point: Vec3, matrix: Mat4) -> Vec3 {
    let v = matrix * point.extend(1.0);
    v.truncate() / v.w
}

fn adjugate_and_det_f64(m: Mat4) -> ([f64; 16], f64) {
    let raw = m.to_cols_array();
    let mut c = [0.0_f64; 16];
    for (dst, &src) in c.iter_mut().zip(&raw) {
        *dst = f64::from(src);
    }
    // c[col * 4 + row]
    let m00 = c[0];
    let m10 = c[1];
    let m20 = c[2];
    let m30 = c[3];
    let m01 = c[4];
    let m11 = c[5];
    let m21 = c[6];
    let m31 = c[7];
    let m02 = c[8];
    let m12 = c[9];
    let m22 = c[10];
    let m32 = c[11];
    let m03 = c[12];
    let m13 = c[13];
    let m23 = c[14];
    let m33 = c[15];

    let s0 = m00 * m11 - m10 * m01;
    let s1 = m00 * m12 - m10 * m02;
    let s2 = m00 * m13 - m10 * m03;
    let s3 = m01 * m12 - m11 * m02;
    let s4 = m01 * m13 - m11 * m03;
    let s5 = m02 * m13 - m12 * m03;

    let c5 = m22 * m33 - m32 * m23;
    let c4 = m21 * m33 - m31 * m23;
    let c3 = m21 * m32 - m31 * m22;
    let c2 = m20 * m33 - m30 * m23;
    let c1 = m20 * m32 - m30 * m22;
    let c0 = m20 * m31 - m30 * m21;

    let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;

    // Adjugate stored in column-major order matching Mat4::to_cols_array.
    let adj = [
        // Column 0
        m11 * c5 - m12 * c4 + m13 * c3,
        -m10 * c5 + m12 * c2 - m13 * c1,
        m10 * c4 - m11 * c2 + m13 * c0,
        -m10 * c3 + m11 * c1 - m12 * c0,
        // Column 1
        -m01 * c5 + m02 * c4 - m03 * c3,
        m00 * c5 - m02 * c2 + m03 * c1,
        -m00 * c4 + m01 * c2 - m03 * c0,
        m00 * c3 - m01 * c1 + m02 * c0,
        // Column 2
        m31 * s5 - m32 * s4 + m33 * s3,
        -m30 * s5 + m32 * s2 - m33 * s1,
        m30 * s4 - m31 * s2 + m33 * s0,
        -m30 * s3 + m31 * s1 - m32 * s0,
        // Column 3
        -m21 * s5 + m22 * s4 - m23 * s3,
        m20 * s5 - m22 * s2 + m23 * s1,
        -m20 * s4 + m21 * s2 - m23 * s0,
        m20 * s3 - m21 * s1 + m22 * s0,
    ];
    (adj, det)
}

fn jacobi_svd_step_2x2(
    a: &mut [[f64; 3]; 3],
    u: &mut [[f64; 3]; 3],
    v: &mut [[f64; 3]; 3],
    p: usize,
    q: usize,
) -> bool {
    let m00 = a[p][p];
    let m01 = a[p][q];
    let m10 = a[q][p];
    let m11 = a[q][q];
    if m01.abs() <= 1e-13 && m10.abs() <= 1e-13 {
        return false;
    }

    let t = m00 + m11;
    let d = m10 - m01;
    let (c1, s1) = if t.abs() + d.abs() == 0.0 {
        (1.0, 0.0)
    } else {
        let r = t.hypot(d);
        (t / r, d / r)
    };

    let b00 = c1 * m00 + s1 * m10;
    let b01 = c1 * m01 + s1 * m11;
    let b11 = -s1 * m01 + c1 * m11;

    let (c2, s2) = if b01.abs() < 1e-15 * (b00.abs() + b11.abs() + 1e-30) {
        (1.0, 0.0)
    } else {
        let tau = (b11 - b00) / (2.0 * b01);
        let w = 1.0_f64.hypot(tau);
        let t2 = -1.0 / (tau + w.copysign(tau));
        let c = 1.0 / 1.0_f64.hypot(t2);
        (c, t2 * c)
    };

    let cl = c1 * c2 - s1 * s2;
    let sl = s1 * c2 + c1 * s2;

    // Rows `p` and `q` rotate together, so a single iterator does not fit.
    #[allow(clippy::needless_range_loop)]
    for col in 0..3 {
        let ap = a[p][col];
        let aq = a[q][col];
        a[p][col] = cl * ap + sl * aq;
        a[q][col] = -sl * ap + cl * aq;
    }
    for row in 0..3 {
        let ap = a[row][p];
        let aq = a[row][q];
        a[row][p] = c2 * ap + s2 * aq;
        a[row][q] = -s2 * ap + c2 * aq;

        let up = u[row][p];
        let uq = u[row][q];
        u[row][p] = cl * up + sl * uq;
        u[row][q] = -sl * up + cl * uq;

        let vp = v[row][p];
        let vq = v[row][q];
        v[row][p] = c2 * vp + s2 * vq;
        v[row][q] = -s2 * vp + c2 * vq;
    }
    true
}

fn mat3_cols_to_mat4(m: &[[f64; 3]; 3], order: [usize; 3]) -> Mat4 {
    let col = |c_idx: usize| -> Vec4 {
        let k = order[c_idx];
        Vec4::new(m[0][k] as f32, m[1][k] as f32, m[2][k] as f32, 0.0)
    };
    Mat4::from_cols(col(0), col(1), col(2), Vec4::W)
}

/// Converts a 3x3 rotation matrix into Blender extrinsic XYZ Euler angles `(rx, ry, rz)`
/// matching `BLI_math_rotation::mat3_to_eul`.
#[must_use]
pub fn mat3_to_euler_xyz(m: Mat3) -> Vec3 {
    let c0 = m.x_axis;
    let c1 = m.y_axis;
    let c2 = m.z_axis;
    let cy = c0.x.hypot(c0.y);
    if cy > 16.0 * f32::EPSILON {
        let e1 = Vec3::new(c1.z.atan2(c2.z), (-c0.z).atan2(cy), c0.y.atan2(c0.x));
        let e2 = Vec3::new(
            (-c1.z).atan2(-c2.z),
            (-c0.z).atan2(-cy),
            (-c0.y).atan2(-c0.x),
        );
        if e1.x.abs() + e1.y.abs() + e1.z.abs() > e2.x.abs() + e2.y.abs() + e2.z.abs() {
            e2
        } else {
            e1
        }
    } else {
        Vec3::new((-c2.y).atan2(c1.y), (-c0.z).atan2(cy), 0.0)
    }
}

fn local_axis_vec(axis: u8) -> Vec3 {
    match axis {
        0 => Vec3::X,
        1 => Vec3::Y,
        _ => Vec3::Z,
    }
}

/// Orients an extrinsic XYZ Euler rotation toward `vector` (`FunctionNodeAlignEulerToVector`).
///
/// `axis`: `0=X, 1=Y, 2=Z`. `pivot`: `0=AUTO, 1=X, 2=Y, 3=Z`.
#[must_use]
pub fn align_euler_to_vector(euler: Vec3, factor: f32, vector: Vec3, axis: u8, pivot: u8) -> Vec3 {
    if vector == Vec3::ZERO {
        return euler;
    }
    let main_local = local_axis_vec(axis);
    let old_rot = euler_xyz_to_mat3(euler);
    let old_axis = old_rot * main_local;

    let delta = if pivot == 0 {
        let new_axis = vector.normalize();
        let mut rot_axis = DVec3::cross(old_axis.as_dvec3(), new_axis.as_dvec3()).as_vec3();
        if rot_axis == Vec3::ZERO {
            rot_axis = DVec3::cross(old_axis.as_dvec3(), DVec3::X).as_vec3();
            if rot_axis == Vec3::ZERO {
                rot_axis = DVec3::cross(old_axis.as_dvec3(), DVec3::Y).as_vec3();
            }
        }
        let full_angle = old_axis.dot(new_axis).clamp(-1.0, 1.0).acos();
        Mat3::from_axis_angle(rot_axis.normalize_or(Vec3::Z), factor * full_angle)
    } else {
        if axis == pivot - 1 {
            return euler;
        }
        let pivot_axis = (old_rot * local_axis_vec(pivot - 1)).normalize_or(Vec3::Z);
        let p_old = old_axis - pivot_axis * old_axis.dot(pivot_axis);
        let p_vec = vector - pivot_axis * vector.dot(pivot_axis);
        let full_angle = if p_old.length_squared() < 1e-16 || p_vec.length_squared() < 1e-16 {
            0.0
        } else {
            pivot_axis.dot(p_old.cross(p_vec)).atan2(p_old.dot(p_vec))
        };
        Mat3::from_axis_angle(pivot_axis, factor * full_angle)
    };
    mat3_to_euler_xyz(delta * old_rot)
}

/// Applies a secondary Euler or axis-angle rotation in object or local space
/// (`FunctionNodeRotateEuler`).
#[must_use]
pub fn rotate_euler(
    input: Vec3,
    rotate_by: Vec3,
    axis: Vec3,
    angle: f32,
    is_axis_angle: bool,
    is_local: bool,
) -> Vec3 {
    let input_mat = euler_xyz_to_mat3(input);
    let rot_mat = if is_axis_angle {
        let len = axis.length();
        if len > 0.0 {
            Mat3::from_axis_angle(axis / len, angle)
        } else {
            Mat3::IDENTITY
        }
    } else {
        euler_xyz_to_mat3(rotate_by)
    };
    mat3_to_euler_xyz(if is_local {
        input_mat * rot_mat
    } else {
        rot_mat * input_mat
    })
}

/// Builds a normalized rotation quaternion from `(w, x, y, z)` (`FunctionNodeQuaternionToRotation`).
#[must_use]
pub fn quaternion_to_rotation(w: f32, x: f32, y: f32, z: f32) -> Quat {
    let q = Quat::from_xyzw(x, y, z, w);
    let len = q.length();
    if len > 0.0 { q / len } else { Quat::IDENTITY }
}

/// Reads a single quaternion component (`0=W, 1=X, 2=Y, 3=Z`) (`FunctionNodeRotationToQuaternion`).
#[must_use]
pub fn rotation_to_quaternion_elem(q: Quat, comp: u8) -> f32 {
    match comp {
        0 => q.w,
        1 => q.x,
        2 => q.y,
        _ => q.z,
    }
}

/// Extracts `(axis, angle)` from a quaternion matching Blender's `math::to_axis_angle`
/// (`FunctionNodeRotationToAxisAngle`).
#[must_use]
pub fn rotation_to_axis_angle(q: Quat) -> (Vec3, f32) {
    let len = q.length();
    let qn = if len > 0.0 { q / len } else { Quat::IDENTITY };
    let v = Vec3::new(qn.x, qn.y, qn.z);
    let sin_half = v.length();
    if sin_half <= 1e-6 {
        (Vec3::Y, 0.0)
    } else {
        (v / sin_half, 2.0 * qn.w.clamp(-1.0, 1.0).acos())
    }
}

/// Hashes a 32-bit integer with `seed` (`FunctionNodeHashValue`, `INT`).
#[must_use]
pub const fn hash_value_int(value: i32, seed: i32) -> i32 {
    hash_uint2(hash_uint(value as u32), seed as u32) as i32
}

/// Hashes a float bit-exact with `seed` (`FunctionNodeHashValue`, `FLOAT`).
#[must_use]
pub const fn hash_value_float(value: f32, seed: i32) -> i32 {
    hash_uint2(hash_uint(value.to_bits()), seed as u32) as i32
}

/// Hashes a 3D vector bit-exact with `seed` (`FunctionNodeHashValue`, `VECTOR`).
#[must_use]
pub const fn hash_value_vec3(value: Vec3, seed: i32) -> i32 {
    hash_uint2(
        hash_uint3(value.x.to_bits(), value.y.to_bits(), value.z.to_bits()),
        seed as u32,
    ) as i32
}

/// Hashes an RGBA color bit-exact with `seed` (`FunctionNodeHashValue`, `RGBA`).
#[must_use]
pub const fn hash_value_color(value: [f32; 4], seed: i32) -> i32 {
    hash_uint2(
        hash_uint4(
            value[0].to_bits(),
            value[1].to_bits(),
            value[2].to_bits(),
            value[3].to_bits(),
        ),
        seed as u32,
    ) as i32
}

/// Hashes a quaternion in `(w, x, y, z)` order with `seed` (`FunctionNodeHashValue`, `ROTATION`).
#[must_use]
pub fn hash_value_quat(value: Quat, seed: i32) -> i32 {
    hash_uint2(
        hash_uint4(
            value.w.to_bits(),
            value.x.to_bits(),
            value.y.to_bits(),
            value.z.to_bits(),
        ),
        seed as u32,
    ) as i32
}

/// Hashes a 4x4 matrix column-by-column with `seed` (`FunctionNodeHashValue`, `MATRIX`).
#[must_use]
pub fn hash_value_mat4(value: Mat4, seed: i32) -> i32 {
    let cols = value.to_cols_array_2d();
    let hc = |c: [f32; 4]| {
        hash_uint4(
            c[0].to_bits(),
            c[1].to_bits(),
            c[2].to_bits(),
            c[3].to_bits(),
        )
    };
    let combined = hash_uint4(hc(cols[0]), hc(cols[1]), hc(cols[2]), hc(cols[3]));
    hash_uint2(combined, seed as u32) as i32
}

/// Deterministic `BLI_hash_string` polynomial hash used by Blender (`h = h * 37 + byte`).
#[must_use]
pub fn hash_string_u32(s: &str) -> u32 {
    let mut h: u32 = 0;
    for &b in s.as_bytes() {
        h = h.wrapping_mul(37).wrapping_add(u32::from(b));
    }
    h
}

/// Hashes a string with `seed` (`FunctionNodeHashValue`, `STRING`).
#[must_use]
pub fn hash_value_string(s: &str, seed: i32) -> i32 {
    hash_uint2(hash_string_u32(s), seed as u32) as i32
}

/// Computes a compact 32-bit integer tag identifying a Blender menu item label.
#[must_use]
pub fn menu_tag(name: &str) -> i32 {
    hash_string_u32(name) as i32
}

#[rustfmt::skip]
#[allow(clippy::excessive_precision, clippy::unreadable_literal)]
const BLACKBODY_LUT: [[f32; 3]; 257] = [
[5.4138593673706055, 0.0, 0.0],
[5.219219207763672, 0.0, 0.0],
[5.034926414489746, 0.0, 0.0],
[4.859522342681885, 0.0, 0.0],
[4.693000316619873, 0.011739283800125122, 0.0],
[4.53468656539917, 0.05889466404914856, 0.0],
[4.385399341583252, 0.10330784320831299, 0.0],
[4.244067668914795, 0.1453041434288025, 0.0],
[4.10978364944458, 0.18515944480895996, 0.0],
[3.983152389526367, 0.22267985343933105, 0.0],
[3.862907886505127, 0.2582551836967468, 0.0],
[3.749420642852783, 0.29176032543182373, 0.0],
[3.6420226097106934, 0.32340008020401, 0.0],
[3.5401296615600586, 0.35335350036621094, 0.0],
[3.4432294368743896, 0.381777286529541, 0.0],
[3.3518919944763184, 0.4084826707839966, 0.0],
[3.2643067836761475, 0.43404632806777954, 0.0],
[3.1813697814941406, 0.45817315578460693, 0.0],
[3.102696657180786, 0.4809819459915161, 0.0],
[3.027944803237915, 0.502578616142273, 0.0],
[2.956806182861328, 0.5230583548545837, 0.0],
[2.889005661010742, 0.5425062775611877, 0.0],
[2.824294328689575, 0.5609992742538452, 0.0],
[2.7624475955963135, 0.5786067843437195, 0.0],
[2.7032620906829834, 0.5953915119171143, 0.0],
[2.6465539932250977, 0.6114106178283691, 0.0],
[2.593601942062378, 0.6263696551322937, 0.00724046491086483],
[2.5416483879089355, 0.6408589482307434, 0.016412965953350067],
[2.4919943809509277, 0.6546462774276733, 0.025808244943618774],
[2.4444949626922607, 0.6677762269973755, 0.03541657328605652],
[2.399015188217163, 0.6802896857261658, 0.04522800073027611],
[2.355433225631714, 0.6922240853309631, 0.055232610553503036],
[2.3136351108551025, 0.7036141157150269, 0.06542044878005981],
[2.2735164165496826, 0.7144914269447327, 0.0757816731929779],
[2.2349815368652344, 0.7248855829238892, 0.08630631864070892],
[2.1979403495788574, 0.7348237037658691, 0.0969846099615097],
[2.16231107711792, 0.7443310022354126, 0.10780659317970276],
[2.128016948699951, 0.753430962562561, 0.11876226961612701],
[2.0949862003326416, 0.7621451616287231, 0.12984183430671692],
[2.0631535053253174, 0.7704938650131226, 0.1410353034734726],
[2.032456636428833, 0.7784958481788635, 0.15233291685581207],
[2.002838611602783, 0.7861687541007996, 0.16372470557689667],
[1.9742450714111328, 0.7935287952423096, 0.17520062625408173],
[1.9466266632080078, 0.8005913496017456, 0.18675105273723602],
[1.919935703277588, 0.8073709011077881, 0.19836579263210297],
[1.8941285610198975, 0.8138806223869324, 0.21003518998622894],
[1.869163990020752, 0.8201332688331604, 0.22174924612045288],
[1.8450031280517578, 0.8261405825614929, 0.2334979921579361],
[1.8216099739074707, 0.8319137096405029, 0.24527157843112946],
[1.7989497184753418, 0.8374630808830261, 0.25706005096435547],
[1.7769906520843506, 0.8427984714508057, 0.26885366439819336],
[1.755702018737793, 0.8479292392730713, 0.28064244985580444],
[1.735055685043335, 0.8528639674186707, 0.2924163043498993],
[1.7150242328643799, 0.8576110601425171, 0.3041656017303467],
[1.6955821514129639, 0.8621783256530762, 0.31588035821914673],
[1.6767058372497559, 0.8665729761123657, 0.32755064964294434],
[1.6583716869354248, 0.870802104473114, 0.3391664922237396],
[1.6405584812164307, 0.8748722076416016, 0.35071811079978943],
[1.623103380203247, 0.8796398639678955, 0.36197829246520996],
[1.606546401977539, 0.8832506537437439, 0.37380826473236084],
[1.590444803237915, 0.886745035648346, 0.3855689764022827],
[1.5747811794281006, 0.8901273012161255, 0.39726054668426514],
[1.5595390796661377, 0.8934018015861511, 0.40888285636901855],
[1.5447027683258057, 0.896572470664978, 0.4204357862472534],
[1.5302579402923584, 0.8996429443359375, 0.4319190979003906],
[1.5161900520324707, 0.9026170372962952, 0.4433329105377197],
[1.5024855136871338, 0.9054981470108032, 0.45467710494995117],
[1.4891321659088135, 0.90828937292099, 0.46595144271850586],
[1.4761173725128174, 0.9109940528869629, 0.47715604305267334],
[1.4634296894073486, 0.9136150479316711, 0.48829078674316406],
[1.4510579109191895, 0.916155219078064, 0.499355673789978],
[1.4389915466308594, 0.9186172485351562, 0.5103503465652466],
[1.427220106124878, 0.9210037589073181, 0.5212749242782593],
[1.4157342910766602, 0.9233173131942749, 0.5321292877197266],
[1.404524564743042, 0.9255601167678833, 0.5429133176803589],
[1.3935821056365967, 0.9277346134185791, 0.5536271333694458],
[1.3828985691070557, 0.9298429489135742, 0.5642703771591187],
[1.3724656105041504, 0.9318870306015015, 0.5748430490493774],
[1.3622756004333496, 0.9338691234588623, 0.5853452682495117],
[1.352320671081543, 0.9357908964157104, 0.5957765579223633],
[1.3425941467285156, 0.9376543760299683, 0.6061372756958008],
[1.3330888748168945, 0.9394612312316895, 0.616426944732666],
[1.3237981796264648, 0.9412131309509277, 0.6266456842422485],
[1.3147156238555908, 0.9429118037223816, 0.6367934942245483],
[1.305835485458374, 0.9445587396621704, 0.6468702554702759],
[1.2971515655517578, 0.9461554288864136, 0.656875729560852],
[1.2886583805084229, 0.9477033615112305, 0.6668099164962769],
[1.2803502082824707, 0.9492039084434509, 0.6766728162765503],
[1.2722222805023193, 0.95065838098526, 0.6864641904830933],
[1.2642693519592285, 0.9520680904388428, 0.6961841583251953],
[1.256486177444458, 0.9534343481063843, 0.7058323621749878],
[1.248868703842163, 0.9547581672668457, 0.7154090404510498],
[1.2414124011993408, 0.9560409188270569, 0.7249139547348022],
[1.23411226272583, 0.9572835564613342, 0.7343469858169556],
[1.2269649505615234, 0.9584871530532837, 0.7437080144882202],
[1.219965934753418, 0.9596529006958008, 0.7529972791671753],
[1.213111162185669, 0.9607815742492676, 0.762214183807373],
[1.206397294998169, 0.9618743062019348, 0.7713590860366821],
[1.1998205184936523, 0.9629319310188293, 0.7804316282272339],
[1.1933774948120117, 0.9639554023742676, 0.7894319295883179],
[1.1870644092559814, 0.9649455547332764, 0.7983598709106445],
[1.1808784008026123, 0.9659032225608826, 0.8072152137756348],
[1.1748161315917969, 0.9668291807174683, 0.8159979581832886],
[1.168874740600586, 0.9677243232727051, 0.8247082233428955],
[1.163050889968872, 0.9685893654823303, 0.8333455324172974],
[1.1573419570922852, 0.9694249629974365, 0.8419103622436523],
[1.151745080947876, 0.9702318906784058, 0.8504018783569336],
[1.146257758140564, 0.9710108637809753, 0.8588206768035889],
[1.1408772468566895, 0.971762478351593, 0.86716628074646],
[1.1356010437011719, 0.9724873900413513, 0.8754386901855469],
[1.1304266452789307, 0.9731862545013428, 0.8836380243301392],
[1.1253516674041748, 0.9738596677780151, 0.8917640447616577],
[1.1203739643096924, 0.9745082259178162, 0.899816632270813],
[1.1154913902282715, 0.9751324653625488, 0.907795786857605],
[1.110701560974121, 0.9757329821586609, 0.9157013893127441],
[1.1060023307800293, 0.9763102531433105, 0.9235333204269409],
[1.1013920307159424, 0.9768648147583008, 0.9312915802001953],
[1.0968682765960693, 0.9773972034454346, 0.9389759302139282],
[1.0924296379089355, 0.9779078960418701, 0.9465864896774292],
[1.08807373046875, 0.9783973693847656, 0.9541231393814087],
[1.083799123764038, 0.9788660407066345, 0.9615858793258667],
[1.0796040296554565, 0.979314386844635, 0.968974232673645],
[1.075486660003662, 0.9797428846359253, 0.9762883186340332],
[1.0714452266693115, 0.980151891708374, 0.9835283756256104],
[1.0674784183502197, 0.9805418252944946, 0.9906940460205078],
[1.063584566116333, 0.9809131026268005, 0.997785210609436],
[1.0597620010375977, 0.9812661409378052, 1.004801869392395],
[1.0560095310211182, 0.9816012382507324, 1.0117437839508057],
[1.050719976425171, 0.9833084940910339, 1.0196936130523682],
[1.0471117496490479, 0.9836385846138, 1.0265440940856934],
[1.0435577630996704, 0.9839615225791931, 1.0333399772644043],
[1.0400567054748535, 0.9842774868011475, 1.04008150100708],
[1.0366079807281494, 0.9845864772796631, 1.0467686653137207],
[1.033210039138794, 0.9848887920379639, 1.0534021854400635],
[1.0298621654510498, 0.9851844310760498, 1.0599822998046875],
[1.026563286781311, 0.9854736328125, 1.0665093660354614],
[1.0233125686645508, 0.985756516456604, 1.072983741760254],
[1.020108938217163, 0.9860330820083618, 1.0794057846069336],
[1.016951560974121, 0.9863035678863525, 1.08577561378479],
[1.0138394832611084, 0.9865680932998657, 1.0920937061309814],
[1.0107718706130981, 0.9868266582489014, 1.098360538482666],
[1.007748007774353, 0.9870795011520386, 1.1045761108398438],
[1.0047669410705566, 0.9873266816139221, 1.110741376876831],
[1.0018279552459717, 0.9875683188438416, 1.1168559789657593],
[0.9989302158355713, 0.9878044724464417, 1.1229206323623657],
[0.9960728883743286, 0.988035261631012, 1.128935694694519],
[0.9932554960250854, 0.988260805606842, 1.1349011659622192],
[0.9904770851135254, 0.9884811639785767, 1.140817642211914],
[0.9877369403839111, 0.9886964559555054, 1.1466856002807617],
[0.9850345849990845, 0.9889068007469177, 1.1525053977966309],
[0.982369065284729, 0.9891122579574585, 1.1582767963409424],
[0.9797400236129761, 0.9893128871917725, 1.1640008687973022],
[0.9771466255187988, 0.9895087480545044, 1.1696772575378418],
[0.9745882153511047, 0.9897000789642334, 1.175307035446167],
[0.9720643162727356, 0.9898867607116699, 1.1808898448944092],
[0.9695742130279541, 0.9900690317153931, 1.1864265203475952],
[0.967117428779602, 0.9902468919754028, 1.1919169425964355],
[0.9646934270858765, 0.990420401096344, 1.1973621845245361],
[0.96230149269104, 0.9905896186828613, 1.2027618885040283],
[0.9599411487579346, 0.9907547235488892, 1.2081166505813599],
[0.9576118588447571, 0.9909157156944275, 1.2134268283843994],
[0.9553131461143494, 0.9910726547241211, 1.2186927795410156],
[0.9530444741249084, 0.9912256002426147, 1.2239145040512085],
[0.9508053660392761, 0.991374671459198, 1.2290928363800049],
[0.9485953450202942, 0.9915199279785156, 1.2342277765274048],
[0.9464138746261597, 0.9916613101959229, 1.239319920539856],
[0.9442604780197144, 0.9917990565299988, 1.244369387626648],
[0.9421348571777344, 0.9919331073760986, 1.249376893043518],
[0.9400363564491272, 0.992063581943512, 1.2543421983718872],
[0.937964677810669, 0.9921904802322388, 1.2592660188674927],
[0.9359193444252014, 0.9923139214515686, 1.2641488313674927],
[0.9338999390602112, 0.9924339056015015, 1.268990159034729],
[0.9319061040878296, 0.9925505518913269, 1.2737911939620972],
[0.9299373030662537, 0.9926638603210449, 1.2785521745681763],
[0.9279932975769043, 0.9927738904953003, 1.2832728624343872],
[0.9260736703872681, 0.9928807020187378, 1.2879542112350464],
[0.9241780042648315, 0.9929843544960022, 1.292596459388733],
[0.9223058819770813, 0.9930849075317383, 1.2971998453140259],
[0.920457124710083, 0.993182361125946, 1.3017643690109253],
[0.9186311364173889, 0.9932767748832703, 1.3062909841537476],
[0.9168277978897095, 0.9933682084083557, 1.3107799291610718],
[0.9150466322898865, 0.9934567213058472, 1.3152309656143188],
[0.9132872819900513, 0.9935423135757446, 1.319644808769226],
[0.9115495681762695, 0.9936250448226929, 1.3240219354629517],
[0.9098330140113831, 0.9937050342559814, 1.3283625841140747],
[0.9081374406814575, 0.9937822222709656, 1.3326669931411743],
[0.9064624309539795, 0.99385666847229, 1.3369358777999878],
[0.9048077464103699, 0.9939284324645996, 1.341168761253357],
[0.9031730890274048, 0.9939975738525391, 1.3453668355941772],
[0.9015581607818604, 0.9940640926361084, 1.3495301008224487],
[0.8999626040458679, 0.9941280484199524, 1.3536587953567505],
[0.8983862400054932, 0.9941895008087158, 1.3577531576156616],
[0.8968287706375122, 0.9942483901977539, 1.3618141412734985],
[0.8952898979187012, 0.994304895401001, 1.365841031074524],
[0.8937694430351257, 0.9943588972091675, 1.3698352575302124],
[0.8922670483589172, 0.994410514831543, 1.3737965822219849],
[0.8907824754714966, 0.9944598078727722, 1.3777254819869995],
[0.8893155455589294, 0.9945067763328552, 1.3816224336624146],
[0.8878659605979919, 0.994551420211792, 1.3854871988296509],
[0.886433482170105, 0.9945937991142273, 1.389320731163025],
[0.8850178122520447, 0.9946339726448059, 1.3931232690811157],
[0.8836188316345215, 0.9946719408035278, 1.3968948125839233],
[0.8822363018989563, 0.9947077035903931, 1.400636076927185],
[0.88086998462677, 0.9947413802146912, 1.40434730052948],
[0.8795195817947388, 0.9947729110717773, 1.4080287218093872],
[0.878184974193573, 0.9948023557662964, 1.411680817604065],
[0.8768659234046936, 0.9948297739028931, 1.4153035879135132],
[0.8755621910095215, 0.9948551654815674, 1.4188977479934692],
[0.8742736577987671, 0.9948784708976746, 1.4224637746810913],
[0.8730000257492065, 0.9948998689651489, 1.4260011911392212],
[0.8717411160469055, 0.9949193000793457, 1.4295111894607544],
[0.8704967498779297, 0.9949368238449097, 1.43299400806427],
[0.8692667484283447, 0.9949524402618408, 1.436449646949768],
[0.8680509924888611, 0.9949662089347839, 1.4398785829544067],
[0.8668491840362549, 0.9949780702590942, 1.443280816078186],
[0.8656612038612366, 0.9949881434440613, 1.4466572999954224],
[0.864486813545227, 0.9949964284896851, 1.4500080347061157],
[0.8633259534835815, 0.9950028657913208, 1.4533332586288452],
[0.862178385257721, 0.9950076341629028, 1.4566339254379272],
[0.8610439300537109, 0.9950106143951416, 1.4599095582962036],
[0.8599224090576172, 0.9950118660926819, 1.4631608724594116],
[0.8588136434555054, 0.9950114488601685, 1.4663883447647095],
[0.8577175736427307, 0.9950093626976013, 1.4695919752120972],
[0.8566340208053589, 0.9950056076049805, 1.472772240638733],
[0.855562686920166, 0.9950002431869507, 1.475929856300354],
[0.8545036315917969, 0.994993269443512, 1.4790641069412231],
[0.8534564971923828, 0.9949846863746643, 1.4821768999099731],
[0.8524212837219238, 0.9949745535850525, 1.4852672815322876],
[0.8513978719711304, 0.9949628710746765, 1.4883357286453247],
[0.8503859639167786, 0.9949496388435364, 1.4913831949234009],
[0.8493854999542236, 0.9949349164962769, 1.4944099187850952],
[0.8483964204788208, 0.994918704032898, 1.4974159002304077],
[0.8474184274673462, 0.9949009418487549, 1.5004013776779175],
[0.8464515209197998, 0.994881808757782, 1.5033670663833618],
[0.8454955816268921, 0.9948611855506897, 1.5063132047653198],
[0.8445503115653992, 0.9948391318321228, 1.5092397928237915],
[0.8436157703399658, 0.9948157072067261, 1.5121475458145142],
[0.8426917791366577, 0.9947908520698547, 1.515037178993225],
[0.8417781591415405, 0.9947646260261536, 1.517907977104187],
[0.8408747911453247, 0.9947370290756226, 1.5207608938217163],
[0.8399816155433655, 0.9947081208229065, 1.5235966444015503],
[0.8390985727310181, 0.9946779012680054, 1.5264145135879517],
[0.8382253050804138, 0.9946463108062744, 1.529215931892395],
[0.8373619318008423, 0.9946134090423584, 1.5320008993148804],
[0.8365082740783691, 0.9945793151855469, 1.5347691774368286],
[0.8356642127037048, 0.9945439100265503, 1.5375219583511353],
[0.8348296284675598, 0.9945071935653687, 1.540258765220642],
[0.8340044021606445, 0.9944692850112915, 1.5429807901382446],
[0.8331884741783142, 0.9944301843643188, 1.5456877946853638],
[0.8323817253112793, 0.9943898320198059, 1.5483800172805786],
[0.8315840363502502, 0.9943482875823975, 1.5510584115982056],
[0.8307952880859375, 0.9943055510520935, 1.5537227392196655],
[0.8300154209136963, 0.994261622428894, 1.5563734769821167],
[0.8292443156242371, 0.9942165613174438, 1.5590111017227173],
[0.828481912612915, 0.9941703677177429, 1.5616360902786255],
[0.8277280330657959, 0.9941229820251465, 1.564247965812683],
[0.8262954950332642, 0.9945080280303955, 1.5663076639175415],
];

/// Converts a Kelvin blackbody temperature (`800K..=12000K`) into linear RGBA (`ShaderNodeBlackbody`).
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn blackbody_temperature_to_rgb(temperature: f32) -> [f32; 4] {
    let t = ((temperature - 800.0) / 11200.0).clamp(0.0, 1.0) * 256.0;
    let i0 = (t.floor() as usize).min(256);
    let i1 = (i0 + 1).min(256);
    let f = t - i0 as f32;
    let a = BLACKBODY_LUT[i0];
    let b = BLACKBODY_LUT[i1];
    [
        a[0] + f * (b[0] - a[0]),
        a[1] + f * (b[1] - a[1]),
        a[2] + f * (b[2] - a[2]),
        1.0,
    ]
}

struct RadialSector {
    seg_id: i32,
    is_irreg: bool,
    has_irreg: bool,
    max_full: i32,
    ang: f64,
    omega: f64,
    omega_l: f64,
    bisector: f64,
    s0_l: f64,
    r_max_l: f64,
    w: f64,
}

#[allow(clippy::cast_possible_truncation)]
fn radial_tiling_sector(px: f64, py: f64, sides: f64, r: f64) -> RadialSector {
    let unit_angle = TAU / sides;
    let omega_r = 0.5 * unit_angle;
    let max_full_f = sides.floor();
    let max_full = max_full_f as i32;
    let has_irreg = (sides - max_full_f) > 1e-6;
    let omega_l = if has_irreg {
        0.5 * (TAU - max_full_f * unit_angle)
    } else {
        omega_r
    };
    let t_len = px.hypot(py);
    let ang = if t_len <= 0.0 {
        0.0
    } else {
        let a = py.atan2(px);
        if a < 0.0 { a + TAU } else { a }
    };
    let seg_f = (ang / unit_angle).floor();
    let is_irreg = has_irreg && (seg_f as i32) >= max_full;
    let (seg_id, seg_start, seg_angle) = if is_irreg {
        let s = max_full_f * unit_angle;
        (max_full, s, TAU - s)
    } else {
        (seg_f as i32, seg_f * unit_angle, unit_angle)
    };
    let omega = 0.5 * seg_angle;
    let bisector = seg_start + omega;
    let s0_l = if has_irreg {
        omega_l.cos() / omega_r.cos()
    } else {
        1.0
    };
    let r_max_l = if has_irreg {
        s0_l * omega_l.tan() / f64::midpoint(omega_l, omega_r).tan()
    } else {
        1.0
    };
    let k = if is_irreg { 1.0 / s0_l } else { 1.0 };
    let a_w = (1.0 - r) * omega.tan();
    let w = a_w + (0.5 * (1.0 - r) + 0.5 * k * (1.0 + r)) * (omega - a_w.atan());
    RadialSector {
        seg_id,
        is_irreg,
        has_irreg,
        max_full,
        ang,
        omega,
        omega_l,
        bisector,
        s0_l,
        r_max_l,
        w,
    }
}

fn radial_tiling_x_contrib(ad: f64, dc: f64, omega: f64, r_eff: f64, t_len: f64, k: f64) -> f64 {
    if r_eff <= 0.0 || ad <= dc {
        t_len * ad.sin() * k
    } else if r_eff >= 1.0 {
        ad * k
    } else {
        let dmid = dc + (1.0 - r_eff) * (omega - dc);
        let span = dmid - dc;
        let (int_v, slope_v) = if ad < dmid {
            let u = ad - dc;
            let q = 0.5 * u * u / span;
            (q, dc.sin() + dc.cos() * (u - q))
        } else {
            (
                ad - f64::midpoint(dc, dmid),
                dc.sin() + 0.5 * dc.cos() * span,
            )
        };
        (int_v + t_len * slope_v) * k
    }
}

/// Evaluates `ShaderNodeRadialTiling` -> `(Segment Coordinates, Segment ID, Segment Width, Segment Rotation)`.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn radial_tiling(
    coord: Vec3,
    sides: f32,
    roundness: f32,
    normalize: bool,
) -> (Vec3, f32, f32, f32) {
    let sides = f64::from(sides).max(2.0);
    let r = f64::from(roundness).clamp(0.0, 1.0);
    let (px, py) = (f64::from(coord.x), f64::from(coord.y));
    let sec = radial_tiling_sector(px, py, sides, r);
    let t_len = px.hypot(py);
    if t_len <= 0.0 {
        let origin = if normalize {
            Vec3::new(0.5, 0.0, 0.0)
        } else {
            Vec3::new(0.0, -1.0, 0.0)
        };
        return (origin, sec.seg_id as f32, sec.w as f32, sec.bisector as f32);
    }

    let mut delta = sec.ang - sec.bisector;
    if delta > PI {
        delta -= TAU;
    } else if delta < -PI {
        delta += TAU;
    }
    let sgn = if delta >= 0.0 { 1.0 } else { -1.0 };
    let ad = delta.abs();
    let tan_o = sec.omega.tan();
    let s0 = if sec.is_irreg { sec.s0_l } else { 1.0 };
    let k = 1.0 / s0;
    let adj_irreg = sec.has_irreg
        && !sec.is_irreg
        && ((sec.seg_id == 0 && delta < 0.0) || (sec.seg_id == sec.max_full - 1 && delta > 0.0));
    let (r_eff, rc, cx, cy) = if adj_irreg {
        let re = r * (sec.s0_l * sec.omega_l.tan()) / tan_o;
        let rc = r * sec.r_max_l;
        (re, rc, (1.0 - re) * tan_o, 1.0 - rc)
    } else if sec.is_irreg {
        let rc = r * sec.r_max_l;
        (r, rc, (1.0 - r) * s0 * tan_o, s0 - rc)
    } else {
        (r, r, (1.0 - r) * tan_o, 1.0 - r)
    };
    let dc = ((1.0 - r_eff) * tan_o).atan();
    let y_true = if r_eff <= 0.0 || ad <= dc {
        t_len * ad.cos() * k
    } else {
        let (ux, uy) = (ad.sin(), ad.cos());
        let b_dot = ux * cx + uy * cy;
        let disc = (b_dot * b_dot - (cx * cx + cy * cy - rc * rc)).max(0.0);
        t_len / (b_dot + disc.sqrt())
    };
    let x_false = sgn * radial_tiling_x_contrib(ad, dc, sec.omega, r_eff, t_len, k);
    let sc = if normalize {
        let denom = if r_eff <= 0.0 {
            y_true * tan_o
        } else if r_eff >= 1.0 {
            sec.omega * k
        } else {
            let dmid = dc + (1.0 - r_eff) * (sec.omega - dc);
            let ic_o = sec.omega - f64::midpoint(dc, dmid);
            let sl_o = dc.sin() + 0.5 * dc.cos() * (dmid - dc);
            let r_flat = y_true / (dc.cos() * k);
            let r_used = if ad <= dc {
                r_flat
            } else {
                let frac = ((ad - dc) / (sec.omega - dc)).clamp(0.0, 1.0);
                r_flat + frac * (t_len - r_flat)
            };
            (ic_o + r_used * sl_o) * k
        };
        let xn = if denom > 1e-12 {
            0.5 + 0.5 * (x_false / denom)
        } else {
            0.5
        };
        Vec3::new(xn as f32, y_true as f32, 0.0)
    } else {
        Vec3::new(x_false as f32, (y_true - 1.0) as f32, 0.0)
    };
    (sc, sec.seg_id as f32, sec.w as f32, sec.bisector as f32)
}
