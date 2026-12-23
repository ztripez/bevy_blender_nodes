//! Ports of Blender's polygon tessellation: ear clipping (`BLI_polyfill_calc`, `polyfill_2d.cc`),
//! edge-rotation beautification (`BLI_polyfill_beautify`, `polyfill_2d_beautify.cc`), the
//! projection it runs in (`axis_dominant_v3_to_m3_negate`) and the quad split tests used by
//! `mesh_triangulate.cc`. The arithmetic is single precision and follows Blender's evaluation
//! order, so ties and near-degenerate cases resolve the same way.

use bevy_math::Vec3;

type V2 = [f32; 2];

const UNSET: usize = usize::MAX;

/// `cross_tri_v2`.
fn cross_tri_v2(v1: V2, v2: V2, v3: V2) -> f32 {
    (v1[0] - v2[0]) * (v2[1] - v3[1]) + (v1[1] - v2[1]) * (v3[0] - v2[0])
}

/// `cross_tri_v3`.
fn cross_tri_v3(v1: Vec3, v2: Vec3, v3: Vec3) -> Vec3 {
    let n1 = v1 - v2;
    let n2 = v2 - v3;
    Vec3::new(
        n1.y * n2.z - n1.z * n2.y,
        n1.z * n2.x - n1.x * n2.z,
        n1.x * n2.y - n1.y * n2.x,
    )
}

/// `normalize_v3`: returns the normalized vector and the original length (zero when tiny).
fn normalize_v3(v: Vec3) -> (Vec3, f32) {
    let d = v.x * v.x + v.y * v.y + v.z * v.z;
    if d > 1.0e-35 {
        let len = d.sqrt();
        (v * (1.0 / len), len)
    } else {
        (Vec3::ZERO, 0.0)
    }
}

/// `ortho_basis_v3v3_v3`.
fn ortho_basis(n: Vec3) -> (Vec3, Vec3) {
    let f = n.x * n.x + n.y * n.y;
    if f > f32::EPSILON {
        let d = 1.0 / f.sqrt();
        let n1 = Vec3::new(n.y * d, -n.x * d, 0.0);
        let n2 = Vec3::new(-n.z * n1.y, n.z * n1.x, n.x * n1.y - n.y * n1.x);
        (n1, n2)
    } else {
        let x = if n.z < 0.0 { -1.0 } else { 1.0 };
        (Vec3::new(x, 0.0, 0.0), Vec3::Y)
    }
}

/// `axis_dominant_v3_to_m3` followed by `mul_v2_m3v3`: projects `v` onto the plane of `normal`.
#[derive(Clone, Copy)]
struct Projection(Vec3, Vec3);

impl Projection {
    fn new(normal: Vec3) -> Self {
        let (a, b) = ortho_basis(normal);
        Self(a, b)
    }

    fn apply(self, v: Vec3) -> V2 {
        [
            self.0.x * v.x + self.0.y * v.y + self.0.z * v.z,
            self.1.x * v.x + self.1.y * v.y + self.1.z * v.z,
        ]
    }
}

/// Blender's face normal (`bke::mesh::face_normal_calc` for n-gons): Newell's method starting
/// from the last corner, falling back to +Z for degenerate faces.
pub(crate) fn face_normal(positions: &[Vec3], verts: &[u32]) -> Vec3 {
    let mut n = Vec3::ZERO;
    let mut prev = positions[verts[verts.len() - 1] as usize];
    for &v in verts {
        let curr = positions[v as usize];
        n.x += (prev.y - curr.y) * (prev.z + curr.z);
        n.y += (prev.z - curr.z) * (prev.x + curr.x);
        n.z += (prev.x - curr.x) * (prev.y + curr.y);
        prev = curr;
    }
    let (n, len) = normalize_v3(n);
    if len == 0.0 { Vec3::Z } else { n }
}

