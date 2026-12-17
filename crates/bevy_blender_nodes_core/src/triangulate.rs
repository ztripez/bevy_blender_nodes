//! Topology and domain remapping for the Geometry Nodes Triangulate operation on quads.

use crate::{GeoData, domain::gather_indices};
use bevy_blender_nodes_ir::AttrDomainIr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Blender's supported diagonal choices for splitting a quad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuadSplit {
    /// Split along the shortest diagonal, using corners 1 and 3 for a tie.
    #[default]
    Shortest,
    /// Split along the longest diagonal, using corners 1 and 3 for a tie.
    Longest,
    /// Connect corners 0 and 2.
    Fixed,
    /// Connect corners 1 and 3.
    FixedAlternate,
}

impl GeoData {
    /// Split selected quads, preserving other faces, loose edges, UVs and named attributes.
    #[must_use]
    pub fn triangulate_quads(mut self, method: QuadSplit, select: impl Fn(usize) -> bool) -> Self {
        let pt = &mut self.points;
        let mut offsets = vec![0];
        let mut faces = Vec::new();
        let mut corners = Vec::new();
        let old_edge_count = pt.edges.len();
        let mut edges: BTreeSet<_> = pt
            .edges
            .iter()
            .map(|&[a, b]| [a.min(b), a.max(b)])
            .collect();
        for (f, bounds) in pt.face_offsets.windows(2).enumerate() {
            let start = bounds[0] as usize;
            let end = bounds[1] as usize;
            if end - start != 4 || !select(f) {
                corners.extend(start..end);
                faces.push(f);
                offsets.push(corners.len() as u32);
                continue;
            }

            let v = &pt.face_corners[start..end];
            let diagonal = |a: usize, b: usize| {
                pt.positions[v[a] as usize].distance_squared(pt.positions[v[b] as usize])
            };
            let fixed = match method {
                QuadSplit::Fixed => true,
                QuadSplit::FixedAlternate => false,
                QuadSplit::Shortest => diagonal(0, 2) < diagonal(1, 3),
                QuadSplit::Longest => diagonal(0, 2) > diagonal(1, 3),
            };
            let (tris, a, b) = if fixed {
                ([[2, 0, 1], [0, 2, 3]], v[0], v[2])
            } else {
                ([[1, 3, 0], [3, 1, 2]], v[1], v[3])
            };
            let edge = [a.min(b), a.max(b)];
            if edges.insert(edge) {
                pt.edges.push(edge);
            }
            for tri in tris {
                corners.extend(tri.map(|i| start + i));
                faces.push(f);
                offsets.push(corners.len() as u32);
            }
        }
        let edge_sources: Vec<_> = (0..old_edge_count)
            .chain(std::iter::repeat_n(
                usize::MAX,
                pt.edges.len() - old_edge_count,
            ))
            .collect();
        for ((domain, _), col) in &mut pt.attributes {
            match domain {
                AttrDomainIr::Face => *col = col.gather(&faces),
                AttrDomainIr::Corner => *col = col.gather(&corners),
                AttrDomainIr::Edge => *col = col.gather(&edge_sources),
                _ => {}
            }
        }
        pt.face_offsets = offsets;
        pt.face_corners = gather_indices(&pt.face_corners, &corners);
        pt.corner_uvs = gather_indices(&pt.corner_uvs, &corners);
        pt.face_materials = gather_indices(&pt.face_materials, &faces);
        pt.face_smooth = gather_indices(&pt.face_smooth, &faces);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AttrColumn, PointTable};
    use bevy_math::Vec3;

    #[test]
    #[allow(clippy::float_cmp)] // Copied UVs must match bit for bit.
    fn selected_quad_preserves_domain_values_and_blender_tie_order() {
        let mut mesh = GeoData {
            points: PointTable {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y, Vec3::Z],
                face_offsets: vec![0, 4, 7],
                face_corners: vec![0, 1, 2, 3, 1, 4, 2],
                edges: vec![[0, 1], [1, 2], [2, 3], [0, 3], [1, 4], [2, 4]],
                face_materials: vec![2, 3],
                corner_uvs: (0..7).map(|i| [i as f32, 0.0]).collect(),
                ..Default::default()
            },
            ..Default::default()
        };
        let face_key = (AttrDomainIr::Face, "slot".to_owned());
        let corner_key = (AttrDomainIr::Corner, "index".to_owned());
        let edge_key = (AttrDomainIr::Edge, "weight".to_owned());
        mesh.points
            .attributes
            .insert(face_key.clone(), AttrColumn::Int(vec![4, 5]));
        mesh.points
            .attributes
            .insert(corner_key.clone(), AttrColumn::Int((0..7).collect()));
        mesh.points
            .attributes
            .insert(edge_key.clone(), AttrColumn::Float(vec![1.0; 6]));
        let result = mesh
            .triangulate_quads(QuadSplit::Shortest, |face| face == 0)
            .points;
        assert_eq!(result.face_offsets, [0, 3, 6, 9]);
        assert_eq!(result.face_corners, [1, 3, 0, 3, 1, 2, 1, 4, 2]);
        assert_eq!(result.edges.last(), Some(&[1, 3]));
        assert_eq!(result.face_materials, [2, 2, 3]);
        assert_eq!(result.attributes[&face_key], AttrColumn::Int(vec![4, 4, 5]));
        assert_eq!(
            result.attributes[&corner_key],
            AttrColumn::Int(vec![1, 3, 0, 3, 1, 2, 4, 5, 6])
        );
        assert_eq!(
            result.attributes[&edge_key],
            AttrColumn::Float(vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0])
        );
        assert_eq!(result.corner_uvs[0], [1.0, 0.0]);
    }
}
