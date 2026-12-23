//! Float math with the exact formulas and thresholds of Blender's `BLI_math` used by the bevel.

use bevy_math::{Mat4, Vec2, Vec3, Vec4};

/// `math::normalize`: zero when the squared length is at most `1e-35`.
pub(super) fn normalize(v: Vec3) -> Vec3 {
    normalize_len(v).0
}

/// `math::normalize_and_get_length`.
pub(super) fn normalize_len(v: Vec3) -> (Vec3, f32) {
    let len_sq = v.dot(v);
    if len_sq > 1.0e-35 {
        let len = len_sq.sqrt();
        (v / len, len)
    } else {
        (Vec3::ZERO, 0.0)
    }
}

/// `math::safe_acos`.
pub(super) fn safe_acos(a: f32) -> f32 {
    if a <= -1.0 {
        std::f32::consts::PI
    } else if a >= 1.0 {
        0.0
    } else {
        a.acos()
    }
}

/// `math::angle_between` of two unit vectors.
pub(super) fn angle_between(a: Vec3, b: Vec3) -> f32 {
    safe_acos(a.dot(b))
}

/// `math::safe_acos_approx`.
pub(super) fn safe_acos_approx(x: f32) -> f32 {
    let f = x.abs();
    let m = if f < 1.0 { 1.0 - (1.0 - f) } else { 1.0 };
    let a = (1.0 - m).sqrt()
        * (std::f32::consts::FRAC_PI_2
            + m * (-0.213_300_99 + m * (0.077_980_48 + m * -0.021_640_95)));
    if x < 0.0 { std::f32::consts::PI - a } else { a }
}

/// `math::is_zero`.
pub(super) fn is_zero(v: Vec3) -> bool {
    v.x == 0.0 && v.y == 0.0 && v.z == 0.0
}

/// `math::midpoint`.
pub(super) fn midpoint(a: Vec3, b: Vec3) -> Vec3 {
    (a + b) * 0.5
}

/// `math::interpolate`.
pub(super) fn interpolate(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    a * (1.0 - t) + b * t
}

/// `project_v3_v3v3`.
fn project(p: Vec3, v_proj: Vec3) -> Vec3 {
    if is_zero(v_proj) {
        return Vec3::ZERO;
    }
    v_proj * (p.dot(v_proj) / v_proj.dot(v_proj))
}

/// `isect_line_line_v3`: 0 for parallel lines, 1 for coplanar lines (one point), 2 for the two
/// nearest points of skew lines.
pub(super) fn isect_line_line(v1: Vec3, v2: Vec3, v3: Vec3, v4: Vec3) -> (i32, Vec3, Vec3) {
    const EPSILON: f32 = 0.000_001;
    let c = v3 - v1;
    let a = v2 - v1;
    let b = v4 - v3;
    let ab = a.cross(b);
    let d = c.dot(ab);
    let div = ab.dot(ab);
    if div == 0.0 {
        return (0, Vec3::ZERO, Vec3::ZERO);
    }
    if d.abs() <= EPSILON {
        let cb = c.cross(b);
        let i1 = v1 + a * (cb.dot(ab) / div);
        return (1, i1, i1);
    }
    let t = project(v1 - v3, a.cross(b));
    let v3t = v3 + t;
    let v4t = v4 + t;
    let c = v3t - v1;
    let a = v2 - v1;
    let b = v4t - v3t;
    let ab = a.cross(b);
    let cb = c.cross(b);
    let i1 = v1 + a * (cb.dot(ab) / ab.dot(ab));
    (2, i1, i1 - t)
}

/// `isect_line_plane_v3`.
pub(super) fn isect_line_plane(l1: Vec3, l2: Vec3, plane_co: Vec3, plane_no: Vec3) -> Option<Vec3> {
    let u = l2 - l1;
    let h = l1 - plane_co;
    let dot = plane_no.dot(u);
    if dot.abs() > f32::EPSILON {
        let lambda = -plane_no.dot(h) / dot;
        Some(l1 + u * lambda)
    } else {
        None
    }
}