/// Triangulates one n-gon the way Blender's mesh code does: project along the negated face
/// normal, ear-clip (`BLI_polyfill_calc`), then optionally `BLI_polyfill_beautify`. Returns
/// triangles as indices into `verts`.
pub(crate) fn ngon_tris(
    positions: &[Vec3],
    verts: &[u32],
    normal: Vec3,
    beautify: bool,
) -> Vec<[usize; 3]> {
    let proj = Projection::new(-normal);
    let coords: Vec<V2> = verts
        .iter()
        .map(|&v| proj.apply(positions[v as usize]))
        .collect();
    let mut tris = polyfill_calc(&coords, 1);
    if beautify && coords.len() > 3 {
        polyfill_beautify(&coords, &mut tris);
    }
    tris.into_iter()
        .map(|[a, b, c]| [a as usize, b as usize, c as usize])
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sign {
    Concave,
    Tangential,
    Convex,
}

/// `span_tri_v2_sign`: the sign of `area_tri_signed_v2_alt_2x(v3, v2, v1)`.
fn span_sign(v1: V2, v2: V2, v3: V2) -> Sign {
    let d2 = [v2[0] - v3[0], v2[1] - v3[1]];
    let d3 = [v1[0] - v3[0], v1[1] - v3[1]];
    let a = d2[0] * d3[1] - d3[0] * d2[1];
    if a > 0.0 {
        Sign::Convex
    } else if a == 0.0 {
        Sign::Tangential
    } else {
        Sign::Concave
    }
}

/// `TriIsectPrecomputed`: inclusive point-in-triangle test.
fn point_in_tri(vs: [V2; 3], co: V2) -> bool {
    let edge = [
        [vs[1][0] - vs[0][0], vs[1][1] - vs[0][1]],
        [vs[2][0] - vs[1][0], vs[2][1] - vs[1][1]],
        [vs[0][0] - vs[2][0], vs[0][1] - vs[2][1]],
    ];
    let c = [
        (edge[0][0] * vs[0][1]) - (vs[0][0] * edge[0][1]),
        (edge[1][0] * vs[1][1]) - (vs[1][0] * edge[1][1]),
        (edge[2][0] * vs[2][1]) - (vs[2][0] * edge[2][1]),
    ];
    let side = |k: usize| (edge[k][1] * co[0]) - (edge[k][0] * co[1]) + c[k] >= 0.0;
    side(1) && side(2) && side(0)
}

/// The circular list `PolyFill` clips ears from. Slots are list nodes; `index` maps a slot to
/// its coordinate. `blocking` holds the non-convex coordinates still in the polygon (Blender's
/// KD-tree, whose lookups are exact, so a linear scan gives the same answers).
struct PolyFill<'a> {
    coords: &'a [V2],
    next: Vec<usize>,
    prev: Vec<usize>,
    index: Vec<usize>,
    sign: Vec<Sign>,
    blocking: Vec<bool>,
    head: usize,
    len: usize,
    concave: usize,
    tris: Vec<[u32; 3]>,
}

