//! Cube grid topology, Field to Grid, Grid to Points, and volumetric point distribution.

use super::sockets::{Voxel, convert_storage};
use super::tree::{LEAF_DIM, Leaf, Tile, Tree};
use super::{
    GridClass, GridStorage, GridValueType, VolumeGrid, grid_value, socket_grid, with_tree,
};
use crate::{AttrColumn, GeoData, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{DMat4, DVec3, IVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Hidden point attribute names for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_X_ATTR: &str = "\0voxel_x";
/// Hidden Y coordinate attribute for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_Y_ATTR: &str = "\0voxel_y";
/// Hidden Z coordinate attribute for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_Z_ATTR: &str = "\0voxel_z";
/// Hidden tile flag attribute for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_IS_TILE_ATTR: &str = "\0voxel_is_tile";
/// Hidden X extent attribute for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_EXTENT_X_ATTR: &str = "\0voxel_extent_x";
/// Hidden Y extent attribute for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_EXTENT_Y_ATTR: &str = "\0voxel_extent_y";
/// Hidden Z extent attribute for `GeometryNodeInputVoxelIndex`.
pub const VOXEL_EXTENT_Z_ATTR: &str = "\0voxel_extent_z";

/// Distribution mode for `GeometryNodeDistributePointsInVolume` and `GeometryNodeDistributePointsInGrid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DistributeVolumeMode {
    /// Random Poisson scatter proportional to voxel density.
    Random,
    /// Regular grid lattice inside cells meeting the threshold.
    Grid,
}

/// Optional anonymous attribute names emitted by `GeometryNodeGridToPoints`.
#[derive(Debug, Clone, Default)]
pub struct GridToPointsAttrs<'a> {
    /// Output attribute for `Value`.
    pub value: Option<&'a str>,
    /// Output attribute for `X`.
    pub x: Option<&'a str>,
    /// Output attribute for `Y`.
    pub y: Option<&'a str>,
    /// Output attribute for `Z`.
    pub z: Option<&'a str>,
    /// Output attribute for `Is Tile`.
    pub is_tile: Option<&'a str>,
    /// Output attribute for `Extent`.
    pub extent: Option<&'a str>,
}

/// Precomputed voxel/tile evaluation plan for `GeometryNodeFieldToGrid`.
#[derive(Debug, Clone)]
pub struct FieldGridPlan {
    /// Synthetic point-cloud geometry context passed to field evaluation.
    pub context: GeoData,
    transform: DMat4,
    voxel_entries: Vec<(IVec3, usize)>,
    tile_origins: Vec<IVec3>,
}

impl FieldGridPlan {
    /// Number of field samples to evaluate (`voxels + tiles + 1 background`, or `0` if null).
    #[must_use]
    pub fn sample_count(&self) -> usize {
        self.context.points.positions.len()
    }

    /// True when the topology input was null or empty.
    #[must_use]
    pub fn is_null(&self) -> bool {
        self.sample_count() == 0
    }
}

/// `GeometryNodeCubeGridTopology`.
#[must_use]
pub fn cube_grid_topology(
    bounds_min: Vec3,
    bounds_max: Vec3,
    resolution: [i32; 3],
    min_coord: [i32; 3],
) -> GeoData {
    let res = IVec3::from_array(resolution);
    let min_ijk = IVec3::from_array(min_coord);
    if res.min_element() <= 0 || bounds_min.cmpge(bounds_max).any() {
        return GeoData::default();
    }
    let scale_fac = (bounds_max.as_dvec3() - bounds_min.as_dvec3()) / res.as_dvec3();
    if !super::voxel_size_valid(scale_fac.as_vec3()) {
        return GeoData::default();
    }
    let translation = bounds_min.as_dvec3() - scale_fac * min_ijk.as_dvec3();
    let transform = DMat4::from_translation(translation) * DMat4::from_scale(scale_fac);

    let max_ijk = min_ijk + res - IVec3::ONE;
    let blo = min_ijk.div_euclid(IVec3::splat(LEAF_DIM));
    let bhi = max_ijk.div_euclid(IVec3::splat(LEAF_DIM));
    let mut tree = Tree::new(false);
    for bx in blo.x..=bhi.x {
        for by in blo.y..=bhi.y {
            for bz in blo.z..=bhi.z {
                let origin = IVec3::new(bx, by, bz) * LEAF_DIM;
                let block_max = origin + IVec3::splat(LEAF_DIM - 1);
                if origin.cmpge(min_ijk).all() && block_max.cmple(max_ijk).all() {
                    tree.insert_leaf(Leaf::filled(origin, true, true));
                } else {
                    let mut leaf = Leaf::filled(origin, false, false);
                    for offset in 0..leaf.values.len() {
                        let c = leaf.coord(offset);
                        if c.cmpge(min_ijk).all() && c.cmple(max_ijk).all() {
                            leaf.values[offset] = true;
                            leaf.active.set(offset, true);
                        }
                    }
                    tree.insert_leaf(leaf);
                }
            }
        }
    }
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform,
        data: GridStorage::Bool(tree),
    }))
}

