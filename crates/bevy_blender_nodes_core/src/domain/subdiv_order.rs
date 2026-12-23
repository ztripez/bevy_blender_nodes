//! Blender's element order for subdivided meshes (`blenkernel/intern/subdiv_foreach.cc`).
//!
//! geo-bevy refines one level at a time, while Blender builds the result in one pass from ptex
//! grids at resolution `2^level + 1`: coarse vertices, then the inner vertices of every coarse
//! edge, then the inner vertices of every coarse face; boundary edges of every coarse edge before
//! the inner edges of every face; faces per coarse face in ptex-grid order with each loop starting
//! at the lower-left corner of its ptex cell. [`SubdivOrder`] records where every refined vertex
//! and face corner lies on the coarse mesh while the levels are refined, then permutes the result
//! into Blender's order.

use super::PointTable;
use super::mesh_topology::{corner_edges_from_table, gather_column};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use std::collections::HashMap;

/// Where a refined vertex lies on the coarse mesh.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VertParam {
    /// A coarse vertex, which keeps its index.
    Coarse(u32),
    /// On a coarse edge, `t` grid steps from `edge[0]`.
    Edge(u32, u32),
    /// Inside a coarse face; its index comes from an incident corner.
    Inner,
}

/// A refined face corner in ptex coordinates: coarse face, patch (n-gon corner), `x`, `y`.
///
/// Quads use one patch on a `2^level` grid; n-gons use one patch per corner on a
/// `2^(level - 1)` grid with the coarse vertex at `(0, 0)`, the midpoint of the edge leaving it at
/// `(P, 0)`, the face center at `(P, P)` and the midpoint of the edge entering it at `(0, P)`.
type CornerParam = [u32; 4];

/// Tracks ptex coordinates through repeated `subdiv_refine_step` calls.
pub(crate) struct SubdivOrder {
    grid: u32,
    first_step: bool,
    coarse_verts: usize,
    coarse_edges: Vec<[u32; 2]>,
    coarse_faces: Vec<Vec<u32>>,
    coarse_face_edges: Vec<Vec<u32>>,
    verts: Vec<VertParam>,
    corners: Vec<CornerParam>,
    valid: bool,
}

fn mid(a: CornerParam, b: CornerParam) -> CornerParam {
    [a[0], a[1], a[2].midpoint(b[2]), a[3].midpoint(b[3])]
}

impl SubdivOrder {
    /// Starts tracking `levels` refinement steps of `coarse`.
    pub(crate) fn new(coarse: &PointTable, levels: u32) -> Self {
        let corner_edges = corner_edges_from_table(coarse);
        let faces = (0..coarse.face_count()).map(|f| {
            let (s, e) = (
                coarse.face_offsets[f] as usize,
                coarse.face_offsets[f + 1] as usize,
            );
            (
                coarse.face_corners[s..e].to_vec(),
                corner_edges[s..e].to_vec(),
            )
        });
        let (coarse_faces, coarse_face_edges) = faces.unzip();
        let nv = coarse.positions.len();
        Self {
            grid: 1 << levels,
            first_step: true,
            coarse_verts: nv,
            coarse_edges: coarse.edges.clone(),
            coarse_faces,
            coarse_face_edges,
            verts: (0..nv as u32).map(VertParam::Coarse).collect(),
            corners: Vec::new(),
            valid: levels > 0 && corner_edges.len() == coarse.face_corners.len(),
        }
    }

    fn edge_mid(&self, a: VertParam, b: VertParam) -> VertParam {
        let on_edge = |v: u32, e: u32, t: u32| {
            let edge = self.coarse_edges[e as usize];
            if edge[0] == v {
                VertParam::Edge(e, t / 2)
            } else if edge[1] == v {
                VertParam::Edge(e, self.grid.midpoint(t))
            } else {
                VertParam::Inner
            }
        };
        match (a, b) {
            (VertParam::Edge(e, ta), VertParam::Edge(f, tb)) if e == f => {
                VertParam::Edge(e, ta.midpoint(tb))
            }
            (VertParam::Coarse(v), VertParam::Edge(e, t))
            | (VertParam::Edge(e, t), VertParam::Coarse(v)) => on_edge(v, e, t),
            _ => VertParam::Inner,
        }
    }

