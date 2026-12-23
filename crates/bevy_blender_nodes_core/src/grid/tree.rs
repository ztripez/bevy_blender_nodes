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

    /// Tile of the block containing `c`.
    #[must_use]
    pub fn tile(&self, c: IVec3) -> Option<&Tile<T>> {
        self.tiles.get(&BlockKey::of(c))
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

    /// Removes any leaf or tile of the block containing `c`, leaving background there.
    pub fn remove_block(&mut self, c: IVec3) {
        let key = BlockKey::of(c);
        self.leaves.remove(&key);
        self.tiles.remove(&key);
    }

    /// Origins of all stored leaves and tiles in traversal order.
    #[must_use]
    pub fn block_origins(&self) -> Vec<IVec3> {
        let mut keys: Vec<BlockKey> = self
            .leaves
            .keys()
            .chain(self.tiles.keys())
            .copied()
            .collect();
        keys.sort_unstable();
        keys.into_iter().map(BlockKey::origin).collect()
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

    /// Replaces the background without touching stored voxels.
    pub const fn set_background_value(&mut self, background: T) {
        self.background = background;
    }

    /// Number of active voxels, counting the voxels of active tiles.
    #[must_use]
    pub fn active_voxel_count(&self) -> usize {
        let leaves: usize = self.leaves.values().map(|l| l.active.count()).sum();
        leaves + LEAF_SIZE * self.tiles.values().filter(|t| t.active).count()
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