fn collect_topology_items<T: Copy>(
    tree: &Tree<T>,
    transform: DMat4,
) -> (FieldGridPlan, Vec<Vec3>, [Vec<i32>; 6], Vec<bool>) {
    let mut positions = Vec::new();
    let mut vx = Vec::new();
    let mut vy = Vec::new();
    let mut vz = Vec::new();
    let mut ex = Vec::new();
    let mut ey = Vec::new();
    let mut ez = Vec::new();
    let mut is_tile = Vec::new();
    let mut voxel_entries = Vec::new();
    let mut tile_origins = Vec::new();

    for leaf in tree.leaves() {
        for offset in leaf.active.iter() {
            let c = leaf.coord(offset);
            positions.push(transform.transform_point3(c.as_dvec3()).as_vec3());
            vx.push(c.x);
            vy.push(c.y);
            vz.push(c.z);
            ex.push(1);
            ey.push(1);
            ez.push(1);
            is_tile.push(false);
            voxel_entries.push((leaf.origin, offset));
        }
    }
    for tile in tree.tiles().filter(|t| t.active) {
        let center = tile.origin.as_dvec3() + DVec3::splat(3.5);
        positions.push(transform.transform_point3(center).as_vec3());
        vx.push(tile.origin.x);
        vy.push(tile.origin.y);
        vz.push(tile.origin.z);
        ex.push(LEAF_DIM);
        ey.push(LEAF_DIM);
        ez.push(LEAF_DIM);
        is_tile.push(true);
        tile_origins.push(tile.origin);
    }
    // Background sample evaluated once at the end (`CoordBBox::inf().getCenter() == (-0.5, -0.5, -0.5)`).
    positions.push(transform.transform_point3(DVec3::splat(-0.5)).as_vec3());
    vx.push(0);
    vy.push(0);
    vz.push(0);
    ex.push(0);
    ey.push(0);
    ez.push(0);
    is_tile.push(true);

    let plan = FieldGridPlan {
        context: GeoData::default(),
        transform,
        voxel_entries,
        tile_origins,
    };
    (plan, positions, [vx, vy, vz, ex, ey, ez], is_tile)
}

/// Builds the field evaluation context for `GeometryNodeFieldToGrid`.
#[must_use]
pub fn field_to_grid_context(topology: &GeoData) -> FieldGridPlan {
    let Some(grid) = socket_grid(topology) else {
        return FieldGridPlan {
            context: GeoData::default(),
            transform: DMat4::IDENTITY,
            voxel_entries: Vec::new(),
            tile_origins: Vec::new(),
        };
    };
    let (mut plan, positions, [vx, vy, vz, ex, ey, ez], is_tile) =
        with_tree!(&grid.data, tree => collect_topology_items(tree, grid.transform));

    let mut attributes = BTreeMap::new();
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_X_ATTR.to_string()),
        AttrColumn::Int(vx),
    );
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_Y_ATTR.to_string()),
        AttrColumn::Int(vy),
    );
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_Z_ATTR.to_string()),
        AttrColumn::Int(vz),
    );
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_IS_TILE_ATTR.to_string()),
        AttrColumn::Bool(is_tile),
    );
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_EXTENT_X_ATTR.to_string()),
        AttrColumn::Int(ex),
    );
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_EXTENT_Y_ATTR.to_string()),
        AttrColumn::Int(ey),
    );
    attributes.insert(
        (AttrDomainIr::Point, VOXEL_EXTENT_Z_ATTR.to_string()),
        AttrColumn::Int(ez),
    );
    let len = positions.len();
    plan.context = GeoData {
        points: PointTable {
            is_point_cloud: true,
            normals: vec![Vec3::Z; len],
            radii: vec![0.0; len],
            positions,
            attributes,
            ..PointTable::default()
        },
        ..GeoData::default()
    };
    plan
}

