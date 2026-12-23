//! Bevel construction records. Pointers of the C++ structs are indices: edge halves into
//! [`BevVert::edges`], boundary vertices into [`BevVert::bounds`].

use bevy_math::Vec3;

/// A vmesh grid slot: its mesh vertex (-1 until created) and position.
#[derive(Debug, Clone, Copy)]
pub(super) struct NewVert {
    pub v: i32,
    pub co: Vec3,
}

impl Default for NewVert {
    fn default() -> Self {
        Self {
            v: -1,
            co: Vec3::ZERO,
        }
    }
}

/// Edge profile between a boundary vertex and the next one.
#[derive(Debug, Clone, Default)]
pub(super) struct Profile {
    pub super_r: f32,
    pub start: Vec3,
    pub middle: Vec3,
    pub end: Vec3,
    pub plane_no: Vec3,
    pub plane_co: Vec3,
    pub proj_dir: Vec3,
    pub prof_co: Vec<Vec3>,
    pub prof_co_2: Vec<Vec3>,
    pub special_params: bool,
}

/// One edge at a beveled vertex.
#[derive(Debug, Clone)]
pub(super) struct EdgeHalf {
    pub next: usize,
    pub prev: usize,
    pub e: i32,
    pub fprev: i32,
    pub fnext: i32,
    pub leftv: Option<usize>,
    pub rightv: Option<usize>,
    pub profile_index: i32,
    pub seg: i32,
    pub offset_l: f32,
    pub offset_r: f32,
    pub offset_l_spec: f32,
    pub offset_r_spec: f32,
    pub is_bev: bool,
    pub is_rev: bool,
    pub is_seam: bool,
}

impl Default for EdgeHalf {
    fn default() -> Self {
        Self {
            next: 0,
            prev: 0,
            e: -1,
            fprev: -1,
            fnext: -1,
            leftv: None,
            rightv: None,
            profile_index: 0,
            seg: 0,
            offset_l: 0.0,
            offset_r: 0.0,
            offset_l_spec: 0.0,
            offset_r_spec: 0.0,
            is_bev: false,
            is_rev: false,
            is_seam: false,
        }
    }
}

/// A vertex on the boundary of the vmesh that replaces a beveled vertex.
#[derive(Debug, Clone, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "mirrors Blender's `BoundVert`"
)]
pub(super) struct BoundVert {
    pub next: usize,
    pub prev: usize,
    pub nv: NewVert,
    pub efirst: Option<usize>,
    pub elast: Option<usize>,
    pub ebev: Option<usize>,
    pub index: i32,
    pub profile: Profile,
    pub any_seam: bool,
    pub is_arc_start: bool,
    pub is_patch_start: bool,
    pub is_profile_start: bool,
}

/// How the vmesh of a beveled vertex is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MeshKind {
    None,
    Poly,
    Adj,
    TriFan,
}

/// The patch of new geometry that replaces a beveled vertex.
#[derive(Debug, Clone)]
pub(super) struct VMesh {
    pub mesh: Vec<NewVert>,
    pub boundstart: usize,
    pub count: i32,
    pub seg: i32,
    pub mesh_kind: MeshKind,
}

impl Default for VMesh {
    fn default() -> Self {
        Self {
            mesh: Vec::new(),
            boundstart: 0,
            count: 0,
            seg: 0,
            mesh_kind: MeshKind::None,
        }
    }
}

#[allow(dead_code, reason = "grid accessors for the multi-segment (ADJ) port")]
impl VMesh {
    /// `mesh_vert`: grid slot `(i, j, k)`.
    pub(super) fn idx(&self, i: i32, j: i32, k: i32) -> usize {
        let nk = self.seg + 1;
        let nj = self.seg / 2 + 1;
        (i * nj * nk + j * nk + k) as usize
    }

    pub(super) fn at(&self, i: i32, j: i32, k: i32) -> &NewVert {
        &self.mesh[self.idx(i, j, k)]
    }

    pub(super) fn at_mut(&mut self, i: i32, j: i32, k: i32) -> &mut NewVert {
        let idx = self.idx(i, j, k);
        &mut self.mesh[idx]
    }

    /// `mesh_vert_canon`: the stored slot equivalent to `(i, j, k)`.
    pub(super) fn canon_idx(&self, i: i32, j: i32, k: i32) -> usize {
        let n = self.count;
        let ns = self.seg;
        let ns2 = ns / 2;
        let odd = ns % 2;
        if odd == 0 && j == ns2 && k == ns2 {
            self.idx(0, j, k)
        } else if j <= ns2 - 1 + odd && k <= ns2 {
            self.idx(i, j, k)
        } else if k <= ns2 {
            self.idx((i + n - 1) % n, k, ns - j)
        } else {
            self.idx((i + 1) % n, ns - k, j)
        }
    }

