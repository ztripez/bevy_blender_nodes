//! `GeometryNodeDistributePointsOnFaces`, ported from Blender 5.2
//! `nodes/geometry/nodes/node_geo_distribute_points_on_faces.cc`.
//!
//! Points are sampled per corner triangle with Blender's `RandomNumberGenerator`, seeded by
//! `noise::hash(tri_index, seed)`, so counts, positions and the `id` attribute match Blender
//! for the same mesh triangulation. Point, corner and face attributes of the mesh are
//! interpolated onto the points; Normal and Rotation are stored under anonymous names.

use crate::blender_hash::{hash_uint2, hash_uint3};
use crate::domain::polyfill;
use crate::domain::{AttrColumn, GeoData, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Quat, Vec3};
use std::collections::{BTreeMap, HashMap};

/// Sampling mode of the node (`distribute_method`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DistributeMode {
    /// `RANDOM`: the corner weights are densities.
    Random,
    /// `POISSON`: sample at `density_max`, then thin out; the corner weights are density factors.
    Poisson {
        /// Minimum distance between points.
        distance_min: f32,
        /// Density of the initial random sampling.
        density_max: f32,
    },
}

/// Settings of one Distribute Points on Faces evaluation.
#[derive(Debug, Clone, Copy)]
pub struct DistributeOptions<'a> {
    /// Sampling mode.
    pub mode: DistributeMode,
    /// The node's `Seed` input, before Blender scales it.
    pub seed: i32,
    /// `use_legacy_normal`: triangle normals instead of the mesh's normals.
    pub legacy_normal: bool,
    /// Anonymous attribute receiving the `Normal` output, when it is used.
    pub normal_attr: Option<&'a str>,
    /// Anonymous attribute receiving the `Rotation` output (XYZ Euler), when it is used.
    pub rotation_attr: Option<&'a str>,
}

/// Blender's `RandomNumberGenerator` (`BLI_rand.hh`): a 48-bit linear congruential generator.
struct BlenderRng {
    x: u64,
}

impl BlenderRng {
    fn new(seed: u32) -> Self {
        Self {
            x: (u64::from(seed) << 16) | 0x330E,
        }
    }

    fn step(&mut self) {
        self.x = (0x5_DEEC_E66D_u64.wrapping_mul(self.x).wrapping_add(0xB)) & 0xFFFF_FFFF_FFFF;
    }

    fn get_float(&mut self) -> f32 {
        self.step();
        let v = (self.x >> 17) as u32 as i32;
        (f64::from(v) / f64::from(0x8000_0000_u32)) as f32
    }

    fn round_probabilistic(&mut self, x: f32) -> usize {
        let round_up = x.fract() > self.get_float();
        x as usize + usize::from(round_up)
    }

    fn barycentric(&mut self) -> Vec3 {
        let mut r1 = self.get_float();
        let mut r2 = self.get_float();
        if r1 + r2 > 1.0 {
            r1 = 1.0 - r1;
            r2 = 1.0 - r2;
        }
        Vec3::new(r1, r2, 1.0 - r1 - r2)
    }
}

/// Blender's `noise::hash_float(float3)`.
fn hash_float3(v: Vec3) -> u32 {
    hash_uint3(v.x.to_bits(), v.y.to_bits(), v.z.to_bits())
}

/// Blender's `area_tri_v3`.
fn area_tri(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    (a - b).cross(b - c).length() * 0.5
}

/// Blender's `normal_tri_v3`.
fn normal_tri(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    (a - b).cross(b - c).normalize_or_zero()
}

/// Corner triangles in Blender's `corner_tris` order: `(corners, face)`.
pub(crate) fn corner_tris(pt: &PointTable) -> Vec<([usize; 3], usize)> {
    let mut tris = Vec::new();
    for face in 0..pt.face_count() {
        let start = pt.face_offsets[face] as usize;
        let local = face_corner_tris(pt, face);
        tris.extend(local.into_iter().map(|t| (t.map(|k| start + k), face)));
    }
    tris
}

