//! `build_output_mesh`: surviving source elements, then new ones, with attribute propagation.

use super::BevelOutputNames;
use super::emesh::{EMesh, NewEdgeKind, NewFaceKind};
use super::interp::CornerWeights;
use super::math;
use super::mix;
use super::state::State;
use super::uv::UvSource;
use crate::domain::AttributeMap;
use crate::domain::mesh_topology::gather_column;
use crate::domain::{AttrColumn, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Vec2, Vec3};

/// Old-to-new index maps and counts of the surviving source elements.
struct Survivors {
    verts: Vec<usize>,
    edges: Vec<usize>,
    faces: Vec<usize>,
    vert_map: Vec<i32>,
    edge_map: Vec<i32>,
    corners: usize,
}

fn survivors(kill: &[bool]) -> (Vec<usize>, Vec<i32>) {
    let mut keep = Vec::new();
    let mut map = vec![-1i32; kill.len()];
    for (i, &k) in kill.iter().enumerate() {
        if !k {
            map[i] = keep.len() as i32;
            keep.push(i);
        }
    }
    (keep, map)
}

impl Survivors {
    fn new(emesh: &EMesh) -> Self {
        let (verts, vert_map) = survivors(&emesh.kill_verts);
        let (edges, edge_map) = survivors(&emesh.kill_edges);
        let (faces, _) = survivors(&emesh.kill_faces);
        let corners = faces.iter().map(|&f| emesh.src.face(f as i32).len()).sum();
        Self {
            verts,
            edges,
            faces,
            vert_map,
            edge_map,
            corners,
        }
    }

    fn vert(&self, emesh: &EMesh, v: i32) -> u32 {
        if v < emesh.src.verts_num() {
            self.vert_map[v as usize] as u32
        } else {
            (self.verts.len() as i32 + v - emesh.src.verts_num()) as u32
        }
    }

    /// Source corners of the surviving faces, in output order.
    fn corner_indices(&self, emesh: &EMesh) -> Vec<usize> {
        self.faces
            .iter()
            .flat_map(|&f| emesh.src.face(f as i32).map(|c| c as usize))
            .collect()
    }
}

/// Element indices to gather: survivors, then examples (`usize::MAX` gives the default).
fn gather_list(surv: &[usize], examples: &[i32]) -> Vec<usize> {
    surv.iter()
        .copied()
        .chain(
            examples
                .iter()
                .map(|&e| if e >= 0 { e as usize } else { usize::MAX }),
        )
        .collect()
}

/// Topology of the output table.
fn build_topology(emesh: &EMesh, s: &Survivors, pt: &mut PointTable) {
    pt.positions = s
        .verts
        .iter()
        .map(|&v| emesh.src.positions[v])
        .chain(emesh.new_positions().iter().copied())
        .collect();
    pt.edges = s
        .edges
        .iter()
        .map(|&e| {
            let [a, b] = emesh.src.edges[e];
            [s.vert_map[a as usize] as u32, s.vert_map[b as usize] as u32]
        })
        .chain(
            emesh
                .new_edges()
                .iter()
                .map(|&[a, b]| [s.vert(emesh, a), s.vert(emesh, b)]),
        )
        .collect();
    let mut offsets = vec![0u32];
    let mut corners = Vec::new();
    for &f in &s.faces {
        for c in emesh.src.face(f as i32) {
            corners.push(s.vert(emesh, emesh.src.corner_verts[c as usize]));
        }
        offsets.push(corners.len() as u32);
    }
    let base = s.corners as u32;
    for &o in &emesh.new_face_offsets()[1..] {
        offsets.push(base + o as u32);
    }
    corners.extend(emesh.new_corner_verts().iter().map(|&v| s.vert(emesh, v)));
    pt.face_offsets = if offsets.len() > 1 {
        offsets
    } else {
        Vec::new()
    };
    pt.face_corners = corners;
}

fn mix_corner_column(col: &AttrColumn, w: &CornerWeights, emesh: &EMesh) -> AttrColumn {
    let groups: Vec<Vec<(usize, f32)>> = w
        .src_faces
        .iter()
        .zip(&w.weights)
        .map(|(&f, ws)| {
            if f < 0 {
                return Vec::new();
            }
            emesh
                .src
                .face(f)
                .map(|c| c as usize)
                .zip(ws.iter().copied())
                .collect()
        })
        .collect();
    match col {
        AttrColumn::Float(v) => AttrColumn::Float(mix::mix_simple(v, &groups, 0.0)),
        AttrColumn::Vec3(v) => AttrColumn::Vec3(mix::mix_simple(v, &groups, Vec3::ZERO)),
        AttrColumn::Color(v) => AttrColumn::Color(mix::mix_colors(v, &groups)),
        AttrColumn::Int(v) => AttrColumn::Int(mix::mix_ints(v, &groups)),
        AttrColumn::Bool(v) => AttrColumn::Bool(mix::mix_bools(v, &groups)),
        AttrColumn::Quat(v) => AttrColumn::Quat(mix::mix_quats(v, &groups)),
        AttrColumn::Mat4(v) => AttrColumn::Mat4(mix::mix_mats(v, &groups)),
    }
}

