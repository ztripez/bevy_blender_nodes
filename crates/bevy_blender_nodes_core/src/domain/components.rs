//! Keep independent mesh and cloud attribute domains through joins and field evaluation.

use super::attribute_kinds::{Kind, Kinds};
use super::materials::JoinedSlots;
use super::{
    AttrColumn, AttrDomainIr, AttrValue, EvaluatedCurve, Frame, GeoData, InstanceSource,
    PointTable, retain_points,
};
use crate::EvaluatedSpline;
use crate::domain::{AttributeMap, FieldCtx};
use bevy_blender_nodes_ir::PrototypeCollectionIr;
use bevy_math::Vec3;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Borrow,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Output component of Blender's Separate Components node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeometryComponent {
    /// Polygon mesh, including loose vertices and edges.
    Mesh,
    /// Point cloud with its own local point indices.
    PointCloud,
    /// Curve splines.
    Curve,
    /// Unexpanded instance references.
    Instances,
}

impl GeoData {
    /// Creates a point cloud with position and radius fields evaluated on local indices.
    #[must_use]
    pub fn from_point_fields(
        count: i32,
        field: impl Fn(&FieldCtx<'_>, usize) -> (Vec3, f32),
    ) -> Self {
        let n = count.clamp(0, 1_000_000) as usize;
        let mut cloud = Self {
            points: PointTable {
                is_point_cloud: true,
                positions: vec![Vec3::ZERO; n],
                normals: vec![Vec3::Z; n],
                ..PointTable::default()
            },
            ..Self::default()
        };
        let cloud_fields = cloud.fields();
        let (positions, radii) = (0..n).map(|i| field(&cloud_fields, i)).unzip();
        cloud.points.positions = positions;
        cloud.points.radii = radii;
        cloud
    }

    /// Returns only mesh data. A cloud without faces is still a cloud.
    pub fn mesh_points(&self) -> Option<&PointTable> {
        (!self.points.is_point_cloud).then_some(&self.points)
    }

    /// Returns only point-cloud data, including on a mixed geometry set.
    pub fn cloud_points(&self) -> Option<&PointTable> {
        if self.points.is_point_cloud {
            Some(&self.points)
        } else {
            self.point_cloud.as_deref()
        }
    }

    pub(super) fn point_tables(&self) -> impl Iterator<Item = &PointTable> {
        std::iter::once(&self.points).chain(self.point_cloud.as_deref())
    }

    pub(super) fn point_tables_mut(&mut self) -> impl Iterator<Item = &mut PointTable> {
        std::iter::once(&mut self.points).chain(self.point_cloud.as_deref_mut())
    }

    /// Extracts a single component without realizing any instances.
    #[must_use]
    pub fn component(&self, which: GeometryComponent) -> Self {
        let mut result = Self::default();
        match which {
            GeometryComponent::Mesh => {
                result.points = self.mesh_points().cloned().unwrap_or_default();
            }
            GeometryComponent::PointCloud => {
                result.points = self.cloud_points().cloned().unwrap_or_default();
                result.points.is_point_cloud = true;
            }
            GeometryComponent::Curve => result.curves.clone_from(&self.curves),
            GeometryComponent::Instances => result.instances.clone_from(&self.instances),
        }
        result
    }

    /// Applies a point-domain operation with a fresh field context per component.
    /// Non-point data is carried by the first call only.
    #[must_use]
    pub fn map_point_components(mut self, mut f: impl FnMut(Self) -> Self) -> Self {
        let Some(cloud) = self.point_cloud.take() else {
            return f(self);
        };
        let mut result = f(self);
        let cloud = f(Self {
            points: *cloud,
            ..Self::default()
        });
        if cloud.point_cloud.is_some()
            || cloud.curves.is_some()
            || !cloud.instances.is_empty()
            || !cloud.points.is_point_cloud
            || result.points.is_point_cloud
        {
            return Self::join(&[result, cloud]);
        }
        if result.points.is_empty() {
            result.points = cloud.points;
        } else if !cloud.points.is_empty() {
            result.point_cloud = Some(Box::new(cloud.points));
        }
        result
    }

    /// Evaluates a read-only operation with per-component indices, avoiding a clone for
    /// the common single-component case.
    #[must_use]
    pub fn map_point_components_ref(&self, mut f: impl FnMut(&Self) -> Self) -> Self {
        if self.point_cloud.is_none() {
            return f(self);
        }
        self.clone().map_point_components(|g| f(&g))
    }

    /// Evaluates `f` on the mesh, the point cloud and the curve separately, each in its own
    /// field context, and joins the results in that order (Instance on Points).
    #[must_use]
    pub fn map_point_and_curve_components_ref(&self, mut f: impl FnMut(&Self) -> Self) -> Self {
        let Some(curves) = &self.curves else {
            return self.map_point_components_ref(f);
        };
        if self.points.is_empty() && self.point_cloud.is_none() {
            return f(self);
        }
        let mut points = self.clone();
        points.curves = None;
        let from_points = points.map_point_components_ref(&mut f);
        let from_curves = f(&Self {
            curves: Some(Arc::clone(curves)),
            ..Self::default()
        });
        Self::join(&[from_points, from_curves])
    }

    /// Splits point fields into per-component evaluations, keeping other domains intact.
    #[must_use]
    pub fn map_components_on(self, domain: AttrDomainIr, mut f: impl FnMut(Self) -> Self) -> Self {
        if domain == AttrDomainIr::Instance {
            return f(self);
        }
        self.map_inline_geometry(|mut g| {
            if domain != AttrDomainIr::Point {
                return f(g);
            }
            let Some(curve) = g.curves.take() else {
                return g.map_point_components(&mut f);
            };
            let mut result = g.map_point_components(&mut f);
            result.curves = f(Self::from_curves(curve)).curves;
            result
        })
    }

    /// Converts selected cloud points to loose vertices in input order, including
    /// the clouds inside inline instances. Mesh and curve components are discarded.
    #[must_use]
    pub fn points_to_vertices(&self, selection: impl Fn(&FieldCtx<'_>, usize) -> bool) -> Self {
        self.points_to_vertices_with_collections(&BTreeMap::new(), selection)
    }

    /// Converts point clouds while preserving the original frames of packed instances.
    #[must_use]
    pub fn points_to_vertices_with_collections(
        &self,
        collections: &BTreeMap<String, PrototypeCollectionIr>,
        selection: impl Fn(&FieldCtx<'_>, usize) -> bool,
    ) -> Self {
        let mut input = self.component(GeometryComponent::PointCloud);
        input.instances.clone_from(&self.instances);
        input.map_references(
            &mut |mut g| {
                let mut cloud = if g.points.is_point_cloud {
                    g.points
                } else if let Some(cloud) = g.point_cloud.take() {
                    *cloud
                } else {
                    return Self::default();
                };
                let input = Self {
                    points: cloud,
                    ..Self::default()
                };
                let input_fields = input.fields();
                let keep = (0..input.points.len())
                    .map(|i| selection(&input_fields, i))
                    .collect::<Vec<_>>();
                cloud = input.points;
                if keep.contains(&false) {
                    retain_points(&mut cloud, &keep);
                }
                cloud.is_point_cloud = false;
                cloud.radii.clear();
                cloud.normals = cloud
                    .positions
                    .iter()
                    .map(|p| p.normalize_or_zero())
                    .collect();
                cloud
                    .attributes
                    .retain(|(domain, name), _| *domain == AttrDomainIr::Point && name != "radius");
                // A mesh's vertex selection is `.select_vert` (`node_geo_points_to_vertices.cc`).
                if let Some(selection) = cloud
                    .attributes
                    .remove(&(AttrDomainIr::Point, ".selection".to_owned()))
                {
                    cloud
                        .attributes
                        .insert((AttrDomainIr::Point, ".select_vert".to_owned()), selection);
                }
                Self {
                    points: cloud,
                    ..Self::default()
                }
            },
            &mut BTreeMap::new(),
            Some(collections),
        )
    }

    /// Applies a non-instance operation independently to each inline prototype.
    /// The operation receives direct geometry only. Instance transforms, nesting,
    /// attributes and sharing are preserved. Packed collection entries stay opaque.
    #[must_use]
    pub fn map_inline_geometry(self, mut f: impl FnMut(Self) -> Self) -> Self {
        self.map_references(&mut f, &mut BTreeMap::new(), None)
    }

    /// Blender's `foreach_real_geometry`: applies `f` to the real (non-instance) geometry at
    /// every level of inline instance nesting, and joins each result after the instances of its
    /// level, which keeps the existing instances first. Packed collection entries stay opaque.
    #[must_use]
    pub fn map_real_geometry(&self, mut f: impl FnMut(&Self) -> Self) -> Self {
        if self.instances.is_empty() {
            return f(self);
        }
        self.clone().map_owned_real_geometry(|real| f(&real))
    }

    /// As [`Self::map_real_geometry`], for an operation that edits the geometry it is given.
    #[must_use]
    pub fn map_owned_real_geometry(self, mut f: impl FnMut(Self) -> Self) -> Self {
        self.map_real_levels(&mut f, &mut BTreeMap::new())
    }

    fn map_real_levels(
        mut self,
        f: &mut impl FnMut(Self) -> Self,
        converted: &mut BTreeMap<*const Self, Arc<Self>>,
    ) -> Self {
        let mut instances = std::mem::take(&mut self.instances);
        for instance in &mut instances {
            if let InstanceSource::InlineGeometry(child) = &mut instance.source {
                let key = Arc::as_ptr(child);
                if let Some(cached) = converted.get(&key) {
                    Arc::clone_from(child, cached);
                } else {
                    *child = Arc::new(take_shared(child).map_real_levels(f, converted));
                    converted.insert(key, Arc::clone(child));
                }
            }
        }
        let real = f(self);
        if instances.is_empty() {
            return real;
        }
        let existing = Self {
            instances,
            ..Self::default()
        };
        Self::join(&[existing, real])
    }

    fn map_references(
        mut self,
        f: &mut impl FnMut(Self) -> Self,
        converted: &mut BTreeMap<*const Self, Arc<Self>>,
        discard_packed: Option<&BTreeMap<String, PrototypeCollectionIr>>,
    ) -> Self {
        if self.instances.is_empty() {
            return f(self);
        }
        let mut instances = std::mem::take(&mut self.instances);
        let mut result = f(self);
        for instance in &mut instances {
            if let InstanceSource::InlineGeometry(child) = &mut instance.source {
                let key = Arc::as_ptr(child);
                if let Some(cached) = converted.get(&key) {
                    Arc::clone_from(child, cached);
                } else {
                    let mapped = take_shared(child).map_references(f, converted, discard_packed);
                    *child = Arc::new(mapped);
                    converted.insert(key, Arc::clone(child));
                }
            } else if let Some(collections) = discard_packed {
                instance.clear_packed_mesh(collections);
            }
        }
        if result.instances.is_empty() {
            result.instances = instances;
        } else {
            result.instances.extend(instances);
        }
        result
    }

    /// Joins corresponding components in input order, preserving local point domains. An
    /// attribute that the inputs store on different domains or in different types ends on one
    /// domain, in one type, as in Blender.
    #[must_use]
    pub fn join<G: Borrow<Self>>(inputs: &[G]) -> Self {
        let members: Vec<_> = inputs
            .iter()
            .map(|input| Member {
                geometry: input.borrow(),
                placement: None,
            })
            .collect();
        let curves: Vec<_> = (0..members.len()).collect();
        Self::join_members(&members, &curves, &Kinds::default())
    }

    /// Joins geometries, some of which are still to be placed by instances.
    ///
    /// `curves` holds the indices of the members in the order their curves are joined, and
    /// `instances` every attribute of the instances that are realized.
    pub(super) fn join_members(
        members: &[Member<'_>],
        curves: &[usize],
        instances: &Kinds,
    ) -> Self {
        let pieces = |table: fn(&Self) -> Option<&PointTable>| -> Vec<Piece<'_, PointTable>> {
            members
                .iter()
                .filter_map(|member| {
                    Some(Piece {
                        source: table(member.geometry)?,
                        placement: member.placement.as_ref(),
                    })
                })
                .filter(|piece| !piece.source.is_empty())
                .collect()
        };
        let meshes = pieces(Self::mesh_points);
        let clouds = pieces(Self::cloud_points);
        let mut result = Self::default();
        if meshes.is_empty() {
            result.points = join_tables(&clouds, instances);
        } else {
            result.points = join_tables(&meshes, instances);
            if !clouds.is_empty() {
                result.point_cloud = Some(Box::new(join_tables(&clouds, instances)));
            }
        }
        let curves: Vec<_> = curves
            .iter()
            .filter_map(|&i| {
                let member = members.get(i)?;
                Some(Piece {
                    source: member.geometry.curves.as_deref()?,
                    placement: member.placement.as_ref(),
                })
            })
            .filter(|piece| !piece.source.splines.is_empty())
            .collect();
        if !curves.is_empty() {
            let splines = join_splines(&curves, instances);
            // Joined curves have the materials of the first ones.
            result.curves = Some(Arc::new(curves[0].source.with_splines(splines)));
        }
        let mut bundles: Vec<&crate::volume::GeoBundle> = Vec::new();
        for member in members {
            let input = member.geometry;
            if member.placement.is_none() {
                result.instances.extend_from_slice(&input.instances);
            }
            for (name, grid) in &input.named_grids {
                result
                    .named_grids
                    .entry(name.clone())
                    .or_insert_with(|| Arc::clone(grid));
            }
            if let Some(bundle) = &input.bundle {
                bundles.push(bundle.as_ref());
            }
        }
        if !bundles.is_empty() {
            result.bundle = Some(Arc::new(crate::volume::GeoBundle::join(&bundles)));
        }
        result
    }
}

/// The geometry in `shared`, copied only when something else still holds it. The caller replaces
/// `shared` afterwards.
fn take_shared(shared: &mut Arc<GeoData>) -> GeoData {
    match Arc::get_mut(shared) {
        Some(geometry) => std::mem::take(geometry),
        None => GeoData::clone(shared),
    }
}

/// One input of a join.
pub(super) struct Member<'a> {
    pub geometry: &'a GeoData,
    /// Set for the contents of an instance, whose own instances are not joined.
    pub placement: Option<Placement<'a>>,
}

/// A frame that realizing applies, and the frame around it.
pub(super) struct Step {
    pub frame: Frame,
    pub outer: Option<usize>,
}

/// What the instances around some geometry do to it when they are realized.
pub(super) struct Placement<'a> {
    pub steps: &'a [Step],
    /// The step to apply first. The others follow from it.
    pub innermost: usize,
    /// Attributes of the instances, for contents that lack them.
    pub attributes: &'a BTreeMap<String, AttrValue>,
}

impl Placement<'_> {
    fn frames(&self) -> impl Iterator<Item = &Frame> {
        std::iter::successors(self.steps.get(self.innermost), |step| {
            self.steps.get(step.outer?)
        })
        .map(|step| &step.frame)
    }
}

