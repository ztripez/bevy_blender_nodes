//! Mesh domain attribute interpolation, cached topology incidence tables,
//! Blender 5.2 mesh topology queries, shortest edge paths, and UV operations.

use super::{
    AttrColumn, AttrDomainIr, AttrValue, PointTable,
    cache_identity::{TableIdentity, table_content},
};
use crate::domain::AttributeMap;
use bevy_math::{Mat4, Quat, Vec3};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

thread_local! {
    /// Belongs to the thread, like the caches it guards: an evaluation stays on one thread, and
    /// others running at the same time must not clear its caches.
    static EVAL_EPOCH: Cell<u64> = const { Cell::new(1) };
}

/// Advances this thread's cache epoch, so that evaluations do not read each other's cached mesh
/// topology.
pub fn bump_eval_epoch() {
    EVAL_EPOCH.with(|epoch| epoch.set(epoch.get().wrapping_add(1)));
}

/// This thread's evaluation epoch.
pub fn eval_epoch() -> u64 {
    EVAL_EPOCH.with(Cell::get)
}

/// Marks that a geometry step finished on this thread, so caches stop trusting table addresses.
///
/// Called after every geometry-producing instruction: the next step may hold different geometry at
/// the same address (a repeat zone moves positions in place).
pub fn bump_geometry_step() {
    super::cache_identity::bump_step();
}

pub(crate) fn pairs_u32(verts: &[u32]) -> impl Iterator<Item = [u32; 2]> + '_ {
    verts
        .iter()
        .zip(verts.iter().cycle().skip(1))
        .map(|(&a, &b)| [a, b])
}

pub(crate) fn face_has_edge(verts: &[u32], edge: [u32; 2]) -> bool {
    pairs_u32(verts).any(|e| e == edge || e == [edge[1], edge[0]])
}

pub(crate) fn face_of_corner(pt: &PointTable, corner: usize) -> Option<usize> {
    if corner >= pt.face_corners.len() || pt.face_offsets.len() < 2 {
        return None;
    }
    let idx = pt
        .face_offsets
        .partition_point(|&offset| (offset as usize) <= corner);
    idx.checked_sub(1)
}

/// Evaluates `name` stored on another mesh domain adapted onto `target_domain` at `idx`,
/// matching Blender's domain interpolation semantics (`Point`, `Edge`, `Face`, `Corner`).
#[allow(clippy::too_many_lines)]
pub fn adapt_attr_on_domain(
    pt: &PointTable,
    target_domain: AttrDomainIr,
    name: &str,
    idx: usize,
) -> AttrValue {
    let lookup = |d: AttrDomainIr| pt.attributes.column(d, name);
    let face_verts = |f: usize| -> &[u32] {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        &pt.face_corners[s..e]
    };

    if let Some(col) = lookup(target_domain) {
        return col.get(idx);
    }

    match target_domain {
        AttrDomainIr::Point => {
            if let Some(edges) = lookup(AttrDomainIr::Edge) {
                let incident = pt
                    .edges
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| e.contains(&(idx as u32)).then_some(i));
                return edges.adapted_value(target_domain, incident);
            }
            if let Some(faces) = lookup(AttrDomainIr::Face) {
                let incident =
                    (0..pt.face_count()).filter(|&f| face_verts(f).contains(&(idx as u32)));
                return faces.adapted_value(target_domain, incident);
            }
            if let Some(corners) = lookup(AttrDomainIr::Corner) {
                let incident = pt
                    .face_corners
                    .iter()
                    .enumerate()
                    .filter_map(|(c, &v)| (v as usize == idx).then_some(c));
                return corners.adapted_value(target_domain, incident);
            }
            AttrValue::Float(0.0)
        }
        AttrDomainIr::Edge if idx < pt.edges.len() => {
            let [a, b] = pt.edges[idx];
            if let Some(points) = lookup(AttrDomainIr::Point) {
                return points.adapted_value(target_domain, [a as usize, b as usize].into_iter());
            }
            if let Some(faces) = lookup(AttrDomainIr::Face) {
                let incident =
                    (0..pt.face_count()).filter(|&f| face_has_edge(face_verts(f), [a, b]));
                return faces.adapted_value(target_domain, incident);
            }
            if let Some(corners) = lookup(AttrDomainIr::Corner) {
                let incident = corner_indices_for_edge(pt, [a, b]);
                return corners.adapted_value(target_domain, incident.into_iter());
            }
            AttrValue::Float(0.0)
        }
        AttrDomainIr::Face if idx < pt.face_count() => {
            let s = pt.face_offsets[idx] as usize;
            let e = pt.face_offsets[idx + 1] as usize;
            if let Some(corners) = lookup(AttrDomainIr::Corner) {
                return corners.adapted_value(target_domain, s..e);
            }
            if let Some(points) = lookup(AttrDomainIr::Point) {
                return points.adapted_value(
                    target_domain,
                    pt.face_corners[s..e].iter().map(|&v| v as usize),
                );
            }
            if let Some(edges) = lookup(AttrDomainIr::Edge) {
                let verts = &pt.face_corners[s..e];
                let incident = pt
                    .edges
                    .iter()
                    .enumerate()
                    .filter_map(|(ei, &edge)| face_has_edge(verts, edge).then_some(ei));
                return edges.adapted_value(target_domain, incident);
            }
            AttrValue::Float(0.0)
        }
        AttrDomainIr::Corner if idx < pt.face_corners.len() => {
            if let Some(points) = lookup(AttrDomainIr::Point) {
                return points.get(pt.face_corners[idx] as usize);
            }
            if let Some(faces) = lookup(AttrDomainIr::Face)
                && let Some(f) = face_of_corner(pt, idx)
            {
                return faces.get(f);
            }
            if let Some(edges) = lookup(AttrDomainIr::Edge)
                && let Some(f) = face_of_corner(pt, idx)
            {
                let s = pt.face_offsets[f] as usize;
                let e = pt.face_offsets[f + 1] as usize;
                let len = e - s;
                let local = idx - s;
                let v_cur = pt.face_corners[idx];
                let v_next = pt.face_corners[s + (local + 1) % len];
                let v_prev = pt.face_corners[s + (local + len - 1) % len];
                let e_next = [v_cur.min(v_next), v_cur.max(v_next)];
                let e_prev = [v_cur.min(v_prev), v_cur.max(v_prev)];
                let incident = pt.edges.iter().enumerate().filter_map(|(ei, &[ea, eb])| {
                    let k = [ea.min(eb), ea.max(eb)];
                    (k == e_next || k == e_prev).then_some(ei)
                });
                return edges.adapted_value(target_domain, incident);
            }
            AttrValue::Float(0.0)
        }
        _ => AttrValue::Float(0.0),
    }
}