fn build_tree_from_plan<T: Copy + Default>(plan: &FieldGridPlan, values: &[T]) -> Tree<T> {
    let background = values.last().copied().unwrap_or_default();
    let mut tree = Tree::new(background);
    let voxel_count = plan.voxel_entries.len();
    let mut leaves: BTreeMap<[i32; 3], Leaf<T>> = BTreeMap::new();
    for (idx, &(origin, offset)) in plan.voxel_entries.iter().enumerate() {
        let leaf = leaves
            .entry(origin.to_array())
            .or_insert_with(|| Leaf::filled(origin, background, false));
        leaf.values[offset] = values[idx];
        leaf.active.set(offset, true);
    }
    for leaf in leaves.into_values() {
        tree.insert_leaf(leaf);
    }
    for (ti, &origin) in plan.tile_origins.iter().enumerate() {
        tree.insert_tile(Tile {
            origin,
            value: values[voxel_count + ti],
            active: true,
        });
    }
    tree
}

/// Builds a float grid from evaluated `GeometryNodeFieldToGrid` samples.
#[must_use]
pub fn field_to_grid_float(plan: &FieldGridPlan, values: &[f32]) -> GeoData {
    if plan.is_null() {
        return GeoData::default();
    }
    let tree = build_tree_from_plan(plan, values);
    grid_value(Arc::new(VolumeGrid::float(
        tree,
        plan.transform,
        GridClass::Unknown,
    )))
}

/// Builds an int grid from evaluated `GeometryNodeFieldToGrid` samples.
#[must_use]
pub fn field_to_grid_int(plan: &FieldGridPlan, values: &[i32]) -> GeoData {
    if plan.is_null() {
        return GeoData::default();
    }
    let tree = build_tree_from_plan(plan, values);
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: plan.transform,
        data: GridStorage::Int(tree),
    }))
}

/// Builds a boolean grid from evaluated `GeometryNodeFieldToGrid` samples.
#[must_use]
pub fn field_to_grid_bool(plan: &FieldGridPlan, values: &[bool]) -> GeoData {
    if plan.is_null() {
        return GeoData::default();
    }
    let tree = build_tree_from_plan(plan, values);
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: plan.transform,
        data: GridStorage::Bool(tree),
    }))
}

/// Builds a vector grid from evaluated `GeometryNodeFieldToGrid` samples.
#[must_use]
pub fn field_to_grid_vec3(plan: &FieldGridPlan, values: &[Vec3]) -> GeoData {
    if plan.is_null() {
        return GeoData::default();
    }
    let tree = build_tree_from_plan(plan, values);
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: plan.transform,
        data: GridStorage::Vec3(tree),
    }))
}

fn scalar_as_f32(s: super::GridScalar) -> f32 {
    match s {
        super::GridScalar::Float(v) => v,
        super::GridScalar::Int(v) => v as f32,
        super::GridScalar::Bool(v) => f32::from(u8::from(v)),
        super::GridScalar::Vec3(v) => (v.x + v.y + v.z) / 3.0,
    }
}

fn scalar_as_vec3(s: super::GridScalar) -> Vec3 {
    match s {
        super::GridScalar::Vec3(v) => v,
        super::GridScalar::Float(v) => Vec3::splat(v),
        super::GridScalar::Int(v) => Vec3::splat(v as f32),
        super::GridScalar::Bool(v) => Vec3::splat(f32::from(u8::from(v))),
    }
}

fn sample_topology_column<T: Copy>(
    plan: &FieldGridPlan,
    tree: &Tree<T>,
    conv: impl Fn(T) -> super::GridScalar,
    ty: GridValueType,
) -> AttrColumn {
    let n = plan.sample_count();
    let mut vals = Vec::with_capacity(n);
    for &(origin, offset) in &plan.voxel_entries {
        let v = tree
            .leaf(origin)
            .map_or_else(|| tree.background(), |l| l.values[offset]);
        vals.push(conv(v));
    }
    for &origin in &plan.tile_origins {
        vals.push(conv(tree.probe(origin).0));
    }
    vals.push(conv(tree.background()));
    scalars_to_column(&vals, ty)
}

