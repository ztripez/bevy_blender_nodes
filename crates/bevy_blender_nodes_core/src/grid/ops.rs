//! Grid inspection, transforms, clipping, pruning and sampling.

use super::tree::{LEAF_DIM, LEAF_SIZE, Leaf, Tile, offset_coord};
use super::{GridStorage, GridValueType, VolumeGrid, tree::Tree, with_tree};
use bevy_math::{DVec3, IVec3, Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// A single scalar value of any supported grid type.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum GridScalar {
    /// Float value.
    Float(f32),
    /// Integer value.
    Int(i32),
    /// Boolean value.
    Bool(bool),
    /// Vector value.
    Vec3(Vec3),
}

impl GridScalar {
    /// Converts to float using Blender's implicit conversions.
    #[must_use]
    pub fn as_f32(self) -> f32 {
        match self {
            Self::Float(v) => v,
            Self::Int(v) => v as f32,
            Self::Bool(v) => f32::from(u8::from(v)),
            Self::Vec3(v) => v.x,
        }
    }

    /// Converts to integer using truncation.
    #[must_use]
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Float(v) => v as i32,
            Self::Int(v) => v,
            Self::Bool(v) => i32::from(v),
            Self::Vec3(v) => v.x as i32,
        }
    }

    /// Converts to boolean.
    #[must_use]
    pub fn as_bool(self) -> bool {
        match self {
            Self::Float(v) => v != 0.0,
            Self::Int(v) => v != 0,
            Self::Bool(v) => v,
            Self::Vec3(v) => v != Vec3::ZERO,
        }
    }

    /// Converts to a vector using implicit broadcast conversions.
    #[must_use]
    pub fn as_vec3(self) -> Vec3 {
        match self {
            Self::Float(v) => Vec3::splat(v),
            Self::Int(v) => Vec3::splat(v as f32),
            Self::Bool(v) => Vec3::splat(f32::from(u8::from(v))),
            Self::Vec3(v) => v,
        }
    }
}

/// Interpolation mode for `GeometryNodeSampleGrid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridInterpolation {
    /// Nearest-neighbor voxel lookup.
    Nearest,
    /// Trilinear box interpolation.
    Trilinear,
    /// Triquadratic 27-point interpolation.
    Triquadratic,
}

/// Pruning mode for `GeometryNodeGridPrune`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridPruneMode {
    /// Remove inactive tiles and leaves without active voxels.
    Inactive,
    /// Collapse constant blocks within tolerance into tiles.
    Threshold,
    /// Collapse inactive regions of an SDF into sign tiles.
    Sdf,
}

/// `GeometryNodeGridInfo`: returns `(transform, background)`.
#[must_use]
pub fn grid_info(grid: Option<&VolumeGrid>, ty: GridValueType) -> (Mat4, GridScalar) {
    let Some(grid) = grid else {
        let bg = match ty {
            GridValueType::Float => GridScalar::Float(0.0),
            GridValueType::Int => GridScalar::Int(0),
            GridValueType::Bool => GridScalar::Bool(false),
            GridValueType::Vec3 => GridScalar::Vec3(Vec3::ZERO),
        };
        return (Mat4::IDENTITY, bg);
    };
    let bg = match &grid.data {
        GridStorage::Float(t) => GridScalar::Float(t.background()),
        GridStorage::Int(t) => GridScalar::Int(t.background()),
        GridStorage::Bool(t) => GridScalar::Bool(t.background()),
        GridStorage::Vec3(t) => GridScalar::Vec3(t.background()),
    };
    (grid.transform.as_mat4(), bg)
}

/// Whether `transform` can be used as a grid index-to-object matrix.
#[must_use]
pub fn is_valid_grid_transform(transform: Mat4) -> bool {
    let dmat = transform.as_dmat4();
    dmat.determinant().abs() > 1e-12 && dmat.is_finite()
}

/// `GeometryNodeSetGridBackground`.
#[must_use]
pub fn set_grid_background(
    grid: &VolumeGrid,
    background: GridScalar,
    update_inactive: bool,
) -> VolumeGrid {
    let mut out = grid.clone();
    match &mut out.data {
        GridStorage::Float(tree) => {
            let v = background.as_f32();
            tree.set_background_value(v);
            if update_inactive {
                tree.set_inactive_values(v);
            }
        }
        GridStorage::Int(tree) => {
            let v = background.as_i32();
            tree.set_background_value(v);
            if update_inactive {
                tree.set_inactive_values(v);
            }
        }
        GridStorage::Bool(tree) => {
            let v = background.as_bool();
            tree.set_background_value(v);
            if update_inactive {
                tree.set_inactive_values(v);
            }
        }
        GridStorage::Vec3(tree) => {
            let v = background.as_vec3();
            tree.set_background_value(v);
            if update_inactive {
                tree.set_inactive_values(v);
            }
        }
    }
    out
}

