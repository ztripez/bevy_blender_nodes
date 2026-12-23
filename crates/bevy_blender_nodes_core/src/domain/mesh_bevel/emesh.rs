//! `ExtendableMesh`: the source mesh plus the elements the bevel adds, in creation order.

use super::math;
use bevy_math::{Vec2, Vec3};
use std::collections::HashMap;

/// Index groups (`GroupedSpan<int>`), each in ascending order.
#[derive(Debug, Default, Clone)]
pub(super) struct Groups {
    offsets: Vec<usize>,
    indices: Vec<i32>,
}

impl Groups {
    /// Groups `values[i]` (each `< groups`) by value, collecting `map(i)` in ascending `i`.
    fn build(groups: usize, values: &[i32], map: impl Fn(usize) -> i32) -> Self {
        let mut counts = vec![0usize; groups + 1];
        for &v in values {
            counts[v as usize + 1] += 1;
        }
        for i in 0..groups {
            counts[i + 1] += counts[i];
        }
        let mut fill = counts.clone();
        let mut indices = vec![0i32; values.len()];
        for (i, &v) in values.iter().enumerate() {
            indices[fill[v as usize]] = map(i);
            fill[v as usize] += 1;
        }
        Self {
            offsets: counts,
            indices,
        }
    }

    pub(super) fn get(&self, i: i32) -> &[i32] {
        let i = i as usize;
        &self.indices[self.offsets[i]..self.offsets[i + 1]]
    }
}

/// Kind of a new face for the `Vertex Face` / `Edge Face` outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NewFaceKind {
    Other,
    VertexFace,
    EdgeFace,
}

/// Kind of a new edge for the `Outer Edge` / `Mid Edge` outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NewEdgeKind {
    Other,
    OuterEdge,
    MidEdge,
}

/// Read-only source mesh with the topology maps the bevel queries.
#[derive(Debug, Default)]
pub(super) struct SrcMesh {
    pub positions: Vec<Vec3>,
    pub edges: Vec<[i32; 2]>,
    pub face_offsets: Vec<i32>,
    pub corner_verts: Vec<i32>,
    pub corner_edges: Vec<i32>,
    pub vert_normals: Vec<Vec3>,
    pub face_normals: Vec<Vec3>,
    pub vert_to_edge: Groups,
    pub edge_to_face: Groups,
    pub vert_to_corner: Groups,
    pub corner_to_face: Vec<i32>,
}

impl SrcMesh {
    /// Builds the source mesh. `corner_edges` holds the edge from each corner to the next.
    pub(super) fn new(
        positions: Vec<Vec3>,
        edges: Vec<[i32; 2]>,
        face_offsets: Vec<i32>,
        corner_verts: Vec<i32>,
        corner_edges: Vec<i32>,
    ) -> Self {
        let faces_num = face_offsets.len().saturating_sub(1);
        let mut corner_to_face = vec![0i32; corner_verts.len()];
        let mut face_normals = Vec::with_capacity(faces_num);
        for f in 0..faces_num {
            let (s, e) = (face_offsets[f] as usize, face_offsets[f + 1] as usize);
            corner_to_face[s..e].fill(f as i32);
            face_normals.push(math::face_normal(&positions, &corner_verts[s..e]));
        }
        let vert_normals =
            math::vert_normals(&positions, &face_offsets, &corner_verts, &face_normals);
        let flat: Vec<i32> = edges.iter().flatten().copied().collect();
        let vert_to_edge = Groups::build(positions.len(), &flat, |i| (i / 2) as i32);
        let edge_to_face = Groups::build(edges.len(), &corner_edges, |c| corner_to_face[c]);
        let vert_to_corner = Groups::build(positions.len(), &corner_verts, |c| c as i32);
        Self {
            positions,
            edges,
            face_offsets,
            corner_verts,
            corner_edges,
            vert_normals,
            face_normals,
            vert_to_edge,
            edge_to_face,
            vert_to_corner,
            corner_to_face,
        }
    }

