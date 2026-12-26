//! Material slots of meshes and curves.
//!
//! As in Blender, every mesh has a slot list of its own, and its faces store slot numbers. A slot
//! holds an index into the project's materials, where `0` stands for no material.

use super::{AttrColumn, GeoData, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use std::{borrow::Cow, sync::Arc};

/// Name of the face attribute that holds the slot numbers.
pub(crate) const MATERIAL_INDEX: &str = "material_index";

/// The project material of an empty slot.
const NO_MATERIAL: u16 = 0;

/// `value` as a slot number: Blender keeps them between zero and the largest `short`.
#[must_use]
pub fn material_slot_number(value: i32) -> u16 {
    value.clamp(0, i32::from(i16::MAX)) as u16
}

/// The slots and slot numbers of a mesh whose faces name the project's materials themselves.
///
/// Exports without material slots kept Blender's slot numbers as an attribute. With it the slots
/// that faces use come out as they were. Without it, or where it does not fit, there is a slot
/// for each material of the project up to the highest one in use.
pub(crate) fn slots_from_faces(
    face_materials: Vec<u16>,
    numbers: Option<&AttrColumn>,
) -> (Vec<u16>, Vec<u16>) {
    if let Some(AttrColumn::Int(numbers)) = numbers
        && numbers.len() == face_materials.len()
    {
        let numbers: Vec<u16> = numbers.iter().map(|&n| material_slot_number(n)).collect();
        let count = numbers.iter().max().map_or(0, |&n| usize::from(n) + 1);
        let mut slots = vec![None; count];
        let fits = numbers
            .iter()
            .zip(&face_materials)
            .all(|(&n, &material)| *slots[usize::from(n)].get_or_insert(material) == material);
        if fits {
            let slots = slots.into_iter().map(|m| m.unwrap_or(NO_MATERIAL));
            return (slots.collect(), numbers);
        }
    }
    match face_materials.iter().max() {
        None | Some(0) => (Vec::new(), face_materials),
        Some(&highest) => ((0..=highest).collect(), face_materials),
    }
}

impl PointTable {
    /// The material that face `face` shows, as an index into the project's materials.
    ///
    /// A slot number past the last slot shows the material of the last one, as Blender's
    /// renderers do. Without slots there is no material, index `0`.
    #[must_use]
    pub fn face_material(&self, face: usize) -> u16 {
        let Some(last) = self.material_slots.len().checked_sub(1) else {
            return NO_MATERIAL;
        };
        let slot = usize::from(self.face_materials.get(face).copied().unwrap_or(0));
        self.material_slots[slot.min(last)]
    }

    /// Gives a mesh without slots an empty one, as Blender's mesh primitives have
    /// (`BKE_id_material_eval_ensure_default_slot`).
    pub(crate) fn ensure_default_slot(&mut self) {
        if self.material_slots.is_empty() {
            self.material_slots.push(NO_MATERIAL);
        }
    }

    /// Whether the mesh has the `material_index` attribute. Slot numbers that are all zero mean
    /// the same as none.
    pub(crate) fn has_slot_numbers(&self) -> bool {
        self.face_materials.iter().any(|&slot| slot != 0)
    }

    /// The slot numbers as an attribute.
    pub(crate) fn slot_numbers(&self) -> AttrColumn {
        AttrColumn::Int(self.face_materials.iter().map(|&m| i32::from(m)).collect())
    }

    /// Writes the `material_index` attribute. Blender ignores it on another domain or type.
    pub(crate) fn store_slot_numbers(&mut self, domain: AttrDomainIr, column: &AttrColumn) {
        if let (AttrDomainIr::Face, AttrColumn::Int(values)) = (domain, column)
            && values.len() == self.face_count()
        {
            self.face_materials = values.iter().map(|&v| material_slot_number(v)).collect();
        }
    }

    /// Runs `edit` while the slot numbers are among the named attributes, so that it can rename
    /// or overwrite them there.
    pub(crate) fn with_named_slot_numbers(&mut self, edit: impl FnOnce(&mut Self)) {
        let key = (AttrDomainIr::Face, MATERIAL_INDEX.to_owned());
        if self.has_slot_numbers() {
            self.attributes.insert(key.clone(), self.slot_numbers());
        }
        edit(self);
        self.face_materials = vec![0; self.face_count()];
        if let Some(column) = self.attributes.remove(&key) {
            self.store_slot_numbers(AttrDomainIr::Face, &column);
        }
    }

    /// Set Material on the faces where `selected` is true.
    fn set_material(&mut self, material: u16, selected: &[bool]) {
        let faces = self.face_count();
        if faces == 0 {
            return;
        }
        let all = selected.len() == faces && selected.iter().all(|&s| s);
        if !all {
            // The other faces keep a slot that shows no material.
            self.ensure_default_slot();
        }
        let slot = self.slot_with(material);
        self.face_materials.resize(faces, 0);
        if all {
            self.face_materials.fill(slot);
            return;
        }
        for (face, _) in selected
            .iter()
            .enumerate()
            .filter(|(_, selected)| **selected)
        {
            self.face_materials[face] = slot;
        }
    }

    /// The first slot that holds `material`. The mesh gets a new slot when none does.
    fn slot_with(&mut self, material: u16) -> u16 {
        let slot = self.material_slots.iter().position(|&m| m == material);
        slot.unwrap_or_else(|| {
            self.material_slots.push(material);
            self.material_slots.len() - 1
        }) as u16
    }
}

impl GeoData {
    /// `GeometryNodeSetMaterial`, on this geometry without its instances. `selected` holds one
    /// value for each face.
    ///
    /// Curves have one material, whatever the selection is, and pass it to a mesh that is made
    /// from them.
    #[must_use]
    pub fn set_material(mut self, material: u16, selected: &[bool]) -> Self {
        if self.mesh_points().is_some() {
            self.points.set_material(material, selected);
        }
        if let Some(curve) = &mut self.curves {
            let slots = &mut Arc::make_mut(curve).material_slots;
            match slots.first_mut() {
                Some(first) => *first = material,
                None => slots.push(material),
            }
        }
        self
    }

    /// `GeometryNodeReplaceMaterial`: every slot that holds `old` holds `new`, inline instances
    /// included. Without `old`, which is then a material that nothing uses, nothing changes.
    #[must_use]
    pub fn replace_material(self, old: Option<u16>, new: u16) -> Self {
        let Some(old) = old else {
            return self;
        };
        self.map_inline_geometry(|mut geo| {
            for slot in &mut geo.points.material_slots {
                if *slot == old {
                    *slot = new;
                }
            }
            geo
        })
    }
}

/// The slots of a mesh that several meshes are joined into (`join_mesh_material_indices` in
/// Blender's `realize_instances.cc`): each material once, in the order the meshes bring them.
#[derive(Debug, Default)]
pub(crate) struct JoinedSlots {
    slots: Vec<u16>,
    /// The last slots of the first mesh, when it has more than there are materials. Blender
    /// writes the joined list over that of the first mesh, and these stay.
    surplus: Vec<u16>,
}

impl JoinedSlots {
    pub(crate) fn of<'a>(meshes: impl IntoIterator<Item = &'a PointTable>) -> Self {
        let mut joined = Self::default();
        let mut first: Option<&[u16]> = None;
        let mut previous: &[u16] = &[];
        for mesh in meshes {
            let slots = slots_or_empty_one(mesh);
            first.get_or_insert(slots);
            if slots != previous {
                for &material in slots {
                    joined.add(material);
                }
                previous = slots;
            }
        }
        if let Some(surplus) = first.and_then(|slots| slots.get(joined.slots.len()..)) {
            joined.surplus = surplus.to_vec();
        }
        joined
    }

    /// The slots of the joined mesh.
    pub(crate) fn into_slots(mut self) -> Vec<u16> {
        self.slots.append(&mut self.surplus);
        self.slots
    }

    pub(crate) fn add(&mut self, material: u16) {
        if !self.slots.contains(&material) {
            self.slots.push(material);
        }
    }

    fn number_of(&self, material: u16) -> u16 {
        let slot = self.slots.iter().position(|&m| m == material);
        slot.unwrap_or_default() as u16
    }

    /// The numbers that the faces of `mesh` have in the joined mesh. A number past the slots of
    /// `mesh` becomes the first slot of the joined mesh.
    pub(crate) fn face_slots<'a>(&self, mesh: &'a PointTable) -> Cow<'a, [u16]> {
        let faces = mesh.face_count();
        if self.slots.len() <= 1 {
            return Cow::Owned(vec![0; faces]);
        }
        let slots = slots_or_empty_one(mesh);
        if mesh.face_materials.len() == faces
            && self.slots.starts_with(slots)
            && let Some(&highest) = mesh.face_materials.iter().max()
            && usize::from(highest) < slots.len()
            && !mesh.material_slots.is_empty()
        {
            return Cow::Borrowed(&mesh.face_materials);
        }
        let numbers: Vec<u16> = slots.iter().map(|&m| self.number_of(m)).collect();
        if mesh.material_slots.is_empty() {
            return Cow::Owned(vec![numbers[0]; faces]);
        }
        let joined = |face: usize| {
            let slot = mesh.face_materials.get(face).copied().unwrap_or(0);
            numbers.get(usize::from(slot)).copied().unwrap_or(0)
        };
        Cow::Owned((0..faces).map(joined).collect())
    }
}

