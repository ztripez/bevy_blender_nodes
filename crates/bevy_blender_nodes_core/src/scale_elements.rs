//! Port of Blender's `node_geo_scale_elements.cc`: scale islands of connected faces or edges.

use crate::{domain::GeoData, primitives::recompute_vertex_normals};
use bevy_math::{Mat3, Vec3};

/// Element domain scaled by [`scale_elements`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleElementsDomain {
    /// Faces, joined into islands through shared vertices.
    Face,
    /// Edges, joined into islands through shared vertices.
    Edge,
}

/// Union-find over vertex indices.
struct Islands(Vec<usize>);

impl Islands {
    fn root(&mut self, mut v: usize) -> usize {
        while self.0[v] != v {
            self.0[v] = self.0[self.0[v]];
            v = self.0[v];
        }
        v
    }

    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra != rb {
            // Keep the smaller index as the root, so islands are found in a stable order.
            self.0[ra.max(rb)] = ra.min(rb);
        }
    }
}

/// Per-island means of the evaluated element values, in element order.
#[derive(Default)]
struct Island {
    elems: usize,
    scale: f32,
    center: Vec3,
    axis: Vec3,
}

/// Scales selected faces or edges (`GeometryNodeScaleElements`).
///
/// Selected elements sharing a vertex form one island. Each island moves its vertices once,
/// using the means of its elements' `scale`, `center` and `axis`. A `None` center is the
/// element's center (the Position field on that domain). A `None` axis scales uniformly;
/// otherwise the scale applies along the island's mean axis (X when it is zero).
#[must_use]
pub fn scale_elements<FSel, FScale, FCenter, FAxis>(
    mut geo: GeoData,
    domain: ScaleElementsDomain,
    selection: FSel,
    scale: FScale,
    center: FCenter,
    axis: FAxis,
) -> GeoData
where
    FSel: Fn(usize) -> bool,
    FScale: Fn(usize) -> f32,
    FCenter: Fn(usize) -> Option<Vec3>,
    FAxis: Fn(usize) -> Option<Vec3>,
{
    let pt = &mut geo.points;
    let elements: Vec<Vec<usize>> = match domain {
        ScaleElementsDomain::Face => (0..pt.face_count())
            .map(|f| {
                let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
                pt.face_corners[s..e].iter().map(|&v| v as usize).collect()
            })
            .collect(),
        ScaleElementsDomain::Edge => pt
            .edges
            .iter()
            .map(|&[a, b]| vec![a as usize, b as usize])
            .collect(),
    };
    let selected: Vec<usize> = (0..elements.len())
        .filter(|&i| !elements[i].is_empty() && selection(i))
        .collect();
    if selected.is_empty() {
        return geo;
    }
    let mut islands = Islands((0..pt.positions.len()).collect());
    let mut in_island = vec![false; pt.positions.len()];
    for &i in &selected {
        let verts = &elements[i];
        for &v in verts {
            in_island[v] = true;
            islands.join(verts[0], v);
        }
    }
    let mut stats: std::collections::BTreeMap<usize, Island> = std::collections::BTreeMap::new();
    let mut single_axis = false;
    for &i in &selected {
        let verts = &elements[i];
        let own_center =
            || verts.iter().map(|&v| pt.positions[v]).sum::<Vec3>() / verts.len() as f32;
        let island = stats.entry(islands.root(verts[0])).or_default();
        island.elems += 1;
        island.scale += scale(i);
        island.center += center(i).unwrap_or_else(own_center);
        if let Some(a) = axis(i) {
            single_axis = true;
            island.axis += a;
        }
    }
    let transforms: std::collections::BTreeMap<usize, (Mat3, Vec3)> = stats
        .into_iter()
        .map(|(root, island)| {
            let n = island.elems as f32;
            let (s, c) = (island.scale / n, island.center / n);
            let m = if single_axis {
                let axis = island.axis / n;
                single_axis_matrix(if axis == Vec3::ZERO { Vec3::X } else { axis }, s)
            } else {
                Mat3::from_diagonal(Vec3::splat(s))
            };
            // As Blender's 4x4: move the center to the origin, scale, and move it back.
            (root, (m, m * -c + c))
        })
        .collect();
    for (v, position) in pt.positions.iter_mut().enumerate() {
        if in_island[v]
            && let Some((m, offset)) = transforms.get(&islands.root(v))
        {
            *position = *m * *position + *offset;
        }
    }
    recompute_vertex_normals(pt);
    geo
}

/// Scale by `scale` along `axis`, as Blender's `create_single_axis_transform`.
fn single_axis_matrix(axis: Vec3, scale: f32) -> Mat3 {
    let x = axis.normalize();
    let mut y = x.cross(Vec3::Z);
    if y == Vec3::ZERO {
        y = x.cross(Vec3::Y);
    }
    let y = y.normalize();
    let z = x.cross(y);
    let base = Mat3::from_cols(x, y, z);
    base * Mat3::from_diagonal(Vec3::new(scale, 1.0, 1.0)) * base.transpose()
}
