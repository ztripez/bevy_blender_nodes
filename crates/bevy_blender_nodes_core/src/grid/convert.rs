//! Point-cloud and mesh conversions to sparse voxel grids and volumes.

use super::surface::VolumeResolution;
use super::tree::{LEAF_DIM, Leaf, LeafMask, Tile, Tree, offset_coord};
use super::{GridClass, VolumeGrid, grid_value};
use crate::domain::GeometryComponent;
use crate::{GeoData, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{DMat4, DVec3, IVec3, Vec3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const DEFAULT_SDF_HALF_WIDTH: f32 = 3.0;

/// Checks the `OpenVDB` minimum transform determinant constraint (`|det| >= 3e-8`).
#[must_use]
pub fn voxel_size_valid(voxel_size: Vec3) -> bool {
    let det = f64::from(voxel_size.x) * f64::from(voxel_size.y) * f64::from(voxel_size.z);
    det.is_finite() && det.abs() >= 3.0e-8 && voxel_size.min_element() > 0.0
}

fn gather_points_with_radius(
    geo: &GeoData,
    eval_radius: &mut impl FnMut(&GeoData, usize) -> f32,
) -> (Vec<Vec3>, Vec<f32>) {
    let mut positions = Vec::new();
    let mut radii = Vec::new();
    for kind in [
        GeometryComponent::Mesh,
        GeometryComponent::PointCloud,
        GeometryComponent::Curve,
    ] {
        let comp = geo.component(kind);
        let len = comp.attribute_domain_len(AttrDomainIr::Point);
        if len == 0 {
            continue;
        }
        for i in 0..len {
            positions.push(comp.domain_position(AttrDomainIr::Point, i));
            radii.push(eval_radius(&comp, i));
        }
    }
    (positions, radii)
}

fn wrap_volume_density(grid: VolumeGrid) -> GeoData {
    let mut geo = GeoData::default();
    geo.named_grids
        .insert("density".to_string(), Arc::new(grid));
    geo
}

fn sdf_to_fog_tree(sdf: &Tree<f32>, gradient_width: f32, density: f32) -> Tree<f32> {
    let mut fog = Tree::new(0.0_f32);
    let inv_width = if gradient_width > 0.0 {
        1.0 / gradient_width
    } else {
        f32::INFINITY
    };
    let map_val = |d: f32| -> Option<f32> {
        if d >= 0.0 {
            None
        } else if inv_width.is_infinite() {
            Some(density)
        } else {
            Some(((-d * inv_width).clamp(0.0, 1.0)) * density)
        }
    };
    for tile in sdf.tiles() {
        if let Some(val) = map_val(tile.value)
            && val > 0.0
        {
            fog.insert_tile(Tile {
                origin: tile.origin,
                value: val,
                active: true,
            });
        }
    }
    for leaf in sdf.leaves() {
        let mut out_leaf = Leaf::filled(leaf.origin, 0.0_f32, false);
        let mut any_on = false;
        let mut all_same = true;
        let mut first_val = 0.0_f32;
        for offset in 0..leaf.values.len() {
            let d = leaf.values[offset];
            let val = if leaf.active.get(offset) || d < 0.0 {
                map_val(d).unwrap_or(0.0)
            } else {
                0.0
            };
            if val > 0.0 {
                out_leaf.values[offset] = val;
                out_leaf.active.set(offset, true);
                any_on = true;
            }
            if offset == 0 {
                first_val = val;
            } else if val.to_bits() != first_val.to_bits()
                || out_leaf.active.get(offset) != out_leaf.active.get(0)
            {
                all_same = false;
            }
        }
        if !any_on {
            continue;
        }
        if all_same {
            fog.insert_tile(Tile {
                origin: leaf.origin,
                value: first_val,
                active: true,
            });
        } else {
            fog.insert_leaf(out_leaf);
        }
    }
    fog
}

/// Inserts a leaf as a constant tile when uniform, dropping background-only inactive blocks.
pub(super) fn compact_float_leaf(tree: &mut Tree<f32>, leaf: Leaf<f32>) {
    let first = leaf.values[0];
    let on = leaf.active.get(0);
    let constant = leaf.values.iter().all(|v| v.to_bits() == first.to_bits())
        && leaf.active
            == if on {
                LeafMask::FULL
            } else {
                LeafMask::default()
            };
    if !constant {
        tree.insert_leaf(leaf);
    } else if on || first.to_bits() != tree.background().to_bits() {
        tree.insert_tile(Tile {
            origin: leaf.origin,
            value: first,
            active: on,
        });
    }
}

fn points_sdf_tree(positions: &[Vec3], radii: &[f32], voxel_size: f32) -> Tree<f32> {
    let background = DEFAULT_SDF_HALF_WIDTH * voxel_size;
    let mut tree = Tree::new(background);
    let block_half_diag = 3.5_f32 * 3.0_f32.sqrt() + 0.5_f32;
    let inv_vs = 1.0 / voxel_size;

    let mut interior_blocks: BTreeSet<[i32; 3]> = BTreeSet::new();
    let mut band_points: BTreeMap<[i32; 3], Vec<usize>> = BTreeMap::new();

    for (idx, (&pos, &rad)) in positions.iter().zip(radii.iter()).enumerate() {
        if !pos.is_finite() || !rad.is_finite() || rad <= 0.0 {
            continue;
        }
        let c = pos * inv_vs;
        let r_idx = rad * inv_vs;
        let outer = r_idx + DEFAULT_SDF_HALF_WIDTH + 1.0;
        let lo = (c - Vec3::splat(outer))
            .floor()
            .as_ivec3()
            .div_euclid(IVec3::splat(LEAF_DIM));
        let hi = (c + Vec3::splat(outer))
            .ceil()
            .as_ivec3()
            .div_euclid(IVec3::splat(LEAF_DIM));
        if (hi - lo).cmpgt(IVec3::splat(256)).any() {
            continue;
        }
        for bx in lo.x..=hi.x {
            for by in lo.y..=hi.y {
                for bz in lo.z..=hi.z {
                    let b = IVec3::new(bx, by, bz);
                    let bk = b.to_array();
                    if interior_blocks.contains(&bk) {
                        continue;
                    }
                    let center = (b * LEAF_DIM).as_vec3() + Vec3::splat(3.5);
                    let dist = (center - c).length();
                    if dist - block_half_diag > r_idx + DEFAULT_SDF_HALF_WIDTH {
                        continue;
                    }
                    if dist + block_half_diag < r_idx - DEFAULT_SDF_HALF_WIDTH {
                        interior_blocks.insert(bk);
                        band_points.remove(&bk);
                    } else {
                        band_points.entry(bk).or_default().push(idx);
                    }
                }
            }
        }
    }

    for bk in interior_blocks {
        tree.insert_tile(Tile {
            origin: IVec3::from_array(bk) * LEAF_DIM,
            value: -background,
            active: false,
        });
    }

    for (bk, indices) in band_points {
        let origin = IVec3::from_array(bk) * LEAF_DIM;
        let mut leaf = Leaf::filled(origin, background, false);
        for offset in 0..leaf.values.len() {
            let ijk = origin + offset_coord(offset);
            let wp = ijk.as_vec3() * voxel_size;
            let mut best = background;
            let mut hit = false;
            for &pi in &indices {
                let d = (wp - positions[pi]).length() - radii[pi];
                if !hit || d < best {
                    best = d;
                    hit = true;
                }
            }
            if hit && best <= background {
                if best < -background {
                    leaf.values[offset] = -background;
                    leaf.active.set(offset, false);
                } else {
                    leaf.values[offset] = best;
                    leaf.active.set(offset, true);
                }
            }
        }
        compact_float_leaf(&mut tree, leaf);
    }
    tree
}

/// `GeometryNodePointsToSDFGrid`.
#[must_use]
pub fn points_to_sdf_grid(
    geo: &GeoData,
    voxel_size: f32,
    mut eval_radius: impl FnMut(&GeoData, usize) -> f32,
) -> GeoData {
    if !voxel_size_valid(Vec3::splat(voxel_size)) {
        return GeoData::default();
    }
    let (positions, radii) = gather_points_with_radius(geo, &mut eval_radius);
    if positions.is_empty() {
        return GeoData::default();
    }
    let tree = points_sdf_tree(&positions, &radii, voxel_size);
    if tree.active_voxel_count() == 0 && tree.tiles().next().is_none() {
        return GeoData::default();
    }
    let transform = DMat4::from_scale(DVec3::splat(f64::from(voxel_size)));
    grid_value(Arc::new(VolumeGrid::float(
        tree,
        transform,
        GridClass::LevelSet,
    )))
}

/// `GeometryNodePointsToVolume`.
#[must_use]
pub fn points_to_volume(
    geo: &GeoData,
    resolution: VolumeResolution,
    density: f32,
    mut eval_radius: impl FnMut(&GeoData, usize) -> f32,
) -> GeoData {
    geo.clone().map_inline_geometry(|g| {
        let (positions, radii) = gather_points_with_radius(&g, &mut eval_radius);
        if positions.is_empty() {
            return GeoData::default();
        }
        let voxel_size = match resolution {
            VolumeResolution::Size(s) => s,
            VolumeResolution::Amount(amount) => {
                if amount <= 1.0 {
                    return GeoData::default();
                }
                let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                for &p in &positions {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                let max_r = radii.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                (lo.distance(hi) + 2.0 * max_r) / amount
            }
            VolumeResolution::Grid => return GeoData::default(),
        };
        if !voxel_size_valid(Vec3::splat(voxel_size)) {
            return GeoData::default();
        }
        let sdf = points_sdf_tree(&positions, &radii, voxel_size);
        let fog = sdf_to_fog_tree(&sdf, DEFAULT_SDF_HALF_WIDTH * voxel_size, density);
        let transform = DMat4::from_scale(DVec3::splat(f64::from(voxel_size)));
        wrap_volume_density(VolumeGrid::float(fog, transform, GridClass::FogVolume))
    })
}

fn gather_mesh_triangles(mesh: &PointTable) -> Vec<[Vec3; 3]> {
    let mut tris = Vec::new();
    for fi in 0..mesh.face_count() {
        let s = mesh.face_offsets[fi] as usize;
        let e = mesh.face_offsets[fi + 1] as usize;
        let corners = &mesh.face_corners[s..e];
        if corners.len() < 3 {
            continue;
        }
        let v0 = mesh.positions[corners[0] as usize];
        for k in 1..(corners.len() - 1) {
            let v1 = mesh.positions[corners[k] as usize];
            let v2 = mesh.positions[corners[k + 1] as usize];
            tris.push([v0, v1, v2]);
        }
    }
    tris
}

fn point_to_triangle_dist_sq(p: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length_squared();
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length_squared();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v - p).length_squared();
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length_squared();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w - p).length_squared();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w - p).length_squared();
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    (a + ab * v + ac * w - p).length_squared()
}