fn concat(a: AttrColumn, b: AttrColumn) -> AttrColumn {
    match (a, b) {
        (AttrColumn::Float(mut a), AttrColumn::Float(b)) => {
            a.extend(b);
            AttrColumn::Float(a)
        }
        (AttrColumn::Int(mut a), AttrColumn::Int(b)) => {
            a.extend(b);
            AttrColumn::Int(a)
        }
        (AttrColumn::Bool(mut a), AttrColumn::Bool(b)) => {
            a.extend(b);
            AttrColumn::Bool(a)
        }
        (AttrColumn::Vec3(mut a), AttrColumn::Vec3(b)) => {
            a.extend(b);
            AttrColumn::Vec3(a)
        }
        (AttrColumn::Color(mut a), AttrColumn::Color(b)) => {
            a.extend(b);
            AttrColumn::Color(a)
        }
        (AttrColumn::Quat(mut a), AttrColumn::Quat(b)) => {
            a.extend(b);
            AttrColumn::Quat(a)
        }
        (AttrColumn::Mat4(mut a), AttrColumn::Mat4(b)) => {
            a.extend(b);
            AttrColumn::Mat4(a)
        }
        (a, _) => a,
    }
}

/// Generic attribute propagation (UV layers are written separately).
/// `try_propagate_single_value`: Blender keeps a single-value attribute single, so new
/// elements without a source get the value too. The IR does not record how an attribute is
/// stored, so a uniform column stands in for a single value.
fn single_value(col: &AttrColumn, domain: AttrDomainIr, out: &PointTable) -> Option<AttrColumn> {
    let n = col.len();
    if n == 0 || gather_column(col, &vec![0; n]) != *col {
        return None;
    }
    let n_out = match domain {
        AttrDomainIr::Point => out.positions.len(),
        AttrDomainIr::Edge => out.edges.len(),
        AttrDomainIr::Face => out.face_offsets.len().saturating_sub(1),
        AttrDomainIr::Corner => out.face_corners.len(),
        _ => return None,
    };
    Some(gather_column(col, &vec![0; n_out]))
}

fn propagate_attributes(
    state: &State,
    s: &Survivors,
    w: &CornerWeights,
    src: &PointTable,
    out: &mut PointTable,
) {
    let emesh = &state.emesh;
    let uv_names: Vec<&str> = state
        .ctx
        .uv
        .layers
        .iter()
        .filter_map(|l| match &l.source {
            UvSource::Attr(n) => Some(n.as_str()),
            UvSource::CornerUvs => None,
        })
        .collect();
    let corner_src = s.corner_indices(emesh);
    for ((domain, name), col) in &src.attributes {
        if *domain == AttrDomainIr::Corner && uv_names.contains(&name.as_str()) {
            continue;
        }
        if let Some(single) = single_value(col, *domain, out) {
            out.attributes.insert((*domain, name.clone()), single);
            continue;
        }
        let new_col = match domain {
            AttrDomainIr::Point => {
                gather_column(col, &gather_list(&s.verts, &emesh.new_vert_examples))
            }
            AttrDomainIr::Edge => {
                gather_column(col, &gather_list(&s.edges, &emesh.new_edge_examples))
            }
            AttrDomainIr::Face => {
                gather_column(col, &gather_list(&s.faces, &emesh.new_face_examples))
            }
            AttrDomainIr::Corner => concat(
                gather_column(col, &corner_src),
                mix_corner_column(col, w, emesh),
            ),
            _ => col.clone(),
        };
        out.attributes.insert((*domain, name.clone()), new_col);
    }
    apply_overrides(
        out,
        s.edges.len(),
        "uv_seam",
        &emesh.new_edge_seam_overrides,
    );
    apply_overrides(
        out,
        s.edges.len(),
        "sharp_edge",
        &emesh.new_edge_sharp_overrides,
    );
}

fn apply_overrides(out: &mut PointTable, n_surv: usize, name: &str, overrides: &[i8]) {
    if let Some(AttrColumn::Bool(v)) = out
        .attributes
        .get_mut(&(AttrDomainIr::Edge, name.to_owned()))
    {
        for (i, &o) in overrides.iter().enumerate() {
            if o >= 0 {
                v[n_surv + i] = o == 1;
            }
        }
    }
}

