//! Duplicate Elements produces independent copies in source order. The copy
//! index belongs to the output geometry, so it travels with other attributes.

use super::{AttrColumn, AttrDomainIr, AttrValue, BTreeMap, GeoData, PointTable, gather_indices};
use crate::hash_uint2;

impl GeoData {
    /// Blender's ID field reads integer point or instance IDs when present.
    /// Geometry without a stored ID uses its current element index.
    pub fn element_id(&self, domain: AttrDomainIr, index: usize) -> i32 {
        let id = match domain {
            AttrDomainIr::Point if self.points.is_empty() && self.curves.is_some() => {
                return self.control_id(index).unwrap_or(index as i32);
            }
            AttrDomainIr::Point => point_ids(&self.points).and_then(|ids| ids.get(index)),
            AttrDomainIr::Instance => self.instances.get(index).and_then(|instance| match instance
                .attributes
                .get("id")
            {
                Some(AttrValue::Int(id)) => Some(id),
                _ => None,
            }),
            _ => None,
        };
        id.copied().unwrap_or(index as i32)
    }

    /// Copy selected points, edges, faces, splines or instances, evaluating fields on
    /// the original component. `None` skips an unselected element and a
    /// non-positive amount emits no copies. When requested, `index_name`
    /// captures the zero-based duplicate index on the duplicated domain.
    #[must_use]
    pub fn duplicate_elements(
        self,
        domain: AttrDomainIr,
        index_name: Option<&str>,
        amount: impl Fn(&Self, usize) -> Option<i32>,
    ) -> Self {
        if domain == AttrDomainIr::Instance {
            let mut instances = Vec::new();
            for (i, instance) in self.instances.iter().enumerate() {
                for member in 0..amount(&self, i).unwrap_or_default() {
                    let mut copy = instance.clone();
                    // Blender drops the instance ID on this operation.
                    copy.attributes.remove("id");
                    if let Some(name) = index_name {
                        copy.attributes.insert(name.into(), AttrValue::Int(member));
                    }
                    instances.push(copy);
                }
            }
            return Self {
                instances,
                ..Self::default()
            };
        }
        self.map_inline_geometry(|g| g.duplicate_component(domain, index_name, &amount))
    }

    fn duplicate_component(
        self,
        domain: AttrDomainIr,
        index_name: Option<&str>,
        amount: &impl Fn(&Self, usize) -> Option<i32>,
    ) -> Self {
        if domain == AttrDomainIr::Curve {
            return self.duplicate_splines(index_name, amount);
        }
        if domain == AttrDomainIr::Layer {
            let Some(gp) = self.grease_pencil.as_deref() else {
                return Self::default();
            };
            let counts: Vec<usize> = (0..gp.layer_count())
                .map(|i| amount(&self, i).unwrap_or_default().max(0) as usize)
                .collect();
            let (mut dup_gp, dup_indices) = gp.duplicate_layers(&counts);
            if let Some(name) = index_name {
                dup_gp.store_layer_attr(name.to_owned(), AttrColumn::Int(dup_indices));
            }
            return Self {
                grease_pencil: (!dup_gp.is_empty()).then(|| std::sync::Arc::new(dup_gp)),
                ..Self::default()
            };
        }
        let duplicate = |source: Self| {
            let selected = (0..source.points.domain_len(domain))
                .filter_map(|i| amount(&source, i).map(|count| (i, count)));
            let mut output = Self::default();
            output.points.is_point_cloud = source.points.is_point_cloud;
            let mut copies = Copies::default();
            let ids = point_ids(&source.points);
            let edges = if domain == AttrDomainIr::Face {
                source
                    .points
                    .edges
                    .iter()
                    .enumerate()
                    .map(|(i, &[a, b])| (edge_key(a, b), i))
                    .collect()
            } else {
                BTreeMap::new()
            };
            for (ordinal, (i, count)) in selected.enumerate() {
                for member in 0..count {
                    let first = copies.points.len();
                    match domain {
                        AttrDomainIr::Point => copies.points.push(i),
                        AttrDomainIr::Edge => {
                            copies.edge(i, source.points.edges[i], &mut output.points);
                        }
                        AttrDomainIr::Face => {
                            copies.face(i, &source.points, &edges, &mut output.points);
                        }
                        _ => continue,
                    }
                    if let Some(ids) = ids {
                        for &point in &copies.points[first..] {
                            // Blender 5.3's POINT path indexes IDs by selected
                            // ordinal, including zero-count selections. All
                            // other attributes use the actual source point.
                            let slot = if domain == AttrDomainIr::Point {
                                ordinal
                            } else {
                                point
                            };
                            let id = ids.get(slot).copied().unwrap_or_default();
                            copies.ids.push(if member == 0 {
                                id
                            } else {
                                hash_uint2(id as u32, member as u32) as i32
                            });
                        }
                    }
                    if index_name.is_some() {
                        copies.members.push(member);
                    }
                }
            }
            copies.apply(source.points, &mut output.points, domain, index_name);
            output
        };
        if domain == AttrDomainIr::Point {
            let mut source = self;
            let curves = source.curves.take().and_then(|curve| {
                Self::from_curves(curve)
                    .duplicate_control_points(index_name, amount)
                    .curves
            });
            let mut result = source.map_point_components(duplicate);
            result.curves = curves;
            result
        } else {
            duplicate(self)
        }
    }
}

