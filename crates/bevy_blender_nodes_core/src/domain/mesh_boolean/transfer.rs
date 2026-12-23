//! Build the output [`PointTable`] from the merged Manifold result and map attributes from the
//! joined input, as Blender's `meshgl_to_mesh` and `OutToInMaps` do.

use super::{
    MeshOffsets,
    assemble::{MeshAssembly, assemble},
};
use crate::domain::{AttrColumn, AttrValue, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Mat4, Quat, Vec2, Vec3, Vec4};
use manifold_rust::types::MeshGL;
use std::collections::HashMap;

/// Output-to-input element maps (`None` where no input element corresponds).
struct Maps {
    face: Vec<usize>,
    vert: Vec<Option<usize>>,
    corner: Vec<Option<usize>>,
    edge: Vec<Option<usize>>,
}

/// Face corner range of `face` in `table`.
fn face_range(table: &PointTable, face: usize) -> std::ops::Range<usize> {
    table.face_offsets[face] as usize..table.face_offsets[face + 1] as usize
}

/// Edge index of each corner (the edge from the corner's vertex to the next corner's vertex).
fn corner_edges(table: &PointTable) -> Vec<usize> {
    let lookup: HashMap<(u32, u32), usize> = table
        .edges
        .iter()
        .enumerate()
        .map(|(i, &[a, b])| ((a.min(b), a.max(b)), i))
        .collect();
    let mut out = vec![usize::MAX; table.face_corners.len()];
    for face in 0..table.face_count() {
        let range = face_range(table, face);
        let n = range.len();
        for (k, c) in range.clone().enumerate() {
            let a = table.face_corners[c];
            let b = table.face_corners[range.start + (k + 1) % n];
            out[c] = lookup
                .get(&(a.min(b), a.max(b)))
                .copied()
                .unwrap_or(usize::MAX);
        }
    }
    out
}

pub(super) fn meshgl_to_table(
    mgl: &MeshGL,
    joined: &PointTable,
    offsets: &MeshOffsets,
    intersecting_edges: Option<&str>,
) -> PointTable {
    let mut out = PointTable::default();
    if mgl.vert_properties.is_empty() || mgl.tri_verts.is_empty() {
        if let Some(name) = intersecting_edges {
            out.attributes.insert(
                (AttrDomainIr::Edge, name.to_owned()),
                AttrColumn::Bool(Vec::new()),
            );
        }
        return out;
    }
    let MeshAssembly { positions, faces } = assemble(mgl, offsets);
    out.normals = vec![Vec3::Z; positions.len()];
    out.positions = positions;
    out.face_offsets.push(0);
    for face in &faces {
        out.face_corners.extend_from_slice(&face.verts);
        out.face_offsets.push(out.face_corners.len() as u32);
    }
    crate::primitives::complete_edges(&mut out);
    let in_corner_edges = corner_edges(joined);
    let out_corner_edges = corner_edges(&out);
    let mut maps = Maps {
        face: faces.iter().map(|f| f.face_id).collect(),
        vert: Vec::new(),
        corner: Vec::new(),
        edge: Vec::new(),
    };
    maps.vert = vertex_map(&out, joined, &maps.face);
    maps.corner = corner_map(&out, joined, &maps);
    maps.edge = edge_map(
        &out,
        joined,
        offsets,
        &maps,
        &in_corner_edges,
        &out_corner_edges,
    );
    copy_domain_attributes(&mut out, joined, &maps);
    interpolate_corner_attributes(&mut out, joined, &maps);
    if let Some(name) = intersecting_edges {
        let flags = intersecting_edge_flags(&out, &out_corner_edges, &maps.face, offsets);
        out.attributes.insert(
            (AttrDomainIr::Edge, name.to_owned()),
            AttrColumn::Bool(flags),
        );
    }
    crate::primitives::recompute_vertex_normals(&mut out);
    out
}

/// Each output vertex maps to the first vertex at exactly the same position on its input face.
fn vertex_map(out: &PointTable, joined: &PointTable, face_map: &[usize]) -> Vec<Option<usize>> {
    let mut map = vec![None; out.len()];
    for (out_face, &in_face) in face_map.iter().enumerate() {
        let in_verts = &joined.face_corners[face_range(joined, in_face)];
        for &out_v in &out.face_corners[face_range(out, out_face)] {
            let out_v = out_v as usize;
            if map[out_v].is_some() {
                continue;
            }
            let pos = out.positions[out_v];
            map[out_v] = in_verts
                .iter()
                .find(|&&in_v| joined.positions[in_v as usize] == pos)
                .map(|&in_v| in_v as usize);
        }
    }
    map
}

