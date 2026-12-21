//! Grease Pencil data model (`GreasePencilData` / `GreasePencilLayer`) and Blender 5.2
//! Grease Pencil Geometry Nodes operations.

use crate::{
    EvaluatedCurve, EvaluatedSpline,
    domain::{AttrColumn, AttrValue, GeoData, InstanceSource, PlacedInstance},
    euler_xyz_to_quat,
    matrix_ops::separate_transform,
    quat_to_euler_xyz,
};
use bevy_blender_nodes_ir::{
    AttrDomainIr, AttributeValuesIr, GreasePencilLayerIr, GreasePencilObjectIr, NamedAttributeIr,
};
use bevy_math::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Stroke depth ordering mode (`GeometryNodeSetGreasePencilDepth`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GreasePencilDepthOrder {
    /// Draw layers and strokes in 2D stack order (`2D`).
    #[default]
    Order2D,
    /// Depth-sort strokes in 3D space (`3D`).
    Order3D,
}

impl GreasePencilDepthOrder {
    /// Parses Blender's `depth_order` RNA enum string.
    #[must_use]
    pub fn from_blender_str(value: &str) -> Self {
        match value.to_ascii_uppercase().as_str() {
            "3D" => Self::Order3D,
            _ => Self::Order2D,
        }
    }
}

/// Target mode for `GeometryNodeSetGreasePencilColor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GreasePencilColorMode {
    /// Set per-point `vertex_color` and `opacity` (`STROKE`).
    #[default]
    Stroke,
    /// Set per-stroke `fill_color` and `fill_opacity` (`FILL`).
    Fill,
}

impl GreasePencilColorMode {
    /// Parses Blender's `GeometryNodeSetGreasePencilColor.mode` enum string.
    #[must_use]
    pub fn from_blender_str(value: &str) -> Self {
        match value.to_ascii_uppercase().as_str() {
            "FILL" => Self::Fill,
            _ => Self::Stroke,
        }
    }
}

/// Grouping mode for `GeometryNodeMergeLayers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MergeLayersMode {
    /// Merge selected layers sharing the same layer name (`MERGE_BY_NAME`).
    #[default]
    ByName,
    /// Merge selected layers sharing the same integer `Group ID` (`MERGE_BY_ID`).
    ById,
}

impl MergeLayersMode {
    /// Parses Blender's `GeometryNodeMergeLayers.mode` enum string.
    #[must_use]
    pub fn from_blender_str(value: &str) -> Self {
        match value.to_ascii_uppercase().as_str() {
            "MERGE_BY_ID" => Self::ById,
            _ => Self::ByName,
        }
    }
}

/// One layer inside a [`GreasePencilData`] component.
#[derive(Debug, Clone)]
pub struct GreasePencilLayer {
    /// Layer name.
    pub name: String,
    /// Layer opacity in `[0, 1]`.
    pub opacity: f32,
    /// Local transform of this layer in authoring Z-up space.
    pub local_transform: Mat4,
    /// Evaluated drawing strokes for this layer (`None` when the layer has no drawing).
    pub strokes: Option<Arc<EvaluatedCurve>>,
}

impl Default for GreasePencilLayer {
    fn default() -> Self {
        Self {
            name: String::new(),
            opacity: 1.0,
            local_transform: Mat4::IDENTITY,
            strokes: None,
        }
    }
}

/// Grease Pencil component stored inside [`GeoData`].
#[derive(Debug, Clone, Default)]
pub struct GreasePencilData {
    /// Ordered Grease Pencil layers from bottom to top.
    pub layers: Vec<GreasePencilLayer>,
    /// Depth sorting mode (`2D` or `3D`).
    pub depth_order: GreasePencilDepthOrder,
    /// Named attributes stored on the `LAYER` domain (`col.len() == layers.len()`).
    pub attributes: BTreeMap<String, AttrColumn>,
}

fn attr_ir_to_column(values: &AttributeValuesIr) -> AttrColumn {
    match values {
        AttributeValuesIr::Float(v) => AttrColumn::Float(v.clone()),
        AttributeValuesIr::Int(v) => AttrColumn::Int(v.clone()),
        AttributeValuesIr::Bool(v) => AttrColumn::Bool(v.clone()),
        AttributeValuesIr::Vec2(v) => AttrColumn::Vec3(
            v.iter()
                .copied()
                .map(|[x, y]| Vec3::new(x, y, 0.0))
                .collect(),
        ),
        AttributeValuesIr::Vec3(v) => {
            AttrColumn::Vec3(v.iter().copied().map(Vec3::from_array).collect())
        }
        AttributeValuesIr::Color(v) => AttrColumn::Color(v.clone()),
    }
}

