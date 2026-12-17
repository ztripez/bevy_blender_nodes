//! 3D Quickhull convex hull mesh construction (`GeometryNodeConvexHull`).

use super::{GeoData, PointTable};
use crate::primitives::{complete_edges, recompute_vertex_normals};
use bevy_math::{DVec3, Vec3};
use std::collections::{HashMap, HashSet, VecDeque};

/// Computes the convex hull mesh of realized components and recurses into inline instances.
#[must_use]
pub fn convex_hull(geo: GeoData) -> GeoData {
    geo.map_inline_geometry(|g| {
        let mut pts = Vec::new();
        for table in g.point_tables() {
            pts.extend_from_slice(&table.positions);
        }
        if let Some(curves) = &g.curves {
            for sp in &curves.splines {
                pts.extend_from_slice(&sp.polyline);
            }
        }
        if pts.is_empty() {
            return GeoData::default();
        }
        GeoData {
            points: convex_hull_points(&pts),
            ..GeoData::default()
        }
    })
}

/// Builds a convex-hull [`PointTable`] from an arbitrary set of 3D positions.
#[must_use]
pub fn convex_hull_points(raw: &[Vec3]) -> PointTable {
    let pts = dedup_positions(raw);
    if pts.is_empty() {
        return PointTable::default();
    }
    if pts.len() == 1 {
        return PointTable {
            positions: vec![pts[0].as_vec3()],
            normals: vec![Vec3::Z],
            ..PointTable::default()
        };
    }

    let Some((a, b, max_d2)) = initial_extreme_pair(&pts) else {
        return PointTable::default();
    };
    if max_d2 <= 1e-12 {
        return PointTable {
            positions: vec![pts[0].as_vec3()],
            normals: vec![Vec3::Z],
            ..PointTable::default()
        };
    }

    let dir = (pts[b] - pts[a]).normalize();
    let Some((c, line_dist)) = furthest_from_line(&pts, pts[a], dir) else {
        return collinear_hull(&pts, pts[a], dir);
    };
    if line_dist <= 1e-6 {
        return collinear_hull(&pts, pts[a], dir);
    }

    let normal = (pts[b] - pts[a]).cross(pts[c] - pts[a]).normalize_or_zero();
    let Some((d, plane_dist)) = furthest_from_plane(&pts, pts[a], normal) else {
        return planar_hull(&pts, pts[a], dir, normal);
    };
    if plane_dist <= 1e-6 || normal.length_squared() <= 1e-12 {
        return planar_hull(&pts, pts[a], dir, normal);
    }

    let scale = max_d2.sqrt().max(1.0);
    let faces = run_quickhull(&pts, [a, b, c, d], scale * 1e-6);
    build_hull_mesh(&pts, &faces, scale)
}

fn dedup_positions(raw: &[Vec3]) -> Vec<DVec3> {
    let mut out: Vec<DVec3> = Vec::new();
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let cell_inv = 1e5_f64;
    for &p in raw {
        if !p.is_finite() {
            continue;
        }
        let dp = p.as_dvec3();
        let key = [
            (dp.x * cell_inv).round() as i64,
            (dp.y * cell_inv).round() as i64,
            (dp.z * cell_inv).round() as i64,
        ];
        let mut dup = false;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&[key[0] + dx, key[1] + dy, key[2] + dz])
                        && bucket
                            .iter()
                            .any(|&idx| out[idx].distance_squared(dp) <= 1e-12)
                    {
                        dup = true;
                        break 'search;
                    }
                }
            }
        }
        if !dup {
            let idx = out.len();
            out.push(dp);
            grid.entry(key).or_default().push(idx);
        }
    }
    out
}

fn initial_extreme_pair(pts: &[DVec3]) -> Option<(usize, usize, f64)> {
    if pts.is_empty() {
        return None;
    }
    let mut cands = [0_usize; 6];
    for (i, &p) in pts.iter().enumerate() {
        if p.x < pts[cands[0]].x {
            cands[0] = i;
        }
        if p.x > pts[cands[1]].x {
            cands[1] = i;
        }
        if p.y < pts[cands[2]].y {
            cands[2] = i;
        }
        if p.y > pts[cands[3]].y {
            cands[3] = i;
        }
        if p.z < pts[cands[4]].z {
            cands[4] = i;
        }
        if p.z > pts[cands[5]].z {
            cands[5] = i;
        }
    }
    let mut best = (0_usize, 0_usize, -1.0_f64);
    for &i in &cands {
        for &j in &cands {
            let d2 = pts[i].distance_squared(pts[j]);
            if d2 > best.2 {
                best = (i, j, d2);
            }
        }
    }
    Some(best)
}