    /// Records one refinement step of `pt` (the mesh before the step), mirroring the vertex
    /// order (old vertices, edge midpoints, face centers) and the child corner order of
    /// `subdiv_refine_step`.
    pub(crate) fn step(&mut self, pt: &PointTable) {
        if !self.valid {
            return;
        }
        let nf = pt.face_count();
        let mut verts = self.verts.clone();
        for (ei, &[a, b]) in pt.edges.iter().enumerate() {
            verts.push(if self.first_step {
                VertParam::Edge(ei as u32, self.grid / 2)
            } else {
                self.edge_mid(self.verts[a as usize], self.verts[b as usize])
            });
        }
        verts.resize(verts.len() + nf, VertParam::Inner);
        let (g, p) = (self.grid, self.grid / 2);
        let mut corners = Vec::with_capacity(pt.face_corners.len() * 4);
        for f in 0..nf {
            let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
            let len = e - s;
            let frame: Vec<CornerParam> = if self.first_step {
                let fu = f as u32;
                [[0, 0], [g, 0], [g, g], [0, g]]
                    .iter()
                    .map(|&[x, y]| [fu, 0, x, y])
                    .collect()
            } else {
                self.corners[s..e].to_vec()
            };
            if !self.first_step && len != 4 {
                self.valid = false;
                return;
            }
            for k in 0..len {
                let raw = if self.first_step && len != 4 {
                    let (fu, ku) = (f as u32, k as u32);
                    [
                        [fu, ku, 0, 0],
                        [fu, ku, p, 0],
                        [fu, ku, p, p],
                        [fu, ku, 0, p],
                    ]
                } else {
                    // Opposite corners of the square ptex cell.
                    let center = mid(frame[0], frame[2]);
                    [
                        frame[k],
                        mid(frame[k], frame[(k + 1) % 4]),
                        center,
                        mid(frame[(k + 3) % 4], frame[k]),
                    ]
                };
                let rot = if len == 4 { k } else { 0 };
                corners.extend((0..4).map(|i| raw[(i + 4 - rot) % 4]));
            }
        }
        self.verts = verts;
        self.corners = corners;
        self.first_step = false;
    }
}

/// Blender's index layout at the final resolution.
struct Layout<'a> {
    order: &'a SubdivOrder,
    /// Coarse-edge grid steps (`resolution - 1`).
    g: i64,
    /// N-gon patch grid steps (`(resolution >> 1)`).
    p: i64,
    /// Vertices inside one coarse edge (`resolution - 2`).
    r2: i64,
    face_offsets: Vec<i64>,
    total_verts: i64,
}

impl<'a> Layout<'a> {
    fn new(order: &'a SubdivOrder) -> Self {
        let g = i64::from(order.grid);
        let (p, r2) = (g / 2, g - 1);
        let inner_offset = order.coarse_verts as i64 + order.coarse_edges.len() as i64 * r2;
        let mut face_offsets = Vec::with_capacity(order.coarse_faces.len());
        let mut total = inner_offset;
        for face in &order.coarse_faces {
            face_offsets.push(total);
            total += if face.len() == 4 {
                r2 * r2
            } else {
                1 + face.len() as i64 * p * (p - 1)
            };
        }
        Self {
            order,
            g,
            p,
            r2,
            face_offsets,
            total_verts: total,
        }
    }

    fn edge_vert(&self, edge: u32, k: i64) -> i64 {
        self.order.coarse_verts as i64 + i64::from(edge) * self.r2 + k
    }

    fn vert_index(&self, param: VertParam) -> Option<i64> {
        match param {
            VertParam::Coarse(v) => Some(i64::from(v)),
            VertParam::Edge(e, t) => {
                let t = i64::from(t);
                (t > 0 && t < self.g).then(|| self.edge_vert(e, t - 1))
            }
            VertParam::Inner => None,
        }
    }