fn attach_drawing_attributes(splines: &mut [EvaluatedSpline], attrs: &[NamedAttributeIr]) {
    for attr in attrs {
        let col = attr_ir_to_column(&attr.values);
        match attr.domain {
            AttrDomainIr::Curve => {
                for (si, sp) in splines.iter_mut().enumerate() {
                    sp.attributes
                        .insert((AttrDomainIr::Curve, attr.name.clone()), col.gather(&[si]));
                }
            }
            AttrDomainIr::Point => {
                let mut offset = 0usize;
                for sp in splines.iter_mut() {
                    let count = sp.control_point_count;
                    let idx: Vec<usize> = (offset..offset + count).collect();
                    sp.attributes
                        .insert((AttrDomainIr::Point, attr.name.clone()), col.gather(&idx));
                    offset += count;
                }
            }
            _ => {}
        }
    }
}

fn layer_from_ir(ir: &GreasePencilLayerIr) -> GreasePencilLayer {
    let strokes = if ir.splines.is_empty() {
        None
    } else {
        let mut splines: Vec<EvaluatedSpline> = ir
            .splines
            .iter()
            .map(EvaluatedSpline::from_bezier_ir)
            .collect();
        attach_drawing_attributes(&mut splines, &ir.attributes);
        Some(Arc::new(EvaluatedCurve { splines }))
    };
    GreasePencilLayer {
        name: ir.name.clone(),
        opacity: ir.opacity,
        local_transform: Mat4::from_cols_array(&ir.local_transform),
        strokes,
    }
}

fn column_from_values(values: &[AttrValue]) -> AttrColumn {
    let Some(first) = values.first() else {
        return AttrColumn::Float(Vec::new());
    };
    match first {
        AttrValue::Float(_) => AttrColumn::Float(values.iter().map(|v| v.as_f32()).collect()),
        AttrValue::Int(_) => AttrColumn::Int(values.iter().map(|v| v.as_i32()).collect()),
        AttrValue::Bool(_) => AttrColumn::Bool(values.iter().map(|v| v.as_bool()).collect()),
        AttrValue::Vec3(_) => AttrColumn::Vec3(values.iter().map(|v| v.as_vec3()).collect()),
        AttrValue::Color(_) => AttrColumn::Color(
            values
                .iter()
                .map(|v| match *v {
                    AttrValue::Color(c) => c,
                    other => {
                        let rgb = other.as_vec3();
                        [rgb.x, rgb.y, rgb.z, 1.0]
                    }
                })
                .collect(),
        ),
        AttrValue::Quat(_) => AttrColumn::Quat(values.iter().map(|v| v.as_quat()).collect()),
        AttrValue::Mat4(_) => AttrColumn::Mat4(values.iter().map(|v| v.as_mat4()).collect()),
    }
}

fn push_attr_value(col: &mut AttrColumn, value: AttrValue) {
    match col {
        AttrColumn::Float(v) => v.push(value.as_f32()),
        AttrColumn::Int(v) => v.push(value.as_i32()),
        AttrColumn::Bool(v) => v.push(value.as_bool()),
        AttrColumn::Vec3(v) => v.push(value.as_vec3()),
        AttrColumn::Color(v) => v.push(match value {
            AttrValue::Color(c) => c,
            other => {
                let rgb = other.as_vec3();
                [rgb.x, rgb.y, rgb.z, 1.0]
            }
        }),
        AttrColumn::Quat(v) => v.push(value.as_quat()),
        AttrColumn::Mat4(v) => v.push(value.as_mat4()),
    }
}

fn join_evaluated_curves(parts: &[EvaluatedCurve]) -> Option<Arc<EvaluatedCurve>> {
    let mut splines = Vec::new();
    for part in parts {
        splines.extend(part.splines.iter().cloned());
    }
    if splines.is_empty() {
        return None;
    }
    let mut all_keys: BTreeMap<(AttrDomainIr, String), AttrColumn> = BTreeMap::new();
    for sp in &splines {
        for (key, col) in &sp.attributes {
            all_keys
                .entry(key.clone())
                .or_insert_with(|| col.zeros_like(0));
        }
    }
    for sp in &mut splines {
        for (key, proto) in &all_keys {
            if !sp.attributes.contains_key(key) {
                let len = if key.0 == AttrDomainIr::Curve {
                    1
                } else {
                    sp.control_point_count
                };
                sp.attributes.insert(key.clone(), proto.zeros_like(len));
            }
        }
    }
    Some(Arc::new(EvaluatedCurve { splines }))
}

impl GreasePencilData {
    /// Constructs a [`GreasePencilData`] component from a serialized [`GreasePencilObjectIr`].
    #[must_use]
    pub fn from_ir(ir: &GreasePencilObjectIr) -> Self {
        let layers: Vec<GreasePencilLayer> = ir.layers.iter().map(layer_from_ir).collect();
        let depth_order = ir.depth_order.as_deref().map_or(
            GreasePencilDepthOrder::Order2D,
            GreasePencilDepthOrder::from_blender_str,
        );
        let mut attributes = BTreeMap::new();
        for attr in &ir.attributes {
            if attr.domain == AttrDomainIr::Layer {
                attributes.insert(attr.name.clone(), attr_ir_to_column(&attr.values));
            }
        }
        Self {
            layers,
            depth_order,
            attributes,
        }
    }