fn corner_indices_for_edge(pt: &PointTable, [a, b]: [u32; 2]) -> Vec<usize> {
    let key = [a.min(b), a.max(b)];
    let mut out = Vec::new();
    for f in 0..pt.face_count() {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let len = e - s;
        for k in 0..len {
            let va = pt.face_corners[s + k];
            let vb = pt.face_corners[s + (k + 1) % len];
            if [va.min(vb), va.max(vb)] == key {
                out.push(s + k);
                out.push(s + (k + 1) % len);
            }
        }
    }
    out
}

/// Evaluates `col` interpolated to `target_domain` across all `0..len` target elements.
#[allow(dead_code)]
pub(crate) fn adapt_column_all(
    pt: &PointTable,
    name: &str,
    target: AttrDomainIr,
    col: &AttrColumn,
) -> AttrColumn {
    let n = pt.domain_len(target);
    match col {
        AttrColumn::Float(_) => AttrColumn::Float(
            (0..n)
                .map(|i| adapt_attr_on_domain(pt, target, name, i).as_f32())
                .collect(),
        ),
        AttrColumn::Int(_) => AttrColumn::Int(
            (0..n)
                .map(|i| adapt_attr_on_domain(pt, target, name, i).as_i32())
                .collect(),
        ),
        AttrColumn::Bool(_) => AttrColumn::Bool(
            (0..n)
                .map(|i| adapt_attr_on_domain(pt, target, name, i).as_bool())
                .collect(),
        ),
        AttrColumn::Vec3(_) => AttrColumn::Vec3(
            (0..n)
                .map(|i| adapt_attr_on_domain(pt, target, name, i).as_vec3())
                .collect(),
        ),
        AttrColumn::Color(_) => AttrColumn::Color(
            (0..n)
                .map(|i| match adapt_attr_on_domain(pt, target, name, i) {
                    AttrValue::Color(c) => c,
                    other => {
                        let v = other.as_vec3();
                        [v.x, v.y, v.z, 1.0]
                    }
                })
                .collect(),
        ),
        AttrColumn::Quat(_) => AttrColumn::Quat(
            (0..n)
                .map(|i| adapt_attr_on_domain(pt, target, name, i).as_quat())
                .collect(),
        ),
        AttrColumn::Mat4(_) => AttrColumn::Mat4(
            (0..n)
                .map(|i| adapt_attr_on_domain(pt, target, name, i).as_mat4())
                .collect(),
        ),
    }
}

/// Evaluates the Blender-exact surface/edge/vertex normal on `domain` at `idx`.
pub fn domain_normal(pt: &PointTable, domain: AttrDomainIr, idx: usize) -> Vec3 {
    let has_custom = [
        AttrDomainIr::Corner,
        AttrDomainIr::Point,
        AttrDomainIr::Face,
    ]
    .iter()
    .any(|&d| pt.attributes.has_column(d, "custom_normal"));
    if has_custom {
        return adapt_attr_on_domain(pt, domain, "custom_normal", idx)
            .as_vec3()
            .normalize_or_zero();
    }
    match domain {
        AttrDomainIr::Face if idx < pt.face_count() => {
            let s = pt.face_offsets[idx] as usize;
            let e = pt.face_offsets[idx + 1] as usize;
            crate::primitives::polygon_normal(&pt.positions, &pt.face_corners[s..e])
        }
        AttrDomainIr::Point if idx < pt.positions.len() => {
            if pt.face_count() == 0 {
                let p = pt.positions[idx];
                return if p.length_squared() > 1e-16 {
                    p.normalize()
                } else {
                    Vec3::Z
                };
            }
            let n = pt.normals.get(idx).copied().unwrap_or(Vec3::ZERO);
            if n.length_squared() > 1e-16 {
                n
            } else {
                let p = pt.positions[idx];
                if p.length_squared() > 1e-16 {
                    p.normalize()
                } else {
                    Vec3::Z
                }
            }
        }
        AttrDomainIr::Edge if idx < pt.edges.len() => {
            let edge = pt.edges[idx];
            let mut sum = Vec3::ZERO;
            let mut count = 0usize;
            for f in 0..pt.face_count() {
                let s = pt.face_offsets[f] as usize;
                let e = pt.face_offsets[f + 1] as usize;
                let verts = &pt.face_corners[s..e];
                if face_has_edge(verts, edge) {
                    sum += crate::primitives::polygon_normal(&pt.positions, verts);
                    count += 1;
                }
            }
            if count > 0 && sum.length_squared() > 1e-16 {
                sum.normalize()
            } else {
                let n0 = domain_normal(pt, AttrDomainIr::Point, edge[0] as usize);
                let n1 = domain_normal(pt, AttrDomainIr::Point, edge[1] as usize);
                (n0 + n1).normalize_or_zero()
            }
        }
        AttrDomainIr::Corner => {
            face_of_corner(pt, idx).map_or(Vec3::Z, |f| domain_normal(pt, AttrDomainIr::Face, f))
        }
        _ => Vec3::Z,
    }
}