fn ray_x_triangle_hit(ry: f32, rz: f32, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let e1y = b.y - a.y;
    let e1z = b.z - a.z;
    let e2y = c.y - a.y;
    let e2z = c.z - a.z;
    let det = e1y * e2z - e1z * e2y;
    if det.abs() < 1.0e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    let py = ry - a.y;
    let pz = rz - a.z;
    let u = (py * e2z - pz * e2y) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let v = (e1y * pz - e1z * py) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(a.x + u * (b.x - a.x) + v * (c.x - a.x))
}

fn build_scanline_hits(tris: &[[Vec3; 3]], voxel_size: f32) -> BTreeMap<(i32, i32), Vec<f32>> {
    let inv_vs = 1.0 / voxel_size;
    let mut cols: BTreeMap<(i32, i32), Vec<f32>> = BTreeMap::new();
    for &[a, b, c] in tris {
        let min_y = (a.y.min(b.y).min(c.y) * inv_vs).floor() as i32;
        let max_y = (a.y.max(b.y).max(c.y) * inv_vs).ceil() as i32;
        let min_z = (a.z.min(b.z).min(c.z) * inv_vs).floor() as i32;
        let max_z = (a.z.max(b.z).max(c.z) * inv_vs).ceil() as i32;
        for y in min_y..=max_y {
            let ry = (y as f32 + 1.37e-4) * voxel_size;
            for z in min_z..=max_z {
                let rz = (z as f32 + 2.71e-4) * voxel_size;
                if let Some(hx) = ray_x_triangle_hit(ry, rz, [a, b, c]) {
                    cols.entry((y, z)).or_default().push(hx * inv_vs);
                }
            }
        }
    }
    for hits in cols.values_mut() {
        hits.sort_by(f32::total_cmp);
    }
    cols
}

