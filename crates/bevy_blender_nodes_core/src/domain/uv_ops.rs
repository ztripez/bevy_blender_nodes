//! UV tangent computation, LSCM UV unwrapping, and 2D UV island packing.

use super::{
    PointTable,
    cache_identity::{Fingerprint, TableContent, TableIdentity, cache_generation, table_content},
    mesh_topology::{domain_normal, with_topo_maps},
    spatial::mesh_corner_tris,
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::Arc,
};

/// Tangent calculation method for `GeometryNodeUVTangent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UvTangentMethod {
    /// MikkTSpace tangents (`EXACT`).
    Exact,
    /// Per-triangle tangent averaged at shared vertex UVs (`FAST`).
    Fast,
}

/// Unwrapping algorithm for `GeometryNodeUVUnwrap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UvUnwrapMethod {
    /// Angle-based LSCM (`ANGLE_BASED`).
    AngleBased,
    /// Conformal LSCM (`CONFORMAL`).
    Conformal,
    /// Minimum-stretch SLIM/ARAP (`MINIMUM_STRETCH`).
    MinimumStretch,
}

/// Packing shape method for `GeometryNodeUVPackIslands`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UvPackMethod {
    /// Axis-aligned bounding boxes (`AABB`).
    Aabb,
    /// Convex hull approximation (`CONVEX`).
    Convex,
    /// Exact shape (`CONCAVE`).
    Concave,
}

/// One UV node's corner values for one table within one geometry step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct UvCacheKey {
    op: UvOp,
    cache_key: u64,
    table: TableIdentity,
}

/// One UV node's corner values for a mesh and input values, wherever and whenever they occur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct UvContentKey {
    op: UvOp,
    cache_key: u64,
    mesh: TableContent,
    inputs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum UvOp {
    Tangent,
    Unwrap,
    Pack,
}

/// Content-keyed results kept for later steps; the cache is emptied when it reaches this size.
const UV_CONTENT_LIMIT: usize = 16;

#[derive(Default)]
struct UvCache {
    generation: (u64, u64),
    current: HashMap<UvCacheKey, Arc<Vec<Vec3>>>,
    by_content: HashMap<UvContentKey, Arc<Vec<Vec3>>>,
}

thread_local! {
    static UV_CACHE: RefCell<UvCache> = RefCell::new(UvCache::default());
}

/// Corner values of UV node `cache_key` on `pt`, adapted to `domain` at `idx`.
///
/// The first lookup of a step reads the node inputs with `gather` (returning their fingerprint);
/// `solve` runs only when no earlier step saw the same mesh, positions and inputs. Later lookups in
/// the step reuse the result without reading inputs, as one node evaluates its inputs once per
/// geometry step.
fn cached_corner_values<I>(
    pt: &PointTable,
    (domain, idx): (AttrDomainIr, usize),
    (op, cache_key): (UvOp, u64),
    gather: impl FnOnce() -> (Fingerprint, I),
    solve: impl FnOnce(I) -> Vec<Vec3>,
) -> Vec3 {
    let key = UvCacheKey {
        op,
        cache_key,
        table: TableIdentity::of(pt),
    };
    let generation = cache_generation();
    let current = UV_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.generation != generation {
            cache.generation = generation;
            cache.current.clear();
        }
        cache.current.get(&key).cloned()
    });
    if let Some(values) = current {
        return adapt_vec3_from_corner(pt, &values, domain, idx);
    }
    let (inputs, gathered) = gather();
    let content = UvContentKey {
        op,
        cache_key,
        mesh: table_content(pt),
        inputs: inputs.finish(),
    };
    let seen = UV_CACHE.with(|cell| cell.borrow().by_content.get(&content).cloned());
    let values = seen.unwrap_or_else(|| Arc::new(solve(gathered)));
    UV_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.by_content.len() >= UV_CONTENT_LIMIT {
            cache.by_content.clear();
        }
        cache.by_content.insert(content, Arc::clone(&values));
        cache.current.insert(key, Arc::clone(&values));
    });
    adapt_vec3_from_corner(pt, &values, domain, idx)
}

fn fingerprint_flags(fp: &mut Fingerprint, flags: &[bool]) {
    for &f in flags {
        fp.flag(f);
    }
}