impl PolyFill<'_> {
    fn sign_calc(&mut self, pi: usize) {
        let c = self.coords;
        self.sign[pi] = span_sign(
            c[self.index[self.prev[pi]]],
            c[self.index[pi]],
            c[self.index[self.next[pi]]],
        );
    }

    fn ear_tip_check(&self, pi: usize, accept: Sign) -> bool {
        if self.concave == 0 {
            return true;
        }
        if self.sign[pi] != accept {
            return false;
        }
        let ind = [
            self.index[pi],
            self.index[self.next[pi]],
            self.index[self.prev[pi]],
        ];
        let vs = ind.map(|i| self.coords[i]);
        !(0..self.coords.len())
            .any(|i| self.blocking[i] && !ind.contains(&i) && point_in_tri(vs, self.coords[i]))
    }

    fn ear_tip_find(&self, init: usize, reverse: bool) -> usize {
        for accept in [Sign::Convex, Sign::Tangential] {
            let mut pi = init;
            for _ in 0..self.len {
                if self.ear_tip_check(pi, accept) {
                    return pi;
                }
                pi = if reverse {
                    self.prev[pi]
                } else {
                    self.next[pi]
                };
            }
        }
        let mut pi = init;
        for _ in 0..self.len {
            if self.sign[pi] != Sign::Concave {
                return pi;
            }
            pi = self.next[pi];
        }
        pi
    }

    fn ear_tip_cut(&mut self, pi: usize) {
        let (p, n) = (self.prev[pi], self.next[pi]);
        self.tris.push([
            self.index[p] as u32,
            self.index[pi] as u32,
            self.index[n] as u32,
        ]);
        self.blocking[self.index[pi]] = false;
        self.next[p] = n;
        self.prev[n] = p;
        if self.head == pi {
            self.head = n;
        }
        self.len -= 1;
    }

    /// Re-evaluates a neighbour of a clipped ear (it can only turn convex).
    fn refresh(&mut self, pi: usize) {
        if self.sign[pi] != Sign::Convex {
            self.sign_calc(pi);
            if self.sign[pi] == Sign::Convex {
                self.concave -= 1;
                self.blocking[self.index[pi]] = false;
            }
        }
    }

    fn triangulate(&mut self) {
        let mut init = self.head;
        let mut reverse = false;
        while self.len > 3 {
            let ear = self.ear_tip_find(init, reverse);
            if self.sign[ear] != Sign::Convex {
                self.concave -= 1;
            }
            let (p, n) = (self.prev[ear], self.next[ear]);
            self.ear_tip_cut(ear);
            self.refresh(p);
            self.refresh(n);
            init = if reverse { self.prev[p] } else { self.next[n] };
            if self.sign[init] != Sign::Convex {
                init = if reverse {
                    self.prev[init]
                } else {
                    self.next[init]
                };
                reverse = !reverse;
            }
        }
        if self.len == 3 {
            let a = self.head;
            let b = self.next[a];
            let c = self.next[b];
            self.tris.push([
                self.index[a] as u32,
                self.index[b] as u32,
                self.index[c] as u32,
            ]);
        }
    }
}

/// `cross_poly_v2` (trapezium rule).
fn cross_poly_v2(coords: &[V2]) -> f32 {
    let mut prev = coords[coords.len() - 1];
    let mut cross = 0.0;
    for &curr in coords {
        cross += (prev[0] - curr[0]) * (curr[1] + prev[1]);
        prev = curr;
    }
    cross
}

/// `BLI_polyfill_calc`: ear-clipping triangulation of a simple 2D polygon. `coords_sign` is 1
/// for clockwise input, -1 for counter-clockwise and 0 to detect it.
pub(crate) fn polyfill_calc(coords: &[V2], coords_sign: i32) -> Vec<[u32; 3]> {
    let n = coords.len();
    if n < 3 {
        return Vec::new();
    }
    let sign = if coords_sign == 0 {
        if cross_poly_v2(coords) <= 0.0 { 1 } else { -1 }
    } else {
        coords_sign
    };
    let mut pf = PolyFill {
        coords,
        next: (0..n).map(|i| (i + 1) % n).collect(),
        prev: (0..n).map(|i| (i + n - 1) % n).collect(),
        index: (0..n)
            .map(|i| if sign == 1 { i } else { n - 1 - i })
            .collect(),
        sign: vec![Sign::Convex; n],
        blocking: vec![false; n],
        head: 0,
        len: n,
        concave: 0,
        tris: Vec::with_capacity(n - 2),
    };
    for pi in 0..n {
        pf.sign_calc(pi);
        if pf.sign[pi] != Sign::Convex {
            pf.concave += 1;
            pf.blocking[pf.index[pi]] = true;
        }
    }
    pf.triangulate();
    pf.tris
}

