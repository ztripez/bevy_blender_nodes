//! 3D Quickhull convex hull mesh construction (`GeometryNodeConvexHull`).

use super::{GeoData, PointTable};
use crate::primitives::{complete_edges, recompute_vertex_normals};
use bevy_math::{DVec3, Vec3};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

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
        let mut hull = convex_hull_points(&pts);
        match g.mesh_points() {
            Some(mesh) => carry_mesh_layout(mesh, &mut hull),
            None => hull.ensure_default_slot(),
        }
        GeoData {
            points: hull,
            ..GeoData::default()
        }
    })
}

/// Blender builds the hull from the input mesh as a template
/// (`BKE_mesh_new_nomain_from_template`): it has the material slots and every attribute of the
/// mesh, and its UV map, on the same domains with default values.
fn carry_mesh_layout(mesh: &PointTable, hull: &mut PointTable) {
    for ((domain, name), column) in &mesh.attributes {
        let len = hull.domain_len(*domain);
        hull.attributes
            .entry((*domain, name.clone()))
            .or_insert_with(|| column.zeros_like(len));
    }
    hull.material_slots.clone_from(&mesh.material_slots);
    if !mesh.corner_uvs.is_empty() {
        hull.corner_uvs = vec![[0.0; 2]; hull.face_corners.len()];
    }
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
    let Some((_, plane_dist)) = furthest_from_plane(&pts, pts[a], normal) else {
        return planar_hull(&pts, pts[a], dir, normal);
    };
    if plane_dist <= 1e-6 || normal.length_squared() <= 1e-12 {
        return planar_hull(&pts, pts[a], dir, normal);
    }

    lattice_hull(raw).unwrap_or_else(|| planar_hull(&pts, pts[a], dir, normal))
}

/// Blender's hull (Bullet's `btConvexHullComputer`) is exact on an integer lattice: each axis
/// spans 10216 steps of its range about the bounds' centre, truncated towards zero. Points in
/// one cell are one point, and faces are the exactly coplanar triangles merged. The output keeps
/// the original positions. `None` when the lattice points are coplanar.
fn lattice_hull(raw: &[Vec3]) -> Option<PointTable> {
    let finite: Vec<Vec3> = raw.iter().copied().filter(|p| p.is_finite()).collect();
    let (min, max) = finite
        .iter()
        .fold((Vec3::splat(1e30), Vec3::splat(-1e30)), |(lo, hi), &p| {
            (lo.min(p), hi.max(p))
        });
    let step = (max - min) * (1.0 / 10216.0);
    let inv = Vec3::select(step.cmpne(Vec3::ZERO), step.recip(), Vec3::ZERO);
    let center = (min + max) * 0.5;
    let mut cells = HashMap::new();
    let (mut lattice, mut original) = (Vec::new(), Vec::new());
    for &p in &finite {
        let q = ((p - center) * inv).trunc().as_dvec3();
        let key = [q.x as i64, q.y as i64, q.z as i64];
        if cells.insert(key, lattice.len()).is_none() {
            lattice.push(q);
            original.push(p.as_dvec3());
        }
    }
    let (a, b, _) = initial_extreme_pair(&lattice)?;
    let dir = (lattice[b] - lattice[a]).normalize();
    let (c, _) = furthest_from_line(&lattice, lattice[a], dir)?;
    let normal = (lattice[b] - lattice[a]).cross(lattice[c] - lattice[a]);
    let d = (0..lattice.len()).max_by(|&i, &j| {
        let side = |k: usize| normal.dot(lattice[k] - lattice[a]).abs();
        side(i).total_cmp(&side(j))
    })?;
    if normal.dot(lattice[d] - lattice[a]) == 0.0 {
        return None;
    }
    let faces = run_quickhull(&lattice, [a, b, c, d]);
    Some(build_hull_mesh(&lattice, &original, &faces))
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
    /// Unit normal, for ranking distances between faces.
    normal: DVec3,
    offset: f64,
    /// Unnormalised normal: exact on lattice points, for the side tests.
    exact: DVec3,
    origin: DVec3,
    outside: Vec<usize>,
    alive: bool,
}

impl HullFace {
    fn new(pts: &[DVec3], verts: [usize; 3]) -> Self {
        let a = pts[verts[0]];
        let b = pts[verts[1]];
        let c = pts[verts[2]];
        let exact = (b - a).cross(c - a);
        let normal = exact.normalize_or_zero();
        let offset = normal.dot(a);
        Self {
            verts,
            neighbors: [usize::MAX; 3],
            normal,
            offset,
            exact,
            origin: a,
            outside: Vec::new(),
            alive: true,
        }
    }

    fn signed_dist(&self, p: DVec3) -> f64 {
        self.normal.dot(p) - self.offset
    }

    /// Whether `p` is strictly in front of the face's plane, exactly for lattice points.
    fn sees(&self, p: DVec3) -> bool {
        self.exact.dot(p - self.origin) > 0.0
    }
}