    /// Index of the inner vertex at an inner corner (`subdiv_foreach_inner_vertices_*`).
    fn inner_index(&self, [f, c, x, y]: CornerParam) -> Option<i64> {
        let n = self.order.coarse_faces.get(f as usize)?.len() as i64;
        let start = self.face_offsets[f as usize];
        let (c, x, y) = (i64::from(c), i64::from(x), i64::from(y));
        if n == 4 {
            let inside = (1..self.g).contains(&x) && (1..self.g).contains(&y);
            return inside.then(|| start + (y - 1) * self.r2 + (x - 1));
        }
        let p = self.p;
        if x == p && y == p {
            return Some(start);
        }
        // The line towards the center from the entering edge belongs to the previous patch.
        let (c, x, y) = if y == p {
            ((c + n - 1) % n, p, x)
        } else {
            (c, x, y)
        };
        let inside = (1..=p).contains(&x) && (1..p).contains(&y);
        inside.then(|| start + 1 + c * p * (p - 1) + (y - 1) * p + (x - 1))
    }

    /// Ptex cells (lower-left corners) in Blender's face order (`subdiv_foreach_loops_*`).
    fn cells(&self) -> Vec<[i64; 4]> {
        let mut cells = Vec::new();
        let g = self.g;
        for (f, face) in self.order.coarse_faces.iter().enumerate() {
            let f = f as i64;
            if face.len() == 4 {
                for y in 1..g - 1 {
                    cells.extend((1..g - 1).map(|x| [f, 0, x, y]));
                }
                cells.extend((0..g - 1).map(|i| [f, 0, i, 0]));
                cells.extend((0..g - 1).map(|i| [f, 0, g - 1, i]));
                cells.extend((0..g - 1).map(|i| [f, 0, g - 1 - i, g - 1]));
                cells.extend((0..g - 1).map(|i| [f, 0, 0, g - 1 - i]));
                continue;
            }
            let (n, p) = (face.len() as i64, self.p);
            for c in 0..n {
                for y in 1..p - 1 {
                    cells.extend((1..p).map(|x| [f, c, x, y]));
                }
            }
            for c in 0..n {
                cells.extend((1..p - 1).map(|row| [f, (c + 1) % n, row, p - 1]));
            }
            if p >= 2 {
                cells.extend((0..n).map(|c| [f, c, p - 1, p - 1]));
            }
            for c in 0..n {
                cells.extend((0..p).map(|i| [f, c, i, 0]));
                cells.extend((0..p - 1).map(|i| [f, c, 0, i + 1]));
            }
        }
        cells
    }

    /// Edges in Blender's order: every coarse edge's chain, then each face's inner edges.
    fn edges(&self) -> Vec<[i64; 2]> {
        let mut out = Vec::new();
        for (e, &[a, b]) in self.order.coarse_edges.iter().enumerate() {
            let mut last = i64::from(a);
            for k in 0..self.r2 {
                let v = self.edge_vert(e as u32, k);
                out.push([last, v]);
                last = v;
            }
            out.push([last, i64::from(b)]);
        }
        for f in 0..self.order.coarse_faces.len() {
            if self.order.coarse_faces[f].len() == 4 {
                self.quad_edges(f, &mut out);
            } else {
                self.ngon_edges(f, &mut out);
            }
        }
        out
    }

    /// The `k`-th vertex inside the face's corner edge, counted from that corner.
    fn side_vert(&self, f: usize, corner: usize, edge_corner: usize, k: i64) -> i64 {
        let vert = self.order.coarse_faces[f][corner];
        let edge = self.order.coarse_face_edges[f][edge_corner];
        let flip = self.order.coarse_edges[edge as usize][1] == vert;
        self.edge_vert(edge, if flip { self.g - 2 - k } else { k })
    }

    fn grid_edges(out: &mut Vec<[i64; 2]>, start: i64, width: i64, rows: i64) {
        out.extend((0..width - 1).map(|i| [start + i, start + i + 1]));
        for row in 0..rows - 1 {
            let s = start + row * width;
            out.extend((0..width).map(|i| [s + i, s + i + width]));
            out.extend((0..width - 1).map(|i| [s + width + i, s + width + i + 1]));
        }
    }