/// `plane_from_point_normal`.
pub(super) fn plane_from_point_normal(co: Vec3, no: Vec3) -> Vec4 {
    Vec4::new(no.x, no.y, no.z, -no.dot(co))
}

/// `closest_to_plane_normalized`.
pub(super) fn closest_to_plane_normalized(plane: Vec4, pt: Vec3) -> Vec3 {
    let n = plane.truncate();
    pt - (n.dot(pt) + plane.w) * n
}

/// `dist_squared_to_plane`.
pub(super) fn dist_squared_to_plane(p: Vec3, plane: Vec4) -> f32 {
    let n = plane.truncate();
    let len_sq = n.dot(n);
    let side = n.dot(p) + plane.w;
    let fac = side / len_sq;
    len_sq * (fac * fac)
}

/// `math::closest_to_plane`.
pub(super) fn closest_to_plane(plane: Vec4, pt: Vec3) -> Vec3 {
    let n = plane.truncate();
    let len_sq = n.dot(n);
    let side = n.dot(pt) + plane.w;
    pt - (side / len_sq) * n
}

/// `math::transform_point` of a column-major 4x4 matrix.
pub(super) fn transform_point(m: &Mat4, p: Vec3) -> Vec3 {
    let c0 = m.x_axis.truncate();
    let c1 = m.y_axis.truncate();
    let c2 = m.z_axis.truncate();
    let c3 = m.w_axis.truncate();
    c0 * p.x + c1 * p.y + c2 * p.z + c3
}

/// `bke::mesh::face_normal_calc`.
pub(super) fn face_normal(positions: &[Vec3], verts: &[i32]) -> Vec3 {
    let p = |i: usize| positions[verts[i] as usize];
    let mut n = match verts.len() {
        4 => {
            let n1 = p(0) - p(2);
            let n2 = p(1) - p(3);
            normalize(cross_exact(n1, n2))
        }
        3 => {
            let n1 = p(0) - p(1);
            let n2 = p(1) - p(2);
            normalize(cross_exact(n1, n2))
        }
        _ => {
            let mut n = Vec3::ZERO;
            let mut prev = p(verts.len() - 1);
            for i in 0..verts.len() {
                let curr = p(i);
                n.x += (prev.y - curr.y) * (prev.z + curr.z);
                n.y += (prev.z - curr.z) * (prev.x + curr.x);
                n.z += (prev.x - curr.x) * (prev.y + curr.y);
                prev = curr;
            }
            normalize(n)
        }
    };
    if is_zero(n) {
        n.z = 1.0;
    }
    n
}

/// Cross product written out like Blender's `normal_tri_v3`.
fn cross_exact(n1: Vec3, n2: Vec3) -> Vec3 {
    Vec3::new(
        n1.y * n2.z - n1.z * n2.y,
        n1.z * n2.x - n1.x * n2.z,
        n1.x * n2.y - n1.y * n2.x,
    )
}

/// `bke::mesh::normals_calc_verts`: corner-angle weighted face normals.
pub(super) fn vert_normals(
    positions: &[Vec3],
    face_offsets: &[i32],
    corner_verts: &[i32],
    face_normals: &[Vec3],
) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; positions.len()];
    let mut has_face = vec![false; positions.len()];
    for f in 0..face_offsets.len().saturating_sub(1) {
        let (s, e) = (face_offsets[f] as usize, face_offsets[f + 1] as usize);
        let n = e - s;
        for c in s..e {
            let v = corner_verts[c] as usize;
            let prev = corner_verts[s + (c - s + n - 1) % n] as usize;
            let next = corner_verts[s + (c - s + 1) % n] as usize;
            let dir_prev = normalize(positions[prev] - positions[v]);
            let dir_next = normalize(positions[next] - positions[v]);
            let factor = safe_acos_approx(dir_prev.dot(dir_next));
            acc[v] += face_normals[f] * factor;
            has_face[v] = true;
        }
    }
    acc.iter()
        .zip(&has_face)
        .zip(positions)
        .map(|((&n, &has), &p)| if has { normalize(n) } else { normalize(p) })
        .collect()
}