    /// Number of layers (`LAYER` domain size).
    #[must_use]
    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Returns `true` when there are zero layers.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Reads named attribute `name` at layer `idx`.
    #[must_use]
    pub fn layer_attr(&self, name: &str, idx: usize) -> AttrValue {
        if let Some(col) = self.attributes.get(name) {
            return col.get(idx);
        }
        if name == "opacity" {
            return AttrValue::Float(self.layers.get(idx).map_or(1.0, |l| l.opacity));
        }
        AttrValue::Float(0.0)
    }

    /// Returns `true` if layer attribute `name` exists.
    #[must_use]
    pub fn has_layer_attr(&self, name: &str) -> bool {
        name == "opacity" || self.attributes.contains_key(name)
    }

    /// Writes a column onto the `LAYER` domain (updating `Layer.opacity` for `"opacity"`).
    pub fn store_layer_attr(&mut self, name: String, col: AttrColumn) {
        if name == "opacity" {
            for (i, layer) in self.layers.iter_mut().enumerate() {
                layer.opacity = col.get(i).as_f32();
            }
            return;
        }
        self.attributes.insert(name, col);
    }

    /// Evaluates `GeometryNodeInputNamedLayerSelection` for layer `idx`.
    #[must_use]
    pub fn named_layer_selected(&self, name: &str, idx: usize) -> bool {
        !name.is_empty() && self.layers.get(idx).is_some_and(|l| l.name == name)
    }

    /// Transforms every layer's strokes by `matrix`.
    #[must_use]
    pub fn transformed(&self, matrix: Mat4) -> Self {
        let mut out = self.clone();
        for layer in &mut out.layers {
            if let Some(strokes) = &layer.strokes {
                let transformed = EvaluatedCurve {
                    splines: strokes
                        .splines
                        .iter()
                        .map(|s| s.transformed(matrix))
                        .collect(),
                };
                layer.strokes = Some(Arc::new(transformed));
            }
        }
        out
    }

    /// Joins multiple Grease Pencil components in input order, preserving layer attributes.
    #[must_use]
    pub fn join(inputs: &[&Self]) -> Self {
        let mut layers = Vec::new();
        let mut schemas: BTreeMap<String, AttrColumn> = BTreeMap::new();
        let mut depth_order = GreasePencilDepthOrder::Order2D;
        for gp in inputs {
            if gp.depth_order == GreasePencilDepthOrder::Order3D {
                depth_order = GreasePencilDepthOrder::Order3D;
            }
            for (name, col) in &gp.attributes {
                schemas
                    .entry(name.clone())
                    .or_insert_with(|| col.zeros_like(0));
            }
            layers.extend(gp.layers.iter().cloned());
        }
        let mut attributes = BTreeMap::new();
        for (name, mut dst) in schemas {
            for gp in inputs {
                let n = gp.layers.len();
                if let Some(src) = gp.attributes.get(&name) {
                    dst.extend_from(src, n);
                } else {
                    let zeros = dst.zeros_like(n);
                    dst.extend_from(&zeros, n);
                }
            }
            attributes.insert(name, dst);
        }
        Self {
            layers,
            depth_order,
            attributes,
        }
    }

    /// Retains only layers where `keep[i]` is `true`.
    #[must_use]
    pub fn filter_layers(&self, keep: &[bool]) -> Self {
        let layers = self
            .layers
            .iter()
            .zip(keep)
            .filter(|&(_, &k)| k)
            .map(|(l, _)| l.clone())
            .collect();
        let attributes = self
            .attributes
            .iter()
            .map(|(name, col)| (name.clone(), col.filter_keep(keep)))
            .collect();
        Self {
            layers,
            depth_order: self.depth_order,
            attributes,
        }
    }

    /// Reorders layers according to `order`.
    #[must_use]
    pub fn gather_layers(&self, order: &[usize]) -> Self {
        let layers = order
            .iter()
            .filter_map(|&i| self.layers.get(i).cloned())
            .collect();
        let attributes = self
            .attributes
            .iter()
            .map(|(name, col)| (name.clone(), col.gather(order)))
            .collect();
        Self {
            layers,
            depth_order: self.depth_order,
            attributes,
        }
    }

    /// Duplicates each layer `counts[i]` times, returning the result and duplicate indices.
    #[must_use]
    pub fn duplicate_layers(&self, counts: &[usize]) -> (Self, Vec<i32>) {
        let mut order = Vec::new();
        let mut dup_indices = Vec::new();
        for (i, &count) in counts.iter().enumerate() {
            for copy in 0..count {
                order.push(i);
                dup_indices.push(copy as i32);
            }
        }
        (self.gather_layers(&order), dup_indices)
    }

    /// Removes named layer attributes matching `name` (exact or single `*` wildcard).
    pub fn remove_named_attribute(&mut self, name: &str, wildcard: bool) {
        if wildcard {
            let (prefix, suffix) = name.split_once('*').unwrap_or((name, ""));
            self.attributes.retain(|k, _| {
                !(k.len() >= prefix.len() + suffix.len()
                    && k.starts_with(prefix)
                    && k.ends_with(suffix))
            });
        } else {
            self.attributes.remove(name);
        }
    }

