//! The rules a [`MeshIr`] follows, for meshes that do not come from a Blender export.

use crate::{AttrDomainIr, MeshIr};
use std::collections::{BTreeSet, HashMap};
use thiserror::Error;

/// Why [`MeshIr::validate`] rejects a mesh.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidMesh {
    /// A coordinate is infinite or not a number.
    #[error("the position of vertex {0} is not finite")]
    Position(usize),
    /// An edge does not join two different vertices of the mesh.
    #[error("edge {edge} joins {vertices:?}, but needs two different vertices out of {count}")]
    Edge {
        /// Index into `edges`.
        edge: usize,
        /// The edge as given.
        vertices: [u32; 2],
        /// Number of vertices.
        count: usize,
    },
    /// Two edges join the same vertices.
    #[error("edges {0} and {1} join the same vertices")]
    DuplicateEdge(usize, usize),
    /// `face_offsets` does not cover `face_corners`.
    #[error("face_offsets must run from 0 to the number of face corners, {0}")]
    FaceOffsets(usize),
    /// A face does not have three or more different vertices of the mesh.
    #[error(
        "face {face} has {vertices:?}, but needs three or more different vertices out of {count}"
    )]
    Face {
        /// Index of the face.
        face: usize,
        /// The face's part of `face_corners`.
        vertices: Vec<u32>,
        /// Number of vertices.
        count: usize,
    },
    /// A side of a face is not in `edges`.
    #[error("face {face} has the side {vertices:?}, which is not in edges")]
    MissingEdge {
        /// Index of the face.
        face: usize,
        /// The side's two vertices.
        vertices: [u32; 2],
    },
    /// A column does not hold one value for each element of its domain.
    #[error("{column} holds {found} values for {expected} elements")]
    Length {
        /// Field of [`MeshIr`], or the attribute's name.
        column: String,
        /// Number of elements on the domain.
        expected: usize,
        /// Number of values.
        found: usize,
    },
    /// An attribute is on the `Curve` or `Instance` domain.
    #[error("attribute `{0}` is on a domain that a mesh does not have")]
    Domain(String),
    /// Two attributes have the same name.
    #[error("two attributes are named `{0}`")]
    DuplicateAttribute(String),
}

impl MeshIr {
    /// Checks that nodes can evaluate the mesh. A mesh that a program builds needs this check, and
    /// an exported one passes it.
    ///
    /// - Coordinates are finite.
    /// - `edges` holds every side of every face once, in either direction, and any loose edges.
    /// - A face has three or more different vertices. It can be concave.
    /// - `corner_uvs`, `face_materials` and `shade_smooth` are empty or complete.
    /// - Attributes have different names and one value for each point, edge, face or corner.
    ///
    /// # Errors
    ///
    /// Returns the first rule that the mesh breaks.
    pub fn validate(&self) -> Result<(), InvalidMesh> {
        let not_finite = |p: &[f32; 3]| p.iter().any(|c| !c.is_finite());
        if let Some(vertex) = self.positions.iter().position(not_finite) {
            return Err(InvalidMesh::Position(vertex));
        }
        let edges = self.checked_edges()?;
        self.check_faces(&edges)?;
        self.check_columns()
    }

    /// The index of each edge, by its vertices in ascending order.
    fn checked_edges(&self) -> Result<HashMap<[u32; 2], usize>, InvalidMesh> {
        let count = self.positions.len();
        let mut edges = HashMap::with_capacity(self.edges.len());
        for (edge, &vertices) in self.edges.iter().enumerate() {
            let [low, high] = ascending(vertices);
            if low == high || high as usize >= count {
                return Err(InvalidMesh::Edge {
                    edge,
                    vertices,
                    count,
                });
            }
            if let Some(first) = edges.insert([low, high], edge) {
                return Err(InvalidMesh::DuplicateEdge(first, edge));
            }
        }
        Ok(edges)
    }