/// `GeometryNodeSetGridTransform`: returns `(is_valid, updated_grid)`.
#[must_use]
pub fn set_grid_transform(grid: &VolumeGrid, transform: Mat4) -> (bool, VolumeGrid) {
    if !is_valid_grid_transform(transform) {
        return (false, grid.clone());
    }
    let mut out = grid.clone();
    out.transform = transform.as_dmat4();
    (true, out)
}

fn clip_tree<T: Copy>(tree: &Tree<T>, min: IVec3, max: IVec3) -> Tree<T> {
    let mut out = Tree::new(tree.background());
    if min.cmpgt(max).any() {
        return out;
    }
    let bg = tree.background();
    for tile in tree.tiles().filter(|t| t.active) {
        let block_hi = tile.origin + IVec3::splat(LEAF_DIM - 1);
        if block_hi.cmplt(min).any() || tile.origin.cmpgt(max).any() {
            continue;
        }
        if tile.origin.cmpge(min).all() && block_hi.cmple(max).all() {
            out.insert_tile(*tile);
            continue;
        }
        let mut leaf = Leaf::filled(tile.origin, bg, false);
        for offset in 0..LEAF_SIZE {
            let c = tile.origin + offset_coord(offset);
            if c.cmpge(min).all() && c.cmple(max).all() {
                leaf.values[offset] = tile.value;
                leaf.active.set(offset, true);
            }
        }
        if !leaf.active.is_empty() {
            out.insert_leaf(leaf);
        }
    }
    for leaf in tree.leaves() {
        let block_hi = leaf.origin + IVec3::splat(LEAF_DIM - 1);
        if block_hi.cmplt(min).any() || leaf.origin.cmpgt(max).any() {
            continue;
        }
        if leaf.origin.cmpge(min).all() && block_hi.cmple(max).all() {
            if !leaf.active.is_empty() {
                out.insert_leaf(leaf.clone());
            }
            continue;
        }
        let mut clipped = Leaf::filled(leaf.origin, bg, false);
        for offset in leaf.active.iter() {
            let c = leaf.coord(offset);
            if c.cmpge(min).all() && c.cmple(max).all() {
                clipped.values[offset] = leaf.values[offset];
                clipped.active.set(offset, true);
            }
        }
        if !clipped.active.is_empty() {
            out.insert_leaf(clipped);
        }
    }
    out
}

/// `GeometryNodeGridClip`: deactivates all voxels outside `[min, max]`.
#[must_use]
pub fn grid_clip(grid: &VolumeGrid, min: IVec3, max: IVec3) -> VolumeGrid {
    let data = match &grid.data {
        GridStorage::Float(t) => GridStorage::Float(clip_tree(t, min, max)),
        GridStorage::Int(t) => GridStorage::Int(clip_tree(t, min, max)),
        GridStorage::Bool(t) => GridStorage::Bool(clip_tree(t, min, max)),
        GridStorage::Vec3(t) => GridStorage::Vec3(clip_tree(t, min, max)),
    };
    VolumeGrid {
        class: grid.class,
        transform: grid.transform,
        data,
    }
}

/// `GeometryNodeGridVoxelize`: expands all active tiles into dense leaves.
#[must_use]
pub fn grid_voxelize(grid: &VolumeGrid) -> VolumeGrid {
    let mut out = grid.clone();
    with_tree!(&mut out.data, tree => tree.voxelize_active_tiles());
    out
}

fn prune_threshold_tree<T: Copy>(
    tree: &mut Tree<T>,
    approx_eq: impl Fn(T, T) -> bool,
    collapse_leaf: impl Fn(&[T]) -> Option<T>,
) {
    let bg = tree.background();
    let tiles_to_drop: Vec<IVec3> = tree
        .tiles()
        .filter(|t| !t.active && approx_eq(t.value, bg))
        .map(|t| t.origin)
        .collect();
    for origin in tiles_to_drop {
        tree.remove_tile(origin);
    }
    let mut to_tile: Vec<Tile<T>> = Vec::new();
    let mut to_drop: Vec<IVec3> = Vec::new();
    for leaf in tree.leaves() {
        let on = leaf.active.get(0);
        let same_state = if on {
            leaf.active.is_full()
        } else {
            leaf.active.is_empty()
        };
        if !same_state {
            continue;
        }
        let Some(tile_val) = collapse_leaf(&leaf.values) else {
            continue;
        };
        if !on && approx_eq(tile_val, bg) {
            to_drop.push(leaf.origin);
        } else {
            to_tile.push(Tile {
                origin: leaf.origin,
                value: tile_val,
                active: on,
            });
        }
    }
    for origin in to_drop {
        tree.remove_leaf(origin);
    }
    for tile in to_tile {
        tree.insert_tile(tile);
    }
}