fn run_quickhull(pts: &[DVec3], seed: [usize; 4]) -> Vec<[usize; 3]> {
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
        assign_point_to_faces(pts, &mut faces, i, 0..4);
    }

    while let Some((face_idx, eye)) = pick_furthest_outside(pts, &faces) {
        let visible = collect_visible_faces(&faces, face_idx, pts[eye]);
        let Some(horizon) = build_horizon_loop(&faces, &visible) else {
            break;
        };
        let mut orphans = Vec::new();
        for &vf in &visible {
            faces[vf].alive = false;
            orphans.append(&mut faces[vf].outside);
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
                assign_point_to_faces(pts, &mut faces, p_idx, first_new..total_faces);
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
    for face in faces.iter_mut() {
        for e in 0..3 {
            let key = (face.verts[(e + 1) % 3], face.verts[e]);
            if let Some(&(ni, _)) = edge_owner.get(&key) {
                face.neighbors[e] = ni;
            }
        }
    }
}

fn assign_point_to_faces(
    pts: &[DVec3],
    faces: &mut [HullFace],
    p_idx: usize,
    range: std::ops::Range<usize>,
) {
    let p = pts[p_idx];
    let mut best_f = None;
    let mut best_d = 0.0;
    for fi in range {
        if !faces[fi].alive || !faces[fi].sees(p) {
            continue;
        }
        let d = faces[fi].signed_dist(p);
        if best_f.is_none() || d > best_d {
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

/// Faces seen from `eye`, ordered so that the orphaned points are reassigned in a fixed order.
fn collect_visible_faces(faces: &[HullFace], start: usize, eye: DVec3) -> BTreeSet<usize> {
    let mut visible = BTreeSet::new();
    let mut queue = VecDeque::new();
    visible.insert(start);
    queue.push_back(start);
    while let Some(fi) = queue.pop_front() {
        for &ni in &faces[fi].neighbors {
            if ni < faces.len() && faces[ni].alive && !visible.contains(&ni) && faces[ni].sees(eye)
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
    visible: &BTreeSet<usize>,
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

/// Hull faces over lattice points `pts`, placed at `original` positions.
fn build_hull_mesh(pts: &[DVec3], original: &[DVec3], tris: &[[usize; 3]]) -> PointTable {
    if tris.is_empty() {
        return PointTable::default();
    }
    let polys = merge_coplanar_tris(pts, tris);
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
                positions.push(original[v].as_vec3());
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

/// Merges triangles that are exactly coplanar on the lattice into polygons.
fn merge_coplanar_tris(pts: &[DVec3], tris: &[[usize; 3]]) -> Vec<Vec<usize>> {
    let mut edge_to_tri: HashMap<(usize, usize), usize> = HashMap::new();
    let mut normals = Vec::with_capacity(tris.len());
    for (ti, t) in tris.iter().enumerate() {
        normals.push((pts[t[1]] - pts[t[0]]).cross(pts[t[2]] - pts[t[0]]));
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
        let origin = pts[tris[start][0]];
        // Exact for lattice points: the products stay below 2^53.
        let on_plane = |t: &[usize; 3]| t.iter().all(|&v| n0.dot(pts[v] - origin) == 0.0);
        while let Some(ti) = queue.pop_front() {
            for e in 0..3 {
                let rev = (tris[ti][(e + 1) % 3], tris[ti][e]);
                if let Some(&ni) = edge_to_tri.get(&rev)
                    && !visited[ni]
                    && n0.dot(normals[ni]) > 0.0
                    && on_plane(&tris[ni])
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

#[cfg(test)]
mod tests {
    use super::super::{AttrColumn, AttrDomainIr};
    use super::*;
    use crate::domain::AttributeMap;

    /// Blender's hull of a mesh keeps the mesh's attributes and UV map, set to their defaults.
    #[test]
    fn hull_of_a_mesh_keeps_its_attribute_layout_at_defaults() {
        let cube = crate::primitives::mesh_cube(Vec3::ONE, 2, 2, 2);
        let mut mesh = cube.points.clone();
        let corners = mesh.face_corners.len();
        mesh.corner_uvs = vec![[0.5; 2]; corners];
        mesh.attributes.insert(
            (AttrDomainIr::Point, "weight".to_string()),
            AttrColumn::Float(vec![1.0; mesh.positions.len()]),
        );
        let hull = convex_hull(GeoData {
            points: mesh,
            ..GeoData::default()
        })
        .points;
        assert_eq!(hull.positions.len(), 8);
        assert_eq!(hull.corner_uvs, vec![[0.0; 2]; 24]);
        let weight = hull.attributes.column(AttrDomainIr::Point, "weight");
        assert_eq!(weight, Some(&AttrColumn::Float(vec![0.0; 8])));
    }

    /// Points mirrored in X on a 1/64 lattice, like Suzanne's: many hull distances tie.
    fn mirrored_lattice(count: usize) -> Vec<Vec3> {
        let mut state = 0x2545_f491_u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from(u8::try_from(state >> 25).unwrap_or_default()) / 64.0 - 1.0
        };
        let mut points = Vec::with_capacity(count * 2);
        for _ in 0..count {
            let p = Vec3::new(next(), next(), next());
            points.extend([p, p * Vec3::new(-1.0, 1.0, 1.0)]);
        }
        points
    }

    /// The hull is a function of its input, so an evaluation that rebuilds it
    /// matches the full evaluation.
    #[test]
    fn hull_topology_is_deterministic() {
        let points = mirrored_lattice(250);
        let first = convex_hull_points(&points);
        for _ in 0..8 {
            let again = convex_hull_points(&points);
            assert_eq!(again.positions, first.positions);
            assert_eq!(again.face_offsets, first.face_offsets);
            assert_eq!(again.face_corners, first.face_corners);
        }
    }
}