/// Computes per-corner edge index into `pt.edges` matching `[v_c, v_next]`.
pub(crate) fn corner_edges_from_table(pt: &PointTable) -> Vec<u32> {
    let mut edge_map = std::collections::HashMap::with_capacity(pt.edges.len());
    for (ei, &[a, b]) in pt.edges.iter().enumerate() {
        edge_map.insert([a.min(b), a.max(b)], ei as u32);
    }
    let mut out = vec![0_u32; pt.face_corners.len()];
    for f in 0..pt.face_count() {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        let len = e - s;
        for k in 0..len {
            let va = pt.face_corners[s + k];
            let vb = pt.face_corners[s + (k + 1) % len];
            if let Some(&ei) = edge_map.get(&[va.min(vb), va.max(vb)]) {
                out[s + k] = ei;
            }
        }
    }
    out
}

/// Gathers `src_indices` from an attribute column.
pub(crate) fn gather_column(col: &AttrColumn, src_indices: &[usize]) -> AttrColumn {
    match col {
        AttrColumn::Float(v) => AttrColumn::Float(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or(0.0))
                .collect(),
        ),
        AttrColumn::Int(v) => AttrColumn::Int(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or(0))
                .collect(),
        ),
        AttrColumn::Bool(v) => AttrColumn::Bool(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or(false))
                .collect(),
        ),
        AttrColumn::Vec3(v) => AttrColumn::Vec3(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or(Vec3::ZERO))
                .collect(),
        ),
        AttrColumn::Color(v) => AttrColumn::Color(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or([0.0; 4]))
                .collect(),
        ),
        AttrColumn::Quat(v) => AttrColumn::Quat(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or(Quat::IDENTITY))
                .collect(),
        ),
        AttrColumn::Mat4(v) => AttrColumn::Mat4(
            src_indices
                .iter()
                .map(|&i| v.get(i).copied().unwrap_or(Mat4::IDENTITY))
                .collect(),
        ),
    }
}

/// Mixes groups of source element indices using Blender's `DefaultPropagationMixer` rules
/// (mean for numeric/vector/color, rounded mean for integers, logical OR for booleans).
pub(crate) fn mix_column(col: &AttrColumn, groups: &[Vec<usize>]) -> AttrColumn {
    match col {
        AttrColumn::Float(v) => AttrColumn::Float(
            groups
                .iter()
                .map(|g| {
                    if g.is_empty() {
                        0.0
                    } else {
                        g.iter()
                            .map(|&i| v.get(i).copied().unwrap_or(0.0))
                            .sum::<f32>()
                            / g.len() as f32
                    }
                })
                .collect(),
        ),
        AttrColumn::Int(v) => AttrColumn::Int(
            groups
                .iter()
                .map(|g| {
                    if g.is_empty() {
                        0
                    } else {
                        let sum: f64 = g
                            .iter()
                            .map(|&i| f64::from(v.get(i).copied().unwrap_or(0)))
                            .sum();
                        (sum / g.len() as f64).round() as i32
                    }
                })
                .collect(),
        ),
        AttrColumn::Bool(v) => AttrColumn::Bool(
            groups
                .iter()
                .map(|g| g.iter().any(|&i| v.get(i).copied().unwrap_or(false)))
                .collect(),
        ),
        AttrColumn::Vec3(v) => AttrColumn::Vec3(
            groups
                .iter()
                .map(|g| {
                    if g.is_empty() {
                        Vec3::ZERO
                    } else {
                        g.iter()
                            .map(|&i| v.get(i).copied().unwrap_or(Vec3::ZERO))
                            .sum::<Vec3>()
                            / g.len() as f32
                    }
                })
                .collect(),
        ),
        AttrColumn::Color(v) => AttrColumn::Color(
            groups
                .iter()
                .map(|g| {
                    if g.is_empty() {
                        [0.0; 4]
                    } else {
                        let mut acc = [0.0_f32; 4];
                        for &i in g {
                            let c = v.get(i).copied().unwrap_or([0.0; 4]);
                            for k in 0..4 {
                                acc[k] += c[k];
                            }
                        }
                        let n = g.len() as f32;
                        [acc[0] / n, acc[1] / n, acc[2] / n, acc[3] / n]
                    }
                })
                .collect(),
        ),
        // Rotations and transforms share the domain-interpolation rule.
        AttrColumn::Quat(_) => AttrColumn::Quat(
            groups
                .iter()
                .map(|g| {
                    col.adapted_value(AttrDomainIr::Point, g.iter().copied())
                        .as_quat()
                })
                .collect(),
        ),
        AttrColumn::Mat4(_) => AttrColumn::Mat4(
            groups
                .iter()
                .map(|g| {
                    if g.is_empty() {
                        Mat4::IDENTITY
                    } else {
                        col.adapted_value(AttrDomainIr::Point, g.iter().copied())
                            .as_mat4()
                    }
                })
                .collect(),
        ),
    }
}

/// Returns a zero/default-filled `AttrColumn` matching `col`'s variant of length `len`.
pub(crate) fn default_column_like(col: &AttrColumn, len: usize) -> AttrColumn {
    match col {
        AttrColumn::Float(_) => AttrColumn::Float(vec![0.0; len]),
        AttrColumn::Int(_) => AttrColumn::Int(vec![0; len]),
        AttrColumn::Bool(_) => AttrColumn::Bool(vec![false; len]),
        AttrColumn::Vec3(_) => AttrColumn::Vec3(vec![Vec3::ZERO; len]),
        AttrColumn::Color(_) => AttrColumn::Color(vec![[0.0; 4]; len]),
        AttrColumn::Quat(_) => AttrColumn::Quat(vec![Quat::IDENTITY; len]),
        AttrColumn::Mat4(_) => AttrColumn::Mat4(vec![Mat4::IDENTITY; len]),
    }
}

/// Placeholder helper to compute Newell polygon normal for callers in this module.
#[allow(dead_code)]
pub(crate) fn newell_normal(positions: &[Vec3], corners: &[u32]) -> Vec3 {
    crate::primitives::polygon_normal(positions, corners)
}

/// Topology a [`MeshTopoMaps`] was built from: equal keys give equal maps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TopoCacheKey((u64, [usize; 4]));

impl TopoCacheKey {
    pub(crate) fn from_table(pt: &PointTable) -> Self {
        Self(table_content(pt).topology)
    }
}