pub(super) fn prune_sdf_float(tree: &mut Tree<f32>) {
    let bg = tree.background().abs();
    let mut to_tile = Vec::new();
    let mut to_drop = Vec::new();
    for leaf in tree.leaves() {
        if !leaf.active.is_empty() {
            continue;
        }
        if leaf.values[0] < 0.0 {
            to_tile.push(Tile {
                origin: leaf.origin,
                value: -bg,
                active: false,
            });
        } else {
            to_drop.push(leaf.origin);
        }
    }
    for origin in to_drop {
        tree.remove_leaf(origin);
    }
    for tile in to_tile {
        tree.insert_tile(tile);
    }
    let drop_tiles: Vec<IVec3> = tree
        .tiles()
        .filter(|t| !t.active && t.value >= 0.0)
        .map(|t| t.origin)
        .collect();
    for origin in drop_tiles {
        tree.remove_tile(origin);
    }
}

/// `GeometryNodeGridPrune`.
#[must_use]
pub fn grid_prune(grid: &VolumeGrid, mode: GridPruneMode, threshold: GridScalar) -> VolumeGrid {
    let mut out = grid.clone();
    match mode {
        GridPruneMode::Inactive => with_tree!(&mut out.data, tree => tree.prune_inactive()),
        GridPruneMode::Threshold => prune_threshold(&mut out, threshold),
        GridPruneMode::Sdf => {
            if let GridStorage::Float(t) = &mut out.data {
                prune_sdf_float(t);
            } else {
                with_tree!(&mut out.data, tree => tree.prune_inactive());
            }
        }
    }
    out
}

fn median_f32(values: &[f32]) -> f32 {
    let mut sorted = values.to_vec();
    let mid = (sorted.len() - 1) >> 1;
    let (_, val, _) = sorted.select_nth_unstable_by(mid, f32::total_cmp);
    *val
}

fn median_i32(values: &[i32]) -> i32 {
    let mut sorted = values.to_vec();
    let mid = (sorted.len() - 1) >> 1;
    let (_, val, _) = sorted.select_nth_unstable(mid);
    *val
}