    /// `subdiv_foreach_edges_all_patches_regular`.
    fn quad_edges(&self, f: usize, out: &mut Vec<[i64; 2]>) {
        let (r2, start) = (self.r2, self.face_offsets[f]);
        Self::grid_edges(out, start, r2, r2);
        for corner in 0..4 {
            let (side, stride) = match corner {
                0 => (start, 1),
                1 => (start + r2 - 1, r2),
                2 => (start + r2 * r2 - 1, -1),
                _ => (start + r2 * (r2 - 1), -r2),
            };
            out.extend((0..r2).map(|i| [self.side_vert(f, corner, corner, i), side + stride * i]));
        }
    }

    /// `subdiv_foreach_edges_all_patches_special`.
    fn ngon_edges(&self, f: usize, out: &mut Vec<[i64; 2]>) {
        let n = self.order.coarse_faces[f].len();
        let (p, pr) = (self.p, self.p + 1);
        let (inner, per_patch) = (p - 1, p * (p - 1));
        let center = self.face_offsets[f];
        let start = center + 1;
        for c in 0..n as i64 {
            Self::grid_edges(out, start + c * per_patch, inner + 1, inner);
        }
        for c in 0..n as i64 {
            let next = (c + 1) % n as i64;
            let cur = start + c * per_patch + inner;
            let nxt = start + next * per_patch + per_patch - pr + 1;
            out.extend((0..inner).map(|r| [cur + r * (inner + 1), nxt + r]));
        }
        if pr >= 3 {
            out.extend((0..n as i64).map(|c| [center, start + c * per_patch + per_patch - 1]));
        }
        for c in 0..n {
            let prev = (c + n - 1) % n;
            let patch = start + per_patch * c as i64;
            let side = if pr >= 3 { patch } else { center };
            out.extend((0..pr - 1).map(|i| [self.side_vert(f, c, c, i), side + i]));
            if pr >= 3 {
                out.extend(
                    (0..pr - 2).map(|i| [self.side_vert(f, c, prev, i), patch + (inner + 1) * i]),
                );
            }
        }
    }
}

/// Element maps from Blender's order to the refined mesh's order.
struct Permutation {
    /// Blender vertex index of every refined vertex.
    vert_index: Vec<u32>,
    /// Refined vertex at every Blender vertex index.
    verts: Vec<usize>,
    edges: Vec<usize>,
    edge_verts: Vec<[u32; 2]>,
    faces: Vec<usize>,
    corners: Vec<usize>,
}

impl SubdivOrder {
    fn vertex_indices(&self, layout: &Layout<'_>, pt: &PointTable) -> Option<Vec<u32>> {
        let mut index: Vec<Option<i64>> =
            self.verts.iter().map(|&v| layout.vert_index(v)).collect();
        for (&param, &v) in self.corners.iter().zip(&pt.face_corners) {
            if self.verts[v as usize] != VertParam::Inner {
                continue;
            }
            let i = layout.inner_index(param)?;
            match index[v as usize] {
                Some(existing) if existing != i => return None,
                _ => index[v as usize] = Some(i),
            }
        }
        let mut seen = vec![false; index.len()];
        let mut out = Vec::with_capacity(index.len());
        for i in index {
            let i = usize::try_from(i?).ok()?;
            if std::mem::replace(seen.get_mut(i)?, true) {
                return None;
            }
            out.push(i as u32);
        }
        Some(out)
    }