fn scalars_to_column(vals: &[super::GridScalar], ty: GridValueType) -> AttrColumn {
    match ty {
        GridValueType::Float => {
            AttrColumn::Float(vals.iter().copied().map(scalar_as_f32).collect())
        }
        GridValueType::Int => AttrColumn::Int(
            vals.iter()
                .copied()
                .map(|s| scalar_as_f32(s) as i32)
                .collect(),
        ),
        GridValueType::Bool => AttrColumn::Bool(
            vals.iter()
                .copied()
                .map(|s| scalar_as_f32(s) != 0.0)
                .collect(),
        ),
        GridValueType::Vec3 => AttrColumn::Vec3(vals.iter().copied().map(scalar_as_vec3).collect()),
    }
}

/// Builds a [`FieldGridPlan`] populated with sampled input grid attributes for math-on-grid ops.
#[must_use]
pub fn grid_expr_context(
    topology: &GeoData,
    inputs: &[(&str, &GeoData, GridValueType)],
) -> FieldGridPlan {
    let mut plan = field_to_grid_context(topology);
    if plan.is_null() {
        return plan;
    }
    let Some(topo_grid) = socket_grid(topology) else {
        return plan;
    };
    for &(name, grid_geo, ty) in inputs {
        let Some(grid) = socket_grid(grid_geo) else {
            continue;
        };
        let col = if Arc::ptr_eq(grid, topo_grid) {
            match &grid.data {
                GridStorage::Float(t) => {
                    sample_topology_column(&plan, t, super::GridScalar::Float, ty)
                }
                GridStorage::Int(t) => sample_topology_column(&plan, t, super::GridScalar::Int, ty),
                GridStorage::Bool(t) => {
                    sample_topology_column(&plan, t, super::GridScalar::Bool, ty)
                }
                GridStorage::Vec3(t) => {
                    sample_topology_column(&plan, t, super::GridScalar::Vec3, ty)
                }
            }
        } else {
            let vals: Vec<super::GridScalar> = plan
                .context
                .points
                .positions
                .iter()
                .map(|&p| super::sample_grid(grid, p, super::GridInterpolation::Trilinear))
                .collect();
            scalars_to_column(&vals, ty)
        };
        plan.context
            .points
            .attributes
            .insert((AttrDomainIr::Point, name.to_string()), col);
    }
    plan
}

/// Copies the [`GridClass`] of `topology` onto `grid_geo`.
#[must_use]
pub fn preserve_grid_class(topology: &GeoData, grid_geo: GeoData) -> GeoData {
    let (Some(src), Some(dst)) = (socket_grid(topology), socket_grid(&grid_geo)) else {
        return grid_geo;
    };
    if src.class == dst.class {
        return grid_geo;
    }
    let mut updated = (**dst).clone();
    updated.class = src.class;
    grid_value(Arc::new(updated))
}

trait PushAttr: Voxel {
    fn make_column(values: Vec<Self>) -> AttrColumn;
}

impl PushAttr for f32 {
    fn make_column(values: Vec<Self>) -> AttrColumn {
        AttrColumn::Float(values)
    }
}

impl PushAttr for i32 {
    fn make_column(values: Vec<Self>) -> AttrColumn {
        AttrColumn::Int(values)
    }
}

impl PushAttr for bool {
    fn make_column(values: Vec<Self>) -> AttrColumn {
        AttrColumn::Bool(values)
    }
}

impl PushAttr for Vec3 {
    fn make_column(values: Vec<Self>) -> AttrColumn {
        AttrColumn::Vec3(values)
    }
}

