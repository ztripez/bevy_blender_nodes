//! Whole-column adaptation of mesh attributes, for nodes that carry every attribute of a mesh
//! over to its points (Instance on Points) and for joins whose inputs store a name on different
//! domains.

use super::{
    AttrColumn, AttrDomainIr, AttrValue, PointTable,
    fields_ops::{adapt_incident, build_edge_lookup, canonical_edge, corner_edge_indices},
    mesh_topology::pairs_u32,
};

/// Mesh attributes that are builtin on meshes, which Blender does not carry to instances or
/// point clouds (`mesh_attributes.cc`), plus the instance reference index.
pub(crate) fn is_mesh_builtin(name: &str) -> bool {
    matches!(
        name,
        "position"
            | "material_index"
            | ".edge_verts"
            | ".corner_vert"
            | ".corner_edge"
            | "sharp_face"
            | "sharp_edge"
            | ".reference_index"
    )
}

/// Collects `values` into a column of the same type as `like`.
fn column_like(like: &AttrColumn, values: Vec<AttrValue>) -> AttrColumn {
    let it = values.into_iter();
    match like {
        AttrColumn::Float(_) => AttrColumn::Float(it.map(AttrValue::as_f32).collect()),
        AttrColumn::Int(_) => AttrColumn::Int(it.map(AttrValue::as_i32).collect()),
        AttrColumn::Bool(_) => AttrColumn::Bool(it.map(AttrValue::as_bool).collect()),
        AttrColumn::Vec3(_) => AttrColumn::Vec3(it.map(AttrValue::as_vec3).collect()),
        AttrColumn::Color(_) => AttrColumn::Color(
            it.map(|v| match v {
                AttrValue::Color(c) => c,
                other => {
                    let v = other.as_vec3();
                    [v.x, v.y, v.z, 1.0]
                }
            })
            .collect(),
        ),
        AttrColumn::Quat(_) => AttrColumn::Quat(it.map(AttrValue::as_quat).collect()),
        AttrColumn::Mat4(_) => AttrColumn::Mat4(it.map(AttrValue::as_mat4).collect()),
    }
}

impl PointTable {
    /// For each element of `target`, the elements of `source` it reads, in ascending order.
    fn incidence(&self, source: AttrDomainIr, target: AttrDomainIr) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.domain_len(target)];
        let mut add = |to: usize, from: usize| {
            if let Some(list) = out.get_mut(to) {
                list.push(from);
            }
        };
        let faces = || {
            self.face_offsets
                .windows(2)
                .enumerate()
                .map(|(f, range)| (f, &self.face_corners[range[0] as usize..range[1] as usize]))
        };
        match (source, target) {
            (AttrDomainIr::Edge, AttrDomainIr::Point) => {
                for (i, &[a, b]) in self.edges.iter().enumerate() {
                    add(a as usize, i);
                    add(b as usize, i);
                }
            }
            (AttrDomainIr::Face, AttrDomainIr::Point) => {
                for (f, corners) in faces() {
                    for &v in corners {
                        add(v as usize, f);
                    }
                }
            }
            (AttrDomainIr::Corner, AttrDomainIr::Point) => {
                for (c, &v) in self.face_corners.iter().enumerate() {
                    add(v as usize, c);
                }
            }
            (AttrDomainIr::Face, AttrDomainIr::Edge) => {
                let edges = build_edge_lookup(self);
                for (f, corners) in faces() {
                    for [a, b] in pairs_u32(corners) {
                        if let Some(&edge) = edges.get(&canonical_edge(a, b)) {
                            add(edge, f);
                        }
                    }
                }
            }
            (AttrDomainIr::Edge, AttrDomainIr::Corner) => {
                let edges = build_edge_lookup(self);
                return (0..self.face_corners.len())
                    .map(|corner| corner_edge_indices(self, &edges, corner))
                    .collect();
            }
            _ => {}
        }
        for list in &mut out {
            list.dedup();
        }
        out
    }

    /// `column` of `source` read on `target`, a domain with a higher priority in a join, as
    /// Blender's attribute lookup reads it. The cost is linear in the mesh size.
    pub(super) fn adapted_column(
        &self,
        source: AttrDomainIr,
        target: AttrDomainIr,
        column: &AttrColumn,
    ) -> AttrColumn {
        match (source, target) {
            _ if source == target => column.clone(),
            (AttrDomainIr::Point, AttrDomainIr::Corner) => {
                let points: Vec<_> = self.face_corners.iter().map(|&v| v as usize).collect();
                column.gather(&points)
            }
            (AttrDomainIr::Face, AttrDomainIr::Corner) => {
                let faces: Vec<_> = self
                    .face_offsets
                    .windows(2)
                    .enumerate()
                    .flat_map(|(f, range)| std::iter::repeat_n(f, (range[1] - range[0]) as usize))
                    .collect();
                column.gather(&faces)
            }
            _ => column.adapted(source, target, &self.incidence(source, target)),
        }
    }

    /// Every edge, face and corner attribute accepted by `keep`, adapted to the point domain as
    /// Blender's attribute lookup on the point domain does. One incidence table is built per
    /// source domain, so the cost is linear in the mesh size.
    pub(crate) fn attributes_adapted_to_points(
        &self,
        keep: impl Fn(&str) -> bool,
    ) -> Vec<(String, AttrColumn)> {
        if self.is_point_cloud {
            return Vec::new();
        }
        let mut incidence: [Option<Vec<Vec<usize>>>; 3] = [None, None, None];
        let mut out = Vec::new();
        for ((domain, name), col) in &self.attributes {
            let slot = match domain {
                AttrDomainIr::Edge => 0,
                AttrDomainIr::Face => 1,
                AttrDomainIr::Corner => 2,
                _ => continue,
            };
            if !keep(name) {
                continue;
            }
            let target = AttrDomainIr::Point;
            let incident = incidence[slot].get_or_insert_with(|| self.incidence(*domain, target));
            out.push((name.clone(), col.adapted(*domain, target, incident)));
        }
        out
    }
}

