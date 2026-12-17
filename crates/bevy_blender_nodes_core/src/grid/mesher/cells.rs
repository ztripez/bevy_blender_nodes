//! Corner sign configuration of every intersecting cell (`ComputeAuxiliaryData`).

use super::{Field, intersect::CellMask, tables::AMBIGUOUS_FACE};
use crate::grid::tree::{BlockKey, LEAF_SIZE, voxel_offset};
use bevy_math::IVec3;
use std::collections::BTreeMap;

pub(super) const SIGNS: u16 = 0xFF;
pub(super) const INSIDE: u16 = 0x100;
pub(super) const XEDGE: u16 = 0x200;
pub(super) const YEDGE: u16 = 0x400;
pub(super) const ZEDGE: u16 = 0x800;
pub(super) const EDGES: u16 = XEDGE | YEDGE | ZEDGE;

/// Cell corner offsets in `OpenVDB` order.
pub(super) const CORNERS: [IVec3; 8] = [
    IVec3::new(0, 0, 0),
    IVec3::new(1, 0, 0),
    IVec3::new(1, 0, 1),
    IVec3::new(0, 0, 1),
    IVec3::new(0, 1, 0),
    IVec3::new(1, 1, 0),
    IVec3::new(1, 1, 1),
    IVec3::new(0, 1, 1),
];

/// Cells of one block. A voxel is active when its flags are non-zero.
pub(super) struct CellLeaf {
    pub(super) origin: IVec3,
    pub(super) flags: Vec<u16>,
    /// Region id while merging, then the first point index of each cell.
    pub(super) ids: Vec<u32>,
}

impl CellLeaf {
    pub(super) fn coord(&self, offset: usize) -> IVec3 {
        self.origin + crate::grid::tree::offset_coord(offset)
    }

    /// Active offsets in ascending order.
    pub(super) fn active(&self) -> impl Iterator<Item = usize> {
        (0..LEAF_SIZE).filter(|&o| self.flags[o] != 0)
    }
}

pub(super) type Cells = BTreeMap<BlockKey, CellLeaf>;

/// Flags of the active cell at `c`.
pub(super) fn flags_at(cells: &Cells, c: IVec3) -> u16 {
    cells
        .get(&BlockKey::of(c))
        .map_or(0, |l| l.flags[voxel_offset(c)])
}

pub(super) fn corner_signs(field: &Field<'_>, c: IVec3) -> u8 {
    let mut signs = 0;
    for (i, corner) in CORNERS.into_iter().enumerate() {
        signs |= u8::from(field.inside(c + corner)) << i;
    }
    signs
}

/// Flips cells that disagree with an ambiguous neighbour (`correctCellSigns`).
fn correct_signs(field: &Field<'_>, c: IVec3, signs: u8) -> u8 {
    let (step, expected) = match AMBIGUOUS_FACE[usize::from(signs)] {
        1 => (IVec3::NEG_Z, 3),
        2 => (IVec3::X, 4),
        3 => (IVec3::Z, 1),
        4 => (IVec3::NEG_X, 2),
        5 => (IVec3::NEG_Y, 6),
        6 => (IVec3::Y, 5),
        _ => return signs,
    };
    if AMBIGUOUS_FACE[usize::from(corner_signs(field, c + step))] == expected {
        !signs
    } else {
        signs
    }
}

fn cell_flags(field: &Field<'_>, c: IVec3) -> u16 {
    let signs = corner_signs(field, c);
    if signs == 0 || signs == 0xFF {
        return 0;
    }
    let inside = signs & 1 != 0;
    let mut flags = if inside { INSIDE } else { 0 };
    for (corner, edge) in [(0x02, XEDGE), (0x10, YEDGE), (0x08, ZEDGE)] {
        if inside != (signs & corner != 0) {
            flags |= edge;
        }
    }
    flags | u16::from(correct_signs(field, c, signs))
}

pub(super) fn classify(field: &Field<'_>, mask: &CellMask) -> Cells {
    let mut cells = Cells::new();
    for (&key, leaf_mask) in mask {
        let mut leaf = CellLeaf {
            origin: key.origin(),
            flags: vec![0; LEAF_SIZE],
            ids: vec![0; LEAF_SIZE],
        };
        let mut any = false;
        for offset in leaf_mask.iter() {
            leaf.flags[offset] = cell_flags(field, leaf.coord(offset));
            any |= leaf.flags[offset] != 0;
        }
        if any {
            cells.insert(key, leaf);
        }
    }
    cells
}