fn furthest_from_line(pts: &[DVec3], origin: DVec3, dir: DVec3) -> Option<(usize, f64)> {
    let mut best_i = None;
    let mut best_d = -1.0_f64;
    for (i, &p) in pts.iter().enumerate() {
        let d = (p - origin).cross(dir).length();
        if d > best_d {
            best_d = d;
            best_i = Some(i);
        }
    }
    best_i.map(|i| (i, best_d))
}

fn furthest_from_plane(pts: &[DVec3], origin: DVec3, normal: DVec3) -> Option<(usize, f64)> {
    if normal.length_squared() <= 1e-24 {
        return None;
    }
    let mut best_i = None;
    let mut best_d = -1.0_f64;
    for (i, &p) in pts.iter().enumerate() {
        let d = (p - origin).dot(normal).abs();
        if d > best_d {
            best_d = d;
            best_i = Some(i);
        }
    }
    best_i.map(|i| (i, best_d))
}

fn collinear_hull(pts: &[DVec3], origin: DVec3, dir: DVec3) -> PointTable {
    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    let mut min_p = pts[0];
    let mut max_p = pts[0];
    for &p in pts {
        let t = (p - origin).dot(dir);
        if t < min_t {
            min_t = t;
            min_p = p;
        }
        if t > max_t {
            max_t = t;
            max_p = p;
        }
    }
    let mut pt = PointTable {
        positions: vec![min_p.as_vec3(), max_p.as_vec3()],
        edges: vec![[0, 1]],
        ..PointTable::default()
    };
    recompute_vertex_normals(&mut pt);
    pt
}

