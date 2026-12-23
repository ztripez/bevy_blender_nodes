//! Merge the Manifold result's triangles back into polygons, as Blender's
//! `assemble_mesh_from_meshgl` does: triangles of one original face are spliced along shared
//! edges, then redundant valence-2 vertices on straight boundaries are dissolved.

use super::MeshOffsets;
use bevy_math::Vec3;
use manifold_rust::types::MeshGL;
use std::collections::HashMap;

/// A result polygon in Manifold vertex indexing, with the joined input face it lies on.
#[derive(Debug, Clone)]
pub(super) struct OutFace {
    pub verts: Vec<u32>,
    pub face_id: usize,
}

impl OutFace {
    fn find(&self, v: u32) -> Option<usize> {
        self.verts.iter().position(|&x| x == v)
    }
}

/// Output vertex positions and polygons.
pub(super) struct MeshAssembly {
    pub positions: Vec<Vec3>,
    pub faces: Vec<OutFace>,
}

pub(super) fn assemble(mgl: &MeshGL, offsets: &MeshOffsets) -> MeshAssembly {
    let positions: Vec<Vec3> = mgl
        .vert_properties
        .chunks_exact(mgl.num_prop.max(3) as usize)
        .map(|p| Vec3::new(p[0], p[1], p[2]))
        .collect();
    let mut groups: Vec<Vec<usize>> =
        vec![Vec::new(); offsets.face_start.last().copied().unwrap_or(0)];
    for t in 0..mgl.tri_verts.len() / 3 {
        let id = offsets.clamp_face_id(mgl.face_id.get(t).copied().unwrap_or(0));
        if let Some(group) = groups.get_mut(id) {
            group.push(t);
        }
    }
    let mut faces = Vec::new();
    for (gid, group) in groups.iter().enumerate() {
        let mut group_faces: Vec<OutFace> = group
            .iter()
            .map(|&t| OutFace {
                verts: mgl.tri_verts[3 * t..3 * t + 3].to_vec(),
                face_id: gid,
            })
            .collect();
        merge_out_faces(&mut group_faces);
        faces.extend(group_faces);
    }
    let mut ma = MeshAssembly { positions, faces };
    dissolve_valence2_verts(&mut ma);
    ma
}

/// A pair of opposite group edges (`3 * triangle + side`), `v1 -> v2` along `e1`.
#[derive(Clone, Copy)]
struct SharedEdge {
    e1: usize,
    e2: usize,
    v1: u32,
    v2: u32,
}

fn canon_shared_edge(e1: usize, e2: usize, v1: u32, v2: u32) -> SharedEdge {
    if v1 < v2 {
        SharedEdge { e1, e2, v1, v2 }
    } else {
        SharedEdge {
            e1: e2,
            e2: e1,
            v1: v2,
            v2: v1,
        }
    }
}

fn shared_edge_of_pair(tri1: &OutFace, tri2: &OutFace) -> Option<SharedEdge> {
    for i1 in 0..3 {
        for i2 in 0..3 {
            let v1 = tri1.verts[i1];
            if v1 != tri2.verts[i2] {
                continue;
            }
            let v1_next = tri1.verts[(i1 + 1) % 3];
            if v1_next == tri2.verts[(i2 + 2) % 3] {
                return Some(SharedEdge {
                    e1: i1,
                    e2: 3 + (i2 + 2) % 3,
                    v1,
                    v2: v1_next,
                });
            }
            let v1_prev = tri1.verts[(i1 + 2) % 3];
            if v1_prev == tri2.verts[(i2 + 1) % 3] {
                return Some(SharedEdge {
                    e1: (i1 + 2) % 3,
                    e2: 3 + i2,
                    v1: v1_prev,
                    v2: v1,
                });
            }
        }
    }
    None
}

fn shared_edges(faces: &[OutFace]) -> Vec<SharedEdge> {
    let mut out = Vec::new();
    let mut directed: HashMap<(u32, u32), usize> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for i in 0..3 {
            let (v1, v2) = (f.verts[i], f.verts[(i + 1) % 3]);
            let this_e = fi * 3 + i;
            directed.entry((v1, v2)).or_insert(this_e);
            if let Some(&other_e) = directed.get(&(v2, v1)) {
                out.push(canon_shared_edge(this_e, other_e, v1, v2));
            }
        }
    }
    out
}

fn is_legal_merge(f1: &OutFace, f2: &OutFace, v1: u32, v2: u32) -> bool {
    let clash = |a: &OutFace, b: &OutFace| {
        a.verts
            .iter()
            .any(|&v| v != v1 && v != v2 && b.find(v).is_some())
    };
    !clash(f1, f2) && !clash(f2, f1)
}

