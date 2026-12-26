//! Mesh input fields, evaluated on their native domain before interpolation.
use super::{AttrDomainIr as Domain, AttrValue, PointTable};
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

/// Blender mesh topology outputs, each with a fixed result type and native domain.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum MeshField {
    /// Face material slot.
    MaterialIndex,
    /// Face smooth shading.
    FaceSmooth,
    /// Inverse of the sharp edge flag.
    EdgeSmooth,
    /// Number of edges touching a point.
    VertexEdges,
    /// Number of faces touching a point.
    VertexFaces,
    /// Number of faces using an edge.
    EdgeFaces,
    /// First or second vertex of the edge.
    EdgeVertex(bool),
    /// First or second endpoint position.
    EdgePosition(bool),
    /// Number of corners in a face.
    FaceSize,
    /// Distinct faces sharing an edge.
    FaceNeighbors,
    /// Area of a polygon.
    FaceArea,
    /// Signed or unsigned angle between manifold face normals.
    EdgeAngle(bool),
    /// Face planarity using the threshold field evaluated on faces.
    Planar,
    /// Face uses a slot that holds this material of the project.
    MaterialSelection(i32),
}

impl MeshField {
    fn domain(self) -> Domain {
        match self {
            Self::VertexEdges | Self::VertexFaces => Domain::Point,
            Self::EdgeFaces
            | Self::EdgeVertex(_)
            | Self::EdgePosition(_)
            | Self::EdgeAngle(_)
            | Self::EdgeSmooth => Domain::Edge,
            _ => Domain::Face,
        }
    }

    /// Read a mesh field, adapting the source values to the requested domain.
    pub fn read(
        self,
        mesh: &PointTable,
        target: Domain,
        index: usize,
        threshold: impl Fn(usize) -> f32,
    ) -> AttrValue {
        let domain = self.domain();
        if mesh.is_point_cloud
            || index >= mesh.domain_len(target)
            || (matches!(self, Self::EdgeVertex(_)) && target != Domain::Edge)
        {
            return AttrValue::Int(0);
        }
        let value = |i| self.native(mesh, i, &threshold);
        if domain == target {
            return value(index);
        }
        let mut count = 0u32;
        let mut sum = Vec3::ZERO;
        let mut last = AttrValue::Int(0);
        let mut add = |i| {
            last = value(i);
            sum += last.as_vec3();
            count += 1;
        };
        match (domain, target) {
            (Domain::Point, Domain::Edge) => {
                for v in mesh.edges[index] {
                    add(v as usize);
                }
            }
            (Domain::Point, Domain::Face) => {
                for &v in mesh.face_vertices(index) {
                    add(v as usize);
                }
            }
            (Domain::Point, Domain::Corner) => add(mesh.face_corners[index] as usize),
            (Domain::Face, Domain::Corner) => add(mesh
                .face_offsets
                .partition_point(|&offset| offset as usize <= index)
                - 1),
            (Domain::Face, Domain::Point) => {
                for i in 0..mesh.face_count() {
                    if mesh.face_vertices(i).contains(&(index as u32)) {
                        add(i);
                    }
                }
            }
            (Domain::Face, Domain::Edge) => {
                for i in mesh.edge_faces(mesh.edges[index]) {
                    add(i);
                }
            }
            (Domain::Edge, Domain::Point) => {
                for (i, edge) in mesh.edges.iter().enumerate() {
                    if edge.contains(&(index as u32)) {
                        add(i);
                    }
                }
            }
            (Domain::Edge, Domain::Face | Domain::Corner) => {
                let face = if target == Domain::Face {
                    index
                } else {
                    mesh.face_offsets
                        .partition_point(|&offset| offset as usize <= index)
                        - 1
                };
                let vertices = mesh.face_vertices(face);
                for (i, &edge) in mesh.edges.iter().enumerate() {
                    if (target == Domain::Face || edge.contains(&mesh.face_corners[index]))
                        && has_edge(vertices, edge)
                    {
                        add(i);
                    }
                }
            }
            _ => {}
        }
        let avg = sum / count.max(1) as f32;
        match last {
            AttrValue::Int(_) => AttrValue::Int(avg.x.round() as i32),
            AttrValue::Float(_) => AttrValue::Float(avg.x),
            // `sum` and `count` hold small whole numbers, so equality is exact.
            #[allow(clippy::float_cmp)]
            AttrValue::Bool(_) => {
                AttrValue::Bool(if domain == Domain::Face || target == Domain::Point {
                    sum.x > 0.
                } else {
                    count > 0 && sum.x == count as f32
                })
            }
            _ => AttrValue::Vec3(avg),
        }
    }