    fn face_maps(&self, layout: &Layout<'_>, pt: &PointTable) -> Option<(Vec<usize>, Vec<usize>)> {
        let nf = pt.face_count();
        let mut by_cell = HashMap::with_capacity(nf);
        for f in 0..nf {
            let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
            let params = self.corners.get(s..e)?;
            let [face, patch, ..] = *params.first()?;
            if e - s != 4 || params.iter().any(|c| c[0] != face || c[1] != patch) {
                return None;
            }
            let x = params.iter().map(|c| c[2]).min()?;
            let y = params.iter().map(|c| c[3]).min()?;
            by_cell.insert([face, patch, x, y].map(i64::from), f);
        }
        let cells = layout.cells();
        if cells.len() != nf {
            return None;
        }
        let mut faces = Vec::with_capacity(nf);
        let mut corners = Vec::with_capacity(nf * 4);
        for cell @ [_, _, x, y] in cells {
            let f = *by_cell.get(&cell)?;
            faces.push(f);
            let s = pt.face_offsets[f] as usize;
            for (dx, dy) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                let target = [x + dx, y + dy];
                let k = (0..4).find(|&k| {
                    let c = self.corners[s + k];
                    [i64::from(c[2]), i64::from(c[3])] == target
                })?;
                corners.push(s + k);
            }
        }
        Some((faces, corners))
    }

    fn permutation(&self, pt: &PointTable) -> Option<Permutation> {
        if !self.valid
            || self.first_step
            || self.verts.len() != pt.positions.len()
            || self.corners.len() != pt.face_corners.len()
        {
            return None;
        }
        let layout = Layout::new(self);
        if usize::try_from(layout.total_verts).ok()? != pt.positions.len() {
            return None;
        }
        let vert_index = self.vertex_indices(&layout, pt)?;
        let mut verts = vec![0; vert_index.len()];
        for (v, &i) in vert_index.iter().enumerate() {
            verts[i as usize] = v;
        }
        let (faces, corners) = self.face_maps(&layout, pt)?;
        let by_verts: HashMap<[u32; 2], usize> = pt
            .edges
            .iter()
            .enumerate()
            .map(|(e, &[a, b])| {
                let (a, b) = (vert_index[a as usize], vert_index[b as usize]);
                ([a.min(b), a.max(b)], e)
            })
            .collect();
        let blender_edges = layout.edges();
        if blender_edges.len() != pt.edges.len() || by_verts.len() != pt.edges.len() {
            return None;
        }
        let mut edges = Vec::with_capacity(blender_edges.len());
        let mut edge_verts = Vec::with_capacity(blender_edges.len());
        for [a, b] in blender_edges {
            let (a, b) = (u32::try_from(a).ok()?, u32::try_from(b).ok()?);
            edges.push(*by_verts.get(&[a.min(b), a.max(b)])?);
            edge_verts.push([a, b]);
        }
        Some(Permutation {
            vert_index,
            verts,
            edges,
            edge_verts,
            faces,
            corners,
        })
    }

    /// Reorders the fully refined `pt` into Blender's element order. Leaves `pt` untouched when
    /// the refinement does not line up with Blender's ptex layout.
    pub(crate) fn apply(&self, pt: &mut PointTable) -> bool {
        let Some(perm) = self.permutation(pt) else {
            return false;
        };
        reorder(&mut pt.positions, &perm.verts);
        reorder(&mut pt.normals, &perm.verts);
        reorder(&mut pt.radii, &perm.verts);
        reorder(&mut pt.corner_uvs, &perm.corners);
        reorder(&mut pt.face_materials, &perm.faces);
        reorder(&mut pt.face_smooth, &perm.faces);
        for ((domain, _), column) in &mut pt.attributes {
            let order = match domain {
                AttrDomainIr::Point => &perm.verts,
                AttrDomainIr::Edge => &perm.edges,
                AttrDomainIr::Face => &perm.faces,
                AttrDomainIr::Corner => &perm.corners,
                _ => continue,
            };
            *column = gather_column(column, order);
        }
        pt.face_corners = perm
            .corners
            .iter()
            .map(|&c| perm.vert_index[pt.face_corners[c] as usize])
            .collect();
        pt.face_offsets = (0..=perm.faces.len() as u32).map(|f| f * 4).collect();
        pt.edges = perm.edge_verts;
        true
    }
}

/// Marks the coarse edges that belong to no face.
pub(crate) fn loose_edges(pt: &PointTable) -> Vec<bool> {
    let mut loose = vec![true; pt.edges.len()];
    for e in corner_edges_from_table(pt) {
        if let Some(flag) = loose.get_mut(e as usize) {
            *flag = false;
        }
    }
    loose
}

