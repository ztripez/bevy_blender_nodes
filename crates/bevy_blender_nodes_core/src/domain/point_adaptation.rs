//! Whole-column adaptation of mesh attributes onto the point domain, for nodes that carry
//! every attribute of a mesh over to its points (Instance on Points).

use super::{AttrColumn, AttrDomainIr, AttrValue, PointTable, fields_ops::adapt_bool_mesh};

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
    /// For each point, the incident elements of `domain`, in ascending order.
    fn point_incidence(&self, domain: AttrDomainIr) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.len()];
        let mut add = |v: u32, e: usize| {
            if let Some(list) = out.get_mut(v as usize) {
                list.push(e);
            }
        };
        match domain {
            AttrDomainIr::Edge => {
                for (i, &[a, b]) in self.edges.iter().enumerate() {
                    add(a, i);
                    add(b, i);
                }
            }
            AttrDomainIr::Face => {
                for (f, range) in self.face_offsets.windows(2).enumerate() {
                    for &v in &self.face_corners[range[0] as usize..range[1] as usize] {
                        add(v, f);
                    }
                }
            }
            AttrDomainIr::Corner => {
                for (c, &v) in self.face_corners.iter().enumerate() {
                    add(v, c);
                }
            }
            _ => {}
        }
        for list in &mut out {
            list.dedup();
        }
        out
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
            let inc = incidence[slot].get_or_insert_with(|| self.point_incidence(*domain));
            let values = inc
                .iter()
                .map(|elems| {
                    if matches!(col, AttrColumn::Bool(_)) {
                        adapt_bool_mesh(col, *domain, AttrDomainIr::Point, elems)
                    } else if elems.is_empty() {
                        col.zeros_like(1).get(0)
                    } else {
                        col.adapted_value(AttrDomainIr::Point, elems.iter().copied())
                    }
                })
                .collect();
            out.push((name.clone(), column_like(col, values)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