/// `BLI_polyfill_beautify_quad_rotate_calc_ex`: negative when splitting the quad along (1-3)
/// beats the current (2-4) diagonal. Also returns the quad area used to scale the threshold.
pub(crate) fn quad_rotate_cost(
    v1: V2,
    v2: V2,
    v3: V2,
    v4: V2,
    lock_degenerate: bool,
) -> (f32, f32) {
    const EPS_ZERO_AREA: f32 = 1e-12;
    let a234 = cross_tri_v2(v2, v3, v4);
    let a241 = cross_tri_v2(v2, v4, v1);
    let a123 = cross_tri_v2(v1, v2, v3);
    let a134 = cross_tri_v2(v1, v3, v4);
    let area = (a234.abs() + a241.abs() + a123.abs() + a134.abs()) / 8.0;
    if (a123 >= 0.0) != (a134 >= 0.0) || a123.abs() <= EPS_ZERO_AREA || a134.abs() <= EPS_ZERO_AREA
    {
        return (f32::MAX, area);
    }
    if (a234 >= 0.0) != (a241 >= 0.0) {
        return (if lock_degenerate { f32::MAX } else { -f32::MAX }, area);
    }
    if a234.abs() <= EPS_ZERO_AREA || a241.abs() <= EPS_ZERO_AREA {
        return (-f32::MAX, area);
    }
    let len = |a: V2, b: V2| ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt();
    let (l12, l23, l34, l41) = (len(v1, v2), len(v2, v3), len(v3, v4), len(v4, v1));
    let (l13, l24) = (len(v1, v3), len(v2, v4));
    let fac_24 = a234.abs() / (l23 + l34 + l24) + a241.abs() / (l41 + l12 + l24);
    let fac_13 = a123.abs() / (l12 + l23 + l13) + a134.abs() / (l34 + l41 + l13);
    (fac_24 - fac_13, area)
}

/// `BLI_polyfill_edge_calc_rotate_beauty__area` for a 3D quad.
fn edge_rotate_beauty_area(v1: Vec3, v2: Vec3, v3: Vec3, v4: Vec3, lock_degenerate: bool) -> f32 {
    const EPS: f32 = 1e-5;
    let (no, scale) = normalize_v3(cross_tri_v3(v2, v3, v4) + cross_tri_v3(v2, v4, v1));
    if scale == 0.0 {
        return f32::MAX;
    }
    let proj = Projection::new(no);
    let [p1, p2, p3, p4] = [v1, v2, v3, v4].map(|v| proj.apply(v));
    let signum = |a: f32| {
        if a > EPS {
            1
        } else if a < -EPS {
            -1
        } else {
            0
        }
    };
    if signum(cross_tri_v2(p2, p3, p4) / scale) + signum(cross_tri_v2(p2, p4, p1) / scale) == 0 {
        return f32::MAX;
    }
    quad_rotate_cost(p1, p2, p3, p4, lock_degenerate).0
}

/// `is_quad_flip_v3`: bit 0 set when the (1-3) split folds, bit 1 when the (2-4) split does.
fn is_quad_flip_v3(v1: Vec3, v2: Vec3, v3: Vec3, v4: Vec3) -> u8 {
    let (d12, d23, d34, d41) = (v1 - v2, v2 - v3, v3 - v4, v4 - v1);
    let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
    let mut ret = 0;
    if dot(d12.cross(d23), d34.cross(d41)) < 0.0 {
        ret |= 1;
    }
    if dot(d23.cross(d34), d41.cross(d12)) < 0.0 {
        ret |= 2;
    }
    ret
}

/// `calc_quad_direction_beauty` (`mesh_triangulate.cc`): true for the (0-2) diagonal.
pub(crate) fn quad_beauty_uses_0_2(v0: Vec3, v1: Vec3, v2: Vec3, v3: Vec3) -> bool {
    let flip = is_quad_flip_v3(v1, v2, v3, v0);
    if flip & 1 != 0 {
        return true;
    }
    if flip & 2 != 0 {
        return false;
    }
    edge_rotate_beauty_area(v1, v2, v3, v0, false) > 0.0
}