/// Blender's `key_curve_position_weights` for `KEY_BSPLINE` (`0.666_666_7` is its
/// `0.66666666f` as an `f32`).
fn bspline_weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        -0.166_666_66 * t3 + 0.5 * t2 - 0.5 * t + 0.166_666_66,
        0.5 * t3 - t2 + 0.666_666_7,
        -0.5 * t3 + 0.5 * t2 + 0.5 * t + 0.166_666_66,
        0.166_666_66 * t3,
    ]
}

/// Places the vertices of loose coarse edges on Blender's uniform cubic B-spline through the
/// edge chain (`mesh_interpolate_position_on_edge`), end points included. A vertex continues the
/// chain only when it has exactly two edges; otherwise the curve is extrapolated, which keeps it
/// in place. Expects `pt` in Blender's order (see [`SubdivOrder::apply`]).
pub(crate) fn smooth_loose_edges(
    pt: &mut PointTable,
    coarse_positions: &[Vec3],
    coarse_edges: &[[u32; 2]],
    loose: &[bool],
    levels: u32,
) {
    let mut vert_edges = vec![Vec::new(); coarse_positions.len()];
    for (e, &[a, b]) in coarse_edges.iter().enumerate() {
        vert_edges[a as usize].push(e);
        vert_edges[b as usize].push(e);
    }
    let neighbor = |v: u32, e: usize| -> Option<Vec3> {
        let edges = &vert_edges[v as usize];
        let other = *edges
            .iter()
            .find(|&&o| o != e)
            .filter(|_| edges.len() == 2)?;
        let [a, b] = coarse_edges[other];
        Some(coarse_positions[if a == v { b } else { a } as usize])
    };
    let grid = 1_u32 << levels;
    let inv = 1.0 / grid as f32;
    let nv = coarse_positions.len();
    for (e, &[a, b]) in coarse_edges.iter().enumerate() {
        if !loose[e] {
            continue;
        }
        let (p1, p2) = (coarse_positions[a as usize], coarse_positions[b as usize]);
        let p0 = neighbor(a, e).unwrap_or(p1 * 2.0 - p2);
        let p3 = neighbor(b, e).unwrap_or(p2 * 2.0 - p1);
        for i in 0..=grid {
            let index = match i {
                0 => a as usize,
                i if i == grid => b as usize,
                i => nv + e * (grid as usize - 1) + (i as usize - 1),
            };
            let w = bspline_weights(i as f32 * inv);
            if let Some(position) = pt.positions.get_mut(index) {
                *position = p0 * w[0] + p1 * w[1] + p2 * w[2] + p3 * w[3];
            }
        }
    }
}

