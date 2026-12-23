//! When a thread-local mesh cache entry may be reused.
//!
//! A table's address says nothing about its contents: a repeat zone can move the positions of a
//! table in place, and a freed table's memory is reused by the next one. Every geometry-producing
//! step therefore calls [`super::mesh_topology::bump_geometry_step`]. Within one step a table is
//! told apart by its addresses and sizes ([`TableIdentity`]), which is cheap enough to check on
//! every per-element lookup. A result that should survive later steps while the mesh is unchanged
//! is keyed by [`TableContent`] instead: hashes of the topology and positions, computed once per
//! identity.

use super::{PointTable, mesh_topology::eval_epoch};
use bevy_math::{Vec2, Vec3};
use std::cell::{Cell, RefCell};

thread_local! {
    static GEOMETRY_STEP: Cell<u64> = const { Cell::new(1) };
    static CONTENT_MEMO: RefCell<Vec<(TableIdentity, TableContent)>> = const { RefCell::new(Vec::new()) };
}

/// Tables whose content hashes are remembered within one step.
const MEMO_LIMIT: usize = 8;

/// Starts a new geometry step on this thread; see the module docs.
pub(super) fn bump_step() {
    GEOMETRY_STEP.with(|step| step.set(step.get().wrapping_add(1)));
}

/// The evaluation epoch and geometry step: a cache valid for one step clears when this changes.
pub(crate) fn cache_generation() -> (u64, u64) {
    (eval_epoch(), GEOMETRY_STEP.with(Cell::get))
}

/// One table within one geometry step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TableIdentity {
    generation: (u64, u64),
    table: usize,
    positions: usize,
    edges: usize,
    corners: usize,
    counts: [usize; 4],
}

impl TableIdentity {
    pub(crate) fn of(pt: &PointTable) -> Self {
        Self {
            generation: cache_generation(),
            table: std::ptr::from_ref(pt).addr(),
            positions: pt.positions.as_ptr().addr(),
            edges: pt.edges.as_ptr().addr(),
            corners: pt.face_corners.as_ptr().addr(),
            counts: counts(pt),
        }
    }
}

fn counts(pt: &PointTable) -> [usize; 4] {
    [
        pt.positions.len(),
        pt.edges.len(),
        pt.face_offsets.len(),
        pt.face_corners.len(),
    ]
}

/// What a table holds, independent of where it lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TableContent {
    /// Element counts and a hash of the edges and faces.
    pub topology: (u64, [usize; 4]),
    /// Hash of the point positions.
    pub positions: u64,
}

/// The content hashes of `pt`, computed at most once per [`TableIdentity`].
pub(crate) fn table_content(pt: &PointTable) -> TableContent {
    let id = TableIdentity::of(pt);
    CONTENT_MEMO.with(|cell| {
        let mut memo = cell.borrow_mut();
        memo.retain(|(k, _)| k.generation == id.generation);
        if let Some((_, content)) = memo.iter().find(|(k, _)| *k == id) {
            return *content;
        }
        let mut topology = Fingerprint::default();
        topology.flag(pt.is_point_cloud);
        pt.edges.iter().flatten().for_each(|&v| topology.u32(v));
        pt.face_offsets.iter().for_each(|&v| topology.u32(v));
        pt.face_corners.iter().for_each(|&v| topology.u32(v));
        let mut positions = Fingerprint::default();
        pt.positions.iter().for_each(|&p| positions.vec3(p));
        let content = TableContent {
            topology: (topology.finish(), counts(pt)),
            positions: positions.finish(),
        };
        if memo.len() >= MEMO_LIMIT {
            memo.remove(0);
        }
        memo.push((id, content));
        content
    })
}

/// Fast non-cryptographic 64-bit hash of cache inputs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fingerprint(u64);

impl Default for Fingerprint {
    fn default() -> Self {
        Self(0x243f_6a88_85a3_08d3)
    }
}

impl Fingerprint {
    pub(crate) fn u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    pub(crate) fn u32(&mut self, v: u32) {
        self.u64(u64::from(v));
    }

    pub(crate) fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }

    pub(crate) fn flag(&mut self, v: bool) {
        self.u64(u64::from(v));
    }

    pub(crate) fn vec2(&mut self, v: Vec2) {
        self.f32(v.x);
        self.f32(v.y);
    }

    pub(crate) fn vec3(&mut self, v: Vec3) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }

    /// The hash, with a final avalanche so nearby inputs spread over all bits.
    pub(crate) fn finish(self) -> u64 {
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad() -> PointTable {
        PointTable {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y],
            edges: vec![[0, 1], [1, 2], [2, 3], [3, 0]],
            face_offsets: vec![0, 4],
            face_corners: vec![0, 1, 2, 3],
            ..PointTable::default()
        }
    }

    #[test]
    fn moving_positions_in_place_changes_the_content_after_a_step() {
        let mut pt = quad();
        let before = table_content(&pt);
        pt.positions[2].z = 2.0;
        assert_eq!(
            table_content(&pt),
            before,
            "within one step the memo is reused"
        );
        bump_step();
        let after = table_content(&pt);
        assert_eq!(after.topology, before.topology);
        assert_ne!(after.positions, before.positions);
    }

    #[test]
    fn equal_tables_at_different_addresses_share_content() {
        let (a, b) = (quad(), quad());
        assert_eq!(table_content(&a), table_content(&b));
        assert_ne!(TableIdentity::of(&a), TableIdentity::of(&b));
    }
}