fn adapt_vec3_from_corner(
    pt: &PointTable,
    vals: &[Vec3],
    domain: AttrDomainIr,
    idx: usize,
) -> Vec3 {
    match domain {
        AttrDomainIr::Corner => vals.get(idx).copied().unwrap_or(Vec3::ZERO),
        AttrDomainIr::Point => with_topo_maps(pt, |m| {
            let Some(cs) = m.vert_corners.get(idx) else {
                return Vec3::ZERO;
            };
            if cs.is_empty() {
                return Vec3::ZERO;
            }
            cs.iter()
                .map(|&c| vals.get(c as usize).copied().unwrap_or(Vec3::ZERO))
                .sum::<Vec3>()
                / cs.len() as f32
        }),
        AttrDomainIr::Face if idx < pt.face_count() => {
            let s = pt.face_offsets[idx] as usize;
            let e = pt.face_offsets[idx + 1] as usize;
            let len = e.saturating_sub(s);
            if len == 0 {
                Vec3::ZERO
            } else {
                (s..e)
                    .map(|c| vals.get(c).copied().unwrap_or(Vec3::ZERO))
                    .sum::<Vec3>()
                    / len as f32
            }
        }
        // Blender mixes both corners of the edge in every face that uses it.
        AttrDomainIr::Edge => with_topo_maps(pt, |m| {
            let Some(cs) = m.edge_corners.get(idx) else {
                return Vec3::ZERO;
            };
            if cs.is_empty() {
                return Vec3::ZERO;
            }
            let val = |c: usize| vals.get(c).copied().unwrap_or(Vec3::ZERO);
            let mut sum = Vec3::ZERO;
            for &c in cs {
                let c = c as usize;
                let f = m.corner_face[c] as usize;
                let s = pt.face_offsets[f] as usize;
                let len = pt.face_offsets[f + 1] as usize - s;
                let next = s + (c - s + 1) % len;
                sum += val(c) + val(next);
            }
            sum / (2 * cs.len()) as f32
        }),
        _ => Vec3::ZERO,
    }
}

/// Evaluates `GeometryNodeUVTangent` on `domain` at `idx`.
pub fn uv_tangent(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    method: UvTangentMethod,
    uv_fn: impl Fn(usize) -> Vec2,
) -> Vec3 {
    if pt.is_point_cloud || pt.face_corners.is_empty() {
        return Vec3::ZERO;
    }
    let gather = || {
        let uvs: Vec<Vec2> = (0..pt.face_corners.len()).map(uv_fn).collect();
        let mut fp = Fingerprint::default();
        fp.flag(matches!(method, UvTangentMethod::Exact));
        for &uv in &uvs {
            fp.vec2(uv);
        }
        (fp, uvs)
    };
    cached_corner_values(
        pt,
        (domain, idx),
        (UvOp::Tangent, cache_key),
        gather,
        |uvs| match method {
            UvTangentMethod::Fast => compute_fast_tangents(pt, &uvs),
            UvTangentMethod::Exact => compute_mikk_tangents(pt, &uvs),
        },
    )
}

fn compute_triangle_tangent(p1: Vec3, p2: Vec3, p3: Vec3, uv1: Vec2, uv2: Vec2, uv3: Vec2) -> Vec3 {
    let d1 = p2 - p1;
    let d2 = p3 - p1;
    let s1 = uv2.x - uv1.x;
    let s2 = uv3.x - uv1.x;
    let t1 = uv2.y - uv1.y;
    let t2 = uv3.y - uv1.y;
    let det = s1 * t2 - s2 * t1;
    let r = if det.abs() > 1e-24 { 1.0 / det } else { 0.0 };
    (d1 * t2 - d2 * t1) * r
}

fn compute_fast_tangents(pt: &PointTable, uvs: &[Vec2]) -> Vec<Vec3> {
    let nc = pt.face_corners.len();
    let mut corner_tangents = vec![Vec3::ZERO; nc];
    for (tri, _) in mesh_corner_tris(pt) {
        let tangent = compute_triangle_tangent(
            pt.positions[pt.face_corners[tri[0]] as usize],
            pt.positions[pt.face_corners[tri[1]] as usize],
            pt.positions[pt.face_corners[tri[2]] as usize],
            uvs[tri[0]],
            uvs[tri[1]],
            uvs[tri[2]],
        );
        corner_tangents[tri[0]] = tangent;
        corner_tangents[tri[1]] = tangent;
        corner_tangents[tri[2]] = tangent;
    }

    with_topo_maps(pt, |m| {
        for corners in &m.vert_corners {
            let mut groups: Vec<(Vec2, Vec<usize>, Vec3)> = Vec::new();
            for &c in corners {
                let ci = c as usize;
                let uv = uvs[ci];
                let t = corner_tangents[ci];
                if let Some(g) = groups
                    .iter_mut()
                    .find(|(guv, _, _)| (uv.x - guv.x).abs() + (uv.y - guv.y).abs() < 1e-5)
                {
                    g.1.push(ci);
                    g.2 += t;
                } else {
                    groups.push((uv, vec![ci], t));
                }
            }
            for (_, group_corners, sum) in groups {
                let norm = sum.normalize_or_zero();
                for ci in group_corners {
                    corner_tangents[ci] = norm;
                }
            }
        }
    });
    corner_tangents
}