    pub(super) fn verts_num(&self) -> i32 {
        self.positions.len() as i32
    }
    pub(super) fn edges_num(&self) -> i32 {
        self.edges.len() as i32
    }
    pub(super) fn faces_num(&self) -> i32 {
        self.face_offsets.len().saturating_sub(1) as i32
    }
    pub(super) fn corners_num(&self) -> i32 {
        self.corner_verts.len() as i32
    }

    /// Corner range `[start, end)` of source face `f`.
    pub(super) fn face(&self, f: i32) -> std::ops::Range<i32> {
        self.face_offsets[f as usize]..self.face_offsets[f as usize + 1]
    }

    /// Vertices of source face `f`.
    pub(super) fn face_verts(&self, f: i32) -> &[i32] {
        let r = self.face(f);
        &self.corner_verts[r.start as usize..r.end as usize]
    }

    /// `face_find_corner_from_vert`: first corner of `f` at `v`, or -1.
    pub(super) fn face_corner_of_vert(&self, f: i32, v: i32) -> i32 {
        self.face(f)
            .find(|&c| self.corner_verts[c as usize] == v)
            .unwrap_or(-1)
    }
}

/// The source mesh with the vertices, edges and faces the bevel creates or removes.
#[derive(Debug)]
pub(super) struct EMesh {
    pub src: SrcMesh,
    new_positions: Vec<Vec3>,
    new_face_offsets: Vec<i32>,
    new_corner_verts: Vec<i32>,
    new_corner_edges: Vec<i32>,
    pub new_vert_examples: Vec<i32>,
    pub new_edge_examples: Vec<i32>,
    pub new_face_examples: Vec<i32>,
    pub new_face_kinds: Vec<NewFaceKind>,
    pub new_edge_kinds: Vec<NewEdgeKind>,
    /// Per new edge `uv_seam` override: -1 inherit, 0 false, 1 true.
    pub new_edge_seam_overrides: Vec<i8>,
    /// Per new edge `sharp_edge` override: -1 inherit, 0 false, 1 true.
    pub new_edge_sharp_overrides: Vec<i8>,
    pub new_corner_face_reps: Vec<i32>,
    pub new_corner_snap_edges: Vec<i32>,
    /// Per UV layer, the UV of each new corner.
    pub new_corner_uvs: Vec<Vec<Vec2>>,
    /// Vertex to the new corners at it, in creation order.
    pub vert_to_new_corners: HashMap<i32, Vec<i32>>,
    /// Vertex keys of [`Self::vert_to_new_corners`] in first-insertion order.
    pub vert_to_new_corners_order: Vec<i32>,
    /// New vertex to the beveled source vertex it came from.
    pub new_vert_bev_origin: HashMap<i32, i32>,
    pub kill_verts: Vec<bool>,
    pub kill_edges: Vec<bool>,
    pub kill_faces: Vec<bool>,
    pub kill_corners: Vec<bool>,
    edge_list: Vec<[i32; 2]>,
    edge_lookup: HashMap<(i32, i32), i32>,
}

fn ordered(v1: i32, v2: i32) -> (i32, i32) {
    if v1 < v2 { (v1, v2) } else { (v2, v1) }
}