fn point_ids(points: &PointTable) -> Option<&[i32]> {
    points
        .attributes
        .iter()
        .find_map(|((domain, name), column)| {
            if *domain == AttrDomainIr::Point
                && name == "id"
                && let AttrColumn::Int(ids) = column
            {
                Some(ids.as_slice())
            } else {
                None
            }
        })
}

fn edge_key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

#[derive(Default)]
struct Copies {
    points: Vec<usize>,
    edges: Vec<usize>,
    faces: Vec<usize>,
    corners: Vec<usize>,
    ids: Vec<i32>,
    members: Vec<i32>,
}

impl Copies {
    fn edge(&mut self, i: usize, [a, b]: [u32; 2], output: &mut PointTable) {
        let start = self.points.len() as u32;
        self.points.extend([a as usize, b as usize]);
        self.edges.push(i);
        output.edges.push([start, start + 1]);
    }

    fn face(
        &mut self,
        i: usize,
        source: &PointTable,
        edges: &BTreeMap<(u32, u32), usize>,
        output: &mut PointTable,
    ) {
        let start = self.points.len() as u32;
        let from = source.face_offsets[i] as usize;
        let to = source.face_offsets[i + 1] as usize;
        let face = &source.face_corners[from..to];
        if output.face_offsets.is_empty() {
            output.face_offsets.push(0);
        }
        self.faces.push(i);
        self.corners.extend(from..to);
        for (j, &point) in face.iter().enumerate() {
            let next = (j + 1) % face.len();
            self.points.push(point as usize);
            self.edges.push(
                edges
                    .get(&edge_key(point, face[next]))
                    .copied()
                    .unwrap_or(usize::MAX),
            );
            output.face_corners.push(start + j as u32);
            output.edges.push([start + j as u32, start + next as u32]);
        }
        output.face_offsets.push(output.face_corners.len() as u32);
    }

    fn apply(
        self,
        source: PointTable,
        output: &mut PointTable,
        domain: AttrDomainIr,
        index_name: Option<&str>,
    ) {
        output.positions = gather_indices(&source.positions, &self.points);
        if !source.normals.is_empty() {
            output.normals = gather_indices(&source.normals, &self.points);
        }
        if !source.radii.is_empty() {
            output.radii = gather_indices(&source.radii, &self.points);
        }
        if !source.corner_uvs.is_empty() {
            output.corner_uvs = gather_indices(&source.corner_uvs, &self.corners);
        }
        if !source.face_materials.is_empty() {
            output.face_materials = gather_indices(&source.face_materials, &self.faces);
        }
        if !source.face_smooth.is_empty() {
            output.face_smooth = gather_indices(&source.face_smooth, &self.faces);
        }
        for ((attr_domain, name), col) in source.attributes {
            let indices = match attr_domain {
                AttrDomainIr::Point => &self.points,
                AttrDomainIr::Edge if domain != AttrDomainIr::Point => &self.edges,
                AttrDomainIr::Face if domain == AttrDomainIr::Face => &self.faces,
                AttrDomainIr::Corner if domain == AttrDomainIr::Face => &self.corners,
                _ => continue,
            };
            if attr_domain == AttrDomainIr::Point
                && name == "id"
                && matches!(col, AttrColumn::Int(_))
            {
                continue;
            }
            output
                .attributes
                .insert((attr_domain, name), col.gather(indices));
        }
        if !self.ids.is_empty() {
            output.attributes.insert(
                (AttrDomainIr::Point, "id".into()),
                AttrColumn::Int(self.ids),
            );
        }
        if let Some(name) = index_name {
            output
                .attributes
                .insert((domain, name.into()), AttrColumn::Int(self.members));
        }
    }
}
