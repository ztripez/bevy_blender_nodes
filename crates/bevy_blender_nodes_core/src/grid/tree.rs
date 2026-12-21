//! Sparse voxel tree with the traversal order of `OpenVDB`'s default `5,4,3` configuration.
//!
//! Voxels live in `8x8x8` leaves. A whole constant block may be stored as a tile instead.
//! `OpenVDB` also has `128^3` and `4096^3` tiles; here those regions are always split into
//! `8^3` blocks.

use bevy_math::IVec3;
use std::collections::BTreeMap;

/// Voxels along one side of a leaf.
pub const LEAF_DIM: i32 = 8;
/// Voxels in one leaf.
pub const LEAF_SIZE: usize = 512;

/// Ordering key of an `8^3` block: root child, then offsets in the two internal node levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockKey {
    root: [i32; 3],
    upper: u16,
    lower: u16,
    origin: [i32; 3],
}

impl BlockKey {
    /// Key of the block containing voxel `c`.
    #[must_use]
    pub const fn of(c: IVec3) -> Self {
        let (x, y, z) = (c.x, c.y, c.z);
        let upper = (((x >> 7) & 31) << 10) | (((y >> 7) & 31) << 5) | ((z >> 7) & 31);
        let lower = (((x >> 3) & 15) << 8) | (((y >> 3) & 15) << 4) | ((z >> 3) & 15);
        Self {
            root: [x >> 12, y >> 12, z >> 12],
            upper: upper as u16,
            lower: lower as u16,
            origin: [x & !7, y & !7, z & !7],
        }
    }

    /// First voxel of the block.
    #[must_use]
    pub const fn origin(self) -> IVec3 {
        IVec3::new(self.origin[0], self.origin[1], self.origin[2])
    }
}

/// Linear position of voxel `c` inside its leaf (`x` slowest, `z` fastest).
#[must_use]
pub const fn voxel_offset(c: IVec3) -> usize {
    (((c.x & 7) << 6) | ((c.y & 7) << 3) | (c.z & 7)) as usize
}

/// Leaf-local coordinate of a linear offset.
#[must_use]
pub const fn offset_coord(offset: usize) -> IVec3 {
    IVec3::new(
        (offset >> 6) as i32,
        ((offset >> 3) & 7) as i32,
        (offset & 7) as i32,
    )
}

/// One bit per voxel of a leaf.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeafMask([u64; 8]);

impl LeafMask {
    /// Mask with every voxel set.
    pub const FULL: Self = Self([u64::MAX; 8]);

    /// Whether voxel `offset` is set.
    #[must_use]
    pub const fn get(&self, offset: usize) -> bool {
        self.0[offset >> 6] & (1 << (offset & 63)) != 0
    }

    /// Sets or clears voxel `offset`.
    pub const fn set(&mut self, offset: usize, on: bool) {
        let bit = 1 << (offset & 63);
        if on {
            self.0[offset >> 6] |= bit;
        } else {
            self.0[offset >> 6] &= !bit;
        }
    }

    /// Set offsets in ascending order.
    pub fn iter(self) -> impl Iterator<Item = usize> {
        (0..LEAF_SIZE).filter(move |&i| self.get(i))
    }

    /// Number of set voxels.
    #[must_use]
    pub fn count(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// Whether no voxels are set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0[0] == 0
            && self.0[1] == 0
            && self.0[2] == 0
            && self.0[3] == 0
            && self.0[4] == 0
            && self.0[5] == 0
            && self.0[6] == 0
            && self.0[7] == 0
    }

    /// Whether all 512 voxels are set.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.0[0] == u64::MAX
            && self.0[1] == u64::MAX
            && self.0[2] == u64::MAX
            && self.0[3] == u64::MAX
            && self.0[4] == u64::MAX
            && self.0[5] == u64::MAX
            && self.0[6] == u64::MAX
            && self.0[7] == u64::MAX
    }

    /// Bitwise union of two leaf masks.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self([
            self.0[0] | other.0[0],
            self.0[1] | other.0[1],
            self.0[2] | other.0[2],
            self.0[3] | other.0[3],
            self.0[4] | other.0[4],
            self.0[5] | other.0[5],
            self.0[6] | other.0[6],
            self.0[7] | other.0[7],
        ])
    }
}

/// Dense `8^3` block of values with per-voxel active states.
#[derive(Debug, Clone)]
pub struct Leaf<T> {
    /// First voxel of the leaf.
    pub origin: IVec3,
    /// Values indexed by [`voxel_offset`].
    pub values: Vec<T>,
    /// Active voxels.
    pub active: LeafMask,
}

impl<T: Copy> Leaf<T> {
    /// Leaf filled with one value and state.
    #[must_use]
    pub fn filled(origin: IVec3, value: T, on: bool) -> Self {
        Self {
            origin,
            values: vec![value; LEAF_SIZE],
            active: if on {
                LeafMask::FULL
            } else {
                LeafMask::default()
            },
        }
    }

    /// Global coordinate of voxel `offset`.
    #[must_use]
    pub fn coord(&self, offset: usize) -> IVec3 {
        self.origin + offset_coord(offset)
    }
}