fn is_inside_scanline(cols: &BTreeMap<(i32, i32), Vec<f32>>, c: IVec3) -> bool {
    let Some(hits) = cols.get(&(c.y, c.z)) else {
        return false;
    };
    let count = hits.partition_point(|&h| h < c.x as f32);
    count % 2 == 1
}

struct TriangleScan {
    tri: [Vec3; 3],
    unit_n: Vec3,
    plane_d: f32,
    axis: usize,
    lo: IVec3,
    hi: IVec3,
}

fn scan_triangle_axis(
    scan: &TriangleScan,
    voxel_size: f32,
    band_world: f32,
    dist_sq: &mut BTreeMap<[i32; 3], f32>,
) {
    let inv_vs = 1.0 / voxel_size;
    let band_sq = band_world * band_world;
    let axis = scan.axis;
    let (u_ax, v_ax) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let tol = if scan.unit_n[axis].abs() > 0.1 {
        Some((band_world + 0.87 * voxel_size) / scan.unit_n[axis].abs())
    } else {
        None
    };
    for u in scan.lo[u_ax]..=scan.hi[u_ax] {
        let wu = u as f32 * voxel_size;
        for v in scan.lo[v_ax]..=scan.hi[v_ax] {
            let wv = v as f32 * voxel_size;
            let (s0, s1) = if let Some(t) = tol {
                let c = (scan.plane_d - scan.unit_n[u_ax] * wu - scan.unit_n[v_ax] * wv)
                    / scan.unit_n[axis];
                (
                    ((c - t) * inv_vs).floor() as i32,
                    ((c + t) * inv_vs).ceil() as i32,
                )
            } else {
                (scan.lo[axis], scan.hi[axis])
            };
            for s in s0.max(scan.lo[axis])..=s1.min(scan.hi[axis]) {
                let mut ijk = IVec3::ZERO;
                ijk[axis] = s;
                ijk[u_ax] = u;
                ijk[v_ax] = v;
                let d2 = point_to_triangle_dist_sq(ijk.as_vec3() * voxel_size, scan.tri);
                if d2 <= band_sq {
                    dist_sq
                        .entry(ijk.to_array())
                        .and_modify(|cur| *cur = cur.min(d2))
                        .or_insert(d2);
                }
            }
        }
    }
}