    fn check_faces(&self, edges: &HashMap<[u32; 2], usize>) -> Result<(), InvalidMesh> {
        let (offsets, corners) = (&self.face_offsets, &self.face_corners);
        let ends = (
            offsets.first().map_or(0, |&o| o as usize),
            offsets.last().map_or(0, |&o| o as usize),
        );
        if ends != (0, corners.len()) || !offsets.is_sorted() {
            return Err(InvalidMesh::FaceOffsets(corners.len()));
        }
        let count = self.positions.len();
        let mut different = Vec::new();
        for (face, range) in offsets.windows(2).enumerate() {
            let vertices = &corners[range[0] as usize..range[1] as usize];
            different.clear();
            different.extend_from_slice(vertices);
            different.sort_unstable();
            different.dedup();
            let exist = different.last().is_none_or(|&v| (v as usize) < count);
            if vertices.len() < 3 || different.len() < vertices.len() || !exist {
                return Err(InvalidMesh::Face {
                    face,
                    vertices: vertices.to_vec(),
                    count,
                });
            }
            let next = vertices.iter().cycle().skip(1);
            for vertices in vertices.iter().zip(next).map(|(&a, &b)| [a, b]) {
                if !edges.contains_key(&ascending(vertices)) {
                    return Err(InvalidMesh::MissingEdge { face, vertices });
                }
            }
        }
        Ok(())
    }

    fn check_columns(&self) -> Result<(), InvalidMesh> {
        let faces = self.face_offsets.len().saturating_sub(1);
        let corners = self.face_corners.len();
        for (column, found, expected) in [
            ("corner_uvs", self.corner_uvs.len(), corners),
            ("face_materials", self.face_materials.len(), faces),
            ("shade_smooth", self.shade_smooth.len(), faces),
        ] {
            if found != 0 {
                check_length(column, expected, found)?;
            }
        }
        let mut names = BTreeSet::new();
        for attribute in &self.attributes {
            let name = &attribute.name;
            let expected = match attribute.domain {
                AttrDomainIr::Point => self.positions.len(),
                AttrDomainIr::Edge => self.edges.len(),
                AttrDomainIr::Face => faces,
                AttrDomainIr::Corner => corners,
                AttrDomainIr::Curve | AttrDomainIr::Instance => {
                    return Err(InvalidMesh::Domain(name.clone()));
                }
            };
            check_length(name, expected, attribute.values.count())?;
            if !names.insert(name) {
                return Err(InvalidMesh::DuplicateAttribute(name.clone()));
            }
        }
        Ok(())
    }
}

const fn ascending([a, b]: [u32; 2]) -> [u32; 2] {
    if a < b { [a, b] } else { [b, a] }
}