    fn native(self, m: &PointTable, i: usize, threshold: &impl Fn(usize) -> f32) -> AttrValue {
        let face = || m.face_vertices(i);
        let edge = || m.edges[i];
        let pos = |v: u32| m.positions[v as usize];
        let slot = || m.face_materials.get(i).copied().unwrap_or(0);
        match self {
            Self::MaterialIndex => AttrValue::Int(i32::from(slot())),
            Self::MaterialSelection(material) => {
                let held = m.material_slots.get(usize::from(slot()));
                AttrValue::Bool(held.is_some_and(|&held| i32::from(held) == material))
            }
            Self::FaceSmooth => AttrValue::Bool(m.face_smooth.get(i).copied().unwrap_or(false)),
            Self::EdgeSmooth => {
                AttrValue::Bool(!m.attr_on_domain(Domain::Edge, "sharp_edge", i).as_bool())
            }
            Self::VertexEdges => {
                AttrValue::Int(m.edges.iter().filter(|e| e.contains(&(i as u32))).count() as i32)
            }
            Self::VertexFaces => AttrValue::Int(
                (0..m.face_count())
                    .filter(|&f| m.face_vertices(f).contains(&(i as u32)))
                    .count() as i32,
            ),
            Self::EdgeFaces => AttrValue::Int(m.edge_faces(edge()).count() as i32),
            Self::EdgeVertex(second) => AttrValue::Int(edge()[usize::from(second)] as i32),
            Self::EdgePosition(second) => AttrValue::Vec3(pos(edge()[usize::from(second)])),
            Self::FaceSize => AttrValue::Int(face().len() as i32),
            Self::FaceNeighbors => {
                let vertices = face();
                let n = (0..m.face_count())
                    .filter(|&f| f != i && pairs(vertices).any(|e| has_edge(m.face_vertices(f), e)))
                    .count();
                AttrValue::Int(n as i32)
            }
            Self::FaceArea => {
                let vertices = face();
                let area = vertices.first().map_or(0., |&v| {
                    let origin = pos(v);
                    pairs(vertices)
                        .map(|[a, b]| (pos(a) - origin).cross(pos(b) - origin))
                        .sum::<Vec3>()
                        .length()
                        * 0.5
                });
                AttrValue::Float(area)
            }
            Self::Planar => {
                let vertices = face();
                if vertices.len() <= 3 {
                    return AttrValue::Bool(true);
                }
                let n = crate::polygon_normal(&m.positions, vertices);
                let mut low = f32::INFINITY;
                let mut high = f32::NEG_INFINITY;
                for &v in vertices {
                    let d = n.dot(pos(v));
                    low = low.min(d);
                    high = high.max(d);
                }
                AttrValue::Bool(high - low < threshold(i) * 0.5)
            }
            Self::EdgeAngle(signed) => {
                let e = edge();
                let mut incident = m.edge_faces(e);
                let (Some(a), Some(b), None) = (incident.next(), incident.next(), incident.next())
                else {
                    return AttrValue::Float(0.);
                };
                let n = crate::polygon_normal(&m.positions, m.face_vertices(a));
                let other = crate::polygon_normal(&m.positions, m.face_vertices(b));
                let angle = crate::curves::ops::angle_normalized_v3v3(n, other);
                if !signed || angle == 0. {
                    return AttrValue::Float(angle);
                }
                // Blender tests concavity with the third vertex of the triangle of the second
                // face that holds the edge.
                let midpoint = (pos(e[0]) + pos(e[1])) * 0.5;
                let tangent = m.edge_triangle_apex(b, e).map_or(Vec3::ZERO, |v| {
                    let d = pos(v) - midpoint;
                    let len = d.length();
                    if len * len > 1.0e-35 {
                        d / len
                    } else {
                        Vec3::ZERO
                    }
                });
                AttrValue::Float(if n.dot(tangent) < 0. { angle } else { -angle })
            }
        }
    }
}

fn pairs(vertices: &[u32]) -> impl Iterator<Item = [u32; 2]> + '_ {
    vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .map(|(&a, &b)| [a, b])
}
fn has_edge(vertices: &[u32], edge: [u32; 2]) -> bool {
    pairs(vertices).any(|e| e == edge || e == [edge[1], edge[0]])
}
impl PointTable {
    fn face_vertices(&self, index: usize) -> &[u32] {
        &self.face_corners[self.face_offsets[index] as usize..self.face_offsets[index + 1] as usize]
    }
    /// The vertex opposite `edge` in the first triangle of `face` that holds it.
    fn edge_triangle_apex(&self, face: usize, edge: [u32; 2]) -> Option<u32> {
        let verts = self.face_vertices(face);
        crate::distribute::face_corner_tris(self, face)
            .into_iter()
            .find_map(|tri| {
                let v = tri.map(|k| verts[k]);
                (0..3).find_map(|j| {
                    let side = [v[j], v[(j + 1) % 3]];
                    (side == edge || side == [edge[1], edge[0]]).then_some(v[(j + 2) % 3])
                })
            })
    }
    fn edge_faces(&self, edge: [u32; 2]) -> impl Iterator<Item = usize> + '_ {
        (0..self.face_count()).filter(move |&i| has_edge(self.face_vertices(i), edge))
    }
}