    /// Total control points across all layer drawings.
    #[must_use]
    pub fn point_count(&self) -> usize {
        self.layers
            .iter()
            .filter_map(|l| l.strokes.as_ref())
            .map(|c| c.control_point_count())
            .sum()
    }

    /// Total strokes (`Curve` domain) across all layer drawings.
    #[must_use]
    pub fn spline_count(&self) -> usize {
        self.layers
            .iter()
            .filter_map(|l| l.strokes.as_ref())
            .map(|c| c.splines.len())
            .sum()
    }

    /// Looks up `(layer_idx, spline, control_idx)` for global Grease Pencil point `idx`.
    #[must_use]
    pub fn control_at(&self, mut idx: usize) -> Option<(usize, &EvaluatedSpline, usize)> {
        for (li, layer) in self.layers.iter().enumerate() {
            let Some(curve) = &layer.strokes else {
                continue;
            };
            for sp in &curve.splines {
                if idx < sp.control_point_count {
                    return Some((li, sp, idx));
                }
                idx -= sp.control_point_count;
            }
        }
        None
    }

    /// Looks up `(layer_idx, spline)` for global Grease Pencil stroke index `idx`.
    #[must_use]
    pub fn spline_at(&self, mut idx: usize) -> Option<(usize, &EvaluatedSpline)> {
        for (li, layer) in self.layers.iter().enumerate() {
            let Some(curve) = &layer.strokes else {
                continue;
            };
            if idx < curve.splines.len() {
                return Some((li, &curve.splines[idx]));
            }
            idx -= curve.splines.len();
        }
        None
    }

    /// Builds a single-layer Grease Pencil copy preserving `layer_idx`'s metadata and attributes
    /// while replacing its drawing strokes.
    #[must_use]
    pub fn single_layer_with_strokes(
        &self,
        layer_idx: usize,
        strokes: Option<Arc<EvaluatedCurve>>,
    ) -> Self {
        let mut gp = self.gather_layers(&[layer_idx]);
        if let Some(layer) = gp.layers.first_mut() {
            layer.strokes = strokes;
        }
        gp
    }

    /// Stores a `Point` or `Curve` domain attribute sequentially across all layer strokes.
    pub fn store_drawing_attr(&mut self, domain: AttrDomainIr, name: &str, col: &AttrColumn) {
        let mut start = 0usize;
        for layer in &mut self.layers {
            let Some(curve) = layer.strokes.as_mut() else {
                continue;
            };
            for sp in &mut Arc::make_mut(curve).splines {
                if domain == AttrDomainIr::Curve && name == "id" {
                    continue;
                }
                let count = if domain == AttrDomainIr::Curve {
                    1
                } else {
                    sp.control_point_count
                };
                let indices: Vec<usize> = (start..start + count).collect();
                sp.attributes.retain(|(_, k), _| k != name);
                sp.attributes
                    .insert((domain, name.to_owned()), col.gather(&indices));
                start += count;
            }
        }
    }

    /// Reads an attribute from Grease Pencil drawings (`Point`/`Curve`), falling back to `Layer`
    /// attributes or adapting between `Point` and `Curve` when stored on another drawing domain.
    #[must_use]
    pub fn attr_on_drawing(
        &self,
        domain: AttrDomainIr,
        name: &str,
        idx: usize,
    ) -> Option<AttrValue> {
        match domain {
            AttrDomainIr::Curve => {
                let (li, sp) = self.spline_at(idx)?;
                sp.attribute(name, None)
                    .or_else(|| self.has_layer_attr(name).then(|| self.layer_attr(name, li)))
            }
            AttrDomainIr::Point => {
                let (li, sp, pt) = self.control_at(idx)?;
                sp.attribute(name, Some(pt))
                    .or_else(|| sp.attribute(name, None))
                    .or_else(|| self.has_layer_attr(name).then(|| self.layer_attr(name, li)))
            }
            AttrDomainIr::Layer => Some(self.layer_attr(name, idx)),
            _ => None,
        }
    }

    /// Evaluates `domain_position` for Grease Pencil `Point`, `Curve`, or `Layer`.
    #[must_use]
    pub fn domain_position(&self, domain: AttrDomainIr, idx: usize) -> Option<Vec3> {
        let pt_pos = |sp: &EvaluatedSpline, j: usize| {
            if sp.curve_type == crate::curves::ops::CurveType::Nurbs {
                sp.control_positions.get(j).copied().unwrap_or(Vec3::ZERO)
            } else {
                sp.polyline
                    .get(sp.control_sample(j))
                    .copied()
                    .unwrap_or(Vec3::ZERO)
            }
        };
        match domain {
            AttrDomainIr::Point => {
                let (_, sp, j) = self.control_at(idx)?;
                Some(pt_pos(sp, j))
            }
            AttrDomainIr::Curve => {
                let (_, sp) = self.spline_at(idx)?;
                let n = sp.control_point_count.max(1) as f32;
                let sum: Vec3 = (0..sp.control_point_count).map(|j| pt_pos(sp, j)).sum();
                Some(sum / n)
            }
            _ => None,
        }
    }