fn check_length(column: &str, expected: usize, found: usize) -> Result<(), InvalidMesh> {
    if found == expected {
        return Ok(());
    }
    Err(InvalidMesh::Length {
        column: column.to_owned(),
        expected,
        found,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AttrDomainIr, AttributeValuesIr, NamedAttributeIr};

    /// A quad and a triangle that share the edge between vertices 1 and 2.
    fn house() -> MeshIr {
        let attribute = |name: &str, domain, values| NamedAttributeIr {
            name: name.into(),
            domain,
            values,
        };
        MeshIr {
            positions: vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [1., 1., 0.],
                [0., 1., 0.],
                [2., 0., 0.],
            ],
            edges: vec![[0, 1], [2, 1], [2, 3], [3, 0], [1, 4], [4, 2]],
            face_offsets: vec![0, 4, 7],
            face_corners: vec![0, 1, 2, 3, 1, 4, 2],
            corner_uvs: vec![[0.; 2]; 7],
            face_materials: vec![0, 1],
            shade_smooth: vec![false; 2],
            attributes: vec![
                attribute(
                    "height",
                    AttrDomainIr::Point,
                    AttributeValuesIr::Float(vec![0.; 5]),
                ),
                attribute(
                    "frontage",
                    AttrDomainIr::Edge,
                    AttributeValuesIr::Bool(vec![true; 6]),
                ),
                attribute(
                    "floors",
                    AttrDomainIr::Face,
                    AttributeValuesIr::Int(vec![2; 2]),
                ),
                attribute(
                    "UVMap",
                    AttrDomainIr::Corner,
                    AttributeValuesIr::Vec2(vec![[0.; 2]; 7]),
                ),
            ],
            ..MeshIr::default()
        }
    }

    #[test]
    fn complete_and_partial_meshes_are_valid() {
        assert_eq!(house().validate(), Ok(()));
        assert_eq!(MeshIr::default().validate(), Ok(()));
        let mut plain = house();
        plain.corner_uvs.clear();
        plain.face_materials.clear();
        plain.shade_smooth.clear();
        assert_eq!(plain.validate(), Ok(()));
        let wire = MeshIr {
            positions: vec![[0.; 3], [1.; 3]],
            edges: vec![[1, 0]],
            ..MeshIr::default()
        };
        assert_eq!(wire.validate(), Ok(()));
    }

    #[test]
    fn each_broken_rule_is_named() {
        type Break = fn(&mut MeshIr);
        let cases: [(Break, &str); 17] = [
            (
                |m| m.positions[3][1] = f32::NAN,
                "the position of vertex 3 is not finite",
            ),
            (
                |m| m.edges[2] = [2, 5],
                "edge 2 joins [2, 5], but needs two different vertices out of 5",
            ),
            (
                |m| m.edges[0] = [1, 1],
                "edge 0 joins [1, 1], but needs two different vertices out of 5",
            ),
            (
                |m| m.edges.push([1, 0]),
                "edges 0 and 6 join the same vertices",
            ),
            (
                |m| m.face_offsets.clear(),
                "face_offsets must run from 0 to the number of face corners, 7",
            ),
            (
                |m| m.face_offsets[0] = 1,
                "face_offsets must run from 0 to the number of face corners, 7",
            ),
            (
                |m| m.face_offsets[2] = 6,
                "face_offsets must run from 0 to the number of face corners, 7",
            ),
            (
                |m| {
                    m.face_corners.pop();
                    m.face_offsets[2] = 6;
                },
                "face 1 has [1, 4], but needs three or more different vertices out of 5",
            ),
            (
                |m| m.face_offsets[1] = 9,
                "face_offsets must run from 0 to the number of face corners, 7",
            ),
            (
                |m| m.face_corners[5] = 5,
                "face 1 has [1, 5, 2], but needs three or more different vertices out of 5",
            ),
            (
                |m| m.face_corners[2] = 0,
                "face 0 has [0, 1, 0, 3], but needs three or more different vertices out of 5",
            ),
            (
                |m| m.face_corners.swap(0, 1),
                "face 0 has the side [0, 2], which is not in edges",
            ),
            (
                |m| m.corner_uvs.truncate(6),
                "corner_uvs holds 6 values for 7 elements",
            ),
            (
                |m| m.face_materials.push(0),
                "face_materials holds 3 values for 2 elements",
            ),
            (
                |m| m.shade_smooth.truncate(1),
                "shade_smooth holds 1 values for 2 elements",
            ),
            (
                |m| m.attributes[1].domain = AttrDomainIr::Face,
                "frontage holds 6 values for 2 elements",
            ),
            (
                |m| m.attributes[2].domain = AttrDomainIr::Curve,
                "attribute `floors` is on a domain that a mesh does not have",
            ),
        ];
        for (broken, message) in cases {
            let mut mesh = house();
            broken(&mut mesh);
            let error = mesh.validate().err().map(|e| e.to_string());
            assert_eq!(error.as_deref(), Some(message));
        }
        let mut mesh = house();
        mesh.attributes[2].name = "frontage".into();
        assert_eq!(
            mesh.validate(),
            Err(InvalidMesh::DuplicateAttribute("frontage".into()))
        );
    }
}