/// Reorders `values` to `order` when it holds one value per element.
fn reorder<T: Copy>(values: &mut Vec<T>, order: &[usize]) {
    if values.len() == order.len() {
        *values = order.iter().map(|&i| values[i]).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{GeoData, PointTable, mesh_ops::subdivide_mesh};
    use bevy_math::Vec3;

    // Blender 5.2 Subdivide Mesh (level 2) of a pentagon, a triangle and a quad sharing edges,
    // plus a loose edge and a loose vertex, built with `Mesh.from_pydata`.
    const POSITIONS: [[f32; 3]; 71] = [
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.6, 1.4, 0.0],
        [1.0, 2.4, 0.0],
        [-0.6, 1.4, 0.0],
        [3.5, 0.4, 0.0],
        [2.0, -1.5, 0.0],
        [0.0, -1.5, 0.0],
        [5.0, 5.0, 0.0],
        [6.0, 5.0, 0.0],
        [7.0, 7.0, 0.0],
        [5.25, 5.0, 0.0],
        [5.5, 5.0, 0.0],
        [5.75, 5.0, 0.0],
        [-0.15, 0.35, 0.0],
        [-0.3, 0.7, 0.0],
        [-0.45, 1.05, 0.0],
        [0.5, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.5, 0.0, 0.0],
        [2.15, 0.35, 0.0],
        [2.3, 0.7, 0.0],
        [2.45, 1.05, 0.0],
        [2.2, 1.65, 0.0],
        [1.8, 1.9, 0.0],
        [1.4, 2.15, 0.0],
        [0.6, 2.15, 0.0],
        [0.2, 1.9, 0.0],
        [-0.2, 1.65, 0.0],
        [2.375, 0.1, 0.0],
        [2.75, 0.2, 0.0],
        [3.125, 0.3, 0.0],
        [2.825, 1.15, 0.0],
        [3.05, 0.9, 0.0],
        [3.275, 0.65, 0.0],
        [0.0, -0.375, 0.0],
        [0.0, -0.75, 0.0],
        [0.0, -1.125, 0.0],
        [1.5, -1.5, 0.0],
        [1.0, -1.5, 0.0],
        [0.5, -1.5, 0.0],
        [2.0, -0.375, 0.0],
        [2.0, -0.75, 0.0],
        [2.0, -1.125, 0.0],
        [1.0, 1.04, 0.0],
        [0.425, 0.435, 0.0],
        [1.0, 0.52, 0.0],
        [1.575, 0.435, 0.0],
        [1.65, 0.87, 0.0],
        [1.925, 1.26, 0.0],
        [1.4, 1.47, 0.0],
        [1.0, 1.81, 0.0],
        [0.6, 1.47, 0.0],
        [0.075, 1.26, 0.0],
        [0.35, 0.87, 0.0],
        [2.7, 0.6, 0.0],
        [2.4375, 0.375, 0.0],
        [2.725, 0.4, 0.0],
        [3.0, 0.525, 0.0],
        [2.875, 0.75, 0.0],
        [2.6625, 0.9, 0.0],
        [2.5, 0.65, 0.0],
        [0.5, -0.375, 0.0],
        [0.5, -0.75, 0.0],
        [0.5, -1.125, 0.0],
        [1.0, -0.375, 0.0],
        [1.0, -0.75, 0.0],
        [1.0, -1.125, 0.0],
        [1.5, -0.375, 0.0],
        [1.5, -0.75, 0.0],
        [1.5, -1.125, 0.0],
    ];
    const EDGES: [[u32; 2]; 116] = [
        [8, 11],
        [11, 12],
        [12, 13],
        [13, 9],
        [0, 14],
        [14, 15],
        [15, 16],
        [16, 4],
        [0, 17],
        [17, 18],
        [18, 19],
        [19, 1],
        [1, 20],
        [20, 21],
        [21, 22],
        [22, 2],
        [2, 23],
        [23, 24],
        [24, 25],
        [25, 3],
        [3, 26],
        [26, 27],
        [27, 28],
        [28, 4],
        [1, 29],
        [29, 30],
        [30, 31],
        [31, 5],
        [2, 32],
        [32, 33],
        [33, 34],
        [34, 5],
        [0, 35],
        [35, 36],
        [36, 37],
        [37, 7],
        [6, 38],
        [38, 39],
        [39, 40],
        [40, 7],
        [1, 41],
        [41, 42],
        [42, 43],
        [43, 6],
        [45, 46],
        [47, 48],
        [49, 50],
        [51, 52],
        [53, 54],
        [46, 47],
        [48, 49],
        [50, 51],
        [52, 53],
        [54, 45],
        [44, 46],
        [44, 48],
        [44, 50],
        [44, 52],
        [44, 54],
        [17, 45],
        [18, 46],
        [14, 45],
        [20, 47],
        [21, 48],
        [19, 47],
        [23, 49],
        [24, 50],
        [22, 49],
        [26, 51],
        [27, 52],
        [25, 51],
        [16, 53],
        [15, 54],
        [28, 53],
        [56, 57],
        [58, 59],
        [60, 61],
        [57, 58],
        [59, 60],
        [61, 56],
        [55, 57],
        [55, 59],
        [55, 61],
        [29, 56],
        [30, 57],
        [20, 56],
        [34, 58],
        [33, 59],
        [31, 58],
        [22, 60],
        [21, 61],
        [32, 60],
        [62, 63],
        [63, 64],
        [62, 65],
        [63, 66],
        [64, 67],
        [65, 66],
        [66, 67],
        [65, 68],
        [66, 69],
        [67, 70],
        [68, 69],
        [69, 70],
        [35, 62],
        [36, 63],
        [37, 64],
        [40, 64],
        [39, 67],
        [38, 70],
        [43, 70],
        [42, 69],
        [41, 68],
        [19, 68],
        [18, 65],
        [17, 62],
    ];
    const FACES: [[u32; 4]; 48] = [
        [45, 46, 44, 54],
        [47, 48, 44, 46],
        [49, 50, 44, 48],
        [51, 52, 44, 50],
        [53, 54, 44, 52],
        [0, 17, 45, 14],
        [17, 18, 46, 45],
        [14, 45, 54, 15],
        [1, 20, 47, 19],
        [20, 21, 48, 47],
        [19, 47, 46, 18],
        [2, 23, 49, 22],
        [23, 24, 50, 49],
        [22, 49, 48, 21],
        [3, 26, 51, 25],
        [26, 27, 52, 51],
        [25, 51, 50, 24],
        [4, 16, 53, 28],
        [16, 15, 54, 53],
        [28, 53, 52, 27],
        [56, 57, 55, 61],
        [58, 59, 55, 57],
        [60, 61, 55, 59],
        [1, 29, 56, 20],
        [29, 30, 57, 56],
        [20, 56, 61, 21],
        [5, 34, 58, 31],
        [34, 33, 59, 58],
        [31, 58, 57, 30],
        [2, 22, 60, 32],
        [22, 21, 61, 60],
        [32, 60, 59, 33],
        [62, 63, 66, 65],
        [63, 64, 67, 66],
        [65, 66, 69, 68],
        [66, 67, 70, 69],
        [0, 35, 62, 17],
        [35, 36, 63, 62],
        [36, 37, 64, 63],
        [37, 7, 40, 64],
        [64, 40, 39, 67],
        [67, 39, 38, 70],
        [70, 38, 6, 43],
        [69, 70, 43, 42],
        [68, 69, 42, 41],
        [19, 68, 41, 1],
        [18, 65, 68, 19],
        [17, 62, 65, 18],
    ];

    fn coarse() -> PointTable {
        let verts = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.6, 1.4],
            [1.0, 2.4],
            [-0.6, 1.4],
            [3.5, 0.4],
            [2.0, -1.5],
            [0.0, -1.5],
            [5.0, 5.0],
            [6.0, 5.0],
            [7.0, 7.0],
        ];
        let faces: [&[u32]; 3] = [&[0, 1, 2, 3, 4], &[1, 5, 2], &[0, 7, 6, 1]];
        let mut pt = PointTable {
            positions: verts.iter().map(|&[x, y]| Vec3::new(x, y, 0.0)).collect(),
            edges: vec![
                [8, 9],
                [0, 4],
                [0, 1],
                [1, 2],
                [2, 3],
                [3, 4],
                [1, 5],
                [2, 5],
                [0, 7],
                [6, 7],
                [1, 6],
            ],
            face_offsets: vec![0],
            face_materials: vec![0; 3],
            face_smooth: vec![true; 3],
            ..PointTable::default()
        };
        for face in faces {
            pt.face_corners.extend_from_slice(face);
            pt.face_offsets.push(pt.face_corners.len() as u32);
        }
        pt
    }

    #[test]
    fn subdivided_elements_follow_blenders_order() {
        let geo = GeoData {
            points: coarse(),
            ..GeoData::default()
        };
        let out = subdivide_mesh(geo, 2).points;
        assert_eq!(out.edges, EDGES);
        assert_eq!(
            out.face_offsets,
            (0..=48).map(|f| f * 4).collect::<Vec<u32>>()
        );
        assert_eq!(out.face_corners, FACES.concat());
        assert_eq!(out.positions.len(), POSITIONS.len());
        for (i, (ours, theirs)) in out.positions.iter().zip(POSITIONS).enumerate() {
            let gap = (*ours - Vec3::from_array(theirs)).length();
            assert!(gap < 1.0e-5, "vertex {i}: {ours} vs Blender {theirs:?}");
        }
    }
}