fn extract_points_from_tree<T: PushAttr>(
    tree: &Tree<T>,
    transform: DMat4,
    attrs: &GridToPointsAttrs<'_>,
) -> PointTable {
    let mut positions = Vec::new();
    let mut vals = attrs.value.map(|_| Vec::new());
    let mut xs = attrs.x.map(|_| Vec::new());
    let mut ys = attrs.y.map(|_| Vec::new());
    let mut zs = attrs.z.map(|_| Vec::new());
    let mut is_tiles = attrs.is_tile.map(|_| Vec::new());
    let mut extents = attrs.extent.map(|_| Vec::new());

    let mut push_item = |ijk: IVec3, val: T, is_tile: bool, extent: i32| {
        positions.push(transform.transform_point3(ijk.as_dvec3()).as_vec3());
        if let Some(v) = &mut vals {
            v.push(val);
        }
        if let Some(v) = &mut xs {
            v.push(ijk.x);
        }
        if let Some(v) = &mut ys {
            v.push(ijk.y);
        }
        if let Some(v) = &mut zs {
            v.push(ijk.z);
        }
        if let Some(v) = &mut is_tiles {
            v.push(is_tile);
        }
        if let Some(v) = &mut extents {
            v.push(extent);
        }
    };

    for tile in tree.tiles().filter(|t| t.active) {
        push_item(tile.origin, tile.value, true, LEAF_DIM);
    }
    for leaf in tree.leaves() {
        for offset in leaf.active.iter() {
            push_item(leaf.coord(offset), leaf.values[offset], false, 1);
        }
    }

    let len = positions.len();
    let mut attributes = BTreeMap::new();
    if let (Some(name), Some(v)) = (attrs.value, vals) {
        attributes.insert((AttrDomainIr::Point, name.to_string()), T::make_column(v));
    }
    for (opt_name, opt_vec) in [
        (attrs.x, xs),
        (attrs.y, ys),
        (attrs.z, zs),
        (attrs.extent, extents),
    ] {
        if let (Some(name), Some(v)) = (opt_name, opt_vec) {
            attributes.insert((AttrDomainIr::Point, name.to_string()), AttrColumn::Int(v));
        }
    }
    if let (Some(name), Some(v)) = (attrs.is_tile, is_tiles) {
        attributes.insert((AttrDomainIr::Point, name.to_string()), AttrColumn::Bool(v));
    }

    PointTable {
        is_point_cloud: true,
        normals: vec![Vec3::Z; len],
        positions,
        attributes,
        ..PointTable::default()
    }
}

/// `GeometryNodeGridToPoints`.
#[must_use]
pub fn grid_to_points(
    grid_geo: &GeoData,
    value_type: GridValueType,
    attrs: &GridToPointsAttrs<'_>,
) -> GeoData {
    let Some(grid) = socket_grid(grid_geo) else {
        return GeoData {
            points: PointTable {
                is_point_cloud: true,
                ..PointTable::default()
            },
            ..GeoData::default()
        };
    };
    let converted;
    let storage = if grid.value_type() == value_type {
        &grid.data
    } else {
        converted = convert_storage(&grid.data, value_type);
        &converted
    };
    let points = with_tree!(storage, tree => extract_points_from_tree(tree, grid.transform, attrs));
    GeoData {
        points,
        ..GeoData::default()
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: i32) -> Self {
        Self((i64::from(seed) as u64).wrapping_add(0x9E37_79B9_7F4A_7C15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1_u64 << 53) as f64))
    }

    fn sample_poisson(&mut self, lambda: f64) -> usize {
        if lambda <= 0.0 || !lambda.is_finite() {
            return 0;
        }
        if lambda < 30.0 {
            let l = (-lambda).exp();
            let mut k = 0_usize;
            let mut p = 1.0_f64;
            loop {
                k += 1;
                p *= self.next_f64();
                if p <= l {
                    return k - 1;
                }
            }
        }
        // Normal approximation for large expected counts.
        let u1 = self.next_f64().max(1.0e-12);
        let u2 = self.next_f64();
        let z = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
        ((lambda + lambda.sqrt() * z).round().max(0.0) as usize).min(1_000_000)
    }
}

fn scatter_random(
    tree: &Tree<f32>,
    transform: DMat4,
    density: f32,
    seed: i32,
    out: &mut Vec<Vec3>,
) {
    if density <= 0.0 {
        return;
    }
    let voxel_vol = transform.determinant().abs();
    if voxel_vol <= 0.0 {
        return;
    }
    let mut rng = SplitMix64::new(seed);
    let mut emit_cell = |lo: DVec3, hi: DVec3, val: f32, count_voxels: f64| {
        if val <= 0.0 {
            return;
        }
        let lambda = f64::from(density) * f64::from(val) * voxel_vol * count_voxels;
        let n = rng.sample_poisson(lambda);
        for _ in 0..n {
            let idx_pos = DVec3::new(
                lo.x + rng.next_f64() * (hi.x - lo.x),
                lo.y + rng.next_f64() * (hi.y - lo.y),
                lo.z + rng.next_f64() * (hi.z - lo.z),
            );
            out.push(transform.transform_point3(idx_pos).as_vec3());
        }
    };

    for tile in tree.tiles().filter(|t| t.active) {
        let lo = tile.origin.as_dvec3() - DVec3::splat(0.5);
        let hi = lo + DVec3::splat(f64::from(LEAF_DIM));
        emit_cell(
            lo,
            hi,
            tile.value,
            f64::from(LEAF_DIM * LEAF_DIM * LEAF_DIM),
        );
    }
    for leaf in tree.leaves() {
        for offset in leaf.active.iter() {
            let c = leaf.coord(offset).as_dvec3();
            emit_cell(
                c - DVec3::splat(0.5),
                c + DVec3::splat(0.5),
                leaf.values[offset],
                1.0,
            );
        }
    }
}