/// The triangles of one face in Blender's `corner_tris`, as corners counted from the face's
/// first corner.
pub(crate) fn face_corner_tris(pt: &PointTable, face: usize) -> Vec<[usize; 3]> {
    let start = pt.face_offsets[face] as usize;
    let end = pt.face_offsets[face + 1] as usize;
    let verts = &pt.face_corners[start..end];
    match verts.len() {
        0..=2 => Vec::new(),
        3 => vec![[0, 1, 2]],
        4 => {
            let p = |i: usize| {
                pt.positions
                    .get(verts[i] as usize)
                    .copied()
                    .unwrap_or_default()
            };
            // `is_quad_flip_v3_first_third_fast` flips out of a folded 0-2 split.
            let d13 = p(2) - p(0);
            let cross_a = (p(1) - p(0)).cross(d13);
            let cross_b = (p(3) - p(0)).cross(d13);
            if cross_a.dot(cross_b) > 0.0 {
                vec![[0, 1, 3], [1, 2, 3]]
            } else {
                vec![[0, 1, 2], [0, 2, 3]]
            }
        }
        _ => {
            let normal = polyfill::face_normal(&pt.positions, verts);
            polyfill::ngon_tris(&pt.positions, verts, normal, false)
        }
    }
}

/// One sampled point: position, barycentric weights and corner triangle.
struct Samples {
    positions: Vec<Vec3>,
    bary: Vec<Vec3>,
    tri: Vec<usize>,
}

fn tri_positions(pt: &PointTable, tri: [usize; 3]) -> [Vec3; 3] {
    tri.map(|c| {
        let v = pt.face_corners[c] as usize;
        pt.positions.get(v).copied().unwrap_or_default()
    })
}

/// `calc_tri_point_offsets` followed by `sample_bary_coords`.
fn sample(
    pt: &PointTable,
    tris: &[([usize; 3], usize)],
    density: &dyn Fn([usize; 3]) -> f32,
    seed: i32,
) -> Samples {
    let mut out = Samples {
        positions: Vec::new(),
        bary: Vec::new(),
        tri: Vec::new(),
    };
    for (tri_i, &(tri, _)) in tris.iter().enumerate() {
        let [a, b, c] = tri_positions(pt, tri);
        let tri_seed = hash_uint2(tri_i as u32, seed as u32);
        let mut rng = BlenderRng::new(tri_seed);
        let count = rng.round_probabilistic((area_tri(a, b, c) * density(tri)).max(0.0));
        // `sample_bary_coords` re-seeds and skips the value the count consumed.
        let mut rng = BlenderRng::new(tri_seed);
        rng.step();
        for _ in 0..count {
            let w = rng.barycentric();
            out.positions.push(a * w.x + b * w.y + c * w.z);
            out.bary.push(w);
            out.tri.push(tri_i);
        }
    }
    out
}

/// `update_elimination_mask_for_close_points`: in index order, every kept point removes the
/// other points within `distance` (inclusive, as `kdtree_range_search_cb`).
fn eliminate_close_points(positions: &[Vec3], distance: f32, mask: &mut [bool]) {
    if distance <= 0.0 {
        return;
    }
    let cell = |p: Vec3| (p / distance).floor().as_ivec3();
    let mut grid: HashMap<bevy_math::IVec3, Vec<usize>> = HashMap::new();
    for (i, &p) in positions.iter().enumerate() {
        grid.entry(cell(p)).or_default().push(i);
    }
    let range_sq = distance * distance;
    for i in 0..positions.len() {
        if mask[i] {
            continue;
        }
        let p = positions[i];
        let base = cell(p);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let key = base + bevy_math::IVec3::new(dx, dy, dz);
                    for &j in grid.get(&key).map_or(&[][..], Vec::as_slice) {
                        if j != i && positions[j].distance_squared(p) <= range_sq {
                            mask[j] = true;
                        }
                    }
                }
            }
        }
    }
}

/// Poisson thinning: close points, then density factors, then `remove_and_reorder`.
fn poisson_thin(
    samples: &mut Samples,
    tris: &[([usize; 3], usize)],
    factors: &[f32],
    distance: f32,
) {
    let mut mask = vec![false; samples.positions.len()];
    eliminate_close_points(&samples.positions, distance, &mut mask);
    for i in 0..mask.len() {
        if mask[i] {
            continue;
        }
        let tri = tris[samples.tri[i]].0;
        let w = samples.bary[i];
        let f = |k: usize| factors.get(tri[k]).copied().unwrap_or(0.0);
        let probability = f(0) * w.x + f(1) * w.y + f(2) * w.z;
        let hash = hash_float3(w) as f32 / u32::MAX as f32;
        if hash > probability {
            mask[i] = true;
        }
    }
    for i in (0..mask.len()).rev() {
        if mask[i] {
            samples.positions.swap_remove(i);
            samples.bary.swap_remove(i);
            samples.tri.swap_remove(i);
        }
    }
}