fn corner_map(out: &PointTable, joined: &PointTable, maps: &Maps) -> Vec<Option<usize>> {
    let mut map = vec![None; out.face_corners.len()];
    for (out_face, &in_face) in maps.face.iter().enumerate() {
        let in_range = face_range(joined, in_face);
        for out_c in face_range(out, out_face) {
            let Some(in_v) = maps.vert[out.face_corners[out_c] as usize] else {
                continue;
            };
            map[out_c] = joined.face_corners[in_range.clone()]
                .iter()
                .position(|&v| v as usize == in_v)
                .map(|k| in_range.start + k);
        }
    }
    map
}

fn same_dir(p1: Vec3, p2: Vec3, q1: Vec3, q2: Vec3) -> bool {
    let (p, q) = (p1 - p2, q1 - q2);
    let pq = p.length() * q.length();
    if pq == 0.0 {
        return true;
    }
    ((p.dot(q) / pq).abs() - 1.0).abs() <= 1e-5
}

fn oriented(edge: [u32; 2], first: usize) -> [usize; 2] {
    let [a, b] = edge.map(|v| v as usize);
    if a == first { [a, b] } else { [b, a] }
}

/// Blender's `ensure_edge_map`: an output edge maps to the input edge of its input face that
/// starts at the same corner and either ends at the same vertex or runs the same way.
fn edge_map(
    out: &PointTable,
    joined: &PointTable,
    offsets: &MeshOffsets,
    maps: &Maps,
    in_corner_edges: &[usize],
    out_corner_edges: &[usize],
) -> Vec<Option<usize>> {
    let mut map = vec![None; out.edges.len()];
    let vm = |v: usize| maps.vert[v];
    for (out_face, &in_face) in maps.face.iter().enumerate() {
        let in_range = face_range(joined, in_face);
        let in_verts = offsets.vertex_range_for_face(in_face);
        for out_c in face_range(out, out_face) {
            let Some(in_c) = maps.corner[out_c] else {
                continue;
            };
            let out_e = out_corner_edges[out_c];
            let in_e = in_corner_edges[in_c];
            if out_e >= map.len() || map[out_e].is_some() || in_e >= joined.edges.len() {
                continue;
            }
            let out_v = out.face_corners[out_c] as usize;
            let in_v = joined.face_corners[in_c] as usize;
            let out_ev = oriented(out.edges[out_e], out_v);
            let in_ev = oriented(joined.edges[in_e], in_v);
            let end = vm(out_ev[1]);
            let opos = |e: [usize; 2]| (out.positions[e[0]], out.positions[e[1]]);
            let ipos = |e: [usize; 2]| (joined.positions[e[0]], joined.positions[e[1]]);
            let dir = |a: [usize; 2], b: [usize; 2]| {
                let ((p1, p2), (q1, q2)) = (opos(a), ipos(b));
                same_dir(p1, p2, q1, q2)
            };
            let mut rep = (end == Some(in_ev[1])
                || (end.is_none_or(|v| !in_verts.contains(&v)) && dir(out_ev, in_ev)))
            .then_some(in_e);
            if rep.is_none() {
                // The output face may wind opposite to the input face.
                let n = in_range.len();
                let in_c_prev = in_range.start + (in_c - in_range.start + n - 1) % n;
                let in_e_prev = in_corner_edges[in_c_prev];
                if in_e_prev < joined.edges.len() {
                    let prev_v = joined.face_corners[in_c_prev] as usize;
                    let prev_ev = oriented(joined.edges[in_e_prev], prev_v);
                    if vm(out_ev[0]) == Some(prev_ev[1])
                        && (end == Some(prev_ev[0]) || (end.is_none() && dir(out_ev, prev_ev)))
                    {
                        rep = Some(in_e_prev);
                    }
                }
            }
            if rep.is_some() {
                map[out_e] = rep;
            }
        }
    }
    map
}

fn gather(col: &AttrColumn, map: &[Option<usize>]) -> AttrColumn {
    let indices: Vec<usize> = map.iter().map(|m| m.unwrap_or(usize::MAX)).collect();
    col.gather(&indices)
}

/// Point, edge and face attributes are copied through the maps; unmapped elements get zero.
fn copy_domain_attributes(out: &mut PointTable, joined: &PointTable, maps: &Maps) {
    let face_map: Vec<Option<usize>> = maps.face.iter().map(|&f| Some(f)).collect();
    for ((domain, name), col) in &joined.attributes {
        let map = match domain {
            AttrDomainIr::Point => &maps.vert,
            AttrDomainIr::Edge => &maps.edge,
            AttrDomainIr::Face => &face_map,
            _ => continue,
        };
        out.attributes
            .insert((*domain, name.clone()), gather(col, map));
    }
    out.face_materials = maps
        .face
        .iter()
        .map(|&f| joined.face_materials.get(f).copied().unwrap_or(0))
        .collect();
    out.face_smooth = maps
        .face
        .iter()
        .map(|&f| joined.face_smooth.get(f).copied().unwrap_or(false))
        .collect();
}