fn scatter_grid(
    tree: &Tree<f32>,
    transform: DMat4,
    spacing: Vec3,
    threshold: f32,
    out: &mut Vec<Vec3>,
) {
    let vs = DVec3::new(
        transform.x_axis.truncate().length(),
        transform.y_axis.truncate().length(),
        transform.z_axis.truncate().length(),
    );
    if vs.min_element() <= 0.0 {
        return;
    }
    let voxel_spacing = DVec3::new(
        f64::from(spacing.x) / vs.x,
        f64::from(spacing.y) / vs.y,
        f64::from(spacing.z) / vs.z,
    )
    .abs();
    if voxel_spacing.min_element() < 0.0001 {
        return;
    }

    let mut emit_box = |bmin: IVec3, bmax: IVec3, val: f32| {
        if val < threshold {
            return;
        }
        let box_min = bmin.as_dvec3() - DVec3::splat(0.5);
        let box_max = bmax.as_dvec3() + DVec3::splat(0.5);
        let start = (box_min / voxel_spacing).ceil() * voxel_spacing;
        let mut x = start.x;
        while x < box_max.x {
            let mut y = start.y;
            while y < box_max.y {
                let mut z = start.z;
                while z < box_max.z {
                    out.push(transform.transform_point3(DVec3::new(x, y, z)).as_vec3());
                    z += voxel_spacing.z;
                }
                y += voxel_spacing.y;
            }
            x += voxel_spacing.x;
        }
    };

    for tile in tree.tiles().filter(|t| t.active) {
        emit_box(
            tile.origin,
            tile.origin + IVec3::splat(LEAF_DIM - 1),
            tile.value,
        );
    }
    for leaf in tree.leaves() {
        for offset in leaf.active.iter() {
            let c = leaf.coord(offset);
            emit_box(c, c, leaf.values[offset]);
        }
    }
}

fn distribute_on_grid(
    grid: &VolumeGrid,
    mode: DistributeVolumeMode,
    density: f32,
    seed: i32,
    spacing: Vec3,
    threshold: f32,
    out: &mut Vec<Vec3>,
) {
    let GridStorage::Float(tree) = &grid.data else {
        return;
    };
    match mode {
        DistributeVolumeMode::Random => scatter_random(tree, grid.transform, density, seed, out),
        DistributeVolumeMode::Grid => scatter_grid(tree, grid.transform, spacing, threshold, out),
    }
}

/// `GeometryNodeDistributePointsInVolume`.
#[must_use]
pub fn distribute_points_in_volume(
    geo: &GeoData,
    mode: DistributeVolumeMode,
    density: f32,
    seed: i32,
    spacing: Vec3,
    threshold: f32,
) -> GeoData {
    geo.clone().map_inline_geometry(|g| {
        let mut positions = Vec::new();
        for grid in g.named_grids.values() {
            distribute_on_grid(
                grid,
                mode,
                density,
                seed,
                spacing,
                threshold,
                &mut positions,
            );
        }
        let len = positions.len();
        GeoData {
            points: PointTable {
                is_point_cloud: true,
                normals: vec![Vec3::Z; len],
                radii: vec![0.05; len],
                positions,
                ..PointTable::default()
            },
            ..GeoData::default()
        }
    })
}

/// `GeometryNodeDistributePointsInGrid`.
#[must_use]
pub fn distribute_points_in_grid(
    grid_geo: &GeoData,
    mode: DistributeVolumeMode,
    density: f32,
    seed: i32,
    spacing: Vec3,
    threshold: f32,
) -> GeoData {
    let mut positions = Vec::new();
    if let Some(grid) = socket_grid(grid_geo) {
        distribute_on_grid(
            grid,
            mode,
            density,
            seed,
            spacing,
            threshold,
            &mut positions,
        );
    }
    let len = positions.len();
    GeoData {
        points: PointTable {
            is_point_cloud: true,
            normals: vec![Vec3::Z; len],
            positions,
            ..PointTable::default()
        },
        ..GeoData::default()
    }
}