struct MikkMesh<'a> {
    pt: &'a PointTable,
    faces: Vec<usize>,
    uvs: &'a [Vec2],
    normals: Vec<Vec3>,
    tangents: Vec<Vec3>,
}

impl bevy_mikktspace::Geometry for MikkMesh<'_> {
    fn num_faces(&self) -> usize {
        self.faces.len()
    }

    fn num_vertices_of_face(&self, face: usize) -> usize {
        let f = self.faces[face];
        (self.pt.face_offsets[f + 1] - self.pt.face_offsets[f]) as usize
    }

    fn position(&self, face: usize, vertex: usize) -> [f32; 3] {
        let c = self.pt.face_offsets[self.faces[face]] as usize + vertex;
        self.pt.positions[self.pt.face_corners[c] as usize].to_array()
    }

    fn normal(&self, face: usize, vertex: usize) -> [f32; 3] {
        let c = self.pt.face_offsets[self.faces[face]] as usize + vertex;
        self.normals[c].to_array()
    }

    fn tex_coord(&self, face: usize, vertex: usize) -> [f32; 2] {
        let c = self.pt.face_offsets[self.faces[face]] as usize + vertex;
        self.uvs[c].to_array()
    }

    fn set_tangent(
        &mut self,
        tangent: Option<bevy_mikktspace::TangentSpace>,
        face: usize,
        vertex: usize,
    ) {
        if let Some(t) = tangent {
            let c = self.pt.face_offsets[self.faces[face]] as usize + vertex;
            let [x, y, z, _] = t.tangent_encoded();
            self.tangents[c] = Vec3::new(x, y, z);
        }
    }
}

fn compute_mikk_tangents(pt: &PointTable, uvs: &[Vec2]) -> Vec<Vec3> {
    let nc = pt.face_corners.len();
    let normals: Vec<Vec3> = (0..nc)
        .map(|c| domain_normal(pt, AttrDomainIr::Corner, c))
        .collect();
    let tri_quad_faces: Vec<usize> = (0..pt.face_count())
        .filter(|&f| {
            let len = (pt.face_offsets[f + 1] - pt.face_offsets[f]) as usize;
            len == 3 || len == 4
        })
        .collect();
    let mut tangents = vec![Vec3::ZERO; nc];
    if !tri_quad_faces.is_empty() {
        let mut mikk = MikkMesh {
            pt,
            faces: tri_quad_faces,
            uvs,
            normals,
            tangents,
        };
        let _ = bevy_mikktspace::generate_tangents(&mut mikk);
        tangents = mikk.tangents;
    }
    // Fallback for n-gons (>4 verts): use fast triangle tangent where MikkTSpace skipped them.
    let mut ngon_fallback = None;
    for f in 0..pt.face_count() {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        if e - s > 4 {
            let fb = ngon_fallback.get_or_insert_with(|| compute_fast_tangents(pt, uvs));
            tangents[s..e].copy_from_slice(&fb[s..e]);
        }
    }
    tangents
}

/// Evaluates `GeometryNodeUVUnwrap` on `domain` at `idx`.
#[allow(clippy::too_many_arguments)]
pub fn uv_unwrap(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    margin: f32,
    _method: UvUnwrapMethod,
    sel_fn: impl Fn(usize) -> bool,
    seam_fn: impl Fn(usize) -> bool,
) -> Vec3 {
    if pt.is_point_cloud || pt.face_count() == 0 {
        return Vec3::ZERO;
    }
    let margin = margin.clamp(0.0, 1.0);
    let gather = || {
        let face_sel: Vec<bool> = (0..pt.face_count()).map(sel_fn).collect();
        let edge_seam: Vec<bool> = (0..pt.edges.len()).map(seam_fn).collect();
        let mut fp = Fingerprint::default();
        fp.f32(margin);
        fingerprint_flags(&mut fp, &face_sel);
        fingerprint_flags(&mut fp, &edge_seam);
        (fp, (face_sel, edge_seam))
    };
    cached_corner_values(
        pt,
        (domain, idx),
        (UvOp::Unwrap, cache_key),
        gather,
        |(face_sel, edge_seam)| compute_uv_unwrap(pt, &face_sel, &edge_seam, margin),
    )
}