/// Blender's `interp_weights_poly_v2` (mean value coordinates).
fn interp_weights_poly(v: &[Vec2], co: Vec2) -> Vec<f32> {
    const EPS: f32 = 1e-5;
    let n = v.len();
    let mut w = vec![0.0_f32; n];
    let dir = |a: Vec2| {
        let d = a - co;
        (d, d.length())
    };
    let half_tan = |c: (Vec2, f32), nx: (Vec2, f32)| {
        let area = c.0.perp_dot(nx.0);
        if area != 0.0 {
            let r = (c.1 * nx.1 - c.0.dot(nx.0)) / area;
            if r.is_finite() {
                return r;
            }
        }
        0.0
    };
    let (mut i_curr, mut i_next) = (n - 1, 0);
    let mut d_curr = dir(v[n - 2]);
    let mut d_next = dir(v[n - 1]);
    let mut ht_prev = half_tan(d_curr, d_next);
    let mut total = 0.0;
    let mut hit: Option<bool> = None;
    while i_next < n {
        if d_next.1 < EPS {
            hit = Some(true);
            break;
        }
        if dist_sq_to_segment(co, v[i_curr], v[i_next]) < EPS * EPS {
            hit = Some(false);
            break;
        }
        d_curr = d_next;
        d_next = dir(v[i_next]);
        let ht = half_tan(d_curr, d_next);
        w[i_curr] = (ht_prev + ht) / d_curr.1;
        total += w[i_curr];
        i_curr = i_next;
        i_next += 1;
        ht_prev = ht;
    }
    match hit {
        Some(true) => {
            w.fill(0.0);
            w[i_curr] = 1.0;
        }
        Some(false) => {
            w.fill(0.0);
            let fac = line_point_factor(co, v[i_curr], v[i_next]).clamp(0.0, 1.0);
            w[i_curr] = 1.0 - fac;
            w[i_next] = fac;
        }
        None if total != 0.0 => w.iter_mut().for_each(|x| *x /= total),
        None => {}
    }
    w
}

fn line_point_factor(p: Vec2, l1: Vec2, l2: Vec2) -> f32 {
    let u = l2 - l1;
    let dot = u.dot(u);
    if dot == 0.0 { 0.0 } else { u.dot(p - l1) / dot }
}

fn dist_sq_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let t = line_point_factor(p, a, b).clamp(0.0, 1.0);
    p.distance_squared(a + (b - a) * t)
}

/// Blender's `ortho_basis_v3v3_v3`, the 2D frame of `axis_dominant_v3_to_m3`.
fn face_frame(n: Vec3) -> (Vec3, Vec3) {
    let f = n.x * n.x + n.y * n.y;
    if f > f32::EPSILON {
        let d = 1.0 / f.sqrt();
        let n1 = Vec3::new(n.y * d, -n.x * d, 0.0);
        let n2 = Vec3::new(-n.z * n1.y, n.z * n1.x, n.x * n1.y - n.y * n1.x);
        (n1, n2)
    } else {
        let n1 = Vec3::new(if n.z < 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0);
        (n1, Vec3::Y)
    }
}

/// Weighted mix with Blender's default mixers.
fn mix_value(col: &AttrColumn, weights: &[(usize, f32)]) -> AttrValue {
    let sum = |f: &dyn Fn(usize) -> Vec4| {
        weights
            .iter()
            .fold(Vec4::ZERO, |acc, &(i, w)| acc + f(i) * w)
    };
    match col {
        AttrColumn::Float(v) => AttrValue::Float(sum(&|i| Vec4::splat(v[i])).x),
        AttrColumn::Int(v) => AttrValue::Int(sum(&|i| Vec4::splat(v[i] as f32)).x.round() as i32),
        AttrColumn::Bool(v) => {
            AttrValue::Bool(sum(&|i| Vec4::splat(f32::from(u8::from(v[i])))).x >= 0.5)
        }
        AttrColumn::Vec3(v) => AttrValue::Vec3(sum(&|i| v[i].extend(0.0)).truncate()),
        AttrColumn::Color(v) => AttrValue::Color(sum(&|i| Vec4::from_array(v[i])).to_array()),
        AttrColumn::Quat(v) => {
            AttrValue::Quat(Quat::from_vec4(sum(&|i| Vec4::from(v[i]))).normalize())
        }
        AttrColumn::Mat4(v) => {
            let cols: [Vec4; 4] = std::array::from_fn(|c| sum(&|i| v[i].col(c)));
            AttrValue::Mat4(Mat4::from_cols(cols[0], cols[1], cols[2], cols[3]))
        }
    }
}