struct Piece<'a, T> {
    source: &'a T,
    placement: Option<&'a Placement<'a>>,
}

impl<T> Piece<'_, T> {
    fn frames(&self) -> impl Iterator<Item = &Frame> {
        self.placement.into_iter().flat_map(Placement::frames)
    }

    /// The value its instances give to the attribute `name`.
    fn instance_value(&self, name: &str) -> Option<AttrValue> {
        self.placement?.attributes.get(name).copied()
    }
}

impl Piece<'_, PointTable> {
    /// The only piece of a join: a copy of the table where its instances put it. Its attributes
    /// stay as they are, and the ones it lacks come from the instances.
    fn alone(&self, instances: &Kinds) -> PointTable {
        let mut table = self.source.clone();
        for (name, kind) in instances.iter() {
            if let Some(value) = self.instance_value(name)
                && table.attribute(name).is_none()
            {
                let mut column = kind.empty.clone();
                column.extend_value(value, table.len());
                table
                    .attributes
                    .insert((AttrDomainIr::Point, name.to_owned()), column);
            }
        }
        for frame in self.frames() {
            table.place(frame);
        }
        table
    }
}

fn join_tables(pieces: &[Piece<'_, PointTable>], instances: &Kinds) -> PointTable {
    let Some(first) = pieces.first() else {
        return PointTable::default();
    };
    if pieces.len() == 1 {
        return first.alone(instances);
    }
    let total = |size: fn(&PointTable) -> usize| pieces.iter().map(|p| size(p.source)).sum();
    let points: usize = total(PointTable::len);
    let faces: usize = total(PointTable::face_count);
    let corners: usize = total(|t| t.face_corners.len());
    let mut joined = PointTable {
        is_point_cloud: first.source.is_point_cloud,
        positions: Vec::with_capacity(points),
        normals: Vec::with_capacity(points),
        edges: Vec::with_capacity(total(|t| t.edges.len())),
        face_corners: Vec::with_capacity(corners),
        face_materials: Vec::with_capacity(faces),
        face_smooth: Vec::with_capacity(faces),
        ..PointTable::default()
    };
    if faces > 0 {
        joined.face_offsets.reserve(faces + 1);
    }
    let has_radii = pieces.iter().any(|p| !p.source.radii.is_empty());
    let mut kinds = Kinds::default();
    for piece in pieces {
        for ((domain, name), column) in &piece.source.attributes {
            kinds.add(name, *domain, column);
        }
    }
    kinds.add_realized(instances, AttrDomainIr::Point);
    let slots = if joined.is_point_cloud {
        JoinedSlots::default()
    } else {
        JoinedSlots::of(pieces.iter().map(|piece| piece.source))
    };
    joined.attributes = kinds.into_columns();
    for ((domain, _), col) in &mut joined.attributes {
        col.reserve(pieces.iter().map(|p| p.source.domain_len(*domain)).sum());
    }
    for piece in pieces {
        let table = piece.source;
        let base = joined.len();
        joined.append_points(piece);
        if has_radii {
            joined.radii.extend_from_slice(&table.radii);
            joined.radii.resize(joined.len(), 0.01);
        }
        for ((domain, name), dst) in &mut joined.attributes {
            let len = table.domain_len(*domain);
            if let Some(src) = table.attributes.column(*domain, name) {
                dst.extend_from(src, len);
            } else if let Some((stored, src)) = table.attribute(name) {
                dst.extend_from(&table.adapted_column(stored, *domain, src), len);
            } else if let Some(value) = piece.instance_value(name) {
                dst.extend_value(value, len);
            } else {
                dst.extend_zeros(len);
            }
        }
        joined.append_faces(table, base as u32, &slots);
    }
    joined.material_slots = slots.into_slots();
    joined
}

/// Joins the splines of several curves. Afterwards each of them stores the same attributes.
fn join_splines(pieces: &[Piece<'_, EvaluatedCurve>], instances: &Kinds) -> Vec<EvaluatedSpline> {
    let own: Vec<BTreeSet<&str>> = pieces
        .iter()
        .map(|piece| {
            let splines = piece.source.splines.iter();
            let keys = splines.flat_map(|spline| spline.attributes.keys());
            keys.map(|(_, name)| name.as_str()).collect()
        })
        .collect();
    let mut kinds = Kinds::default();
    if let [alone] = pieces {
        // Its attributes stay as they are, and the ones it lacks come from the instances.
        for (name, kind) in instances.iter() {
            if alone.instance_value(name).is_some() && !own[0].contains(name) {
                kinds.add(name, AttrDomainIr::Curve, &kind.empty);
            }
        }
    } else {
        let splines = pieces.iter().flat_map(|piece| &piece.source.splines);
        for ((domain, name), column) in splines.flat_map(|spline| &spline.attributes) {
            kinds.add(name, *domain, column);
        }
        kinds.add_realized(instances, AttrDomainIr::Curve);
    }
    kinds.retain(|name| !is_curve_builtin(name));
    let splines = || pieces.iter().flat_map(|piece| &piece.source.splines);
    let has_radius = splines().any(|spline| spline.has_radius);
    let mut joined = Vec::with_capacity(pieces.iter().map(|p| p.source.splines.len()).sum());
    for (piece, own) in pieces.iter().zip(&own) {
        for spline in &piece.source.splines {
            let mut spline = piece.frames().fold(spline.clone(), |spline, frame| {
                spline.transformed(frame.matrix())
            });
            if has_radius && !spline.has_radius {
                spline.has_radius = true;
                spline.control_radii.fill(1.0);
                spline.recompute_evaluation();
            }
            for (name, kind) in kinds.iter() {
                // A name that other splines of the piece have is not missing from its curves.
                spline.settle_attribute(name, kind, || {
                    piece.instance_value(name).filter(|_| !own.contains(name))
                });
            }
            joined.push(spline);
        }
    }
    joined
}

/// Attributes that Blender's curves always have, which a spline holds in fields of its own or
/// with a default other than zero.
fn is_curve_builtin(name: &str) -> bool {
    matches!(
        name,
        "position"
            | "radius"
            | "tilt"
            | "id"
            | "fill_id"
            | "cyclic"
            | "resolution"
            | "curve_type"
            | "normal_mode"
            | "custom_normal"
            | "handle_left"
            | "handle_right"
            | "handle_type_left"
            | "handle_type_right"
            | "nurbs_weight"
            | "nurbs_order"
            | "knots_mode"
    )
}

impl EvaluatedSpline {
    /// Stores the attribute `name` as `kind` says. A spline without it takes `missing`, or the
    /// default of the type.
    fn settle_attribute(
        &mut self,
        name: &str,
        kind: &Kind,
        missing: impl FnOnce() -> Option<AttrValue>,
    ) {
        let on_points = kind.domain == AttrDomainIr::Point;
        let len = if on_points {
            self.control_point_count
        } else {
            1
        };
        let stored = |domain| self.attributes.column(domain, name);
        let mut settled = kind.empty.clone();
        if let Some(column) = stored(kind.domain) {
            if std::mem::discriminant(column) == std::mem::discriminant(&settled) {
                return;
            }
            settled.extend_from(column, len);
        } else if let Some(column) = stored(AttrDomainIr::Curve) {
            settled.extend_value(column.get(0), len);
        } else if let Some(value) = missing() {
            settled.extend_value(value, len);
        } else {
            settled.extend_zeros(len);
        }
        self.attributes.retain(|(_, key), _| key != name);
        self.attributes
            .insert((kind.domain, name.to_owned()), settled);
    }
}

impl PointTable {
    /// The attribute `name` and its domain.
    fn attribute(&self, name: &str) -> Option<(AttrDomainIr, &AttrColumn)> {
        self.attributes
            .iter()
            .find(|((_, key), _)| key == name)
            .map(|((domain, _), column)| (*domain, column))
    }

    /// Appends the positions and normals of `piece`, moved to where its instances put them.
    fn append_points(&mut self, piece: &Piece<'_, Self>) {
        let table = piece.source;
        let base = self.len();
        self.positions.extend_from_slice(&table.positions);
        for frame in piece.frames() {
            for p in &mut self.positions[base..] {
                *p = frame.point(*p);
            }
        }
        if piece.placement.is_some() && table.face_count() > 0 {
            crate::primitives::append_vertex_normals(
                &self.positions[base..],
                &table.face_offsets,
                &table.face_corners,
                &mut self.normals,
            );
        } else {
            self.normals.extend_from_slice(&table.normals);
            for frame in piece.frames() {
                for n in &mut self.normals[base..] {
                    *n = frame.normal(*n);
                }
            }
        }
        self.normals.resize(self.len(), Vec3::Z);
    }

    /// Appends the edges and faces of `table`, whose first point is point `base` here.
    fn append_faces(&mut self, table: &Self, base: u32, slots: &JoinedSlots) {
        self.edges
            .extend(table.edges.iter().map(|[a, b]| [a + base, b + base]));
        if table.face_count() == 0 {
            return;
        }
        let corner_base = self.face_corners.len() as u32;
        if self.face_offsets.is_empty() {
            self.face_offsets.push(0);
        }
        self.face_offsets
            .extend(table.face_offsets[1..].iter().map(|v| v + corner_base));
        self.face_corners
            .extend(table.face_corners.iter().map(|v| v + base));
        // A mesh without UVs joins with zeros, wherever it comes in the join.
        if !table.corner_uvs.is_empty() || !self.corner_uvs.is_empty() {
            let corners = self.face_corners.capacity();
            self.corner_uvs
                .reserve(corners.saturating_sub(self.corner_uvs.len()));
            self.corner_uvs.resize(corner_base as usize, [0.0; 2]);
            self.corner_uvs.extend_from_slice(&table.corner_uvs);
            self.corner_uvs.resize(self.face_corners.len(), [0.0; 2]);
        }
        self.face_materials
            .extend_from_slice(&slots.face_slots(table));
        self.face_smooth.extend_from_slice(&table.face_smooth);
        self.face_smooth.resize(self.face_count(), false);
    }
}

#[cfg(test)]
mod real_geometry_tests {
    use super::super::PlacedInstance;
    use super::*;

    fn points(xs: &[f32]) -> GeoData {
        let mut geo = GeoData::default();
        geo.points.positions = xs.iter().map(|&x| Vec3::new(x, 0., 0.)).collect();
        geo
    }

    fn inline(child: GeoData) -> PlacedInstance {
        PlacedInstance {
            position_zup: Vec3::ZERO,
            rotation_euler_zup: Vec3::ZERO,
            scale_zup: Vec3::ONE,
            source: InstanceSource::InlineGeometry(Arc::new(child)),
            attributes: BTreeMap::new(),
        }
    }

    /// Blender's `foreach_real_geometry` runs on every level and joins each result after the
    /// instances already on that level.
    #[test]
    fn real_geometry_is_mapped_at_every_level_after_the_instances() {
        let mut nested = points(&[2.]);
        nested.instances.push(inline(points(&[3., 4.])));
        let mut top = points(&[1.]);
        top.instances.push(inline(nested));
        let mut calls = Vec::new();
        let mapped = top.map_real_geometry(|real| {
            calls.push(real.points.positions.len());
            assert!(real.instances.is_empty());
            let mut out = GeoData::default();
            out.instances.push(inline(real.clone()));
            out
        });
        // Innermost first, then outwards; every call sees only its own real points.
        assert_eq!(calls, [2, 1, 1]);
        assert!(mapped.points.positions.is_empty());
        assert_eq!(mapped.instances.len(), 2);
        let InstanceSource::InlineGeometry(first) = &mapped.instances[0].source else {
            panic!("the old instance stays first");
        };
        // The nested level keeps its old instance, then its new one.
        assert_eq!(first.instances.len(), 2);
    }
}