/// Where a per-node result cached beside the topology maps is valid: the same table within one
/// geometry step, since node inputs (fields, positions) may change between steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SubCacheKey {
    topo: TopoCacheKey,
    table: TableIdentity,
}

impl SubCacheKey {
    fn of(pt: &PointTable) -> Self {
        Self {
            topo: TopoCacheKey::from_table(pt),
            table: TableIdentity::of(pt),
        }
    }
}

/// Cached mesh incidence tables and connected island maps for fast O(1) field queries.
pub(crate) struct MeshTopoMaps {
    pub corner_edges: Vec<u32>,
    pub corner_prev_edge: Vec<u32>,
    pub corner_face: Vec<u32>,
    pub corner_face_local: Vec<u32>,
    pub edge_corners: Vec<Vec<u32>>,
    pub edge_faces: Vec<Vec<u32>>,
    pub vert_corners: Vec<Vec<u32>>,
    pub vert_edges: Vec<Vec<u32>>,
    pub vert_faces: Vec<Vec<u32>>,
    pub vert_islands: Vec<i32>,
    pub island_count: i32,
}

struct CachedMeshState {
    key: TopoCacheKey,
    maps: MeshTopoMaps,
    subs_for: Option<TableIdentity>,
    face_groups: HashMap<u64, Vec<i32>>,
    face_boundaries: HashMap<u64, Vec<bool>>,
    shortest_paths: HashMap<u64, (Vec<i32>, Vec<f32>)>,
    edge_path_sel: HashMap<u64, Vec<bool>>,
    cluster_connected: HashMap<u64, Vec<i32>>,
}

impl CachedMeshState {
    /// Whether the per-node caches below hold results for `key`.
    fn serves(&self, key: SubCacheKey) -> bool {
        self.key == key.topo && self.subs_for == Some(key.table)
    }

    /// The per-node caches for `key`, emptied first when they belong to another table or step.
    fn subs_for(&mut self, key: SubCacheKey) -> Option<&mut Self> {
        if self.key != key.topo {
            return None;
        }
        if self.subs_for != Some(key.table) {
            self.subs_for = Some(key.table);
            self.face_groups.clear();
            self.face_boundaries.clear();
            self.shortest_paths.clear();
            self.edge_path_sel.clear();
            self.cluster_connected.clear();
        }
        Some(self)
    }
}

thread_local! {
    static TOPO_CACHE: RefCell<Option<CachedMeshState>> = const { RefCell::new(None) };
}

pub(crate) fn disjoint_find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

pub(crate) fn disjoint_union(parent: &mut [usize], a: usize, b: usize) {
    let ra = disjoint_find(parent, a);
    let rb = disjoint_find(parent, b);
    if ra != rb {
        parent[rb] = ra;
    }
}

pub(crate) fn calc_reduced_ids(parent: &mut [usize]) -> (Vec<i32>, i32) {
    let n = parent.len();
    let mut root_id = vec![-1_i32; n];
    let mut ids = vec![0_i32; n];
    let mut next_id = 0_i32;
    for (i, slot) in ids.iter_mut().enumerate() {
        let r = disjoint_find(parent, i);
        let mapped = if root_id[r] >= 0 {
            root_id[r]
        } else {
            let id = next_id;
            next_id += 1;
            root_id[r] = id;
            id
        };
        *slot = mapped;
    }
    (ids, next_id)
}

impl MeshTopoMaps {
    fn build(pt: &PointTable) -> Self {
        let nv = pt.positions.len();
        let ne = pt.edges.len();
        let nf = pt.face_count();
        let nc = pt.face_corners.len();

        let corner_edges = corner_edges_from_table(pt);
        let mut corner_prev_edge = vec![0_u32; nc];
        let mut corner_face = vec![0_u32; nc];
        let mut corner_face_local = vec![0_u32; nc];
        let mut edge_faces = vec![Vec::new(); ne];
        let mut vert_faces = vec![Vec::new(); nv];

        for f in 0..nf {
            let s = pt.face_offsets[f] as usize;
            let e = pt.face_offsets[f + 1] as usize;
            let len = e - s;
            for k in 0..len {
                let c = s + k;
                let c_prev = s + (k + len - 1) % len;
                corner_prev_edge[c] = corner_edges[c_prev];
                corner_face[c] = f as u32;
                corner_face_local[c] = k as u32;
                let ei = corner_edges[c] as usize;
                if ei < ne {
                    edge_faces[ei].push(f as u32);
                }
                let vi = pt.face_corners[c] as usize;
                if vi < nv {
                    vert_faces[vi].push(f as u32);
                }
            }
        }

        let mut edge_corners = vec![Vec::new(); ne];
        for (c, &ei) in corner_edges.iter().enumerate() {
            if (ei as usize) < ne {
                edge_corners[ei as usize].push(c as u32);
            }
        }

        let mut vert_corners = vec![Vec::new(); nv];
        for (c, &vi) in pt.face_corners.iter().enumerate() {
            if (vi as usize) < nv {
                vert_corners[vi as usize].push(c as u32);
            }
        }

        let mut vert_edges = vec![Vec::new(); nv];
        let mut parent: Vec<usize> = (0..nv).collect();
        for (ei, &[a, b]) in pt.edges.iter().enumerate() {
            if (a as usize) < nv {
                vert_edges[a as usize].push(ei as u32);
            }
            if (b as usize) < nv && b != a {
                vert_edges[b as usize].push(ei as u32);
            }
            if (a as usize) < nv && (b as usize) < nv {
                disjoint_union(&mut parent, a as usize, b as usize);
            }
        }
        let (vert_islands, island_count) = calc_reduced_ids(&mut parent);

        Self {
            corner_edges,
            corner_prev_edge,
            corner_face,
            corner_face_local,
            edge_corners,
            edge_faces,
            vert_corners,
            vert_edges,
            vert_faces,
            vert_islands,
            island_count,
        }
    }
}

