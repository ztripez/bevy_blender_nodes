//! Mesh domain attribute interpolation, cached topology incidence tables,
//! Blender 5.2 mesh topology queries, shortest edge paths, and UV operations.

use super::{AttrColumn, AttrDomainIr, AttrValue, PointTable};
use bevy_math::Vec3;
use std::sync::atomic::{AtomicU64, Ordering};

static EVAL_EPOCH: AtomicU64 = AtomicU64::new(1);

/// Advances the per-evaluation cache epoch so thread-local mesh topology caches stay isolated across runs.
pub fn bump_eval_epoch() {
    EVAL_EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// Returns the active evaluation epoch counter.
pub fn eval_epoch() -> u64 {
    EVAL_EPOCH.load(Ordering::Relaxed)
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
    let lookup = |d: AttrDomainIr| pt.attributes.get(&(d, name.to_owned()));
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
                let incident = (0..pt.face_count())
                    .filter(|&f| face_verts(f).contains(&(idx as u32)));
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
                let incident = (0..pt.face_count())
                    .filter(|&f| face_has_edge(face_verts(f), [a, b]));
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
pub(crate) fn adapt_column_all(pt: &PointTable, name: &str, target: AttrDomainIr, col: &AttrColumn) -> AttrColumn {
    let n = pt.domain_len(target);
    match col {
        AttrColumn::Float(_) => {
            AttrColumn::Float((0..n).map(|i| adapt_attr_on_domain(pt, target, name, i).as_f32()).collect())
        }
        AttrColumn::Int(_) => {
            AttrColumn::Int((0..n).map(|i| adapt_attr_on_domain(pt, target, name, i).as_i32()).collect())
        }
        AttrColumn::Bool(_) => {
            AttrColumn::Bool((0..n).map(|i| adapt_attr_on_domain(pt, target, name, i).as_bool()).collect())
        }
        AttrColumn::Vec3(_) => {
            AttrColumn::Vec3((0..n).map(|i| adapt_attr_on_domain(pt, target, name, i).as_vec3()).collect())
        }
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
    }
}

/// Evaluates the Blender-exact surface/edge/vertex normal on `domain` at `idx`.
pub fn domain_normal(pt: &PointTable, domain: AttrDomainIr, idx: usize) -> Vec3 {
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
        AttrDomainIr::Corner => face_of_corner(pt, idx)
            .map_or(Vec3::Z, |f| domain_normal(pt, AttrDomainIr::Face, f)),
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
        AttrColumn::Float(v) => {
            AttrColumn::Float(src_indices.iter().map(|&i| v.get(i).copied().unwrap_or(0.0)).collect())
        }
        AttrColumn::Int(v) => {
            AttrColumn::Int(src_indices.iter().map(|&i| v.get(i).copied().unwrap_or(0)).collect())
        }
        AttrColumn::Bool(v) => {
            AttrColumn::Bool(src_indices.iter().map(|&i| v.get(i).copied().unwrap_or(false)).collect())
        }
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
                        g.iter().map(|&i| v.get(i).copied().unwrap_or(0.0)).sum::<f32>()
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
                        let sum: f64 = g.iter().map(|&i| f64::from(v.get(i).copied().unwrap_or(0))).sum();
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
    }
}

/// Placeholder helper to compute Newell polygon normal for callers in this module.
#[allow(dead_code)]
pub(crate) fn newell_normal(positions: &[Vec3], corners: &[u32]) -> Vec3 {
    crate::primitives::polygon_normal(positions, corners)
}