/// UV layers: surviving corners keep their UVs; new corners take the interpolated ones.
fn write_uv_layers(state: &State, s: &Survivors, src: &PointTable, out: &mut PointTable) {
    let corner_src = s.corner_indices(&state.emesh);
    for (li, layer) in state.ctx.uv.layers.iter().enumerate() {
        let uvs: Vec<Vec2> = corner_src
            .iter()
            .map(|&c| layer.values[c])
            .chain(state.emesh.new_corner_uvs[li].iter().copied())
            .collect();
        match &layer.source {
            UvSource::Attr(name) => {
                out.attributes.insert(
                    (AttrDomainIr::Corner, name.clone()),
                    AttrColumn::Vec3(uvs.iter().map(|uv| uv.extend(0.0)).collect()),
                );
            }
            UvSource::CornerUvs => out.corner_uvs = uvs.iter().map(Vec2::to_array).collect(),
        }
    }
    if !src.corner_uvs.is_empty()
        && !state
            .ctx
            .uv
            .layers
            .iter()
            .any(|l| l.source == UvSource::CornerUvs)
    {
        out.corner_uvs.clear();
    }
}

/// Face materials and smooth flags from the face examples, consistent with the attributes.
fn write_face_flags(emesh: &EMesh, s: &Survivors, src: &PointTable, out: &mut PointTable) {
    let list = gather_list(&s.faces, &emesh.new_face_examples);
    // A uniform `material_index` is single-valued in Blender (see `single_value`).
    let uniform = src
        .face_materials
        .first()
        .copied()
        .filter(|&m| src.face_materials.iter().all(|&x| x == m));
    out.face_materials = list
        .iter()
        .map(|&f| src.face_materials.get(f).copied().or(uniform).unwrap_or(0))
        .collect();
    out.face_smooth = list
        .iter()
        .map(|&f| src.face_smooth.get(f).copied().unwrap_or(true))
        .collect();
    if let Some(AttrColumn::Bool(sharp)) = out.attributes.column(AttrDomainIr::Face, "sharp_face") {
        out.face_smooth = sharp.iter().map(|&b| !b).collect();
    }
}

/// The anonymous `Vertex Face`, `Edge Face`, `Outer Edge` and `Mid Edge` outputs.
fn write_outputs(state: &State, s: &Survivors, names: &BevelOutputNames, out: &mut PointTable) {
    let emesh = &state.emesh;
    let n_faces = s.faces.len() + emesh.new_face_kinds.len();
    let n_edges = s.edges.len() + emesh.new_edge_kinds.len();
    let face_flags = |kind: NewFaceKind| {
        let mut v = vec![false; n_faces];
        for (i, &k) in emesh.new_face_kinds.iter().enumerate() {
            v[s.faces.len() + i] = k == kind;
        }
        AttrColumn::Bool(v)
    };
    let edge_flags = |kind: NewEdgeKind, with_src: bool| {
        let mut v = vec![false; n_edges];
        if with_src {
            for &e in &state.outer_edge_src_indices {
                let d = s.edge_map[e as usize];
                if d >= 0 {
                    v[d as usize] = true;
                }
            }
        }
        for (i, &k) in emesh.new_edge_kinds.iter().enumerate() {
            if k == kind {
                v[s.edges.len() + i] = true;
            }
        }
        AttrColumn::Bool(v)
    };
    let mut put = |name: &Option<String>, domain, col: AttrColumn| {
        if let Some(n) = name {
            out.attributes.insert((domain, n.clone()), col);
        }
    };
    put(
        &names.vertex_face,
        AttrDomainIr::Face,
        face_flags(NewFaceKind::VertexFace),
    );
    put(
        &names.edge_face,
        AttrDomainIr::Face,
        face_flags(NewFaceKind::EdgeFace),
    );
    put(
        &names.outer_edge,
        AttrDomainIr::Edge,
        edge_flags(NewEdgeKind::OuterEdge, true),
    );
    put(
        &names.mid_edge,
        AttrDomainIr::Edge,
        edge_flags(NewEdgeKind::MidEdge, false),
    );
}

/// Blender-exact vertex normals of the output table.
fn write_normals(out: &mut PointTable) {
    let offsets: Vec<i32> = out.face_offsets.iter().map(|&o| o as i32).collect();
    let corners: Vec<i32> = out.face_corners.iter().map(|&v| v as i32).collect();
    let face_normals: Vec<Vec3> = (0..out.face_count())
        .map(|f| {
            let (a, b) = (offsets[f] as usize, offsets[f + 1] as usize);
            math::face_normal(&out.positions, &corners[a..b])
        })
        .collect();
    out.normals = math::vert_normals(&out.positions, &offsets, &corners, &face_normals);
}

/// Assembles the bevel result.
pub(super) fn build_output(
    state: &State,
    w: &CornerWeights,
    src: &PointTable,
    names: &BevelOutputNames,
) -> PointTable {
    let s = Survivors::new(&state.emesh);
    let mut out = PointTable {
        is_point_cloud: false,
        material_slots: src.material_slots.clone(),
        radii: Vec::new(),
        ..PointTable::default()
    };
    build_topology(&state.emesh, &s, &mut out);
    propagate_attributes(state, &s, w, src, &mut out);
    write_uv_layers(state, &s, src, &mut out);
    write_face_flags(&state.emesh, &s, src, &mut out);
    write_outputs(state, &s, names, &mut out);
    write_normals(&mut out);
    out
}