/// The slots of a Mesh Boolean result (`node_geo_boolean.cc`): Mesh 1 keeps its list, and the
/// other operands add the materials that are not in it yet. Their empty slots are left out.
#[derive(Debug, Default)]
pub(super) struct BooleanSlots {
    pub slots: Vec<u16>,
    /// Slot numbers of the faces of all operands, one after the other. A face with an empty slot
    /// or none keeps its number.
    pub face_slots: Vec<u16>,
}

impl BooleanSlots {
    /// `has_first` says that the first operand is Mesh 1 of a difference.
    pub(super) fn of(operands: &[PointTable], has_first: bool) -> Self {
        let mut joined = JoinedSlots::default();
        let mut face_slots = Vec::new();
        for (i, operand) in operands.iter().enumerate() {
            if i == 0 && has_first {
                for &material in slots_or_empty_one(operand) {
                    joined.add(material);
                }
                face_slots.extend_from_slice(&operand.face_materials);
            } else {
                let real = operand.material_slots.iter();
                for &material in real.filter(|&&material| material != NO_MATERIAL) {
                    joined.add(material);
                }
                face_slots.extend(operand.face_materials.iter().map(|&slot| {
                    let material = operand.material_slots.get(usize::from(slot)).copied();
                    let material = material.filter(|&material| material != NO_MATERIAL);
                    material.map_or(slot, |material| joined.number_of(material))
                }));
            }
        }
        Self {
            slots: joined.into_slots(),
            face_slots,
        }
    }
}

/// The slots of `mesh`. One without slots brings an empty slot to a join.
fn slots_or_empty_one(mesh: &PointTable) -> &[u16] {
    if mesh.material_slots.is_empty() {
        &[NO_MATERIAL]
    } else {
        &mesh.material_slots
    }
}
