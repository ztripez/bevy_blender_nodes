//! Interpolation of new corner values from representative source faces, and UV merging.

use super::emesh::EMesh;
use super::math::{self, AxisProj};
use super::state::State;
use bevy_math::{Vec2, Vec3};
use std::collections::{BTreeSet, HashMap};

/// `closest_to_line_segment_v2`.
fn closest_to_line_segment_v2(p: Vec2, l1: Vec2, l2: Vec2) -> Vec2 {
    let u = l2 - l1;
    let h = p - l1;
    let denom = u.dot(u);
    let (cp, lambda) = if denom == 0.0 {
        (l1, 0.0)
    } else {
        let lambda = u.dot(h) / denom;
        (l1 + u * lambda, lambda)
    };
    // Written as negations so a NaN `lambda` picks `l1`, as in Blender.
    if lambda.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        l1
    } else if lambda.partial_cmp(&1.0) != Some(std::cmp::Ordering::Less) {
        l2
    } else {
        cp
    }
}

fn dir_len(a: Vec2, b: Vec2) -> ([f64; 2], f64) {
    let d = [
        f64::from(a.x) - f64::from(b.x),
        f64::from(a.y) - f64::from(b.y),
    ];
    (d, (d[0] * d[0] + d[1] * d[1]).sqrt())
}

/// `mean_value_half_tan_v2_db`.
fn half_tan(curr: &([f64; 2], f64), next: &([f64; 2], f64)) -> f64 {
    let area = curr.0[0] * next.0[1] - curr.0[1] * next.0[0];
    if area != 0.0 {
        let dot = curr.0[0] * next.0[0] + curr.0[1] * next.0[1];
        let len = curr.1 * next.1;
        let result = (len - dot) / area;
        if result.is_finite() {
            return result;
        }
    }
    0.0
}

/// `interp_weights_poly_v2`: mean value coordinates of `co` in polygon `v`.
#[allow(clippy::float_cmp)]
pub(super) fn interp_weights_poly(w: &mut [f32], v: &[Vec2], co: Vec2) {
    let n = v.len();
    let mut max_value = 0.0f32;
    for p in v {
        max_value = max_value.max((p.x - co.x).abs());
        max_value = max_value.max((p.y - co.y).abs());
    }
    let eps = 16.0 * f32::EPSILON * max_value;
    let eps_sq = eps * eps;
    let mut totweight = 0.0f32;
    let mut i_curr = n - 1;
    let mut i_next = 0;
    let mut d_curr;
    let mut d_next = dir_len(v[n - 1], co);
    let mut ht_prev = half_tan(&dir_len(v[(n + n - 2) % n], co), &d_next);
    let mut flag = 0;
    while i_next < n {
        let (v_curr, v_next) = (v[i_curr], v[i_next]);
        if d_next.1 < f64::from(eps) {
            flag = 1;
            break;
        }
        let closest = closest_to_line_segment_v2(co, v_curr, v_next);
        if (closest - co).length_squared() < eps_sq {
            flag = 2;
            break;
        }
        d_curr = d_next;
        d_next = dir_len(v_next, co);
        let ht = half_tan(&d_curr, &d_next);
        w[i_curr] = if d_curr.1 == 0.0 {
            0.0
        } else {
            ((ht_prev + ht) / d_curr.1) as f32
        };
        totweight += w[i_curr];
        i_curr = i_next;
        i_next += 1;
        ht_prev = ht;
    }
    if flag != 0 {
        w.fill(0.0);
        if flag == 1 {
            w[i_curr] = 1.0;
        } else {
            let (v_curr, v_next) = (v[i_curr], v[i_next]);
            let u = v_next - v_curr;
            let dot = u.dot(u);
            let fac = if dot > 0.0 {
                u.dot(co - v_curr) / dot
            } else {
                0.0
            };
            let fac = fac.clamp(0.0, 1.0);
            w[i_curr] = 1.0 - fac;
            w[i_next] = fac;
        }
    } else if totweight != 0.0 {
        for x in w.iter_mut() {
            *x /= totweight;
        }
    }
}

/// Mean value weights of every new corner over its source face.
#[derive(Debug, Default)]
pub(super) struct CornerWeights {
    /// Source face per new corner, -1 when none.
    pub src_faces: Vec<i32>,
    /// Weights per new corner over the corners of its source face.
    pub weights: Vec<Vec<f32>>,
}

/// `compute_new_corner_interp_weights`.
pub(super) fn compute_new_corner_weights(emesh: &EMesh) -> CornerWeights {
    let n_new = emesh.new_corner_verts().len();
    let mut out = CornerWeights {
        src_faces: vec![-1; n_new],
        weights: vec![Vec::new(); n_new],
    };
    let offsets = emesh.new_face_offsets();
    for nf in 0..emesh.new_faces_num() as usize {
        let fallback = emesh.new_face_examples[nf];
        for nc in offsets[nf] as usize..offsets[nf + 1] as usize {
            let rep = emesh.new_corner_face_reps[nc];
            let f_src = if rep >= 0 { rep } else { fallback };
            if f_src < 0 || f_src >= emesh.src.faces_num() {
                continue;
            }
            let mut co = emesh.vert_position(emesh.new_corner_verts()[nc]);
            let snap_e = emesh.new_corner_snap_edges[nc];
            if snap_e >= 0 {
                let [a, b] = emesh.edge_verts(snap_e);
                co = math::closest_to_line_segment(
                    co,
                    emesh.vert_position(a),
                    emesh.vert_position(b),
                );
            }
            out.src_faces[nc] = f_src;
            out.weights[nc] = face_weights(emesh, f_src, co);
        }
    }
    out
}