fn prune_threshold(out: &mut VolumeGrid, threshold: GridScalar) {
    match &mut out.data {
        GridStorage::Float(t) => {
            let tol = threshold.as_f32().abs();
            prune_threshold_tree(
                t,
                |a, b| (a - b).abs() <= tol,
                |vals| {
                    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                    for &v in vals {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    (hi - lo <= tol).then(|| median_f32(vals))
                },
            );
        }
        GridStorage::Int(t) => {
            let tol = u64::from(threshold.as_i32().unsigned_abs());
            prune_threshold_tree(
                t,
                |a, b| i64::from(a).abs_diff(i64::from(b)) <= tol,
                |vals| {
                    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
                    for &v in vals {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    (i64::from(hi).abs_diff(i64::from(lo)) <= tol).then(|| median_i32(vals))
                },
            );
        }
        GridStorage::Bool(t) => prune_threshold_tree(
            t,
            |a, b| a == b,
            |vals| vals.iter().all(|&v| v == vals[0]).then_some(vals[0]),
        ),
        GridStorage::Vec3(t) => {
            let tol = threshold.as_vec3().abs();
            prune_threshold_tree(
                t,
                |a, b| (a - b).abs().cmple(tol).all(),
                |vals| {
                    let (mut lo, mut hi) =
                        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                    for &v in vals {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    (hi - lo).cmple(tol).all().then_some(vals[0])
                },
            );
        }
    }
}

/// `GeometryNodeSampleGridIndex`.
#[must_use]
pub fn sample_grid_index(grid: &VolumeGrid, coord: IVec3) -> GridScalar {
    match &grid.data {
        GridStorage::Float(t) => GridScalar::Float(t.value(coord)),
        GridStorage::Int(t) => GridScalar::Int(t.value(coord)),
        GridStorage::Bool(t) => GridScalar::Bool(t.value(coord)),
        GridStorage::Vec3(t) => GridScalar::Vec3(t.value(coord)),
    }
}

fn trilinear_sample<T: Copy>(
    tree: &Tree<T>,
    index_pos: DVec3,
    to_f64: impl Fn(T) -> [f64; 3],
) -> [f64; 3] {
    let base = index_pos.floor();
    let uvw = index_pos - base;
    let b = base.as_ivec3();
    let mut c = [[0.0_f64; 3]; 8];
    for (i, slot) in c.iter_mut().enumerate() {
        let step = IVec3::new((i >> 2) as i32, ((i >> 1) & 1) as i32, (i & 1) as i32);
        *slot = to_f64(tree.value(b + step));
    }
    let lerp = |a: [f64; 3], b: [f64; 3], t: f64| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    let z0 = lerp(c[0], c[1], uvw.z);
    let z1 = lerp(c[2], c[3], uvw.z);
    let z2 = lerp(c[4], c[5], uvw.z);
    let z3 = lerp(c[6], c[7], uvw.z);
    let y0 = lerp(z0, z1, uvw.y);
    let y1 = lerp(z2, z3, uvw.y);
    lerp(y0, y1, uvw.x)
}

fn triquadratic_sample<T: Copy>(
    tree: &Tree<T>,
    index_pos: DVec3,
    to_f64: impl Fn(T) -> [f64; 3],
) -> [f64; 3] {
    let center = (index_pos + 0.5).floor();
    let d = index_pos - center;
    let c = center.as_ivec3();
    let weights = |t: f64| [0.5 * t * (t - 1.0), 1.0 - t * t, 0.5 * t * (t + 1.0)];
    let wx = weights(d.x);
    let wy = weights(d.y);
    let wz = weights(d.z);
    let mut acc = [0.0_f64; 3];
    for (ix, &kx) in wx.iter().enumerate() {
        for (iy, &ky) in wy.iter().enumerate() {
            let kxy = kx * ky;
            for (iz, &kz) in wz.iter().enumerate() {
                let w = kxy * kz;
                let step = IVec3::new(ix as i32 - 1, iy as i32 - 1, iz as i32 - 1);
                let v = to_f64(tree.value(c + step));
                acc[0] += v[0] * w;
                acc[1] += v[1] * w;
                acc[2] += v[2] * w;
            }
        }
    }
    acc
}

fn sample_float_at(tree: &Tree<f32>, index_pos: DVec3, interpolation: GridInterpolation) -> f32 {
    match interpolation {
        GridInterpolation::Nearest => tree.value((index_pos + 0.5).floor().as_ivec3()),
        GridInterpolation::Trilinear => {
            trilinear_sample(tree, index_pos, |v| [f64::from(v), 0.0, 0.0])[0] as f32
        }
        GridInterpolation::Triquadratic => {
            triquadratic_sample(tree, index_pos, |v| [f64::from(v), 0.0, 0.0])[0] as f32
        }
    }
}

fn sample_vec3_at(tree: &Tree<Vec3>, index_pos: DVec3, interpolation: GridInterpolation) -> Vec3 {
    match interpolation {
        GridInterpolation::Nearest => tree.value((index_pos + 0.5).floor().as_ivec3()),
        GridInterpolation::Trilinear => {
            let v = trilinear_sample(tree, index_pos, |p| {
                [f64::from(p.x), f64::from(p.y), f64::from(p.z)]
            });
            Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)
        }
        GridInterpolation::Triquadratic => {
            let v = triquadratic_sample(tree, index_pos, |p| {
                [f64::from(p.x), f64::from(p.y), f64::from(p.z)]
            });
            Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)
        }
    }
}

/// `GeometryNodeSampleGrid` at a world-space `position`.
#[must_use]
pub fn sample_grid(
    grid: &VolumeGrid,
    world_pos: Vec3,
    interpolation: GridInterpolation,
) -> GridScalar {
    let index_pos = grid
        .transform
        .inverse()
        .transform_point3(world_pos.as_dvec3());
    let nearest = (index_pos + 0.5).floor().as_ivec3();
    match &grid.data {
        GridStorage::Bool(t) => GridScalar::Bool(t.value(nearest)),
        GridStorage::Float(t) => GridScalar::Float(sample_float_at(t, index_pos, interpolation)),
        GridStorage::Int(t) => {
            let v = sample_float_at(&t.clone().map(|v| v as f32), index_pos, interpolation);
            GridScalar::Int(if interpolation == GridInterpolation::Nearest {
                t.value(nearest)
            } else {
                v.round() as i32
            })
        }
        GridStorage::Vec3(t) => GridScalar::Vec3(sample_vec3_at(t, index_pos, interpolation)),
    }
}

/// Transform to index space for a world-space position.
#[must_use]
pub fn world_to_index(grid: &VolumeGrid, world_pos: Vec3) -> DVec3 {
    grid.transform
        .inverse()
        .transform_point3(world_pos.as_dvec3())
}
