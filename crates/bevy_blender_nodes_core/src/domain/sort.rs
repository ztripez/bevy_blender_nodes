//! Stable element permutations for Blender's Sort Elements node.

use super::{AttrDomainIr, GeoData, PointTable, gather_indices};
use std::sync::Arc;

impl GeoData {
    /// Sort selected elements by ascending group ID and weight. Elements with
    /// equal keys retain their source order. The other slots stay in place.
    /// The key function sees the geometry before any indices are remapped.
    #[must_use]
    pub fn sort_elements(
        self,
        domain: AttrDomainIr,
        key: impl Fn(&Self, usize) -> Option<(i32, f32)>,
    ) -> Self {
        self.map_components_on(domain, |g| g.sort_component(domain, &key))
    }

    fn sort_component(
        mut self,
        domain: AttrDomainIr,
        key: &impl Fn(&Self, usize) -> Option<(i32, f32)>,
    ) -> Self {
        let n = self.domain_len(domain);
        if n < 2 {
            return self;
        }
        let mut selected = (0..n)
            .filter_map(|i| key(&self, i).map(|(group, weight)| (i, group, weight)))
            .collect::<Vec<_>>();
        let slots: Vec<_> = selected.iter().map(|x| x.0).collect();
        selected.sort_by(|a, b| {
            a.1.cmp(&b.1).then_with(|| {
                // Both signed zeros compare equal. Give NaNs a deterministic order.
                a.2.partial_cmp(&b.2).unwrap_or_else(|| a.2.total_cmp(&b.2))
            })
        });
        if slots.iter().zip(&selected).all(|(&i, x)| i == x.0) {
            return self;
        }
        let mut order: Vec<_> = (0..n).collect();
        for (slot, (source, _, _)) in slots.into_iter().zip(selected) {
            order[slot] = source;
        }
        match domain {
            AttrDomainIr::Point => self.points.reorder_points(&order),
            AttrDomainIr::Edge => self.points.edges = gather_indices(&self.points.edges, &order),
            AttrDomainIr::Face => self.points.reorder_faces(&order),
            AttrDomainIr::Instance => reorder_owned(&mut self.instances, &order),
            AttrDomainIr::Curve => {
                if let Some(curve) = &mut self.curves {
                    reorder_owned(&mut Arc::make_mut(curve).splines, &order);
                }
            }
            AttrDomainIr::Layer => {
                if let Some(gp) = &self.grease_pencil {
                    self.grease_pencil = Some(Arc::new(gp.gather_layers(&order)));
                }
                return self;
            }
            AttrDomainIr::Corner => return self,
        }
        self.points.reorder_attributes(domain, &order);
        self
    }
}

// Move large spline buffers and instance attribute maps without copying them.
fn reorder_owned<T>(values: &mut [T], order: &[usize]) {
    let mut destinations = vec![0; order.len()];
    for (dst, &src) in order.iter().enumerate() {
        destinations[src] = dst;
    }
    for i in 0..order.len() {
        while destinations[i] != i {
            let dst = destinations[i];
            values.swap(i, dst);
            destinations.swap(i, dst);
        }
    }
}

impl PointTable {
    fn reorder_attributes(&mut self, domain: AttrDomainIr, order: &[usize]) {
        for ((attribute_domain, _), column) in &mut self.attributes {
            if *attribute_domain == domain {
                *column = column.gather(order);
            }
        }
    }

    fn reorder_points(&mut self, order: &[usize]) {
        self.positions = gather_indices(&self.positions, order);
        if !self.normals.is_empty() {
            self.normals = gather_indices(&self.normals, order);
        }
        if !self.radii.is_empty() {
            self.radii = gather_indices(&self.radii, order);
        }
        if self.edges.is_empty() && self.face_corners.is_empty() {
            return;
        }
        // The sort maps destination to source. References need the inverse.
        let mut remap = vec![0_u32; order.len()];
        for (dst, &src) in order.iter().enumerate() {
            remap[src] = dst as u32;
        }
        for index in self
            .edges
            .iter_mut()
            .flatten()
            .chain(&mut self.face_corners)
        {
            *index = remap[*index as usize];
        }
    }

    fn reorder_faces(&mut self, order: &[usize]) {
        let mut corners = Vec::with_capacity(self.face_corners.len());
        let mut offsets = Vec::with_capacity(order.len() + 1);
        offsets.push(0);
        for &face in order {
            let start = self.face_offsets[face] as usize;
            let end = self.face_offsets[face + 1] as usize;
            corners.extend(start..end);
            offsets.push(corners.len() as u32);
        }
        self.face_offsets = offsets;
        self.face_corners = gather_indices(&self.face_corners, &corners);
        if !self.corner_uvs.is_empty() {
            self.corner_uvs = gather_indices(&self.corner_uvs, &corners);
        }
        if !self.face_materials.is_empty() {
            self.face_materials = gather_indices(&self.face_materials, order);
        }
        if !self.face_smooth.is_empty() {
            self.face_smooth = gather_indices(&self.face_smooth, order);
        }
        self.reorder_attributes(AttrDomainIr::Corner, &corners);
    }
}