impl AttrColumn {
    /// One value per entry of `incident`, which lists the elements of this column to combine.
    fn adapted(&self, source: AttrDomainIr, target: AttrDomainIr, incident: &[Vec<usize>]) -> Self {
        let values = incident
            .iter()
            .map(|elements| adapt_incident(source, target, self, elements))
            .collect();
        column_like(self, values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::AttributeMap;
    use crate::domain::GeoData;
    use crate::primitives::mesh_grid;
    use bevy_math::Vec3;

    /// A 2x2-vertex grid (one quad) whose edge 0 is selected and whose face carries 4.0.
    fn quad() -> GeoData {
        let mut geo = mesh_grid(1.0, 1.0, 2, 2);
        let edges = geo.points.edges.len();
        let mut select = vec![false; edges];
        select[0] = true;
        geo.points.attributes.insert(
            (AttrDomainIr::Edge, ".select_edge".to_owned()),
            AttrColumn::Bool(select),
        );
        geo.points.attributes.insert(
            (AttrDomainIr::Face, "weight".to_owned()),
            AttrColumn::Float(vec![4.0]),
        );
        geo
    }

    #[test]
    fn instances_carry_edge_and_face_attributes_read_on_points() {
        let points = quad();
        let [a, b] = points.points.edges[0];
        let proto = quad();
        let instances = points.instance_on_points(
            Some(&proto),
            |_, _| true,
            false,
            |_, _| 0,
            |_, _| Vec3::ZERO,
            |_, _| Vec3::ONE,
        );
        // Blender reads an edge selection on a point as "any incident edge selected".
        for (i, inst) in instances.instances.iter().enumerate() {
            let selected = i == a as usize || i == b as usize;
            assert_eq!(inst.attributes[".select_edge"], AttrValue::Bool(selected));
            assert_eq!(inst.attributes["weight"], AttrValue::Float(4.0));
        }
        // Realized, the instance attribute moves the prototype's edge and face attributes to
        // the point domain, which outranks both; the prototype's own values win.
        let real = instances.realize_inline_instances();
        let names: Vec<_> = real
            .points
            .attributes
            .keys()
            .map(|(d, n)| (*d, n.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                (AttrDomainIr::Point, ".select_edge"),
                (AttrDomainIr::Point, "weight")
            ]
        );
    }

    /// Blender's Mesh to Curve keeps every non-builtin attribute on the curve points (hidden
    /// `.select_*` ones included), reading edge and face values on points, and turns a mesh
    /// `radius` attribute into the curve's builtin radius.
    #[test]
    fn mesh_to_curve_carries_hidden_and_adapted_attributes() {
        use crate::domain::mesh_ops::{MeshToCurveMode, mesh_to_curve};
        let mut mesh = quad();
        mesh.points.attributes.insert(
            (AttrDomainIr::Point, "radius".to_owned()),
            AttrColumn::Float(vec![0.5, 1.0, 1.5, 2.0]),
        );
        let [a, b] = mesh.points.edges[0];
        let curves = mesh_to_curve(mesh, MeshToCurveMode::Edges, |_, _| true);
        let Some(curve) = curves.curves.as_ref() else {
            panic!("no curve output");
        };
        let splines = &curve.splines;
        assert_eq!(splines.len(), 1);
        let sp = &splines[0];
        let verts = quad().points.positions;
        let chain: Vec<usize> = sp
            .control_positions
            .iter()
            .filter_map(|p| verts.iter().position(|q| q == p))
            .collect();
        assert_eq!(chain.len(), 4);
        assert_eq!(&chain[..2], &[a as usize, b as usize]);
        let point = |name: &str| sp.attributes.column(AttrDomainIr::Point, name);
        let Some(AttrColumn::Bool(sel)) = point(".select_edge") else {
            panic!("missing .select_edge");
        };
        assert_eq!(sel, &vec![true, true, false, false]);
        let Some(AttrColumn::Float(weight)) = point("weight") else {
            panic!("missing weight");
        };
        assert_eq!(weight, &vec![4.0; 4]);
        assert!(point("radius").is_none());
        let radii = [0.5, 1.0, 1.5, 2.0];
        let want: Vec<f32> = chain.iter().map(|&v| radii[v]).collect();
        assert_eq!(sp.control_radii, want);
    }
}