fn set_value(col: &mut AttrColumn, i: usize, value: AttrValue) {
    match col {
        AttrColumn::Float(v) => v[i] = value.as_f32(),
        AttrColumn::Int(v) => v[i] = value.as_i32(),
        AttrColumn::Bool(v) => v[i] = value.as_bool(),
        AttrColumn::Vec3(v) => v[i] = value.as_vec3(),
        AttrColumn::Color(v) => {
            if let AttrValue::Color(c) = value {
                v[i] = c;
            }
        }
        AttrColumn::Quat(v) => v[i] = value.as_quat(),
        AttrColumn::Mat4(v) => v[i] = value.as_mat4(),
    }
}

/// Mean-value weights of each unmapped output corner of `out_face` over its input face.
fn corner_weights(
    out: &PointTable,
    joined: &PointTable,
    out_face: usize,
    in_face: usize,
) -> Vec<Vec<(usize, f32)>> {
    let in_range = face_range(joined, in_face);
    let in_verts = &joined.face_corners[in_range.clone()];
    let normal = crate::primitives::polygon_normal(&joined.positions, in_verts);
    let (n1, n2) = face_frame(normal);
    let to_2d = |p: Vec3| Vec2::new(n1.dot(p), n2.dot(p));
    let cos: Vec<Vec2> = in_verts
        .iter()
        .map(|&v| to_2d(joined.positions[v as usize]))
        .collect();
    face_range(out, out_face)
        .map(|out_c| {
            let co = to_2d(out.positions[out.face_corners[out_c] as usize]);
            interp_weights_poly(&cos, co)
                .into_iter()
                .enumerate()
                .map(|(k, w)| (in_range.start + k, w))
                .collect()
        })
        .collect()
}

/// Corner attributes (and the primary UV map) are copied for mapped corners and interpolated
/// over the input face for new ones.
fn interpolate_corner_attributes(out: &mut PointTable, joined: &PointTable, maps: &Maps) {
    let n_corners = out.face_corners.len();
    let mut columns: Vec<(String, AttrColumn, AttrColumn)> = joined
        .attributes
        .iter()
        .filter(|((domain, _), _)| *domain == AttrDomainIr::Corner)
        .map(|((_, name), col)| (name.clone(), col.clone(), col.zeros_like(n_corners)))
        .collect();
    let uvs = (!joined.corner_uvs.is_empty()).then(|| {
        let src: Vec<Vec3> = joined
            .corner_uvs
            .iter()
            .map(|uv| Vec3::new(uv[0], uv[1], 0.0))
            .collect();
        AttrColumn::Vec3(src)
    });
    let mut uv_out = uvs.as_ref().map(|c| c.zeros_like(n_corners));
    if columns.is_empty() && uvs.is_none() {
        return;
    }
    for (out_face, &in_face) in maps.face.iter().enumerate() {
        let range = face_range(out, out_face);
        let needs_weights = range.clone().any(|c| maps.corner[c].is_none());
        let weights = if needs_weights {
            corner_weights(out, joined, out_face, in_face)
        } else {
            Vec::new()
        };
        for (k, out_c) in range.enumerate() {
            let single;
            let w: &[(usize, f32)] = if let Some(in_c) = maps.corner[out_c] {
                single = [(in_c, 1.0)];
                &single
            } else {
                &weights[k]
            };
            for (_, src, dst) in &mut columns {
                let value = if w.len() == 1 {
                    src.get(w[0].0)
                } else {
                    mix_value(src, w)
                };
                set_value(dst, out_c, value);
            }
            if let (Some(src), Some(dst)) = (&uvs, &mut uv_out) {
                let value = if w.len() == 1 {
                    src.get(w[0].0)
                } else {
                    mix_value(src, w)
                };
                set_value(dst, out_c, value);
            }
        }
    }
    for (name, _, dst) in columns {
        out.attributes.insert((AttrDomainIr::Corner, name), dst);
    }
    if let Some(AttrColumn::Vec3(uv)) = uv_out {
        out.corner_uvs = uv.iter().map(|p| [p.x, p.y]).collect();
    }
}

/// Edges between faces that come from different operands.
fn intersecting_edge_flags(
    out: &PointTable,
    out_corner_edges: &[usize],
    face_map: &[usize],
    offsets: &MeshOffsets,
) -> Vec<bool> {
    let mut first_face: Vec<Option<usize>> = vec![None; out.edges.len()];
    let mut flags = vec![false; out.edges.len()];
    for face in 0..out.face_count() {
        for c in face_range(out, face) {
            let e = out_corner_edges[c];
            if e >= first_face.len() {
                continue;
            }
            match first_face[e] {
                None => first_face[e] = Some(face),
                Some(other) => {
                    let m1 = offsets.mesh_for_face(face_map[face]);
                    let m2 = offsets.mesh_for_face(face_map[other]);
                    if m1 != m2 {
                        flags[e] = true;
                    }
                }
            }
        }
    }
    flags
}