pub(crate) fn with_topo_maps<R>(pt: &PointTable, f: impl FnOnce(&MeshTopoMaps) -> R) -> R {
    let key = TopoCacheKey::from_table(pt);
    TOPO_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let needs_rebuild = slot.as_ref().is_none_or(|c| c.key != key);
        if needs_rebuild {
            let built = MeshTopoMaps::build(pt);
            let res = f(&built);
            *slot = Some(CachedMeshState {
                key,
                maps: built,
                subs_for: None,
                face_groups: HashMap::new(),
                face_boundaries: HashMap::new(),
                shortest_paths: HashMap::new(),
                edge_path_sel: HashMap::new(),
                cluster_connected: HashMap::new(),
            });
            res
        } else if let Some(state) = slot.as_ref() {
            f(&state.maps)
        } else {
            f(&MeshTopoMaps::build(pt))
        }
    })
}

fn select_sorted_index(
    items: &[u32],
    sort_index: i32,
    weight_fn: Option<&dyn Fn(usize) -> f32>,
) -> (i32, i32) {
    let total = items.len();
    if total == 0 {
        return (0, 0);
    }
    let wrapped = sort_index.rem_euclid(total as i32) as usize;
    let chosen = if let Some(wf) = weight_fn {
        let weights: Vec<f32> = items.iter().map(|&idx| wf(idx as usize)).collect();
        let mut order: Vec<usize> = (0..total).collect();
        order.sort_by(|&a, &b| weights[a].total_cmp(&weights[b]));
        items[order[wrapped]]
    } else {
        items[wrapped]
    };
    (chosen as i32, total as i32)
}

/// Evaluates `GeometryNodeCornersOfEdge` returning `(Corner Index, Total)`.
#[must_use]
pub fn corners_of_edge(
    pt: &PointTable,
    edge_idx: i32,
    sort_index: i32,
    weight_fn: Option<&dyn Fn(usize) -> f32>,
) -> (i32, i32) {
    if pt.is_point_cloud || edge_idx < 0 || (edge_idx as usize) >= pt.edges.len() {
        return (0, 0);
    }
    let ei = edge_idx as usize;
    let corners: Vec<u32> = with_topo_maps(pt, |m| m.edge_corners[ei].clone());
    select_sorted_index(&corners, sort_index, weight_fn)
}

/// Evaluates `GeometryNodeCornersOfFace` returning `(Corner Index, Total)`.
#[must_use]
pub fn corners_of_face(
    pt: &PointTable,
    face_idx: i32,
    sort_index: i32,
    weight_fn: Option<&dyn Fn(usize) -> f32>,
) -> (i32, i32) {
    if pt.is_point_cloud || face_idx < 0 || (face_idx as usize) >= pt.face_count() {
        return (0, 0);
    }
    let fi = face_idx as usize;
    let s = pt.face_offsets[fi] as usize;
    let e = pt.face_offsets[fi + 1] as usize;
    let corners: Vec<u32> = (s as u32..e as u32).collect();
    select_sorted_index(&corners, sort_index, weight_fn)
}

/// Evaluates `GeometryNodeCornersOfVertex` returning `(Corner Index, Total)`.
#[must_use]
pub fn corners_of_vertex(
    pt: &PointTable,
    vert_idx: i32,
    sort_index: i32,
    weight_fn: Option<&dyn Fn(usize) -> f32>,
) -> (i32, i32) {
    if pt.is_point_cloud || vert_idx < 0 || (vert_idx as usize) >= pt.positions.len() {
        return (0, 0);
    }
    let vi = vert_idx as usize;
    let corners: Vec<u32> = with_topo_maps(pt, |m| m.vert_corners[vi].clone());
    select_sorted_index(&corners, sort_index, weight_fn)
}

/// Evaluates `GeometryNodeEdgesOfCorner` returning `(Next Edge Index, Previous Edge Index)`.
#[must_use]
pub fn edges_of_corner(pt: &PointTable, corner_idx: i32) -> (i32, i32) {
    if pt.is_point_cloud || corner_idx < 0 || (corner_idx as usize) >= pt.face_corners.len() {
        return (0, 0);
    }
    let ci = corner_idx as usize;
    with_topo_maps(pt, |m| {
        (m.corner_edges[ci] as i32, m.corner_prev_edge[ci] as i32)
    })
}

/// Evaluates `GeometryNodeEdgesOfVertex` returning `(Edge Index, Total)`.
#[must_use]
pub fn edges_of_vertex(
    pt: &PointTable,
    vert_idx: i32,
    sort_index: i32,
    weight_fn: Option<&dyn Fn(usize) -> f32>,
) -> (i32, i32) {
    if pt.is_point_cloud || vert_idx < 0 || (vert_idx as usize) >= pt.positions.len() {
        return (0, 0);
    }
    let vi = vert_idx as usize;
    let edges: Vec<u32> = with_topo_maps(pt, |m| m.vert_edges[vi].clone());
    select_sorted_index(&edges, sort_index, weight_fn)
}

/// Evaluates `GeometryNodeFaceOfCorner` returning `(Face Index, Index in Face)`.
#[must_use]
pub fn face_of_corner_query(pt: &PointTable, corner_idx: i32) -> (i32, i32) {
    if pt.is_point_cloud || corner_idx < 0 || (corner_idx as usize) >= pt.face_corners.len() {
        return (0, 0);
    }
    let ci = corner_idx as usize;
    with_topo_maps(pt, |m| {
        (m.corner_face[ci] as i32, m.corner_face_local[ci] as i32)
    })
}

/// Evaluates `GeometryNodeOffsetCornerInFace` returning wrapped `Corner Index` (or `0` when invalid).
#[must_use]
pub fn offset_corner_in_face(pt: &PointTable, corner_idx: i32, offset: i32) -> i32 {
    if pt.is_point_cloud || corner_idx < 0 || (corner_idx as usize) >= pt.face_corners.len() {
        return 0;
    }
    let ci = corner_idx as usize;
    let f = with_topo_maps(pt, |m| m.corner_face[ci] as usize);
    let s = pt.face_offsets[f] as usize;
    let e = pt.face_offsets[f + 1] as usize;
    let len = (e - s) as i32;
    if len <= 0 {
        return 0;
    }
    let local = (ci - s) as i32;
    let target = (local + offset).rem_euclid(len) as usize;
    (s + target) as i32
}