/// `compute_face_interp_weights`.
fn face_weights(emesh: &EMesh, f: i32, co: Vec3) -> Vec<f32> {
    let proj = AxisProj::new(emesh.src.face_normals[f as usize]);
    let cos: Vec<Vec2> = emesh
        .src
        .face_verts(f)
        .iter()
        .map(|&v| proj.project(emesh.src.positions[v as usize]))
        .collect();
    let mut w = vec![0.0; cos.len()];
    interp_weights_poly(&mut w, &cos, proj.project(co));
    w
}

/// `fill_new_corner_uvs`.
pub(super) fn fill_new_corner_uvs(state: &mut State, weights: &CornerWeights) {
    let layers = &state.ctx.uv.layers;
    for (nc, &f) in weights.src_faces.iter().enumerate() {
        if f == -1 {
            continue;
        }
        let corners = state.emesh.src.face(f);
        let w = &weights.weights[nc];
        for (li, layer) in layers.iter().enumerate() {
            let mut result = Vec2::ZERO;
            for (i, c) in corners.clone().enumerate() {
                result += w[i] * layer.values[c as usize];
            }
            state.emesh.new_corner_uvs[li][nc] = result;
        }
    }
}

/// `determine_uv_vert_connectivity` for source vertex `v`.
pub(super) fn determine_uv_vert_connectivity(state: &mut State, v: i32) {
    const STD_UV_CONNECT_LIMIT: f32 = 0.0001;
    let corners = state.emesh.src.vert_to_corner.get(v);
    for (li, layer) in state.ctx.uv.layers.iter().enumerate() {
        let mut buckets: Vec<BTreeSet<i32>> = Vec::new();
        for &c in corners {
            let luv = layer.values[c as usize];
            let close = |c2: &i32| {
                let o = layer.values[*c2 as usize];
                (luv.x - o.x).abs() <= STD_UV_CONNECT_LIMIT
                    && (luv.y - o.y).abs() <= STD_UV_CONNECT_LIMIT
            };
            if let Some(bucket) = buckets.iter_mut().find(|b| b.iter().any(close)) {
                bucket.insert(c);
            } else {
                buckets.push(BTreeSet::from([c]));
            }
        }
        state.uv_vert_maps[li].insert(v, buckets);
    }
}

/// `merge_uvs`: averages new-corner UVs at new vertices within each source UV bucket.
pub(super) fn merge_uvs(state: &mut State) {
    let emesh = &mut state.emesh;
    let n_new = emesh.new_corner_verts().len();
    let mut nc_face_rep = vec![-1i32; n_new];
    let offsets = emesh.new_face_offsets().to_vec();
    for nf in 0..emesh.new_faces_num() as usize {
        for rep in &mut nc_face_rep[offsets[nf] as usize..offsets[nf + 1] as usize] {
            *rep = emesh.new_face_examples[nf];
        }
    }
    let mut face_vert_corner: HashMap<(i32, i32), i32> = HashMap::new();
    for f in 0..emesh.src.faces_num() {
        for c in emesh.src.face(f) {
            face_vert_corner
                .entry((f, emesh.src.corner_verts[c as usize]))
                .or_insert(c);
        }
    }
    let verts_num = emesh.src.verts_num();
    for li in 0..state.ctx.uv.layers.len() {
        for &nv in &emesh.vert_to_new_corners_order {
            let new_corners = &emesh.vert_to_new_corners[&nv];
            if nv < verts_num || new_corners.len() <= 1 {
                continue;
            }
            let Some(&origin_v) = emesh.new_vert_bev_origin.get(&nv) else {
                continue;
            };
            let Some(buckets) = state.uv_vert_maps[li].get(&origin_v) else {
                continue;
            };
            for bucket in buckets {
                let matching: Vec<i32> = new_corners
                    .iter()
                    .copied()
                    .filter(|&nc| {
                        let f_rep = nc_face_rep[nc as usize];
                        f_rep >= 0
                            && f_rep < emesh.src.faces_num()
                            && face_vert_corner
                                .get(&(f_rep, origin_v))
                                .is_some_and(|c| bucket.contains(c))
                    })
                    .collect();
                if matching.len() <= 1 {
                    continue;
                }
                let uvs = &mut emesh.new_corner_uvs[li];
                let mut avg = Vec2::ZERO;
                for &nc in &matching {
                    avg += uvs[nc as usize];
                }
                avg /= matching.len() as f32;
                for &nc in &matching {
                    uvs[nc as usize] = avg;
                }
            }
        }
    }
}