/// `BLI_heap`: a binary min-heap with stable node handles, reproducing Blender's tie order.
#[derive(Default)]
struct Heap {
    tree: Vec<usize>,
    value: Vec<f32>,
    ptr: Vec<usize>,
    pos: Vec<usize>,
    free: Vec<usize>,
}

impl Heap {
    fn swap(&mut self, i: usize, j: usize) {
        let (pi, pj) = (self.tree[i], self.tree[j]);
        self.pos[pi] = j;
        self.tree[j] = pi;
        self.pos[pj] = i;
        self.tree[i] = pj;
    }

    fn less(&self, a: usize, b: usize) -> bool {
        self.value[self.tree[a]] < self.value[self.tree[b]]
    }

    fn down(&mut self, mut i: usize) {
        let size = self.tree.len();
        loop {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            let mut smallest = i;
            if l < size && self.less(l, smallest) {
                smallest = l;
            }
            if r < size && self.less(r, smallest) {
                smallest = r;
            }
            if smallest == i {
                break;
            }
            self.swap(i, smallest);
            i = smallest;
        }
    }

    fn up(&mut self, mut i: usize) {
        while i > 0 {
            let p = (i - 1) >> 1;
            if self.less(p, i) {
                break;
            }
            self.swap(p, i);
            i = p;
        }
    }

    fn insert(&mut self, value: f32, ptr: usize) -> usize {
        let node = if let Some(node) = self.free.pop() {
            self.value[node] = value;
            self.ptr[node] = ptr;
            node
        } else {
            self.value.push(value);
            self.ptr.push(ptr);
            self.pos.push(0);
            self.value.len() - 1
        };
        self.pos[node] = self.tree.len();
        self.tree.push(node);
        self.up(self.tree.len() - 1);
        node
    }

    fn pop_min(&mut self) -> usize {
        let node = self.tree[0];
        self.free.push(node);
        let last = self.tree.len() - 1;
        if last > 0 {
            self.swap(0, last);
            self.tree.pop();
            self.down(0);
        } else {
            self.tree.pop();
        }
        self.ptr[node]
    }

    fn remove(&mut self, node: usize) {
        let mut i = self.pos[node];
        while i > 0 {
            let p = (i - 1) >> 1;
            self.swap(p, i);
            i = p;
        }
        self.pop_min();
    }

    fn update(&mut self, node: usize, value: f32, ptr: usize) {
        self.ptr[node] = ptr;
        if value < self.value[node] {
            self.value[node] = value;
            self.up(self.pos[node]);
        } else if value > self.value[node] {
            self.value[node] = value;
            self.down(self.pos[node]);
        }
    }
}

#[derive(Clone, Copy)]
struct HalfEdge {
    v: usize,
    next: usize,
    radial: usize,
    base: usize,
}

struct Beautify<'a> {
    coords: &'a [V2],
    edges: Vec<HalfEdge>,
    heap: Heap,
    table: Vec<Option<usize>>,
}