/// Evaluates `GeometryNodeUVPackIslands` on `domain` at `idx`.
#[allow(clippy::too_many_arguments)]
pub fn uv_pack_islands(
    pt: &PointTable,
    domain: AttrDomainIr,
    idx: usize,
    cache_key: u64,
    margin: f32,
    rotate: bool,
    bottom: Vec2,
    top: Vec2,
    sel_fn: impl Fn(usize) -> bool,
    uv_fn: impl Fn(usize) -> Vec2,
) -> Vec3 {
    if pt.is_point_cloud || pt.face_count() == 0 {
        return Vec3::ZERO;
    }
    let margin = margin.clamp(0.0, 1.0);
    let gather = || {
        let face_sel: Vec<bool> = (0..pt.face_count()).map(sel_fn).collect();
        let uvs: Vec<Vec3> = (0..pt.face_corners.len())
            .map(|c| uv_fn(c).extend(0.0))
            .collect();
        let mut fp = Fingerprint::default();
        fp.f32(margin);
        fp.flag(rotate);
        fp.vec2(bottom);
        fp.vec2(top);
        fingerprint_flags(&mut fp, &face_sel);
        for &uv in &uvs {
            fp.vec3(uv);
        }
        (fp, (face_sel, uvs))
    };
    cached_corner_values(
        pt,
        (domain, idx),
        (UvOp::Pack, cache_key),
        gather,
        |(face_sel, mut uvs)| {
            pack_existing_uv_islands(pt, &face_sel, &mut uvs, margin, rotate, bottom, top);
            uvs
        },
    )
}

fn compute_uv_unwrap(
    pt: &PointTable,
    face_sel: &[bool],
    edge_seam: &[bool],
    margin: f32,
) -> Vec<Vec3> {
    let nc = pt.face_corners.len();
    let mut out = vec![Vec3::ZERO; nc];
    if !face_sel.iter().any(|&b| b) {
        return out;
    }
    let islands = partition_unwrap_islands(pt, face_sel, edge_seam);
    let mut packed_islands: Vec<Vec<usize>> = Vec::with_capacity(islands.len());
    for face_list in islands {
        let corners = unwrap_island_lscm(pt, &face_list, edge_seam, &mut out);
        packed_islands.push(corners);
    }
    pack_corner_islands(
        &packed_islands,
        &mut out,
        margin,
        true,
        Vec2::ZERO,
        Vec2::ONE,
    );
    out
}