    /// Updates control point positions across all layers using a per-point field on `GeoData`.
    #[must_use]
    pub fn set_positions(&self, field: &impl Fn(&GeoData, usize) -> Vec3) -> Self {
        let eval_geo = GeoData {
            grease_pencil: Some(Arc::new(self.clone())),
            ..GeoData::default()
        };
        let mut out = self.clone();
        let mut base = 0usize;
        for layer in &mut out.layers {
            let Some(strokes) = &layer.strokes else {
                continue;
            };
            let n = strokes.control_point_count();
            if n == 0 {
                continue;
            }
            let sub_curve = GeoData::from_curves(Arc::clone(strokes));
            let updated = crate::curves::ops::set_curve_positions(sub_curve, &|_, j| {
                field(&eval_geo, base + j)
            });
            layer.strokes = updated.curves;
            base += n;
        }
        out
    }
}

fn instance_curves_to_gp(
    geo: &GeoData,
    selection: &impl Fn(&GeoData, usize) -> bool,
) -> Option<GreasePencilData> {
    if geo.instances.is_empty() {
        return None;
    }
    let selected: Vec<usize> = (0..geo.instances.len())
        .filter(|&i| selection(geo, i))
        .collect();
    if selected.is_empty() {
        return None;
    }
    let mut layers = Vec::with_capacity(selected.len());
    let mut attr_names: BTreeMap<String, AttrValue> = BTreeMap::new();
    for &idx in &selected {
        let inst = &geo.instances[idx];
        let (name, strokes) = match &inst.source {
            InstanceSource::InlineGeometry(child) => (child.name.clone(), child.curves.clone()),
            InstanceSource::CollectionEntry { .. } => (String::new(), None),
        };
        let opacity = inst.attributes.get("opacity").map_or(1.0, |v| v.as_f32());
        let local_transform = Mat4::from_scale_rotation_translation(
            inst.scale_zup,
            euler_xyz_to_quat(inst.rotation_euler_zup),
            inst.position_zup,
        );
        for (k, v) in &inst.attributes {
            if k != "opacity" {
                attr_names.entry(k.clone()).or_insert(*v);
            }
        }
        layers.push(GreasePencilLayer {
            name,
            opacity,
            local_transform,
            strokes,
        });
    }
    let mut attributes = BTreeMap::new();
    for (name, sample) in attr_names {
        let vals: Vec<AttrValue> = selected
            .iter()
            .map(|&idx| {
                geo.instances[idx]
                    .attributes
                    .get(&name)
                    .copied()
                    .unwrap_or_else(|| zero_like_value(sample))
            })
            .collect();
        attributes.insert(name, column_from_values(&vals));
    }
    Some(GreasePencilData {
        layers,
        depth_order: GreasePencilDepthOrder::Order2D,
        attributes,
    })
}

fn zero_like_value(sample: AttrValue) -> AttrValue {
    match sample {
        AttrValue::Float(_) => AttrValue::Float(0.0),
        AttrValue::Int(_) => AttrValue::Int(0),
        AttrValue::Bool(_) => AttrValue::Bool(false),
        AttrValue::Vec3(_) => AttrValue::Vec3(Vec3::ZERO),
        AttrValue::Color(_) => AttrValue::Color([0.0; 4]),
        AttrValue::Quat(_) => AttrValue::Quat(bevy_math::Quat::IDENTITY),
        AttrValue::Mat4(_) => AttrValue::Mat4(Mat4::IDENTITY),
    }
}

fn single_layer_curves_to_gp(
    geo: &GeoData,
    selection: &impl Fn(&GeoData, usize) -> bool,
) -> Option<GreasePencilData> {
    let curves = geo.curves.as_deref()?;
    let filtered: Vec<EvaluatedSpline> = curves
        .splines
        .iter()
        .enumerate()
        .filter(|&(i, _)| selection(geo, i))
        .map(|(_, s)| s.clone())
        .collect();
    let strokes = (!filtered.is_empty()).then(|| Arc::new(EvaluatedCurve { splines: filtered }));
    Some(GreasePencilData {
        layers: vec![GreasePencilLayer {
            name: geo.name.clone(),
            opacity: 1.0,
            local_transform: Mat4::IDENTITY,
            strokes,
        }],
        depth_order: GreasePencilDepthOrder::Order2D,
        attributes: BTreeMap::new(),
    })
}