impl Beautify<'_> {
    /// `polyedge_rotate_beauty_calc`.
    fn cost(&self, e_a: usize) -> (f32, f32) {
        let e = &self.edges;
        let e_b = e[e_a].radial;
        let a_other = e[e[e_a].next].next;
        let b_other = e[e[e_b].next].next;
        let c = |h: usize| self.coords[e[h].v];
        quad_rotate_cost(c(a_other), c(e_a), c(b_other), c(e_b), false)
    }

    /// `polyedge_beauty_cost_update_single`.
    fn update_single(&mut self, e: usize) {
        let i = self.edges[e].base;
        let (cost, area) = self.cost(e);
        if cost < -1e-6 * area.max(1.0) {
            match self.table[i] {
                Some(node) => self.heap.update(node, cost, e),
                None => self.table[i] = Some(self.heap.insert(cost, e)),
            }
        } else if let Some(node) = self.table[i].take() {
            self.heap.remove(node);
        }
    }

    /// `polyedge_rotate`: flips the shared diagonal of the two triangles around `e`.
    fn rotate(&mut self, e: usize) {
        let ed = &mut self.edges;
        let i0 = e;
        let i1 = ed[i0].next;
        let i2 = ed[i1].next;
        let i3 = ed[i0].radial;
        let i4 = ed[i3].next;
        let i5 = ed[i4].next;
        ed[i0].next = i2;
        ed[i1].next = i3;
        ed[i2].next = i4;
        ed[i3].next = i5;
        ed[i4].next = i0;
        ed[i5].next = i1;
        ed[i0].v = ed[i5].v;
        ed[i3].v = ed[i2].v;
    }

    fn run(&mut self) {
        while !self.heap.tree.is_empty() {
            let e = self.heap.pop_min();
            let base = self.edges[e].base;
            self.table[base] = None;
            self.rotate(e);
            let a0 = self.edges[e].next;
            let a1 = self.edges[a0].next;
            let r = self.edges[e].radial;
            let a2 = self.edges[r].next;
            let a3 = self.edges[a2].next;
            for h in [a0, a1, a2, a3] {
                if self.edges[h].base != UNSET {
                    self.update_single(h);
                }
            }
        }
    }
}