fn partition_unwrap_islands(
    pt: &PointTable,
    face_sel: &[bool],
    edge_seam: &[bool],
) -> Vec<Vec<usize>> {
    let nf = pt.face_count();
    with_topo_maps(pt, |m| {
        let mut visited = vec![false; nf];
        let mut islands = Vec::new();
        for start in 0..nf {
            if !face_sel[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            let mut group = Vec::new();
            let mut queue = VecDeque::from([start]);
            while let Some(f) = queue.pop_front() {
                group.push(f);
                let s = pt.face_offsets[f] as usize;
                let e = pt.face_offsets[f + 1] as usize;
                for c in s..e {
                    let ei = m.corner_edges[c] as usize;
                    if edge_seam.get(ei).copied().unwrap_or(false) {
                        continue;
                    }
                    for &nf_idx in &m.edge_faces[ei] {
                        let nfi = nf_idx as usize;
                        if face_sel[nfi] && !visited[nfi] {
                            visited[nfi] = true;
                            queue.push_back(nfi);
                        }
                    }
                }
            }
            islands.push(group);
        }
        islands
    })
}

fn unwrap_island_lscm(
    pt: &PointTable,
    faces: &[usize],
    edge_seam: &[bool],
    out: &mut [Vec3],
) -> Vec<usize> {
    let mut corner_to_uv_vert = vec![usize::MAX; pt.face_corners.len()];
    let mut uv_vert_pos = Vec::new();
    let mut island_corners = Vec::new();
    assign_island_uv_verts(
        pt,
        faces,
        edge_seam,
        &mut corner_to_uv_vert,
        &mut uv_vert_pos,
        &mut island_corners,
    );

    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut total_area_3d = 0.0_f64;
    for &f in faces {
        let s = pt.face_offsets[f] as usize;
        let e = pt.face_offsets[f + 1] as usize;
        for k in 1..(e - s - 1) {
            let tri = [
                corner_to_uv_vert[s],
                corner_to_uv_vert[s + k],
                corner_to_uv_vert[s + k + 1],
            ];
            let area = (uv_vert_pos[tri[1]] - uv_vert_pos[tri[0]])
                .cross(uv_vert_pos[tri[2]] - uv_vert_pos[tri[0]])
                .length();
            total_area_3d += f64::from(area) * 0.5;
            tris.push(tri);
        }
    }

    let uv_coords = solve_lscm_coords(&uv_vert_pos, &tris);
    let mut total_area_uv = 0.0_f64;
    for t in &tris {
        let a = uv_coords[t[0]];
        let b = uv_coords[t[1]];
        let c = uv_coords[t[2]];
        let area = f64::from((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() * 0.5;
        total_area_uv += area;
    }
    let scale = if total_area_uv > 1e-12 && total_area_3d > 1e-12 {
        (total_area_3d / total_area_uv).sqrt() as f32
    } else {
        1.0
    };
    for &c in &island_corners {
        let uv = uv_coords[corner_to_uv_vert[c]] * scale;
        out[c] = Vec3::new(uv.x, uv.y, 0.0);
    }
    island_corners
}

fn assign_island_uv_verts(
    pt: &PointTable,
    faces: &[usize],
    edge_seam: &[bool],
    corner_to_uv: &mut [usize],
    uv_vert_pos: &mut Vec<Vec3>,
    island_corners: &mut Vec<usize>,
) {
    let face_set: HashSet<usize> = faces.iter().copied().collect();
    with_topo_maps(pt, |m| {
        for &f in faces {
            let s = pt.face_offsets[f] as usize;
            let e = pt.face_offsets[f + 1] as usize;
            for c in s..e {
                island_corners.push(c);
                if corner_to_uv[c] != usize::MAX {
                    continue;
                }
                let uv_id = uv_vert_pos.len();
                let v = pt.face_corners[c] as usize;
                uv_vert_pos.push(pt.positions[v]);
                let mut queue = VecDeque::from([c]);
                corner_to_uv[c] = uv_id;
                while let Some(cur) = queue.pop_front() {
                    for edge_idx in [
                        m.corner_edges[cur] as usize,
                        m.corner_prev_edge[cur] as usize,
                    ] {
                        if edge_seam.get(edge_idx).copied().unwrap_or(false) {
                            continue;
                        }
                        for &other_c in &m.edge_corners[edge_idx] {
                            let oc = other_c as usize;
                            let of = m.corner_face[oc] as usize;
                            if face_set.contains(&of)
                                && pt.face_corners[oc] as usize == v
                                && corner_to_uv[oc] == usize::MAX
                            {
                                corner_to_uv[oc] = uv_id;
                                queue.push_back(oc);
                            }
                        }
                    }
                }
            }
        }
    });
}

fn solve_lscm_coords(pos: &[Vec3], tris: &[[usize; 3]]) -> Vec<Vec2> {
    let n = pos.len();
    if n < 2 || tris.is_empty() {
        return vec![Vec2::ZERO; n];
    }
    let (pin_a, pin_b) = pick_lscm_pins(pos, tris);
    let mut free_map = vec![usize::MAX; n];
    let mut free_verts = Vec::new();
    for (i, slot) in free_map.iter_mut().enumerate().take(n) {
        if i != pin_a && i != pin_b {
            *slot = free_verts.len();
            free_verts.push(i);
        }
    }
    if free_verts.is_empty() {
        let mut out = vec![Vec2::ZERO; n];
        out[pin_b] = Vec2::X;
        return out;
    }

    let nf = free_verts.len() * 2;
    let mut ata: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); nf];
    let mut atb = vec![0.0_f64; nf];
    assemble_lscm_system(pos, tris, pin_b, &free_map, &mut ata, &mut atb);

    let x = solve_cg(&ata, &atb);
    let mut out = vec![Vec2::ZERO; n];
    out[pin_b] = Vec2::X;
    for (idx, &v) in free_verts.iter().enumerate() {
        out[v] = Vec2::new(x[idx * 2] as f32, x[idx * 2 + 1] as f32);
    }
    out
}

fn pick_lscm_pins(pos: &[Vec3], tris: &[[usize; 3]]) -> (usize, usize) {
    let mut edge_counts: HashMap<(usize, usize), usize> = HashMap::new();
    for t in tris {
        for k in 0..3 {
            let a = t[k];
            let b = t[(k + 1) % 3];
            let key = (a.min(b), a.max(b));
            *edge_counts.entry(key).or_insert(0) += 1;
        }
    }
    let mut boundary_verts: Vec<usize> = edge_counts
        .into_iter()
        .filter(|&(_, cnt)| cnt == 1)
        .flat_map(|((a, b), _)| [a, b])
        .collect();
    boundary_verts.sort_unstable();
    boundary_verts.dedup();
    let cands = if boundary_verts.len() >= 2 {
        boundary_verts
    } else {
        (0..pos.len()).collect()
    };
    let mut best = (cands[0], cands[1], -1.0_f32);
    for (idx, &a) in cands.iter().enumerate() {
        for &b in &cands[idx + 1..] {
            let d2 = pos[a].distance_squared(pos[b]);
            if d2 > best.2 {
                best = (a, b, d2);
            }
        }
    }
    (best.0, best.1)
}

fn assemble_lscm_system(
    pos: &[Vec3],
    tris: &[[usize; 3]],
    pin_b: usize,
    free_map: &[usize],
    ata: &mut [BTreeMap<usize, f64>],
    atb: &mut [f64],
) {
    for &tri in tris {
        let p0 = pos[tri[0]].as_dvec3();
        let p1 = pos[tri[1]].as_dvec3();
        let p2 = pos[tri[2]].as_dvec3();
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let l1 = e1.length();
        if l1 <= 1e-12 {
            continue;
        }
        let u_axis = e1 / l1;
        let normal = e1.cross(e2);
        let area2 = normal.length();
        if area2 <= 1e-12 {
            continue;
        }
        let v_axis = (normal / area2).cross(u_axis);
        let local_x = [0.0, l1, e2.dot(u_axis)];
        let local_y = [0.0, 0.0, e2.dot(v_axis)];
        let w = 1.0 / area2.sqrt();
        let coeffs = [
            ((local_x[2] - local_x[1]) * w, (local_y[2] - local_y[1]) * w),
            ((local_x[0] - local_x[2]) * w, (local_y[0] - local_y[2]) * w),
            ((local_x[1] - local_x[0]) * w, (local_y[1] - local_y[0]) * w),
        ];

        for sign_row in 0..2 {
            let mut terms: [(usize, f64); 6] = [(usize::MAX, 0.0); 6];
            let mut len = 0;
            let mut rhs = 0.0_f64;
            for (k, &v) in tri.iter().enumerate() {
                let (cx, cy) = coeffs[k];
                let (wu, wv) = if sign_row == 0 { (cx, -cy) } else { (cy, cx) };
                if free_map[v] != usize::MAX {
                    let fi = free_map[v] * 2;
                    terms[len] = (fi, wu);
                    terms[len + 1] = (fi + 1, wv);
                    len += 2;
                } else if v == pin_b {
                    rhs -= wu;
                }
            }
            for &(ia, va) in terms.iter().take(len) {
                atb[ia] += va * rhs;
                for &(ib, vb) in terms.iter().take(len) {
                    *ata[ia].entry(ib).or_insert(0.0) += va * vb;
                }
            }
        }
    }
}

fn solve_cg(a: &[BTreeMap<usize, f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut x = vec![0.0_f64; n];
    let mut r = b.to_vec();
    let inv_diag: Vec<f64> = a
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let d = row.get(&i).copied().unwrap_or(1.0);
            if d.abs() > 1e-18 { 1.0 / d } else { 1.0 }
        })
        .collect();
    let mut z: Vec<f64> = r.iter().zip(&inv_diag).map(|(&ri, &di)| ri * di).collect();
    let mut p = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(&ri, &zi)| ri * zi).sum();
    let max_iters = (n * 4).clamp(64, 1000);
    for _ in 0..max_iters {
        if rz.abs() <= 1e-18 {
            break;
        }
        let ap: Vec<f64> = a
            .iter()
            .map(|row| row.iter().map(|(&j, &v)| v * p[j]).sum())
            .collect();
        let pap: f64 = p.iter().zip(&ap).map(|(&pi, &api)| pi * api).sum();
        if pap.abs() <= 1e-24 {
            break;
        }
        let alpha = rz / pap;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        for i in 0..n {
            z[i] = r[i] * inv_diag[i];
        }
        let rz_next: f64 = r.iter().zip(&z).map(|(&ri, &zi)| ri * zi).sum();
        if rz_next.abs() <= 1e-18 {
            break;
        }
        let beta = rz_next / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = rz_next;
    }
    x
}