fn merge_gp_groups(gp: &GreasePencilData, groups: &[Vec<usize>]) -> GreasePencilData {
    let mut new_layers = Vec::with_capacity(groups.len());
    let mut new_attrs: BTreeMap<String, AttrColumn> = gp
        .attributes
        .iter()
        .map(|(k, col)| (k.clone(), col.zeros_like(0)))
        .collect();
    for group in groups {
        let Some(&first_i) = group.first() else {
            continue;
        };
        let first = &gp.layers[first_i];
        let inv_first = first.local_transform.inverse();
        let mut stroke_parts = Vec::new();
        for &li in group {
            let layer = &gp.layers[li];
            let Some(strokes) = layer.strokes.as_deref() else {
                continue;
            };
            if layer.local_transform == first.local_transform {
                stroke_parts.push(strokes.clone());
            } else {
                let rel = inv_first * layer.local_transform;
                stroke_parts.push(EvaluatedCurve {
                    splines: strokes.splines.iter().map(|s| s.transformed(rel)).collect(),
                });
            }
        }
        new_layers.push(GreasePencilLayer {
            name: first.name.clone(),
            opacity: first.opacity,
            local_transform: first.local_transform,
            strokes: join_evaluated_curves(&stroke_parts),
        });
        for (name, src_col) in &gp.attributes {
            if let Some(dst_col) = new_attrs.get_mut(name) {
                let merged = src_col.adapted_value(AttrDomainIr::Layer, group.iter().copied());
                push_attr_value(dst_col, merged);
            }
        }
    }
    GreasePencilData {
        layers: new_layers,
        depth_order: gp.depth_order,
        attributes: new_attrs,
    }
}

fn single_layer_context(gp: &GreasePencilData, layer_i: usize) -> GeoData {
    let layer = &gp.layers[layer_i];
    let single_gp = GreasePencilData {
        layers: vec![layer.clone()],
        depth_order: gp.depth_order,
        attributes: gp
            .attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(&[layer_i])))
            .collect(),
    };
    GeoData {
        curves: layer.strokes.clone(),
        grease_pencil: Some(Arc::new(single_gp)),
        name: layer.name.clone(),
        ..GeoData::default()
    }
}

fn write_curve_color_attr(
    splines: &mut [EvaluatedSpline],
    domain: AttrDomainIr,
    name: &str,
    default_color: [f32; 4],
    selected: &[bool],
    values: &[[f32; 4]],
) {
    let mut cursor = 0usize;
    for sp in splines.iter_mut() {
        let len = if domain == AttrDomainIr::Curve {
            1
        } else {
            sp.control_point_count
        };
        let entry = sp
            .attributes
            .entry((domain, name.to_owned()))
            .or_insert_with(|| AttrColumn::Color(vec![default_color; len]));
        let mut buf: Vec<[f32; 4]> = (0..len)
            .map(|i| match entry.get(i) {
                AttrValue::Color(c) => c,
                other => {
                    let v = other.as_vec3();
                    [v.x, v.y, v.z, 1.0]
                }
            })
            .collect();
        for (i, slot) in buf.iter_mut().enumerate() {
            if selected.get(cursor + i).copied().unwrap_or(false) {
                *slot = values[cursor + i];
            }
        }
        *entry = AttrColumn::Color(buf);
        cursor += len;
    }
}

fn write_curve_float_attr(
    splines: &mut [EvaluatedSpline],
    domain: AttrDomainIr,
    name: &str,
    default_val: f32,
    selected: &[bool],
    values: &[f32],
) {
    let mut cursor = 0usize;
    for sp in splines.iter_mut() {
        let len = if domain == AttrDomainIr::Curve {
            1
        } else {
            sp.control_point_count
        };
        let entry = sp
            .attributes
            .entry((domain, name.to_owned()))
            .or_insert_with(|| AttrColumn::Float(vec![default_val; len]));
        let mut buf: Vec<f32> = (0..len).map(|i| entry.get(i).as_f32()).collect();
        for (i, slot) in buf.iter_mut().enumerate() {
            if selected.get(cursor + i).copied().unwrap_or(false) {
                *slot = values[cursor + i];
            }
        }
        *entry = AttrColumn::Float(buf);
        cursor += len;
    }
}

impl GeoData {
    /// Constructs a [`GeoData`] holding a Grease Pencil component from IR.
    #[must_use]
    pub fn from_grease_pencil_ir(ir: &GreasePencilObjectIr) -> Self {
        Self {
            grease_pencil: Some(Arc::new(GreasePencilData::from_ir(ir))),
            name: ir.name.clone(),
            ..Self::default()
        }
    }

    /// `GeometryNodeCurvesToGreasePencil`.
    #[must_use]
    pub fn curves_to_grease_pencil(
        &self,
        instances_as_layers: bool,
        selection: impl Fn(&Self, usize) -> bool,
    ) -> Self {
        let gp = if instances_as_layers {
            instance_curves_to_gp(self, &selection)
        } else {
            single_layer_curves_to_gp(self, &selection)
        };
        Self {
            grease_pencil: gp.map(Arc::new),
            name: self.name.clone(),
            bundle: self.bundle.clone(),
            ..Self::default()
        }
    }