impl EMesh {
    pub(super) fn new(src: SrcMesh) -> Self {
        let mut edge_lookup = HashMap::with_capacity(src.edges.len());
        let mut edge_list = Vec::with_capacity(src.edges.len());
        for (i, &[a, b]) in src.edges.iter().enumerate() {
            let key = ordered(a, b);
            edge_lookup.entry(key).or_insert(i as i32);
            edge_list.push([key.0, key.1]);
        }
        Self {
            kill_verts: vec![false; src.positions.len()],
            kill_edges: vec![false; src.edges.len()],
            kill_faces: vec![false; src.faces_num() as usize],
            kill_corners: vec![false; src.corner_verts.len()],
            src,
            new_positions: Vec::new(),
            new_face_offsets: vec![0],
            new_corner_verts: Vec::new(),
            new_corner_edges: Vec::new(),
            new_vert_examples: Vec::new(),
            new_edge_examples: Vec::new(),
            new_face_examples: Vec::new(),
            new_face_kinds: Vec::new(),
            new_edge_kinds: Vec::new(),
            new_edge_seam_overrides: Vec::new(),
            new_edge_sharp_overrides: Vec::new(),
            new_corner_face_reps: Vec::new(),
            new_corner_snap_edges: Vec::new(),
            new_corner_uvs: Vec::new(),
            vert_to_new_corners: HashMap::new(),
            vert_to_new_corners_order: Vec::new(),
            new_vert_bev_origin: HashMap::new(),
            edge_list,
            edge_lookup,
        }
    }

    pub(super) fn vert_position(&self, v: i32) -> Vec3 {
        if v < self.src.verts_num() {
            self.src.positions[v as usize]
        } else {
            self.new_positions[(v - self.src.verts_num()) as usize]
        }
    }

    pub(super) fn edge_verts(&self, e: i32) -> [i32; 2] {
        if e < self.src.edges_num() {
            self.src.edges[e as usize]
        } else {
            self.edge_list[e as usize]
        }
    }

    /// Corner range of face `f` (source or new).
    pub(super) fn face_corners(&self, f: i32) -> std::ops::Range<i32> {
        if f < self.src.faces_num() {
            return self.src.face(f);
        }
        let n = (f - self.src.faces_num()) as usize;
        let base = self.src.corners_num();
        base + self.new_face_offsets[n]..base + self.new_face_offsets[n + 1]
    }

    pub(super) fn corner_vert(&self, c: i32) -> i32 {
        if c < self.src.corners_num() {
            self.src.corner_verts[c as usize]
        } else {
            self.new_corner_verts[(c - self.src.corners_num()) as usize]
        }
    }

    pub(super) fn corner_edge(&self, c: i32) -> i32 {
        if c < self.src.corners_num() {
            self.src.corner_edges[c as usize]
        } else {
            self.new_corner_edges[(c - self.src.corners_num()) as usize]
        }
    }

    pub(super) fn vert_create(&mut self, co: Vec3, example_vert: i32) -> i32 {
        let index = self.src.verts_num() + self.new_positions.len() as i32;
        self.new_positions.push(co);
        self.new_vert_examples.push(example_vert);
        if example_vert >= 0 {
            self.new_vert_bev_origin.insert(index, example_vert);
        }
        index
    }

    pub(super) fn edge_create(&mut self, v1: i32, v2: i32, example_edge: i32) -> i32 {
        let key = ordered(v1, v2);
        if let Some(&e) = self.edge_lookup.get(&key) {
            return e;
        }
        let e = self.edge_list.len() as i32;
        self.edge_list.push([key.0, key.1]);
        self.edge_lookup.insert(key, e);
        self.new_edge_examples.push(example_edge);
        self.new_edge_kinds.push(NewEdgeKind::Other);
        self.new_edge_seam_overrides.push(-1);
        self.new_edge_sharp_overrides.push(-1);
        e
    }

    pub(super) fn find_edge(&self, v1: i32, v2: i32) -> i32 {
        self.edge_lookup
            .get(&ordered(v1, v2))
            .copied()
            .unwrap_or(-1)
    }