fn pack_existing_uv_islands(
    pt: &PointTable,
    face_sel: &[bool],
    uvs: &mut [Vec3],
    margin: f32,
    rotate: bool,
    bottom: Vec2,
    top: Vec2,
) {
    if !face_sel.iter().any(|&b| b) {
        return;
    }
    let islands = partition_uv_islands(pt, face_sel, uvs);
    pack_corner_islands(&islands, uvs, margin, rotate, bottom, top);
}

fn partition_uv_islands(pt: &PointTable, face_sel: &[bool], uvs: &[Vec3]) -> Vec<Vec<usize>> {
    let nf = pt.face_count();
    with_topo_maps(pt, |m| {
        let mut visited = vec![false; nf];
        let mut islands = Vec::new();
        for start in 0..nf {
            if !face_sel[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            let mut corners = Vec::new();
            let mut queue = VecDeque::from([start]);
            while let Some(f) = queue.pop_front() {
                let s = pt.face_offsets[f] as usize;
                let e = pt.face_offsets[f + 1] as usize;
                for c in s..e {
                    corners.push(c);
                    let ei = m.corner_edges[c] as usize;
                    for &nf_idx in &m.edge_faces[ei] {
                        let nfi = nf_idx as usize;
                        if face_sel[nfi] && !visited[nfi] && faces_share_uv_edge(pt, f, nfi, uvs) {
                            visited[nfi] = true;
                            queue.push_back(nfi);
                        }
                    }
                }
            }
            islands.push(corners);
        }
        islands
    })
}

fn faces_share_uv_edge(pt: &PointTable, fa: usize, fb: usize, uvs: &[Vec3]) -> bool {
    let sa = pt.face_offsets[fa] as usize;
    let ea = pt.face_offsets[fa + 1] as usize;
    let sb = pt.face_offsets[fb] as usize;
    let eb = pt.face_offsets[fb + 1] as usize;
    for ca in sa..ea {
        let va = pt.face_corners[ca];
        let uva = uvs[ca];
        for (cb, &uvb) in uvs.iter().enumerate().take(eb).skip(sb) {
            if pt.face_corners[cb] == va && (uva - uvb).length_squared() < 1e-8 {
                return true;
            }
        }
    }
    false
}

struct IslandBox {
    corners: Vec<usize>,
    uvs: Vec<Vec2>,
    size: Vec2,
}

fn pack_corner_islands(
    islands: &[Vec<usize>],
    uv_out: &mut [Vec3],
    margin: f32,
    rotate: bool,
    bottom: Vec2,
    top: Vec2,
) {
    if islands.is_empty() {
        return;
    }
    let (origin, box_size) = if top.x > bottom.x && top.y > bottom.y {
        (bottom, top - bottom)
    } else {
        (Vec2::ZERO, Vec2::ONE)
    };
    let mut boxes: Vec<IslandBox> = islands
        .iter()
        .filter(|cs| !cs.is_empty())
        .map(|cs| build_island_box(cs, uv_out, rotate))
        .collect();
    if boxes.is_empty() {
        return;
    }
    boxes.sort_by(|a, b| b.size.y.total_cmp(&a.size.y));

    let max_dim = boxes
        .iter()
        .map(|b| b.size.x.max(b.size.y))
        .fold(1e-6_f32, f32::max);
    let mut lo = 0.0_f32;
    let mut hi = (box_size.x.max(box_size.y) / max_dim).max(1.0);
    for _ in 0..24 {
        let mid = f32::midpoint(lo, hi);
        if try_shelf_pack(&boxes, mid, margin, box_size).is_some() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let placements = try_shelf_pack(&boxes, lo, margin, box_size)
        .unwrap_or_else(|| vec![Vec2::ZERO; boxes.len()]);
    for (b, pos) in boxes.iter().zip(placements) {
        let offset = origin + pos;
        for (&c, &local_uv) in b.corners.iter().zip(&b.uvs) {
            let p = offset + local_uv * lo;
            uv_out[c] = Vec3::new(p.x, p.y, 0.0);
        }
    }
}

fn build_island_box(corners: &[usize], uv_out: &[Vec3], rotate: bool) -> IslandBox {
    let raw: Vec<Vec2> = corners
        .iter()
        .map(|&c| Vec2::new(uv_out[c].x, uv_out[c].y))
        .collect();
    let best_angle = if rotate {
        best_rotation_angle(&raw)
    } else {
        0.0
    };
    let (sin_a, cos_a) = best_angle.sin_cos();
    let rot = |p: Vec2| Vec2::new(p.x * cos_a - p.y * sin_a, p.x * sin_a + p.y * cos_a);
    let rotated: Vec<Vec2> = raw.iter().map(|&p| rot(p)).collect();
    let mut min_p = Vec2::splat(f32::INFINITY);
    let mut max_p = Vec2::splat(f32::NEG_INFINITY);
    for &p in &rotated {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let local: Vec<Vec2> = rotated.into_iter().map(|p| p - min_p).collect();
    IslandBox {
        corners: corners.to_vec(),
        uvs: local,
        size: (max_p - min_p).max(Vec2::splat(1e-6)),
    }
}

fn best_rotation_angle(pts: &[Vec2]) -> f32 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut best_area = f32::MAX;
    let mut best_angle = 0.0_f32;
    let step = std::f32::consts::FRAC_PI_2 / 8.0;
    for k in 0..8 {
        let ang = k as f32 * step;
        let (s, c) = ang.sin_cos();
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = Vec2::splat(f32::NEG_INFINITY);
        for &p in pts {
            let r = Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c);
            lo = lo.min(r);
            hi = hi.max(r);
        }
        let d = hi - lo;
        let area = d.x * d.y;
        if area < best_area {
            best_area = area;
            best_angle = ang;
        }
    }
    best_angle
}

fn try_shelf_pack(boxes: &[IslandBox], scale: f32, margin: f32, bounds: Vec2) -> Option<Vec<Vec2>> {
    let pad = margin * 0.5;
    let mut cur_x = pad;
    let mut cur_y = pad;
    let mut shelf_h = 0.0_f32;
    let mut out = Vec::with_capacity(boxes.len());
    for b in boxes {
        let w = b.size.x * scale;
        let h = b.size.y * scale;
        if w + margin > bounds.x || h + margin > bounds.y {
            return None;
        }
        if cur_x + w + pad > bounds.x {
            cur_y += shelf_h + margin;
            cur_x = pad;
            shelf_h = 0.0;
        }
        if cur_y + h + pad > bounds.y {
            return None;
        }
        out.push(Vec2::new(cur_x, cur_y));
        cur_x += w + margin;
        shelf_h = shelf_h.max(h);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::mesh_topology::bump_geometry_step;

    fn strip() -> PointTable {
        PointTable {
            positions: vec![
                Vec3::ZERO,
                Vec3::X,
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::Y,
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(2.0, 1.0, 0.0),
            ],
            edges: vec![[0, 1], [1, 2], [3, 4], [4, 5], [0, 3], [1, 4], [2, 5]],
            face_offsets: vec![0, 4, 8],
            face_corners: vec![0, 1, 4, 3, 1, 2, 5, 4],
            ..PointTable::default()
        }
    }

    fn unwrap_corners(pt: &PointTable) -> Vec<Vec3> {
        (0..pt.face_corners.len())
            .map(|c| {
                let unwrap = UvUnwrapMethod::Conformal;
                uv_unwrap(
                    pt,
                    AttrDomainIr::Corner,
                    c,
                    7,
                    0.0,
                    unwrap,
                    |_| true,
                    |_| false,
                )
            })
            .collect()
    }

    fn content_entries() -> usize {
        UV_CACHE.with(|cell| cell.borrow().by_content.len())
    }

    #[test]
    fn unwrap_follows_positions_moved_in_place_and_reuses_unchanged_meshes() {
        UV_CACHE.with(|cell| cell.borrow_mut().by_content.clear());
        let mut pt = strip();
        let first = unwrap_corners(&pt);
        bump_geometry_step();
        assert_eq!(unwrap_corners(&pt), first);
        assert_eq!(content_entries(), 1, "an unchanged mesh reuses the solve");

        for p in &mut pt.positions {
            p.y *= 3.0;
        }
        bump_geometry_step();
        let stretched = unwrap_corners(&pt);
        assert_eq!(content_entries(), 2);
        let fresh = {
            UV_CACHE.with(|cell| cell.borrow_mut().by_content.clear());
            bump_geometry_step();
            unwrap_corners(&strip_scaled())
        };
        assert_eq!(stretched, fresh);
        assert_ne!(stretched, first);
    }

    fn strip_scaled() -> PointTable {
        let mut pt = strip();
        for p in &mut pt.positions {
            p.y *= 3.0;
        }
        pt
    }
}