/// Evaluates `GeometryNodeVertexOfCorner` returning `Vertex Index` (or `0` when invalid).
#[must_use]
pub fn vertex_of_corner(pt: &PointTable, corner_idx: i32) -> i32 {
    if pt.is_point_cloud || corner_idx < 0 || (corner_idx as usize) >= pt.face_corners.len() {
        return 0;
    }
    pt.face_corners[corner_idx as usize] as i32
}

fn adapt_int_from_point(
    pt: &PointTable,
    m: &MeshTopoMaps,
    vals: &[i32],
    domain: AttrDomainIr,
    idx: usize,
) -> i32 {
    match domain {
        AttrDomainIr::Point => vals.get(idx).copied().unwrap_or(0),
        AttrDomainIr::Edge => pt.edges.get(idx).map_or(0, |&[a, b]| {
            let va = f64::from(vals.get(a as usize).copied().unwrap_or(0));
            let vb = f64::from(vals.get(b as usize).copied().unwrap_or(0));
            f64::midpoint(va, vb).round() as i32
        }),
        AttrDomainIr::Face if idx < pt.face_count() => {
            let s = pt.face_offsets[idx] as usize;
            let e = pt.face_offsets[idx + 1] as usize;
            let verts = &pt.face_corners[s..e];
            if verts.is_empty() {
                0
            } else {
                let sum: f64 = verts
                    .iter()
                    .map(|&v| f64::from(vals.get(v as usize).copied().unwrap_or(0)))
                    .sum();
                (sum / verts.len() as f64).round() as i32
            }
        }
        AttrDomainIr::Corner => pt
            .face_corners
            .get(idx)
            .and_then(|&v| vals.get(v as usize))
            .copied()
            .unwrap_or_else(|| m.vert_islands.get(idx).copied().unwrap_or(0)),
        _ => 0,
    }
}

fn adapt_int_from_face(m: &MeshTopoMaps, vals: &[i32], domain: AttrDomainIr, idx: usize) -> i32 {
    match domain {
        AttrDomainIr::Face => vals.get(idx).copied().unwrap_or(0),
        AttrDomainIr::Corner => m
            .corner_face
            .get(idx)
            .and_then(|&f| vals.get(f as usize))
            .copied()
            .unwrap_or(0),
        AttrDomainIr::Point => m.vert_faces.get(idx).map_or(0, |fs| {
            if fs.is_empty() {
                0
            } else {
                let sum: f64 = fs
                    .iter()
                    .map(|&f| f64::from(vals.get(f as usize).copied().unwrap_or(0)))
                    .sum();
                (sum / fs.len() as f64).round() as i32
            }
        }),
        AttrDomainIr::Edge => m.edge_faces.get(idx).map_or(0, |fs| {
            if fs.is_empty() {
                0
            } else {
                let sum: f64 = fs
                    .iter()
                    .map(|&f| f64::from(vals.get(f as usize).copied().unwrap_or(0)))
                    .sum();
                (sum / fs.len() as f64).round() as i32
            }
        }),
        _ => 0,
    }
}

fn adapt_bool_from_edge(
    pt: &PointTable,
    m: &MeshTopoMaps,
    vals: &[bool],
    domain: AttrDomainIr,
    idx: usize,
) -> bool {
    match domain {
        AttrDomainIr::Edge => vals.get(idx).copied().unwrap_or(false),
        AttrDomainIr::Point => m.vert_edges.get(idx).is_some_and(|es| {
            es.iter()
                .any(|&ei| vals.get(ei as usize).copied().unwrap_or(false))
        }),
        AttrDomainIr::Face if idx < pt.face_count() => {
            let s = pt.face_offsets[idx] as usize;
            let e = pt.face_offsets[idx + 1] as usize;
            (s..e).any(|c| {
                m.corner_edges
                    .get(c)
                    .is_some_and(|&ei| vals.get(ei as usize).copied().unwrap_or(false))
            })
        }
        AttrDomainIr::Corner => {
            m.corner_edges
                .get(idx)
                .is_some_and(|&ei| vals.get(ei as usize).copied().unwrap_or(false))
                || m.corner_prev_edge
                    .get(idx)
                    .is_some_and(|&ei| vals.get(ei as usize).copied().unwrap_or(false))
        }
        _ => false,
    }
}

/// Evaluates `GeometryNodeInputMeshIsland` returning `(Island Index, Island Count)` on `domain` at `idx`.
#[must_use]
pub fn mesh_island(pt: &PointTable, domain: AttrDomainIr, idx: usize) -> (i32, i32) {
    if pt.is_point_cloud || pt.positions.is_empty() {
        return (0, 0);
    }
    with_topo_maps(pt, |m| {
        let island_idx = adapt_int_from_point(pt, m, &m.vert_islands, domain, idx);
        (island_idx, m.island_count)
    })
}

/// Evaluates `GeometryNodeEdgesToFaceGroups` on `domain` at `idx` (with cached region solve per `cache_key`).
pub fn edges_to_face_groups(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    boundary_edge_fn: impl Fn(usize) -> bool,
) -> i32 {
    if pt.is_point_cloud || pt.face_count() == 0 {
        return 0;
    }
    let key = SubCacheKey::of(pt);
    let already_cached = TOPO_CACHE.with(|cell| {
        let slot = cell.borrow();
        let state = slot.as_ref().filter(|c| c.serves(key))?;
        state
            .face_groups
            .get(&cache_key)
            .map(|groups| adapt_int_from_face(&state.maps, groups, domain, idx))
    });
    if let Some(val) = already_cached {
        return val;
    }

    let nf = pt.face_count();
    let ne = pt.edges.len();
    let non_boundary: Vec<bool> = (0..ne).map(|ei| !boundary_edge_fn(ei)).collect();
    let val_and_groups = with_topo_maps(pt, |m| {
        let mut parent: Vec<usize> = (0..nf).collect();
        for (ei, &nb) in non_boundary.iter().enumerate() {
            if !nb {
                continue;
            }
            let fs = &m.edge_faces[ei];
            for w in fs.windows(2) {
                disjoint_union(&mut parent, w[0] as usize, w[1] as usize);
            }
        }
        let (groups, _) = calc_reduced_ids(&mut parent);
        let val = adapt_int_from_face(m, &groups, domain, idx);
        (val, groups)
    });
    let val = val_and_groups.0;
    let groups = val_and_groups.1;
    TOPO_CACHE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut().and_then(|s| s.subs_for(key)) {
            state.face_groups.insert(cache_key, groups);
        }
    });
    val
}