/// Constant `8^3` block.
#[derive(Debug, Clone, Copy)]
pub struct Tile<T> {
    /// First voxel of the block.
    pub origin: IVec3,
    /// Value of every voxel in the block.
    pub value: T,
    /// Active state of every voxel in the block.
    pub active: bool,
}

/// Sparse voxel tree.
#[derive(Debug, Clone)]
pub struct Tree<T> {
    background: T,
    leaves: BTreeMap<BlockKey, Leaf<T>>,
    tiles: BTreeMap<BlockKey, Tile<T>>,
}

impl<T: Copy + Default> Default for Tree<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: Copy> Tree<T> {
    /// Empty tree reporting `background` everywhere.
    #[must_use]
    pub const fn new(background: T) -> Self {
        Self {
            background,
            leaves: BTreeMap::new(),
            tiles: BTreeMap::new(),
        }
    }

    /// Same structure and active states with converted values.
    #[must_use]
    pub fn map<U: Copy>(&self, f: impl Fn(T) -> U) -> Tree<U> {
        Tree {
            background: f(self.background),
            leaves: self
                .leaves
                .iter()
                .map(|(&key, leaf)| {
                    let values = leaf.values.iter().map(|&v| f(v)).collect();
                    let leaf = Leaf {
                        origin: leaf.origin,
                        values,
                        active: leaf.active,
                    };
                    (key, leaf)
                })
                .collect(),
            tiles: self
                .tiles
                .iter()
                .map(|(&key, tile)| {
                    let tile = Tile {
                        origin: tile.origin,
                        value: f(tile.value),
                        active: tile.active,
                    };
                    (key, tile)
                })
                .collect(),
        }
    }

    /// Value outside all leaves and tiles.
    #[must_use]
    pub const fn background(&self) -> T {
        self.background
    }

    /// Value and active state of voxel `c`.
    #[must_use]
    pub fn probe(&self, c: IVec3) -> (T, bool) {
        let key = BlockKey::of(c);
        if let Some(leaf) = self.leaves.get(&key) {
            let offset = voxel_offset(c);
            (leaf.values[offset], leaf.active.get(offset))
        } else if let Some(tile) = self.tiles.get(&key) {
            (tile.value, tile.active)
        } else {
            (self.background, false)
        }
    }

    /// Value of voxel `c`.
    #[must_use]
    pub fn value(&self, c: IVec3) -> T {
        self.probe(c).0
    }

    /// Whether voxel `c` is active.
    #[must_use]
    pub fn is_on(&self, c: IVec3) -> bool {
        self.probe(c).1
    }

    /// Leaf whose origin block contains `c`.
    #[must_use]
    pub fn leaf(&self, c: IVec3) -> Option<&Leaf<T>> {
        self.leaves.get(&BlockKey::of(c))
    }

    /// Leaf containing `c`, expanding a tile or background block when needed.
    pub fn leaf_mut(&mut self, c: IVec3) -> &mut Leaf<T> {
        let key = BlockKey::of(c);
        let background = self.background;
        let tile = self.tiles.remove(&key);
        self.leaves.entry(key).or_insert_with(|| {
            let (value, on) = tile.map_or((background, false), |t| (t.value, t.active));
            Leaf::filled(key.origin(), value, on)
        })
    }

    /// Stores an active value.
    pub fn set_on(&mut self, c: IVec3, value: T) {
        let offset = voxel_offset(c);
        let leaf = self.leaf_mut(c);
        leaf.values[offset] = value;
        leaf.active.set(offset, true);
    }

    /// Stores an inactive value.
    pub fn set_off(&mut self, c: IVec3, value: T) {
        let offset = voxel_offset(c);
        let leaf = self.leaf_mut(c);
        leaf.values[offset] = value;
        leaf.active.set(offset, false);
    }

    /// Inserts a whole leaf, replacing any tile there.
    pub fn insert_leaf(&mut self, leaf: Leaf<T>) {
        let key = BlockKey::of(leaf.origin);
        self.tiles.remove(&key);
        self.leaves.insert(key, leaf);
    }

    /// Inserts a tile, replacing any leaf there.
    pub fn insert_tile(&mut self, tile: Tile<T>) {
        let key = BlockKey::of(tile.origin);
        self.leaves.remove(&key);
        self.tiles.insert(key, tile);
    }

    /// Leaves in `OpenVDB` traversal order.
    pub fn leaves(&self) -> impl Iterator<Item = &Leaf<T>> {
        self.leaves.values()
    }

    /// Mutable leaves in `OpenVDB` traversal order.
    pub fn leaves_mut(&mut self) -> impl Iterator<Item = &mut Leaf<T>> {
        self.leaves.values_mut()
    }

    /// Tiles in traversal order.
    pub fn tiles(&self) -> impl Iterator<Item = &Tile<T>> {
        self.tiles.values()
    }

    /// Mutable tiles in traversal order.
    pub fn tiles_mut(&mut self) -> impl Iterator<Item = &mut Tile<T>> {
        self.tiles.values_mut()
    }

