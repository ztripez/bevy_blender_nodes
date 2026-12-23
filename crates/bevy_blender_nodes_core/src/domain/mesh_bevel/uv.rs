//! `UVMapInfo`: UV layers of the source mesh and their face components.

use super::emesh::SrcMesh;
use bevy_math::Vec2;

/// Where a UV layer lives on the [`crate::domain::PointTable`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UvSource {
    /// A corner `Vec3` attribute with zero Z (an imported `FLOAT2` UV map).
    Attr(String),
    /// The table's primary `corner_uvs`.
    CornerUvs,
}

/// One UV layer: its source and per-corner values.
#[derive(Debug, Clone)]
pub(super) struct UvLayer {
    pub source: UvSource,
    pub values: Vec<Vec2>,
}

/// UV maps of the source mesh.
#[derive(Debug, Clone, Default)]
pub(super) struct UvInfo {
    pub has_uv_maps: bool,
    pub face_component: Vec<i32>,
    pub layers: Vec<UvLayer>,
}

impl UvInfo {
    pub(super) fn new(layers: Vec<UvLayer>) -> Self {
        Self {
            has_uv_maps: !layers.is_empty(),
            face_component: Vec::new(),
            layers,
        }
    }

    /// `contig_uv_maps_across_edge`.
    pub(super) fn contig_across_edge(&self, src: &SrcMesh, e: i32, f1: i32, f2: i32) -> bool {
        if !self.has_uv_maps {
            return true;
        }
        let [v1, v2] = src.edges[e as usize];
        let c1_v1 = src.face_corner_of_vert(f1, v1);
        let c1_v2 = src.face_corner_of_vert(f1, v2);
        let c2_v1 = src.face_corner_of_vert(f2, v1);
        let c2_v2 = src.face_corner_of_vert(f2, v2);
        if c1_v1 == -1 || c1_v2 == -1 || c2_v1 == -1 || c2_v2 == -1 {
            return false;
        }
        self.layers.iter().all(|l| {
            l.values[c1_v1 as usize] == l.values[c2_v1 as usize]
                && l.values[c1_v2 as usize] == l.values[c2_v2 as usize]
        })
    }

    /// `contig_uv_maps_around_vert`.
    pub(super) fn contig_around_vert(&self, src: &SrcMesh, v: i32) -> bool {
        if !self.has_uv_maps {
            return true;
        }
        let corners = src.vert_to_corner.get(v);
        if corners.len() < 2 {
            return true;
        }
        let first = corners[0] as usize;
        self.layers.iter().all(|l| {
            corners[1..]
                .iter()
                .all(|&c| l.values[c as usize] == l.values[first])
        })
    }

    /// `find_components`: faces joined across edges with contiguous UVs in every layer.
    pub(super) fn find_components(&mut self, src: &SrcMesh) {
        if !self.has_uv_maps {
            return;
        }
        let faces_num = src.faces_num() as usize;
        self.face_component = vec![-1; faces_num];
        if faces_num == 0 {
            return;
        }
        let current = self.flood_components(src);
        if current <= 0 {
            return;
        }
        self.order_components_by_z(src);
    }

    fn flood_components(&mut self, src: &SrcMesh) -> i32 {
        let faces_num = self.face_component.len();
        let mut in_stack = vec![false; faces_num];
        let mut stack: Vec<i32> = Vec::with_capacity(faces_num);
        let mut current = -1;
        for f in 0..faces_num {
            if self.face_component[f] != -1 || in_stack[f] {
                continue;
            }
            current += 1;
            stack.push(f as i32);
            in_stack[f] = true;
            while let Some(f_curr) = stack.pop() {
                in_stack[f_curr as usize] = false;
                if self.face_component[f_curr as usize] != -1 {
                    continue;
                }
                self.face_component[f_curr as usize] = current;
                for c in src.face(f_curr) {
                    let e = src.corner_edges[c as usize];
                    for &f_other in src.edge_to_face.get(e) {
                        if f_other == f_curr
                            || self.face_component[f_other as usize] != -1
                            || in_stack[f_other as usize]
                        {
                            continue;
                        }
                        if self.contig_across_edge(src, e, f_curr, f_other) {
                            stack.push(f_other);
                            in_stack[f_other as usize] = true;
                        }
                    }
                }
            }
        }
        current
    }

    fn order_components_by_z(&mut self, src: &SrcMesh) {
        let mut top_z = -1e30f32;
        let mut top_c = -1;
        let mut bot_z = 1e30f32;
        let mut bot_c = -1;
        for f in 0..src.faces_num() {
            let mut min_z = 1e30f32;
            let mut max_z = -1e30f32;
            for &v in src.face_verts(f) {
                let z = src.positions[v as usize].z;
                min_z = min_z.min(z);
                max_z = max_z.max(z);
            }
            let fz = (min_z + max_z) * 0.5;
            if fz > top_z {
                top_z = fz;
                top_c = self.face_component[f as usize];
            }
            if fz < bot_z {
                bot_z = fz;
                bot_c = self.face_component[f as usize];
            }
        }
        let c0 = self.face_component[0];
        self.swap_components(c0, top_c);
        if bot_c != top_c {
            if bot_c == 0 {
                bot_c = top_c;
            }
            let c1 = self.face_component.get(1).copied().unwrap_or(-1);
            self.swap_components(c1, bot_c);
        }
    }

    fn swap_components(&mut self, c1: i32, c2: i32) {
        if c1 == c2 {
            return;
        }
        for c in &mut self.face_component {
            if *c == c1 {
                *c = c2;
            } else if *c == c2 {
                *c = c1;
            }
        }
    }
}