/// Evaluates `GeometryNodeMeshFaceSetBoundaries` on `domain` at `idx` (with cached edge flags per `cache_key`).
pub fn face_group_boundaries(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    face_set_fn: impl Fn(usize) -> i32,
) -> bool {
    if pt.is_point_cloud || pt.edges.is_empty() || pt.face_count() == 0 {
        return false;
    }
    let key = SubCacheKey::of(pt);
    let already_cached = TOPO_CACHE.with(|cell| {
        let slot = cell.borrow();
        let state = slot.as_ref().filter(|c| c.serves(key))?;
        state
            .face_boundaries
            .get(&cache_key)
            .map(|flags| adapt_bool_from_edge(pt, &state.maps, flags, domain, idx))
    });
    if let Some(val) = already_cached {
        return val;
    }

    let nf = pt.face_count();
    let face_ids: Vec<i32> = (0..nf).map(face_set_fn).collect();
    let (val, flags) = with_topo_maps(pt, |m| {
        let flags: Vec<bool> = m
            .edge_faces
            .iter()
            .map(|fs| {
                if fs.len() < 2 {
                    false
                } else {
                    let first = face_ids[fs[0] as usize];
                    fs[1..].iter().any(|&f| face_ids[f as usize] != first)
                }
            })
            .collect();
        let val = adapt_bool_from_edge(pt, m, &flags, domain, idx);
        (val, flags)
    });
    TOPO_CACHE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut().and_then(|s| s.subs_for(key)) {
            state.face_boundaries.insert(cache_key, flags);
        }
    });
    val
}

fn adapt_float_from_point(
    pt: &PointTable,
    m: &MeshTopoMaps,
    vals: &[f32],
    domain: AttrDomainIr,
    idx: usize,
) -> f32 {
    match domain {
        AttrDomainIr::Point => vals.get(idx).copied().unwrap_or(0.0),
        AttrDomainIr::Edge => pt.edges.get(idx).map_or(0.0, |&[a, b]| {
            let va = vals.get(a as usize).copied().unwrap_or(0.0);
            let vb = vals.get(b as usize).copied().unwrap_or(0.0);
            f32::midpoint(va, vb)
        }),
        AttrDomainIr::Face if idx < pt.face_count() => {
            let s = pt.face_offsets[idx] as usize;
            let e = pt.face_offsets[idx + 1] as usize;
            let verts = &pt.face_corners[s..e];
            if verts.is_empty() {
                0.0
            } else {
                let sum: f32 = verts
                    .iter()
                    .map(|&v| vals.get(v as usize).copied().unwrap_or(0.0))
                    .sum();
                sum / verts.len() as f32
            }
        }
        AttrDomainIr::Corner => pt
            .face_corners
            .get(idx)
            .and_then(|&v| vals.get(v as usize))
            .copied()
            .unwrap_or_else(|| {
                m.corner_face
                    .get(idx)
                    .map_or(0.0, |_| vals.first().copied().unwrap_or(0.0))
            }),
        _ => 0.0,
    }
}

#[derive(Clone, Copy)]
struct DijkstraNode(f32, usize);

impl PartialEq for DijkstraNode {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits() && self.1 == other.1
    }
}
impl Eq for DijkstraNode {}
impl PartialOrd for DijkstraNode {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for DijkstraNode {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| other.1.cmp(&self.1))
    }
}

/// Evaluates `GeometryNodeInputShortestEdgePaths` returning `(Next Vertex Index, Total Cost)` on `domain` at `idx`.
pub fn shortest_edge_paths(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    end_vert_fn: impl Fn(usize) -> bool,
    edge_cost_fn: impl Fn(usize) -> f32,
) -> (i32, f32) {
    if pt.is_point_cloud || pt.positions.is_empty() {
        return (0, 0.0);
    }
    let key = SubCacheKey::of(pt);
    let already_cached = TOPO_CACHE.with(|cell| {
        let slot = cell.borrow();
        let state = slot.as_ref().filter(|c| c.serves(key))?;
        state.shortest_paths.get(&cache_key).map(|(nexts, costs)| {
            (
                adapt_int_from_point(pt, &state.maps, nexts, domain, idx),
                adapt_float_from_point(pt, &state.maps, costs, domain, idx),
            )
        })
    });
    if let Some(val) = already_cached {
        return val;
    }

    let nv = pt.positions.len();
    let ne = pt.edges.len();
    let edge_costs: Vec<f32> = (0..ne).map(edge_cost_fn).collect();
    let end_verts: Vec<bool> = (0..nv).map(end_vert_fn).collect();

    let ((nexts, costs), result) = with_topo_maps(pt, |m| {
        let (nexts, costs) = solve_shortest_paths(pt, m, &end_verts, &edge_costs);
        let out = (
            adapt_int_from_point(pt, m, &nexts, domain, idx),
            adapt_float_from_point(pt, m, &costs, domain, idx),
        );
        ((nexts, costs), out)
    });

    TOPO_CACHE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut().and_then(|s| s.subs_for(key)) {
            state.shortest_paths.insert(cache_key, (nexts, costs));
        }
    });
    result
}