fn planar_hull(pts: &[DVec3], origin: DVec3, u: DVec3, normal: DVec3) -> PointTable {
    let v = normal.cross(u).normalize_or_zero();
    let mut proj: Vec<(f64, f64, usize)> = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let d = p - origin;
            (d.dot(u), d.dot(v), i)
        })
        .collect();
    proj.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let cross2 = |o: (f64, f64, usize), a: (f64, f64, usize), b: (f64, f64, usize)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut lower: Vec<(f64, f64, usize)> = Vec::new();
    for &p in &proj {
        while lower.len() >= 2 && cross2(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<(f64, f64, usize)> = Vec::new();
    for &p in proj.iter().rev() {
        while upper.len() >= 2 && cross2(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    let n = lower.len();
    if n < 3 {
        return collinear_hull(pts, origin, u);
    }
    let mut pt = PointTable {
        positions: lower
            .iter()
            .map(|&(_, _, idx)| pts[idx].as_vec3())
            .collect(),
        face_offsets: vec![0, n as u32],
        face_corners: (0..n as u32).collect(),
        face_materials: vec![0],
        face_smooth: vec![false],
        ..PointTable::default()
    };
    complete_edges(&mut pt);
    recompute_vertex_normals(&mut pt);
    pt
}

struct HullFace {
    verts: [usize; 3],
    neighbors: [usize; 3],
    normal: DVec3,
    offset: f64,
    outside: Vec<usize>,
    alive: bool,
}

impl HullFace {
    fn new(pts: &[DVec3], verts: [usize; 3]) -> Self {
        let a = pts[verts[0]];
        let b = pts[verts[1]];
        let c = pts[verts[2]];
        let normal = (b - a).cross(c - a).normalize_or_zero();
        let offset = normal.dot(a);
        Self {
            verts,
            neighbors: [usize::MAX; 3],
            normal,
            offset,
            outside: Vec::new(),
            alive: true,
        }
    }

    fn signed_dist(&self, p: DVec3) -> f64 {
        self.normal.dot(p) - self.offset
    }
}

fn run_quickhull(pts: &[DVec3], seed: [usize; 4], eps: f64) -> Vec<[usize; 3]> {
    let [a, mut b, mut c, d] = seed;
    let n0 = (pts[b] - pts[a]).cross(pts[c] - pts[a]);
    if n0.dot(pts[d] - pts[a]) > 0.0 {
        std::mem::swap(&mut b, &mut c);
    }
    let mut faces = vec![
        HullFace::new(pts, [a, b, c]),
        HullFace::new(pts, [a, c, d]),
        HullFace::new(pts, [b, d, c]),
        HullFace::new(pts, [a, d, b]),
    ];
    link_all_faces(&mut faces);

    let seed_set = [a, b, c, d];
    for i in 0..pts.len() {
        if seed_set.contains(&i) {
            continue;
        }
        assign_point_to_faces(pts, &mut faces, i, 0..4, eps);
    }

    while let Some((face_idx, eye)) = pick_furthest_outside(pts, &faces) {
        let visible = collect_visible_faces(&faces, face_idx, pts[eye], eps);
        let Some(horizon) = build_horizon_loop(&faces, &visible) else {
            break;
        };
        let mut orphans = Vec::new();
        for &vf in &visible {
            faces[vf].alive = false;
            orphans.extend(faces[vf].outside.drain(..));
        }
        let first_new = faces.len();
        for &(u, v, twin, twin_edge) in &horizon {
            let nf_idx = faces.len();
            let mut nf = HullFace::new(pts, [u, v, eye]);
            nf.neighbors[0] = twin;
            faces[twin].neighbors[twin_edge] = nf_idx;
            faces.push(nf);
        }
        let new_count = horizon.len();
        for k in 0..new_count {
            let prev = first_new + (k + new_count - 1) % new_count;
            let next = first_new + (k + 1) % new_count;
            faces[first_new + k].neighbors[1] = next;
            faces[first_new + k].neighbors[2] = prev;
        }
        let total_faces = faces.len();
        for p_idx in orphans {
            if p_idx != eye {
                assign_point_to_faces(pts, &mut faces, p_idx, first_new..total_faces, eps);
            }
        }
    }

    faces
        .into_iter()
        .filter(|f| f.alive)
        .map(|f| f.verts)
        .collect()
}

fn link_all_faces(faces: &mut [HullFace]) {
    let mut edge_owner: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for e in 0..3 {
            edge_owner.insert((f.verts[e], f.verts[(e + 1) % 3]), (fi, e));
        }
    }
    for fi in 0..faces.len() {
        for e in 0..3 {
            let key = (faces[fi].verts[(e + 1) % 3], faces[fi].verts[e]);
            if let Some(&(ni, _)) = edge_owner.get(&key) {
                faces[fi].neighbors[e] = ni;
            }
        }
    }
}

fn assign_point_to_faces(
    pts: &[DVec3],
    faces: &mut [HullFace],
    p_idx: usize,
    range: std::ops::Range<usize>,
    eps: f64,
) {
    let p = pts[p_idx];
    let mut best_f = None;
    let mut best_d = eps;
    for fi in range {
        if !faces[fi].alive {
            continue;
        }
        let d = faces[fi].signed_dist(p);
        if d > best_d {
            best_d = d;
            best_f = Some(fi);
        }
    }
    if let Some(fi) = best_f {
        faces[fi].outside.push(p_idx);
    }
}

fn pick_furthest_outside(pts: &[DVec3], faces: &[HullFace]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, f64)> = None;
    for (fi, f) in faces.iter().enumerate() {
        if !f.alive || f.outside.is_empty() {
            continue;
        }
        for &p_idx in &f.outside {
            let d = f.signed_dist(pts[p_idx]);
            if best.is_none_or(|(_, _, bd)| d > bd) {
                best = Some((fi, p_idx, d));
            }
        }
    }
    best.map(|(fi, p, _)| (fi, p))
}

fn collect_visible_faces(faces: &[HullFace], start: usize, eye: DVec3, eps: f64) -> HashSet<usize> {
    let mut visible = HashSet::new();
    let mut queue = VecDeque::new();
    visible.insert(start);
    queue.push_back(start);
    while let Some(fi) = queue.pop_front() {
        for &ni in &faces[fi].neighbors {
            if ni < faces.len()
                && faces[ni].alive
                && !visible.contains(&ni)
                && faces[ni].signed_dist(eye) > eps
            {
                visible.insert(ni);
                queue.push_back(ni);
            }
        }
    }
    visible
}

fn build_horizon_loop(
    faces: &[HullFace],
    visible: &HashSet<usize>,
) -> Option<Vec<(usize, usize, usize, usize)>> {
    let mut next_edge: HashMap<usize, (usize, usize, usize)> = HashMap::new();
    for &fi in visible {
        let f = &faces[fi];
        for e in 0..3 {
            let ni = f.neighbors[e];
            if ni < faces.len() && !visible.contains(&ni) {
                let u = f.verts[e];
                let v = f.verts[(e + 1) % 3];
                let twin_edge = (0..3)
                    .find(|&te| faces[ni].verts[te] == v && faces[ni].verts[(te + 1) % 3] == u)?;
                next_edge.insert(u, (v, ni, twin_edge));
            }
        }
    }
    let &start = next_edge.keys().min()?;
    let mut ordered = Vec::with_capacity(next_edge.len());
    let mut cur = start;
    for _ in 0..next_edge.len() {
        let &(v, ni, te) = next_edge.get(&cur)?;
        ordered.push((cur, v, ni, te));
        cur = v;
        if cur == start {
            break;
        }
    }
    (ordered.len() == next_edge.len() && cur == start).then_some(ordered)
}

fn build_hull_mesh(pts: &[DVec3], tris: &[[usize; 3]], scale: f64) -> PointTable {
    if tris.is_empty() {
        return PointTable::default();
    }
    let polys = merge_coplanar_tris(pts, tris, scale);
    let mut remap: HashMap<usize, u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut face_offsets = vec![0_u32];
    let mut face_corners = Vec::new();
    for poly in polys {
        if poly.len() < 3 {
            continue;
        }
        for v in poly {
            let next_id = positions.len() as u32;
            let mapped = *remap.entry(v).or_insert_with(|| {
                positions.push(pts[v].as_vec3());
                next_id
            });
            face_corners.push(mapped);
        }
        face_offsets.push(face_corners.len() as u32);
    }
    let fc = face_offsets.len().saturating_sub(1);
    let mut pt = PointTable {
        positions,
        face_offsets: if fc > 0 { face_offsets } else { Vec::new() },
        face_corners,
        face_materials: vec![0; fc],
        face_smooth: vec![false; fc],
        ..PointTable::default()
    };
    complete_edges(&mut pt);
    recompute_vertex_normals(&mut pt);
    pt
}

fn merge_coplanar_tris(pts: &[DVec3], tris: &[[usize; 3]], scale: f64) -> Vec<Vec<usize>> {
    let mut edge_to_tri: HashMap<(usize, usize), usize> = HashMap::new();
    let mut normals = Vec::with_capacity(tris.len());
    let mut offsets = Vec::with_capacity(tris.len());
    for (ti, t) in tris.iter().enumerate() {
        let n = (pts[t[1]] - pts[t[0]])
            .cross(pts[t[2]] - pts[t[0]])
            .normalize_or_zero();
        normals.push(n);
        offsets.push(n.dot(pts[t[0]]));
        for e in 0..3 {
            edge_to_tri.insert((t[e], t[(e + 1) % 3]), ti);
        }
    }
    let mut visited = vec![false; tris.len()];
    let mut polys = Vec::new();
    for start in 0..tris.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut group = vec![start];
        let mut queue = VecDeque::from([start]);
        let n0 = normals[start];
        let off0 = offsets[start];
        while let Some(ti) = queue.pop_front() {
            for e in 0..3 {
                let rev = (tris[ti][(e + 1) % 3], tris[ti][e]);
                if let Some(&ni) = edge_to_tri.get(&rev)
                    && !visited[ni]
                    && n0.dot(normals[ni]) > 1.0 - 1e-6
                    && (off0 - offsets[ni]).abs() < 1e-5 * scale
                {
                    visited[ni] = true;
                    group.push(ni);
                    queue.push_back(ni);
                }
            }
        }
        if group.len() == 1 {
            polys.push(tris[start].to_vec());
            continue;
        }
        let group_set: HashSet<usize> = group.iter().copied().collect();
        let mut next_vert: HashMap<usize, usize> = HashMap::new();
        for &ti in &group {
            for e in 0..3 {
                let u = tris[ti][e];
                let v = tris[ti][(e + 1) % 3];
                let is_internal = edge_to_tri
                    .get(&(v, u))
                    .is_some_and(|ni| group_set.contains(ni));
                if !is_internal {
                    next_vert.insert(u, v);
                }
            }
        }
        if let Some(&first) = next_vert.keys().min() {
            let mut ring = Vec::with_capacity(next_vert.len());
            let mut cur = first;
            for _ in 0..next_vert.len() {
                ring.push(cur);
                let Some(&nv) = next_vert.get(&cur) else {
                    break;
                };
                cur = nv;
                if cur == first {
                    break;
                }
            }
            if ring.len() == next_vert.len() && cur == first {
                polys.push(ring);
                continue;
            }
        }
        for &ti in &group {
            polys.push(tris[ti].to_vec());
        }
    }
    polys
}