    /// `GeometryNodeGreasePencilToCurves`.
    #[must_use]
    pub fn grease_pencil_to_curves(
        &self,
        layers_as_instances: bool,
        selection: impl Fn(&Self, usize) -> bool,
    ) -> Self {
        let Some(gp) = self.grease_pencil.as_deref() else {
            return Self::default();
        };
        let mut instances = Vec::new();
        for (layer_i, layer) in gp.layers.iter().enumerate() {
            if !selection(self, layer_i) {
                continue;
            }
            let (pos, rot, scale) = separate_transform(layer.local_transform);
            let child = Self {
                curves: layer.strokes.clone(),
                name: layer.name.clone(),
                ..Self::default()
            };
            let mut attrs = BTreeMap::new();
            for (name, col) in &gp.attributes {
                if name != "opacity" {
                    attrs.insert(name.clone(), col.get(layer_i));
                }
            }
            attrs.insert("opacity".to_owned(), AttrValue::Float(layer.opacity));
            instances.push(PlacedInstance {
                position_zup: pos,
                rotation_euler_zup: quat_to_euler_xyz(rot),
                scale_zup: scale,
                source: InstanceSource::InlineGeometry(Arc::new(child)),
                attributes: attrs,
            });
        }
        if instances.is_empty() {
            return Self::default();
        }
        let result = Self {
            instances,
            name: self.name.clone(),
            bundle: self.bundle.clone(),
            ..Self::default()
        };
        if layers_as_instances {
            result
        } else {
            result.realize_inline_instances()
        }
    }

    /// `GeometryNodeMergeLayers`.
    #[must_use]
    pub fn merge_grease_pencil_layers(
        &self,
        mode: MergeLayersMode,
        selection: impl Fn(&Self, usize) -> bool,
        group_id: impl Fn(&Self, usize) -> i32,
    ) -> Self {
        self.clone().map_inline_geometry(|mut g| {
            let Some(gp) = g.grease_pencil.as_deref() else {
                return g;
            };
            let n = gp.layers.len();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
            let mut by_id: BTreeMap<i32, usize> = BTreeMap::new();
            for (i, layer) in gp.layers.iter().enumerate() {
                if selection(&g, i) {
                    let gi = match mode {
                        MergeLayersMode::ByName => {
                            let name = layer.name.as_str();
                            if let Some(&existing) = by_name.get(name) {
                                existing
                            } else {
                                let idx = groups.len();
                                groups.push(Vec::new());
                                by_name.insert(name, idx);
                                idx
                            }
                        }
                        MergeLayersMode::ById => {
                            let id = group_id(&g, i);
                            if let Some(&existing) = by_id.get(&id) {
                                existing
                            } else {
                                let idx = groups.len();
                                groups.push(Vec::new());
                                by_id.insert(id, idx);
                                idx
                            }
                        }
                    };
                    groups[gi].push(i);
                } else {
                    groups.push(vec![i]);
                }
            }
            if groups.len() != n {
                g.grease_pencil = Some(Arc::new(merge_gp_groups(gp, &groups)));
            }
            g
        })
    }

    /// `GeometryNodeSetGreasePencilColor`.
    #[must_use]
    pub fn set_grease_pencil_color(
        &self,
        mode: GreasePencilColorMode,
        selection: impl Fn(&Self, usize) -> bool,
        color: impl Fn(&Self, usize) -> [f32; 4],
        opacity: impl Fn(&Self, usize) -> f32,
    ) -> Self {
        let (domain, color_attr, opacity_attr) = match mode {
            GreasePencilColorMode::Stroke => (AttrDomainIr::Point, "vertex_color", "opacity"),
            GreasePencilColorMode::Fill => (AttrDomainIr::Curve, "fill_color", "fill_opacity"),
        };
        self.clone().map_inline_geometry(|mut g| {
            let Some(gp_arc) = g.grease_pencil.as_mut() else {
                return g;
            };
            let gp_snapshot = (**gp_arc).clone();
            let gp = Arc::make_mut(gp_arc);
            for (layer_i, layer) in gp.layers.iter_mut().enumerate() {
                let Some(strokes_arc) = layer.strokes.as_mut() else {
                    continue;
                };
                let ctx = single_layer_context(&gp_snapshot, layer_i);
                let count = ctx.domain_len(domain);
                let sel: Vec<bool> = (0..count).map(|i| selection(&ctx, i)).collect();
                let cols: Vec<[f32; 4]> = (0..count).map(|i| color(&ctx, i)).collect();
                let opac: Vec<f32> = (0..count).map(|i| opacity(&ctx, i)).collect();
                let strokes = Arc::make_mut(strokes_arc);
                write_curve_color_attr(
                    &mut strokes.splines,
                    domain,
                    color_attr,
                    [0.0; 4],
                    &sel,
                    &cols,
                );
                write_curve_float_attr(
                    &mut strokes.splines,
                    domain,
                    opacity_attr,
                    1.0,
                    &sel,
                    &opac,
                );
            }
            g
        })
    }