/// Splices `f2` into `f1` along `se` (`v1 -> v2` in `f1`, reversed in `f2`).
fn try_merge_pair(f1: &mut OutFace, f2: &OutFace, se: SharedEdge) -> bool {
    let (Some(i1), Some(i2)) = (f1.find(se.v1), f2.find(se.v2)) else {
        return false;
    };
    let (len1, len2) = (f1.verts.len(), f2.verts.len());
    let i1_next = (i1 + 1) % len1;
    let i2_next = (i2 + 1) % len2;
    if f1.verts[i1_next] != se.v2 || f2.verts[i2_next] != se.v1 {
        return false;
    }
    if !is_legal_merge(f1, f2, se.v1, se.v2) {
        return false;
    }
    let inserted: Vec<u32> = (0..len2 - 2)
        .map(|k| f2.verts[(i2_next + 1 + k) % len2])
        .collect();
    f1.verts.splice(i1_next..i1_next, inserted);
    true
}

fn merge_pair(faces: &mut Vec<OutFace>) {
    let Some(se) = shared_edge_of_pair(&faces[0], &faces[1]) else {
        return;
    };
    let vc = faces[0].verts[(se.e1 + 2) % 3];
    let vd = faces[1].verts[(se.e2 - 3 + 2) % 3];
    if vc == vd {
        return;
    }
    faces[0].verts = vec![se.v2, vc, se.v1, vd];
    faces.truncate(1);
}

/// Blender's `merge_out_faces`: remove as many shared edges in a face group as stays legal.
fn merge_out_faces(faces: &mut Vec<OutFace>) {
    match faces.len() {
        0 | 1 => return,
        2 => return merge_pair(faces),
        _ => {}
    }
    let edges = shared_edges(faces);
    let mut merged_to: Vec<Option<usize>> = vec![None; faces.len()];
    let final_face = |merged_to: &[Option<usize>], mut f: usize| {
        while let Some(next) = merged_to[f] {
            f = next;
        }
        f
    };
    for se in edges {
        let f1 = final_face(&merged_to, se.e1 / 3);
        let f2 = final_face(&merged_to, se.e2 / 3);
        if f1 == f2 {
            continue;
        }
        let other = faces[f2].clone();
        if try_merge_pair(&mut faces[f1], &other, se) {
            merged_to[f2] = Some(f1);
        }
    }
    let mut index = 0;
    faces.retain(|_| {
        index += 1;
        merged_to[index - 1].is_none()
    });
}

fn approx_in_line(p0: Vec3, p1: Vec3, p2: Vec3) -> bool {
    let cos = (p1 - p0)
        .normalize_or_zero()
        .dot((p2 - p1).normalize_or_zero());
    (f64::from(cos) - 1.0).abs() < 1e-4
}

/// Blender's `dissolve_valence2_verts`: remove vertices that only split a straight edge
/// between the same two polygons.
fn dissolve_valence2_verts(ma: &mut MeshAssembly) {
    let vnum = ma.positions.len();
    let mut dissolve = vec![false; vnum];
    let mut neighbors: Vec<Option<(u32, u32)>> = vec![None; vnum];
    for face in &ma.faces {
        let n = face.verts.len();
        for i in 0..n {
            let vprev = face.verts[(i + n - 1) % n];
            let v = face.verts[i] as usize;
            let vnext = face.verts[(i + 1) % n];
            if v >= vnum {
                continue;
            }
            match neighbors[v] {
                None => {
                    neighbors[v] = Some((vprev, vnext));
                    dissolve[v] = n > 3;
                }
                Some((first, second)) => {
                    if n == 3 || !(vprev == second && vnext == first) {
                        dissolve[v] = false;
                    }
                }
            }
        }
    }
    for face in &ma.faces {
        let count = face
            .verts
            .iter()
            .filter(|&&v| dissolve.get(v as usize).copied().unwrap_or(false))
            .count();
        if face.verts.len() - count < 3 {
            for &v in &face.verts {
                if let Some(d) = dissolve.get_mut(v as usize) {
                    *d = false;
                }
            }
        }
    }
    let pos = |v: u32| ma.positions.get(v as usize).copied().unwrap_or_default();
    for v in 0..vnum {
        if let (true, Some((a, b))) = (dissolve[v], neighbors[v]) {
            dissolve[v] = approx_in_line(pos(a), ma.positions[v], pos(b));
        }
    }
    if !dissolve.contains(&true) {
        return;
    }
    let mut old_to_new = vec![u32::MAX; vnum];
    let mut kept = Vec::with_capacity(vnum);
    for v in 0..vnum {
        if !dissolve[v] {
            old_to_new[v] = kept.len() as u32;
            kept.push(ma.positions[v]);
        }
    }
    ma.positions = kept;
    for face in &mut ma.faces {
        face.verts = face
            .verts
            .iter()
            .filter_map(|&v| old_to_new.get(v as usize).copied())
            .filter(|&v| v != u32::MAX)
            .collect();
    }
}