    pub(super) fn canon(&self, i: i32, j: i32, k: i32) -> &NewVert {
        &self.mesh[self.canon_idx(i, j, k)]
    }

    /// `is_canon`.
    pub(super) fn is_canon(&self, i: i32, j: i32, k: i32) -> bool {
        let ns2 = self.seg / 2;
        if self.seg % 2 == 1 {
            j <= ns2 && k <= ns2
        } else {
            (j < ns2 && k <= ns2) || (j == ns2 && k == ns2 && i == 0)
        }
    }

    /// `vmesh_copy_equiv_verts`.
    pub(super) fn copy_equiv_verts(&mut self) {
        let n = self.count;
        let ns = self.seg;
        let ns2 = ns / 2;
        for i in 0..n {
            for j in 0..=ns2 {
                for k in 0..=ns {
                    if self.is_canon(i, j, k) {
                        continue;
                    }
                    let src = self.mesh[self.canon_idx(i, j, k)];
                    *self.at_mut(i, j, k) = src;
                }
            }
        }
    }

    /// `vmesh_center`.
    pub(super) fn center(&self) -> Vec3 {
        let n = self.count;
        let ns2 = self.seg / 2;
        if self.seg % 2 == 1 {
            let mut cent = Vec3::ZERO;
            for i in 0..n {
                cent += self.at(i, ns2, ns2).co;
            }
            return cent * (1.0 / n as f32);
        }
        self.at(0, ns2, ns2).co
    }

    /// `new_adj_vmesh`: a zeroed grid for `count` sides of `seg` segments.
    pub(super) fn new_adj(count: i32, seg: i32, boundstart: usize) -> Self {
        let len = count * (1 + seg / 2) * (1 + seg);
        Self {
            mesh: vec![NewVert::default(); len.max(0) as usize],
            boundstart,
            count,
            seg,
            mesh_kind: MeshKind::Adj,
        }
    }
}

/// A beveled source vertex.
#[derive(Debug, Clone, Default)]
pub(super) struct BevVert {
    pub v: i32,
    pub edgecount: i32,
    pub selcount: i32,
    pub any_seam: bool,
    pub edges: Vec<EdgeHalf>,
    pub wire_edges: Vec<i32>,
    pub vmesh: VMesh,
    pub bounds: Vec<BoundVert>,
}

impl BevVert {
    /// Rightv of edge half `e` (set by boundary construction).
    pub(super) fn rightv(&self, e: usize) -> usize {
        self.edges[e].rightv.unwrap_or(0)
    }

    /// Leftv of edge half `e` (set by boundary construction).
    pub(super) fn leftv(&self, e: usize) -> usize {
        self.edges[e].leftv.unwrap_or(0)
    }

    /// Next boundary vertex after `b`.
    pub(super) fn bnext(&self, b: usize) -> usize {
        self.bounds[b].next
    }

    /// `add_new_bound_vert`.
    pub(super) fn add_bound_vert(&mut self, co: Vec3) -> usize {
        let idx = self.bounds.len();
        let mut v = BoundVert {
            nv: NewVert { v: -1, co },
            ..BoundVert::default()
        };
        if self.bounds.is_empty() {
            self.vmesh.boundstart = idx;
            v.next = idx;
            v.prev = idx;
        } else {
            let start = self.vmesh.boundstart;
            let prev = self.bounds[start].prev;
            v.prev = prev;
            v.next = start;
            self.bounds[prev].next = idx;
            self.bounds[start].prev = idx;
        }
        v.index = self.vmesh.count;
        self.vmesh.count += 1;
        v.profile.super_r = 1.0;
        self.bounds.push(v);
        idx
    }

    /// Boundary vertices in ring order from the vmesh start.
    pub(super) fn ring(&self) -> Vec<usize> {
        let start = self.vmesh.boundstart;
        let mut out = Vec::with_capacity(self.bounds.len());
        let mut b = start;
        loop {
            out.push(b);
            b = self.bounds[b].next;
            if b == start {
                break;
            }
        }
        out
    }
}

/// Spacing of profile points in the unit square.
#[derive(Debug, Clone, Default)]
pub(super) struct ProfileSpacing {
    pub xvals: Vec<f64>,
    pub yvals: Vec<f64>,
    pub xvals_2: Vec<f64>,
    pub yvals_2: Vec<f64>,
    pub seg_2: i32,
    pub fullness: f32,
}