/// Blender's `vec_to_quat(q, vec, OB_NEGZ, OB_POSY)` followed by `normalize`.
pub(crate) fn normal_to_rotation(normal: Vec3) -> Quat {
    let len = normal.length();
    if len == 0.0 {
        return Quat::IDENTITY;
    }
    let tvec = normal;
    let mut nor = Vec3::new(-tvec.y, tvec.x, 0.0);
    if tvec.x.abs() + tvec.y.abs() < 1e-4 {
        nor.x = 1.0;
    }
    let co = tvec.z / len;
    let nor = nor.normalize_or_zero();
    let phi = 0.5 * co.clamp(-1.0, 1.0).acos();
    let (si, cw) = phi.sin_cos();
    // Blender quaternions are (w, x, y, z).
    let q = [cw, nor.x * si, nor.y * si, nor.z * si];
    let s2 = std::f64::consts::SQRT_2;
    let (q0, q1, q2, q3) = (
        s2 * f64::from(q[0]),
        s2 * f64::from(q[1]),
        s2 * f64::from(q[2]),
        s2 * f64::from(q[3]),
    );
    // Column 2 of `quat_to_mat3`.
    let fp0 = (q0 * q2 + q1 * q3) as f32;
    let fp1 = (-(q0 * q1) + q2 * q3) as f32;
    let angle = -0.5 * (-fp0).atan2(-fp1);
    let co2 = angle.cos();
    let si2 = angle.sin() / len;
    let a = [co2, tvec.x * si2, tvec.y * si2, tvec.z * si2];
    // `mul_qt_qtqt(q, q2, q)`: q2 * q.
    let w = a[0] * q[0] - a[1] * q[1] - a[2] * q[2] - a[3] * q[3];
    let x = a[0] * q[1] + a[1] * q[0] + a[2] * q[3] - a[3] * q[2];
    let y = a[0] * q[2] + a[2] * q[0] + a[3] * q[1] - a[1] * q[3];
    let z = a[0] * q[3] + a[3] * q[0] + a[1] * q[2] - a[2] * q[1];
    Quat::from_xyzw(x, y, z, w).normalize()
}

/// Whether Blender's propagation skips mesh attribute `name` (builtin on meshes, not on
/// point clouds, or the position).
fn skip_attribute(name: &str) -> bool {
    matches!(
        name,
        "position"
            | "material_index"
            | ".edge_verts"
            | ".corner_vert"
            | ".corner_edge"
            | "sharp_face"
            | "sharp_edge"
    )
}

/// Interpolates `col` (on `domain`) onto the samples (`propagate_attributes`).
fn interpolate(
    pt: &PointTable,
    tris: &[([usize; 3], usize)],
    samples: &Samples,
    domain: AttrDomainIr,
    col: &AttrColumn,
) -> Option<AttrColumn> {
    let n = samples.positions.len();
    let sources = |i: usize| -> [usize; 3] {
        let (tri, face) = tris[samples.tri[i]];
        match domain {
            AttrDomainIr::Point => tri.map(|c| pt.face_corners[c] as usize),
            AttrDomainIr::Corner => tri,
            _ => [face; 3],
        }
    };
    macro_rules! mix {
        ($v:expr, $variant:ident, $f:expr) => {
            AttrColumn::$variant(
                (0..n)
                    .map(|i| {
                        let [a, b, c] = sources(i);
                        let get = |k: usize| $v.get(k).copied().unwrap_or_default();
                        $f(samples.bary[i], get(a), get(b), get(c))
                    })
                    .collect(),
            )
        };
    }
    if !matches!(
        domain,
        AttrDomainIr::Point | AttrDomainIr::Corner | AttrDomainIr::Face
    ) {
        return None;
    }
    Some(match col {
        AttrColumn::Float(v) => mix!(v, Float, |w: Vec3, a: f32, b: f32, c: f32| w.x * a
            + w.y * b
            + w.z * c),
        AttrColumn::Int(v) => mix!(v, Int, |w: Vec3, a: i32, b: i32, c: i32| (w.x * a as f32
            + w.y * b as f32
            + w.z * c as f32)
            .round()
            as i32),
        AttrColumn::Bool(v) => mix!(v, Bool, |w: Vec3, a: bool, b: bool, c: bool| (w.x
            * f32::from(u8::from(a))
            + w.y * f32::from(u8::from(b))
            + w.z * f32::from(u8::from(c)))
            >= 0.5),
        AttrColumn::Vec3(v) => mix!(v, Vec3, |w: Vec3, a: Vec3, b: Vec3, c: Vec3| a * w.x
            + b * w.y
            + c * w.z),
        AttrColumn::Color(v) => {
            mix!(v, Color, |w: Vec3,
                            a: [f32; 4],
                            b: [f32; 4],
                            c: [f32; 4]| {
                std::array::from_fn(|k| a[k] * w.x + b[k] * w.y + c[k] * w.z)
            })
        }
        AttrColumn::Quat(v) => mix!(v, Quat, |w: Vec3, a: Quat, b: Quat, c: Quat| {
            <Quat as crate::domain::spatial::BaryMix>::mix3(w, a, b, c)
        }),
        AttrColumn::Mat4(v) => {
            mix!(v, Mat4, |w: Vec3,
                           a: bevy_math::Mat4,
                           b: bevy_math::Mat4,
                           c: bevy_math::Mat4| {
                <bevy_math::Mat4 as crate::domain::spatial::BaryMix>::mix3(w, a, b, c)
            })
        }
    })
}