fn collect_mesh_band_voxels(
    tris: &[[Vec3; 3]],
    voxel_size: f32,
    band_world: f32,
) -> BTreeMap<[i32; 3], f32> {
    let inv_vs = 1.0 / voxel_size;
    let pad = (band_world * inv_vs).ceil() as i32 + 1;
    let mut dist_sq = BTreeMap::new();
    for &tri in tris {
        let [a, b, c] = tri;
        let lo = (a.min(b).min(c) * inv_vs).floor().as_ivec3() - IVec3::splat(pad);
        let hi = (a.max(b).max(c) * inv_vs).ceil().as_ivec3() + IVec3::splat(pad);
        let n = (b - a).cross(c - a);
        let n_len = n.length();
        let unit_n = if n_len > 1.0e-12 { n / n_len } else { Vec3::Z };
        let abs_n = unit_n.abs();
        let axis = if abs_n.x >= abs_n.y && abs_n.x >= abs_n.z {
            0
        } else if abs_n.y >= abs_n.z {
            1
        } else {
            2
        };
        let scan = TriangleScan {
            tri,
            unit_n,
            plane_d: unit_n.dot(a),
            axis,
            lo,
            hi,
        };
        scan_triangle_axis(&scan, voxel_size, band_world, &mut dist_sq);
    }
    dist_sq
}

fn fill_interior_blocks(
    tree: &mut Tree<f32>,
    cols: &BTreeMap<(i32, i32), Vec<f32>>,
    touched_blocks: &BTreeSet<[i32; 3]>,
    background: f32,
) {
    let (mut min_y, mut max_y) = (i32::MAX, i32::MIN);
    let (mut min_z, mut max_z) = (i32::MAX, i32::MIN);
    for &(y, z) in cols.keys() {
        min_y = min_y.min(y);
        max_y = max_y.max(y);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
    }
    if min_y > max_y {
        return;
    }
    for by in min_y.div_euclid(LEAF_DIM)..=max_y.div_euclid(LEAF_DIM) {
        for bz in min_z.div_euclid(LEAF_DIM)..=max_z.div_euclid(LEAF_DIM) {
            let Some(hits) = cols.get(&(by * LEAF_DIM, bz * LEAF_DIM)) else {
                continue;
            };
            for pair in hits.chunks_exact(2) {
                let bx0 = (pair[0].ceil() as i32).div_euclid(LEAF_DIM);
                let bx1 = (pair[1].floor() as i32).div_euclid(LEAF_DIM);
                for bx in bx0..=bx1 {
                    let block = IVec3::new(bx, by, bz);
                    let origin = block * LEAF_DIM;
                    if touched_blocks.contains(&block.to_array()) {
                        let leaf = tree.leaf_mut(origin);
                        for offset in 0..leaf.values.len() {
                            if !leaf.active.get(offset)
                                && is_inside_scanline(cols, origin + offset_coord(offset))
                            {
                                leaf.values[offset] = -background;
                            }
                        }
                    } else if is_inside_scanline(cols, origin) {
                        tree.insert_tile(Tile {
                            origin,
                            value: -background,
                            active: false,
                        });
                    }
                }
            }
        }
    }
}