    pub(super) fn face_create(&mut self, verts: &[i32], example_face: i32) -> i32 {
        let face_index = self.src.faces_num() + self.new_face_offsets.len() as i32 - 1;
        for (i, &v1) in verts.iter().enumerate() {
            let v2 = verts[(i + 1) % verts.len()];
            let e = self.edge_create(v1, v2, -1);
            let nc = self.new_corner_verts.len() as i32;
            self.new_corner_verts.push(v1);
            self.new_corner_edges.push(e);
            self.new_corner_face_reps.push(-1);
            self.new_corner_snap_edges.push(-1);
            for layer in &mut self.new_corner_uvs {
                layer.push(Vec2::ZERO);
            }
            let list = self.vert_to_new_corners.entry(v1).or_default();
            if list.is_empty() {
                self.vert_to_new_corners_order.push(v1);
            }
            list.push(nc);
        }
        self.new_face_offsets
            .push(self.new_corner_verts.len() as i32);
        self.new_face_examples.push(example_face);
        self.new_face_kinds.push(NewFaceKind::Other);
        face_index
    }

    /// Sets per-corner face representatives and snap edges of the last created face.
    pub(super) fn face_set_corner_reps(&mut self, face: i32, reps: &[i32], snaps: &[i32]) {
        let n = (face - self.src.faces_num()) as usize;
        let (s, e) = (
            self.new_face_offsets[n] as usize,
            self.new_face_offsets[n + 1] as usize,
        );
        for i in 0..e - s {
            if !reps.is_empty() {
                self.new_corner_face_reps[s + i] = reps[i];
            }
            if !snaps.is_empty() {
                self.new_corner_snap_edges[s + i] = snaps[i];
            }
        }
    }

    pub(super) fn init_uv_storage(&mut self, layers: usize) {
        self.new_corner_uvs.resize(layers, Vec::new());
    }

    pub(super) fn edge_set_example(&mut self, e: i32, example: i32) {
        let n = e - self.src.edges_num();
        if n >= 0 && (n as usize) < self.new_edge_examples.len() {
            self.new_edge_examples[n as usize] = example;
        }
    }

    /// Index into the new-edge arrays of edge `e`, when it is a new edge.
    fn new_edge_index(&self, e: i32) -> Option<usize> {
        let n = e - self.src.edges_num();
        (n >= 0 && (n as usize) < self.new_edge_examples.len()).then_some(n as usize)
    }

    pub(super) fn edge_set_seam_override(&mut self, e: i32, value: i8) {
        if let Some(n) = self.new_edge_index(e) {
            self.new_edge_seam_overrides[n] = value;
        }
    }

    pub(super) fn edge_set_sharp_override(&mut self, e: i32, value: i8) {
        if let Some(n) = self.new_edge_index(e) {
            self.new_edge_sharp_overrides[n] = value;
        }
    }

    pub(super) fn tag_last_face(&mut self, kind: NewFaceKind) {
        if let Some(k) = self.new_face_kinds.last_mut() {
            *k = kind;
        }
    }

    pub(super) fn tag_edge_kind(&mut self, e: i32, kind: NewEdgeKind) {
        let n = e - self.src.edges_num();
        if n >= 0 && (n as usize) < self.new_edge_kinds.len() {
            self.new_edge_kinds[n as usize] = kind;
        }
    }

    pub(super) fn vert_kill(&mut self, v: i32) {
        if v < self.src.verts_num() {
            self.kill_verts[v as usize] = true;
            for &e in self.src.vert_to_edge.get(v) {
                self.kill_edges[e as usize] = true;
            }
        }
    }

    pub(super) fn face_kill(&mut self, f: i32) {
        if f < self.src.faces_num() {
            self.kill_faces[f as usize] = true;
            for c in self.src.face(f) {
                self.kill_corners[c as usize] = true;
            }
        }
    }

    pub(super) fn new_faces_num(&self) -> i32 {
        self.new_face_offsets.len() as i32 - 1
    }
    pub(super) fn new_positions(&self) -> &[Vec3] {
        &self.new_positions
    }
    pub(super) fn new_edges(&self) -> &[[i32; 2]] {
        &self.edge_list[self.src.edges.len()..]
    }
    pub(super) fn new_face_offsets(&self) -> &[i32] {
        &self.new_face_offsets
    }
    pub(super) fn new_corner_verts(&self) -> &[i32] {
        &self.new_corner_verts
    }
}