/// Normal output of each sample (`compute_normal_outputs` / `compute_legacy_normal_outputs`).
fn sample_normals(
    pt: &PointTable,
    tris: &[([usize; 3], usize)],
    samples: &Samples,
    legacy: bool,
) -> Vec<Vec3> {
    let all_flat = pt.face_smooth.iter().all(|&s| !s);
    let all_smooth = pt.face_smooth.iter().all(|&s| s);
    let sharp_edge = pt
        .attributes
        .get(&(AttrDomainIr::Edge, "sharp_edge".to_owned()));
    let any_sharp_edge = matches!(sharp_edge, Some(AttrColumn::Bool(v)) if v.iter().any(|&b| b));
    (0..samples.positions.len())
        .map(|i| {
            let (tri, face) = tris[samples.tri[i]];
            let w = samples.bary[i];
            if legacy {
                let [a, b, c] = tri_positions(pt, tri);
                return normal_tri(a, b, c);
            }
            let normal = |domain, k| crate::domain::mesh_topology::domain_normal(pt, domain, k);
            if all_flat {
                normal(AttrDomainIr::Face, face)
            } else if all_smooth && !any_sharp_edge {
                let [a, b, c] =
                    tri.map(|c| normal(AttrDomainIr::Point, pt.face_corners[c] as usize));
                (a * w.x + b * w.y + c * w.z).normalize_or_zero()
            } else {
                let [a, b, c] = tri.map(|c| normal(AttrDomainIr::Corner, c));
                (a * w.x + b * w.y + c * w.z).normalize_or_zero()
            }
        })
        .collect()
}