pub(super) fn mesh_sdf_tree(
    mesh: &PointTable,
    voxel_size: f32,
    band_voxels: f32,
) -> Option<Tree<f32>> {
    let tris = gather_mesh_triangles(mesh);
    if tris.is_empty() || !voxel_size_valid(Vec3::splat(voxel_size)) {
        return None;
    }
    let background = band_voxels * voxel_size;
    let cols = build_scanline_hits(&tris, voxel_size);
    let band = collect_mesh_band_voxels(&tris, voxel_size, background);

    let mut tree = Tree::new(background);
    let mut touched_blocks: BTreeSet<[i32; 3]> = BTreeSet::new();
    for (&ijk_arr, &d2) in &band {
        let ijk = IVec3::from_array(ijk_arr);
        touched_blocks.insert(ijk.div_euclid(IVec3::splat(LEAF_DIM)).to_array());
        let d = d2.sqrt();
        let signed = if is_inside_scanline(&cols, ijk) {
            -d
        } else {
            d
        };
        if signed.abs() <= background {
            tree.set_on(ijk, signed);
        }
    }
    fill_interior_blocks(&mut tree, &cols, &touched_blocks, background);
    for bk in touched_blocks {
        if let Some(leaf) = tree.leaf(IVec3::from_array(bk) * LEAF_DIM).cloned() {
            compact_float_leaf(&mut tree, leaf);
        }
    }
    Some(tree)
}

/// `GeometryNodeMeshToSDFGrid`.
#[must_use]
pub fn mesh_to_sdf_grid(geo: &GeoData, voxel_size: f32, band_width: i32) -> GeoData {
    let Some(mesh) = geo.mesh_points() else {
        return GeoData::default();
    };
    let bw = band_width.max(1) as f32;
    let Some(tree) = mesh_sdf_tree(mesh, voxel_size, bw) else {
        return GeoData::default();
    };
    let transform = DMat4::from_scale(DVec3::splat(f64::from(voxel_size)));
    grid_value(Arc::new(VolumeGrid::float(
        tree,
        transform,
        GridClass::LevelSet,
    )))
}

/// `GeometryNodeMeshToDensityGrid`.
#[must_use]
pub fn mesh_to_density_grid(
    geo: &GeoData,
    density: f32,
    voxel_size: f32,
    gradient_width: f32,
) -> GeoData {
    let Some(mesh) = geo.mesh_points() else {
        return GeoData::default();
    };
    let grad = gradient_width.max(1.0e-4);
    let band_voxels = (grad / voxel_size.max(1.0e-4)).ceil().max(2.0) + 1.0;
    let Some(sdf) = mesh_sdf_tree(mesh, voxel_size, band_voxels) else {
        return GeoData::default();
    };
    let fog = sdf_to_fog_tree(&sdf, grad, density);
    let transform = DMat4::from_scale(DVec3::splat(f64::from(voxel_size)));
    grid_value(Arc::new(VolumeGrid::float(
        fog,
        transform,
        GridClass::FogVolume,
    )))
}

/// `GeometryNodeMeshToVolume`.
#[must_use]
pub fn mesh_to_volume(
    geo: &GeoData,
    density: f32,
    resolution: VolumeResolution,
    interior_band_width: f32,
) -> GeoData {
    geo.clone().map_inline_geometry(|g| {
        let Some(mesh) = g.mesh_points() else {
            return GeoData::default();
        };
        if mesh.positions.is_empty() || mesh.face_count() == 0 {
            return GeoData::default();
        }
        let voxel_size = match resolution {
            VolumeResolution::Size(s) => s,
            VolumeResolution::Amount(amount) => {
                if amount <= 0.0 {
                    return GeoData::default();
                }
                // `volume_compute_voxel_size`: the bounding-box diagonal over the amount, which
                // counts at least one voxel (the exterior band is zero for this node).
                let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                for &p in &mesh.positions {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                let diagonal = lo.distance(hi);
                if diagonal <= 0.0 {
                    return GeoData::default();
                }
                diagonal / amount.max(1.0)
            }
            VolumeResolution::Grid => return GeoData::default(),
        };
        let grad = interior_band_width.max(1.0e-4);
        let band_voxels = (grad / voxel_size.max(1.0e-4)).ceil().max(2.0) + 1.0;
        let Some(sdf) = mesh_sdf_tree(mesh, voxel_size, band_voxels) else {
            return GeoData::default();
        };
        let fog = sdf_to_fog_tree(&sdf, grad, density);
        let transform = DMat4::from_scale(DVec3::splat(f64::from(voxel_size)));
        wrap_volume_density(VolumeGrid::float(fog, transform, GridClass::FogVolume))
    })
}
