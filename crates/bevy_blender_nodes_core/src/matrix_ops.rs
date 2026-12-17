//! Runtime helpers for 4x4 matrices (`float4x4`), transforms, rotations, textures, and strings.

use crate::rotations::euler_xyz_to_quat;
use bevy_math::{Mat3, Mat4, Quat, Vec3, Vec4};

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