    /// Replaces the background and updates inactive voxels/tiles equal to the previous background
    /// (matching `OpenVDB` `RootNode::setBackground(value, true)`).
    pub fn set_background_value(&mut self, background: T)
    where
        T: PartialEq,
    {
        let old = self.background;
        self.background = background;
        if old == background {
            return;
        }
        for leaf in self.leaves.values_mut() {
            for offset in 0..LEAF_SIZE {
                if !leaf.active.get(offset) && leaf.values[offset] == old {
                    leaf.values[offset] = background;
                }
            }
        }
        for tile in self.tiles.values_mut() {
            if !tile.active && tile.value == old {
                tile.value = background;
            }
        }
    }

    /// Sets the value of all inactive voxels and tiles without changing active states.
    pub fn set_inactive_values(&mut self, value: T) {
        for leaf in self.leaves.values_mut() {
            for offset in 0..LEAF_SIZE {
                if !leaf.active.get(offset) {
                    leaf.values[offset] = value;
                }
            }
        }
        for tile in self.tiles.values_mut() {
            if !tile.active {
                tile.value = value;
            }
        }
    }

    /// Sets the active state of voxel `c`, expanding a tile or background block if needed.
    pub fn set_active_state(&mut self, c: IVec3, active: bool) {
        let key = BlockKey::of(c);
        if !active
            && !self.leaves.contains_key(&key)
            && self.tiles.get(&key).is_none_or(|t| !t.active)
        {
            return;
        }
        let offset = voxel_offset(c);
        self.leaf_mut(c).active.set(offset, active);
    }

    /// Removes the leaf block containing `origin`, if present.
    pub fn remove_leaf(&mut self, origin: IVec3) {
        self.leaves.remove(&BlockKey::of(origin));
    }

    /// Removes the tile block containing `origin`, if present.
    pub fn remove_tile(&mut self, origin: IVec3) {
        self.tiles.remove(&BlockKey::of(origin));
    }

    /// Removes all leaves and tiles, keeping the background value.
    pub fn clear(&mut self) {
        self.leaves.clear();
        self.tiles.clear();
    }

    /// Number of active tiles.
    #[must_use]
    pub fn active_tile_count(&self) -> usize {
        self.tiles.values().filter(|t| t.active).count()
    }

    /// Whether the tree contains no active voxels or active tiles.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.leaves.values().all(|l| l.active.is_empty()) && self.tiles.values().all(|t| !t.active)
    }

    /// Expands all active tiles into dense active leaves.
    pub fn voxelize_active_tiles(&mut self) {
        let active_origins: Vec<(BlockKey, Tile<T>)> = self
            .tiles
            .iter()
            .filter(|(_, t)| t.active)
            .map(|(&k, &t)| (k, t))
            .collect();
        for (key, tile) in active_origins {
            self.tiles.remove(&key);
            self.leaves
                .insert(key, Leaf::filled(tile.origin, tile.value, true));
        }
    }

    /// Removes inactive tiles and leaves that have zero active voxels.
    pub fn prune_inactive(&mut self) {
        self.leaves.retain(|_, l| !l.active.is_empty());
        self.tiles.retain(|_, t| t.active);
    }

    /// Returns a boolean topology mask containing the active voxels and active tiles of `self`.
    #[must_use]
    pub fn topology_mask(&self) -> Tree<bool> {
        let mut mask = Tree::new(false);
        mask.union_topology(self);
        mask
    }

    /// Number of active voxels, counting the voxels of active tiles.
    #[must_use]
    pub fn active_voxel_count(&self) -> usize {
        let leaves: usize = self.leaves.values().map(|l| l.active.count()).sum();
        leaves + LEAF_SIZE * self.active_tile_count()
    }

    /// Inclusive bounds of all active voxels.
    #[must_use]
    pub fn active_bounds(&self) -> Option<(IVec3, IVec3)> {
        let mut bounds: Option<(IVec3, IVec3)> = None;
        let mut grow = |lo: IVec3, hi: IVec3| {
            let (a, b) = bounds.get_or_insert((lo, hi));
            *a = a.min(lo);
            *b = b.max(hi);
        };
        for leaf in self.leaves.values() {
            for offset in leaf.active.iter() {
                grow(leaf.coord(offset), leaf.coord(offset));
            }
        }
        for tile in self.tiles.values().filter(|t| t.active) {
            grow(tile.origin, tile.origin + IVec3::splat(LEAF_DIM - 1));
        }
        bounds
    }
}

impl Tree<bool> {
    /// Unions the active voxel and tile topology of `other` into this mask tree.
    pub fn union_topology<U: Copy>(&mut self, other: &Tree<U>) {
        for leaf in other.leaves() {
            if leaf.active.is_empty() {
                continue;
            }
            let key = BlockKey::of(leaf.origin);
            if self.tiles.get(&key).is_some_and(|t| t.active) {
                continue;
            }
            let dst = self.leaf_mut(leaf.origin);
            dst.active = dst.active.union(leaf.active);
            for offset in dst.active.iter() {
                dst.values[offset] = true;
            }
        }
        for tile in other.tiles().filter(|t| t.active) {
            self.insert_tile(Tile {
                origin: tile.origin,
                value: true,
                active: true,
            });
        }
    }
}