/// `BLI_polyfill_beautify`: rotates interior edges of a polygon's fan of triangles until no
/// rotation improves the area/perimeter ratio, rewriting `tris` in Blender's output order.
pub(crate) fn polyfill_beautify(coords: &[V2], tris: &mut [[u32; 3]]) {
    let coord_last = coords.len() - 1;
    let mut edges = Vec::with_capacity(tris.len() * 3);
    let mut order: Vec<([usize; 2], usize)> = Vec::new();
    for (i, tri) in tris.iter().enumerate() {
        for (j_prev, j_curr) in [(2, 0), (0, 1), (1, 2)] {
            let e_prev = i * 3 + j_prev;
            let (a, b) = (tri[j_prev] as usize, tri[j_curr] as usize);
            let pair = [a.min(b), a.max(b)];
            let boundary = pair[0] + 1 == pair[1] || (pair[0] == 0 && pair[1] == coord_last);
            if !boundary {
                order.push((pair, e_prev));
            }
        }
        for (j, &v) in tri.iter().enumerate() {
            edges.push(HalfEdge {
                v: v as usize,
                next: i * 3 + (j + 1) % 3,
                radial: UNSET,
                base: UNSET,
            });
        }
    }
    order.sort_unstable();
    for (base, pair) in order.chunks_exact(2).enumerate() {
        let (a, b) = (pair[0].1, pair[1].1);
        edges[a].radial = b;
        edges[b].radial = a;
        edges[a].base = base;
        edges[b].base = base;
    }
    let mut bt = Beautify {
        coords,
        table: vec![None; order.len() / 2],
        edges,
        heap: Heap::default(),
    };
    for i in 0..bt.edges.len() {
        let r = bt.edges[i].radial;
        if r != UNSET && r < i {
            let cost = bt.cost(i).0;
            if cost < 0.0 {
                let base = bt.edges[i].base;
                bt.table[base] = Some(bt.heap.insert(cost, i));
            }
        }
    }
    bt.run();
    let mut k = 0;
    for i in 0..bt.edges.len() {
        if bt.edges[i].v != UNSET {
            let mut e = i;
            for slot in &mut tris[k] {
                *slot = bt.edges[e].v as u32;
                bt.edges[e].v = UNSET;
                e = bt.edges[e].next;
            }
            k += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::mesh_ops::{TriangulateNgonMode, TriangulateQuadMode, triangulate_mesh};
    use crate::domain::{GeoData, PointTable};
    use bevy_math::Vec3;

    fn mesh(verts: &[[f32; 3]], faces: &[&[u32]]) -> GeoData {
        let mut pt = PointTable {
            positions: verts.iter().map(|&v| Vec3::from(v)).collect(),
            face_offsets: vec![0],
            ..PointTable::default()
        };
        for f in faces {
            pt.face_corners.extend_from_slice(f);
            pt.face_offsets.push(pt.face_corners.len() as u32);
        }
        pt.face_materials = vec![0; faces.len()];
        pt.face_smooth = vec![false; faces.len()];
        crate::primitives::complete_edges(&mut pt);
        GeoData {
            points: pt,
            ..GeoData::default()
        }
    }

    fn faces(g: &GeoData) -> Vec<Vec<u32>> {
        let pt = &g.points;
        pt.face_offsets
            .windows(2)
            .map(|w| pt.face_corners[w[0] as usize..w[1] as usize].to_vec())
            .collect()
    }

    fn run(
        verts: &[[f32; 3]],
        input: &[&[u32]],
        quad: TriangulateQuadMode,
        ngon: TriangulateNgonMode,
    ) -> Vec<Vec<u32>> {
        faces(&triangulate_mesh(mesh(verts, input), quad, ngon, |_, _| {
            true
        }))
    }

    /// Expected faces come from Blender 5.2's Triangulate node on the same meshes.
    #[test]
    fn triangulation_matches_blender() {
        use TriangulateNgonMode::{Beauty as NB, Clip};
        use TriangulateQuadMode::{
            Beauty, Fixed, FixedAlternate, LongestDiagonal, ShortestDiagonal,
        };
        let star: Vec<[f32; 3]> = (0..10)
            .map(|k| {
                let a = k as f32 * std::f32::consts::PI / 5.0;
                let r = if k % 2 == 0 { 1.0 } else { 0.4 };
                [a.cos() * r, a.sin() * r, 0.0]
            })
            .collect();
        let ngon: Vec<u32> = (0..10).collect();
        let tris = |v: &[[u32; 3]]| v.iter().map(|t| t.to_vec()).collect::<Vec<_>>();
        let outer = [
            [9, 0, 1],
            [1, 2, 3],
            [3, 4, 5],
            [5, 6, 7],
            [7, 8, 9],
            [9, 1, 3],
        ];
        let mut beauty = outer.to_vec();
        beauty.extend([[3, 5, 9], [5, 7, 9]]);
        let mut clip = outer.to_vec();
        clip.extend([[3, 5, 7], [3, 7, 9]]);
        assert_eq!(run(&star, &[&ngon], Beauty, NB), tris(&beauty));
        assert_eq!(run(&star, &[&ngon], Beauty, Clip), tris(&clip));

        let split_02 = tris(&[[2, 0, 1], [0, 2, 3]]);
        let split_13 = tris(&[[1, 3, 0], [3, 1, 2]]);
        let square = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let quad: &[u32] = &[0, 1, 2, 3];
        for (mode, want) in [
            (Beauty, &split_13),
            (Fixed, &split_02),
            (FixedAlternate, &split_13),
            (ShortestDiagonal, &split_13),
            (LongestDiagonal, &split_13),
        ] {
            assert_eq!(run(&square, &[quad], mode, NB), *want, "{mode:?}");
        }
        let skew = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.2, 1.0, 0.3],
            [0.0, 0.6, 0.0],
        ];
        for (mode, want) in [
            (Beauty, &split_13),
            (ShortestDiagonal, &split_13),
            (LongestDiagonal, &split_02),
        ] {
            assert_eq!(run(&skew, &[quad], mode, NB), *want, "{mode:?}");
        }
    }

    /// New triangles come first; an original triangle equal to a new one is dropped.
    #[test]
    fn duplicate_triangles_match_blender() {
        let verts = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
        ];
        let out = run(
            &verts,
            &[&[1, 4, 2], &[0, 1, 2, 3], &[3, 0, 1]],
            TriangulateQuadMode::ShortestDiagonal,
            TriangulateNgonMode::Beauty,
        );
        assert_eq!(out, vec![vec![1, 3, 0], vec![3, 1, 2], vec![1, 4, 2]]);
    }
}