/// `bke::mesh::face_center_calc`.
pub(super) fn face_center(positions: &[Vec3], verts: &[i32]) -> Vec3 {
    let p = |i: usize| positions[verts[i] as usize];
    match verts.len() {
        3 => (p(0) + p(1) + p(2)) / 3.0,
        4 => (p(0) + p(1) + p(2) + p(3)) / 4.0,
        n => {
            let w = 1.0 / n as f32;
            let mut c = Vec3::ZERO;
            for i in 0..n {
                c += p(i) * w;
            }
            c
        }
    }
}

/// `math::closest_to_line_segment`.
pub(super) fn closest_to_line_segment(p: Vec3, l1: Vec3, l2: Vec3) -> Vec3 {
    let d = l2 - l1;
    let len_sq = d.dot(d);
    if len_sq == 0.0 {
        return l1;
    }
    let lambda = (p - l1).dot(d) / len_sq;
    if lambda <= 0.0 {
        l1
    } else if lambda >= 1.0 {
        l2
    } else {
        l1 + lambda * d
    }
}

/// `math::dist_squared_to_line_segment`.
pub(super) fn dist_squared_to_line_segment(p: Vec3, l1: Vec3, l2: Vec3) -> f32 {
    let d = p - closest_to_line_segment(p, l1, l2);
    d.dot(d)
}

/// The two first rows of `axis_dominant_to_m3(normal)` (`ortho_basis_v3v3_v3`).
#[derive(Debug, Clone, Copy)]
pub(super) struct AxisProj {
    n1: Vec3,
    n2: Vec3,
}

impl AxisProj {
    pub(super) fn new(n: Vec3) -> Self {
        let f = n.x * n.x + n.y * n.y;
        if f > f32::EPSILON {
            let d = 1.0 / f.sqrt();
            let n1 = Vec3::new(n.y * d, -n.x * d, 0.0);
            let n2 = Vec3::new(-n.z * n1.y, n.z * n1.x, n.x * n1.y - n.y * n1.x);
            Self { n1, n2 }
        } else {
            let x = if n.z < 0.0 { -1.0 } else { 1.0 };
            Self {
                n1: Vec3::new(x, 0.0, 0.0),
                n2: Vec3::new(0.0, 1.0, 0.0),
            }
        }
    }

    /// `float2(axis_mat * co)`.
    pub(super) fn project(&self, co: Vec3) -> Vec2 {
        Vec2::new(
            self.n1.x * co.x + self.n1.y * co.y + self.n1.z * co.z,
            self.n2.x * co.x + self.n2.y * co.y + self.n2.z * co.z,
        )
    }
}

/// `isect_point_poly_v2`: crossing-number point in polygon test.
pub(super) fn isect_point_poly(pt: Vec2, verts: &[Vec2]) -> bool {
    let nr = verts.len();
    let mut isect = false;
    let mut j = nr - 1;
    for i in 0..nr {
        let (vi, vj) = (verts[i], verts[j]);
        if ((vi.y > pt.y) != (vj.y > pt.y))
            && (pt.x < (vj.x - vi.x) * (pt.y - vi.y) / (vj.y - vi.y) + vi.x)
        {
            isect = !isect;
        }
        j = i;
    }
    isect
}

/// `area_poly_v2`: trapezium rule polygon area.
pub(super) fn area_poly(verts: &[Vec2]) -> f32 {
    let nr = verts.len();
    let mut cross = 0.0f32;
    let mut prev = verts[nr - 1];
    for &curr in verts {
        cross += (prev.x - curr.x) * (curr.y + prev.y);
        prev = curr;
    }
    (0.5 * cross).abs()
}