    /// `GeometryNodeSetGreasePencilDepth`.
    #[must_use]
    pub fn set_grease_pencil_depth(&self, order: GreasePencilDepthOrder) -> Self {
        self.clone().map_inline_geometry(|mut g| {
            if let Some(gp_arc) = g.grease_pencil.as_mut() {
                Arc::make_mut(gp_arc).depth_order = order;
            }
            g
        })
    }

    /// `GeometryNodeSetGreasePencilSoftness`.
    #[must_use]
    pub fn set_grease_pencil_softness(
        &self,
        selection: impl Fn(&Self, usize) -> bool,
        softness: impl Fn(&Self, usize) -> f32,
    ) -> Self {
        self.clone().map_inline_geometry(|mut g| {
            let Some(gp_arc) = g.grease_pencil.as_mut() else {
                return g;
            };
            let gp_snapshot = (**gp_arc).clone();
            let gp = Arc::make_mut(gp_arc);
            for (layer_i, layer) in gp.layers.iter_mut().enumerate() {
                let Some(strokes_arc) = layer.strokes.as_mut() else {
                    continue;
                };
                let ctx = single_layer_context(&gp_snapshot, layer_i);
                let count = ctx.domain_len(AttrDomainIr::Curve);
                let sel: Vec<bool> = (0..count).map(|i| selection(&ctx, i)).collect();
                let soft: Vec<f32> = (0..count).map(|i| softness(&ctx, i)).collect();
                let strokes = Arc::make_mut(strokes_arc);
                write_curve_float_attr(
                    &mut strokes.splines,
                    AttrDomainIr::Curve,
                    "softness",
                    0.0,
                    &sel,
                    &soft,
                );
            }
            g
        })
    }

    /// Evaluates `GeometryNodeInputNamedLayerSelection` at layer `idx`.
    #[must_use]
    pub fn named_layer_selected(&self, name: &str, idx: usize) -> bool {
        self.grease_pencil
            .as_deref()
            .is_some_and(|gp| gp.named_layer_selected(name, idx))
    }

    /// Evaluates `GeometryNodeInputNamedLayerSelection` on `domain` at `idx`.
    /// When evaluated on `Point` or `Curve` inside a single-layer context (such as
    /// `SetGreasePencilColor` or `SetGreasePencilSoftness`), selects layer `0`.
    #[must_use]
    pub fn named_layer_selected_on(&self, name: &str, domain: AttrDomainIr, idx: usize) -> bool {
        let Some(gp) = self.grease_pencil.as_deref() else {
            return false;
        };
        if domain == AttrDomainIr::Layer {
            gp.named_layer_selected(name, idx)
        } else if gp.layers.len() == 1 {
            gp.named_layer_selected(name, 0)
        } else {
            false
        }
    }

    /// Converts `Curve` and `GreasePencil` components (recursing into inline instances)
    /// into meshes and mesh instances (`GeometryNodeCurveToMesh`).
    #[must_use]
    pub fn curves_to_mesh(
        &self,
        profile: Option<&EvaluatedCurve>,
        scale_mul: f32,
        fill_caps: bool,
    ) -> Self {
        self.clone().map_inline_geometry(|mut g| {
            let mesh_geo = g
                .curves
                .take()
                .map(|c| crate::curve_to_mesh(&c, profile, scale_mul, fill_caps));
            if g.grease_pencil.is_some() {
                let gp_instances = g.grease_pencil_to_mesh_instances(profile, scale_mul, fill_caps);
                g.instances.extend(gp_instances);
                g.grease_pencil = None;
            }
            g.point_cloud = None;
            if let Some(mesh) = mesh_geo {
                g.points = mesh.points;
            } else if g.points.is_point_cloud {
                g.points = crate::domain::PointTable::default();
            }
            g
        })
    }

    /// Converts a Grease Pencil component into mesh instances (one per layer) as performed by
    /// Blender's `GeometryNodeCurveToMesh` when fed a Grease Pencil geometry set.
    #[must_use]
    pub fn grease_pencil_to_mesh_instances(
        &self,
        profile: Option<&EvaluatedCurve>,
        scale_mul: f32,
        fill_caps: bool,
    ) -> Vec<PlacedInstance> {
        let Some(gp) = self.grease_pencil.as_deref() else {
            return Vec::new();
        };
        let mut instances = Vec::with_capacity(gp.layers.len());
        for (layer_i, layer) in gp.layers.iter().enumerate() {
            let child = layer
                .strokes
                .as_deref()
                .map_or_else(Self::default, |strokes| {
                    crate::curve_to_mesh(strokes, profile, scale_mul, fill_caps)
                });
            let mut attrs = BTreeMap::new();
            for (name, col) in &gp.attributes {
                attrs.insert(name.clone(), col.get(layer_i));
            }
            instances.push(PlacedInstance {
                position_zup: Vec3::ZERO,
                rotation_euler_zup: Vec3::ZERO,
                scale_zup: Vec3::ONE,
                source: InstanceSource::InlineGeometry(Arc::new(child)),
                attributes: attrs,
            });
        }
        instances
    }
}