/// Scatters points on the faces of `geo`'s mesh as Blender's Distribute Points on Faces.
///
/// `corner_weights` holds, per face corner, the density (`RANDOM`) or density factor
/// (`POISSON`) field, already zero on corners the selection excludes.
#[must_use]
pub fn distribute_points_on_faces(
    geo: &GeoData,
    corner_weights: &[f32],
    options: &DistributeOptions<'_>,
) -> GeoData {
    let pt = &geo.points;
    let weights: Vec<f32> = corner_weights.iter().map(|w| w.max(0.0)).collect();
    let tris = corner_tris(pt);
    let seed = options.seed.wrapping_mul(5_383_843);
    let corner = |c: usize| weights.get(c).copied().unwrap_or(0.0);
    let mut samples = match options.mode {
        DistributeMode::Random => {
            let constant = weights
                .first()
                .copied()
                .filter(|&w| weights.iter().all(|&x| x.to_bits() == w.to_bits()));
            let density = |t: [usize; 3]| {
                constant.unwrap_or_else(|| (corner(t[0]) + corner(t[1]) + corner(t[2])) / 3.0)
            };
            sample(pt, &tris, &density, seed)
        }
        DistributeMode::Poisson {
            distance_min,
            density_max,
        } => {
            let mut s = sample(pt, &tris, &|_| density_max, seed);
            poisson_thin(&mut s, &tris, &weights, distance_min);
            s
        }
    };
    if samples.positions.is_empty() {
        return GeoData::default();
    }
    let mut attributes = BTreeMap::new();
    for ((domain, name), col) in &pt.attributes {
        if skip_attribute(name) {
            continue;
        }
        if let Some(out) = interpolate(pt, &tris, &samples, *domain, col) {
            attributes.insert((AttrDomainIr::Point, name.clone()), out);
        }
    }
    let ids = samples
        .bary
        .iter()
        .zip(&samples.tri)
        .map(|(&w, &t)| hash_uint2(hash_float3(w), t as u32) as i32)
        .collect();
    attributes.insert((AttrDomainIr::Point, "id".to_owned()), AttrColumn::Int(ids));
    let normals = sample_normals(pt, &tris, &samples, options.legacy_normal);
    if let Some(name) = options.normal_attr {
        attributes.insert(
            (AttrDomainIr::Point, name.to_owned()),
            AttrColumn::Vec3(normals.clone()),
        );
    }
    if let Some(name) = options.rotation_attr {
        let rotations = normals
            .iter()
            .map(|&n| crate::quat_to_euler_xyz(normal_to_rotation(n)))
            .collect();
        attributes.insert(
            (AttrDomainIr::Point, name.to_owned()),
            AttrColumn::Vec3(rotations),
        );
    }
    let count = samples.positions.len();
    GeoData {
        points: PointTable {
            is_point_cloud: true,
            positions: std::mem::take(&mut samples.positions),
            normals,
            radii: vec![0.05; count],
            attributes,
            ..PointTable::default()
        },
        ..GeoData::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_matches_blender_drand48_sequence() {
        // Blender's generator is drand48: seed 0 gives x = 0x330E, first step 0x2BBB62DC5101.
        let mut rng = BlenderRng::new(0);
        rng.step();
        assert_eq!(rng.x, 0x2BBB_62DC_5101);
    }

    #[test]
    fn rotation_maps_z_onto_the_normal() {
        for n in [Vec3::Z, Vec3::X, Vec3::new(0.3, -0.5, 0.8).normalize()] {
            let q = normal_to_rotation(n);
            assert!((q * Vec3::Z).distance(n) < 1e-5, "{n:?}");
        }
        // `vec_to_quat` with OB_POSY up turns a +Z normal half way around Z.
        let q = normal_to_rotation(Vec3::Z);
        assert!(q.abs_diff_eq(Quat::from_rotation_z(std::f32::consts::PI), 1e-6));
    }

    /// Blender 5.2 on the quad (-1,-1,0) (1,-1,0) (1,1,0.5) (-1,1,0): Distribute Points on
    /// Faces then Points to Vertices, read back in Blender.
    #[test]
    fn sampling_matches_blender() {
        let geo = GeoData {
            points: PointTable {
                positions: vec![
                    Vec3::new(-1.0, -1.0, 0.0),
                    Vec3::new(1.0, -1.0, 0.0),
                    Vec3::new(-1.0, 1.0, 0.0),
                    Vec3::new(1.0, 1.0, 0.5),
                ],
                face_offsets: vec![0, 4],
                face_corners: vec![0, 1, 3, 2],
                face_smooth: vec![false],
                ..PointTable::default()
            },
            ..GeoData::default()
        };
        let cases = [
            (
                DistributeMode::Random,
                3.0_f32,
                0,
                13,
                [
                    Vec3::new(0.147_452, -0.386_976, 0.153_256),
                    Vec3::new(0.694_337, 0.629_066, 0.407_266),
                ],
                [-280_028_743, -487_791_974, 1_579_583_283],
            ),
            (
                DistributeMode::Random,
                2.5_f32,
                7,
                10,
                [
                    Vec3::new(0.179_509, -0.339_054, 0.165_237),
                    Vec3::new(0.692_631, 0.676_979, 0.419_245),
                ],
                [-1_524_168_564, 1_608_971_549, 894_772_504],
            ),
            (
                DistributeMode::Poisson {
                    distance_min: 0.3,
                    density_max: 20.0,
                },
                1.0_f32,
                3,
                22,
                [
                    Vec3::new(0.914_241, -0.090_377_9, 0.227_406),
                    Vec3::new(-0.193_477, -0.616_399, 0.095_900_2),
                ],
                [1_700_034_170, -1_203_392_142, 751_436_492],
            ),
        ];
        for (mode, weight, seed, count, first, ids) in cases {
            let options = DistributeOptions {
                mode,
                seed,
                legacy_normal: false,
                normal_attr: None,
                rotation_attr: None,
            };
            let out = distribute_points_on_faces(&geo, &[weight; 4], &options);
            assert_eq!(out.points.positions.len(), count, "{mode:?}");
            for (p, e) in out.points.positions.iter().zip(first) {
                assert!(p.distance(e) < 1e-5, "{mode:?}: {p} vs {e}");
            }
            let Some(AttrColumn::Int(got)) = out
                .points
                .attributes
                .get(&(AttrDomainIr::Point, "id".to_owned()))
            else {
                panic!("missing id")
            };
            assert_eq!(got[..3], ids, "{mode:?}");
        }
    }
}