fn solve_shortest_paths(
    pt: &PointTable,
    m: &MeshTopoMaps,
    end_verts: &[bool],
    edge_costs: &[f32],
) -> (Vec<i32>, Vec<f32>) {
    let nv = pt.positions.len();
    if !end_verts.iter().any(|&b| b) {
        return ((0..nv as i32).collect(), vec![0.0; nv]);
    }
    let mut next_index = vec![-1_i32; nv];
    let mut total_cost = vec![f32::MAX; nv];
    let mut visited = vec![false; nv];
    let mut heap = std::collections::BinaryHeap::new();
    for (vi, &is_end) in end_verts.iter().enumerate() {
        if is_end {
            total_cost[vi] = 0.0;
            heap.push(DijkstraNode(0.0, vi));
        }
    }
    while let Some(DijkstraNode(cost_i, vi)) = heap.pop() {
        if visited[vi] {
            continue;
        }
        visited[vi] = true;
        for &ei in &m.vert_edges[vi] {
            let [a, b] = pt.edges[ei as usize];
            let nb = if a as usize == vi {
                b as usize
            } else {
                a as usize
            };
            if visited[nb] {
                continue;
            }
            let w = edge_costs[ei as usize].max(0.0);
            let new_cost = cost_i + w;
            if new_cost < total_cost[nb] {
                total_cost[nb] = new_cost;
                next_index[nb] = vi as i32;
                heap.push(DijkstraNode(new_cost, nb));
            }
        }
    }
    for i in 0..nv {
        if next_index[i] == -1 {
            next_index[i] = i as i32;
        }
        if !total_cost[i].is_finite() || total_cost[i] >= f32::MAX {
            total_cost[i] = 0.0;
        }
    }
    (next_index, total_cost)
}

/// Evaluates `GeometryNodeEdgePathsToSelection` on `domain` at `idx` (cached per `cache_key`).
pub fn edge_paths_to_selection(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    start_vert_fn: impl Fn(usize) -> bool,
    next_vert_fn: impl Fn(usize) -> i32,
) -> bool {
    if pt.is_point_cloud || pt.edges.is_empty() || pt.positions.is_empty() {
        return false;
    }
    let key = SubCacheKey::of(pt);
    let already_cached = TOPO_CACHE.with(|cell| {
        let slot = cell.borrow();
        let state = slot.as_ref().filter(|c| c.serves(key))?;
        state
            .edge_path_sel
            .get(&cache_key)
            .map(|flags| adapt_bool_from_edge(pt, &state.maps, flags, domain, idx))
    });
    if let Some(val) = already_cached {
        return val;
    }

    let nv = pt.positions.len();
    let ne = pt.edges.len();
    let start_verts: Vec<bool> = (0..nv).map(start_vert_fn).collect();
    let next_indices: Vec<i32> = (0..nv).map(next_vert_fn).collect();
    let mut vert_sel = vec![false; nv];
    for (start_v, &is_start) in start_verts.iter().enumerate() {
        if !is_start {
            continue;
        }
        let mut cur = start_v as i32;
        while let Ok(u) = usize::try_from(cur)
            && u < nv
            && !vert_sel[u]
        {
            vert_sel[u] = true;
            cur = next_indices[u];
        }
    }
    let mut edge_sel = vec![false; ne];
    for (ei, &[a, b]) in pt.edges.iter().enumerate() {
        let (ua, ub) = (a as usize, b as usize);
        if ua < nv
            && ub < nv
            && vert_sel[ua]
            && vert_sel[ub]
            && (a as i32 == next_indices[ub] || b as i32 == next_indices[ua])
        {
            edge_sel[ei] = true;
        }
    }
    let val = with_topo_maps(pt, |m| adapt_bool_from_edge(pt, m, &edge_sel, domain, idx));
    TOPO_CACHE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut().and_then(|s| s.subs_for(key)) {
            state.edge_path_sel.insert(cache_key, edge_sel);
        }
    });
    val
}

/// Evaluates `GeometryNodeClusterByConnected` on `domain` at `idx` (cached per `cache_key`).
pub fn cluster_by_connected(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    distance: f32,
    edge_sel_fn: impl Fn(usize) -> bool,
    pos_fn: impl Fn(usize) -> Vec3,
) -> i32 {
    if pt.is_point_cloud || pt.positions.is_empty() {
        return idx as i32;
    }
    let key = SubCacheKey::of(pt);
    let already_cached = TOPO_CACHE.with(|cell| {
        let slot = cell.borrow();
        let state = slot.as_ref().filter(|c| c.serves(key))?;
        state
            .cluster_connected
            .get(&cache_key)
            .map(|ids| adapt_int_from_point(pt, &state.maps, ids, domain, idx))
    });
    if let Some(val) = already_cached {
        return val;
    }

    let nv = pt.positions.len();
    let ne = pt.edges.len();
    let min_distance = distance.max(0.0);
    let edge_sel: Vec<bool> = (0..ne).map(edge_sel_fn).collect();
    let ids: Vec<i32> = if !edge_sel.iter().any(|&b| b) || min_distance == 0.0 {
        (0..nv as i32).collect()
    } else {
        let mut parent: Vec<usize> = (0..nv).collect();
        let mut center: Vec<Vec3> = (0..nv).map(pos_fn).collect();
        let mut size: Vec<i32> = vec![1; nv];
        for (ei, &[a, b]) in pt.edges.iter().enumerate() {
            if !edge_sel[ei] {
                continue;
            }
            let (ia, ib) = (a as usize, b as usize);
            if ia >= nv || ib >= nv {
                continue;
            }
            let ra = disjoint_find(&mut parent, ia);
            let rb = disjoint_find(&mut parent, ib);
            if ra == rb {
                continue;
            }
            if center[ra].distance(center[rb]) >= min_distance {
                continue;
            }
            let (keep, drop) = if ra < rb { (ra, rb) } else { (rb, ra) };
            let new_size = size[keep] + size[drop];
            let t = size[drop] as f32 / new_size as f32;
            center[keep] = center[keep].lerp(center[drop], t);
            size[keep] = new_size;
            parent[drop] = keep;
        }
        (0..nv)
            .map(|v| disjoint_find(&mut parent, v) as i32)
            .collect()
    };

    let val = with_topo_maps(pt, |m| adapt_int_from_point(pt, m, &ids, domain, idx));
    TOPO_CACHE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut().and_then(|s| s.subs_for(key)) {
            state.cluster_connected.insert(cache_key, ids);
        }
    });
    val
}
