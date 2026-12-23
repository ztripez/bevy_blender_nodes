//! `GeometryNodeGridMean` and `GeometryNodeGridMedian`: `OpenVDB`'s `tools::Filter` box and
//! median filters on active leaf voxels. Active tiles are not processed, as in `OpenVDB` by
//! default.

use super::GridStorage;
use super::edit::edit_grid;
use super::tree::{LEAF_SIZE, Tree};
use super::value::VoxelMath;
use crate::GeoData;
use bevy_math::{IVec3, Vec3};

/// Box filter arithmetic of `Filter::Avg`.
trait Mean: VoxelMath {
    fn add(self, other: Self) -> Self;
    /// `static_cast<ValueType>(sum * frac)`.
    fn scale(self, frac: f32) -> Self;
}

impl Mean for f32 {
    fn add(self, other: Self) -> Self {
        self + other
    }
    fn scale(self, frac: f32) -> Self {
        self * frac
    }
}

impl Mean for i32 {
    fn add(self, other: Self) -> Self {
        self.wrapping_add(other)
    }
    fn scale(self, frac: f32) -> Self {
        (self as f32 * frac) as Self
    }
}

impl Mean for Vec3 {
    fn add(self, other: Self) -> Self {
        self + other
    }
    fn scale(self, frac: f32) -> Self {
        self * frac
    }
}

/// Replaces every active leaf voxel by `op` evaluated on a snapshot of the tree.
pub(super) fn pass<T: Copy>(tree: &mut Tree<T>, op: impl Fn(&Tree<T>, IVec3) -> T) {
    let snapshot = tree.clone();
    for leaf in tree.leaves_mut() {
        for offset in 0..LEAF_SIZE {
            if leaf.active.get(offset) {
                leaf.values[offset] = op(&snapshot, leaf.coord(offset));
            }
        }
    }
}

fn box_axis<T: Mean>(tree: &Tree<T>, c: IVec3, axis: usize, width: i32) -> T {
    let frac = 1.0 / (2 * width + 1) as f32;
    let step = IVec3::AXES[axis];
    let sum = (-width..=width).fold(T::default(), |sum, i| sum.add(tree.value(c + step * i)));
    sum.scale(frac)
}

fn mean<T: Mean>(tree: &mut Tree<T>, width: i32, iterations: i32) {
    for _ in 0..iterations {
        // `OpenVDB` runs the Z pass before the Y pass.
        for axis in [0, 2, 1] {
            pass(tree, |t, c| box_axis(t, c, axis, width));
        }
    }
}

pub(super) fn median_at<T: VoxelMath>(tree: &Tree<T>, c: IVec3, width: i32) -> T {
    let mut values = Vec::with_capacity((2 * width + 1).pow(3) as usize);
    for x in -width..=width {
        for y in -width..=width {
            for z in -width..=width {
                values.push(tree.value(c + IVec3::new(x, y, z)));
            }
        }
    }
    let mid = (values.len() - 1) / 2;
    values.select_nth_unstable_by(mid, |a, b| {
        if a.less(*b) {
            std::cmp::Ordering::Less
        } else if b.less(*a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    values[mid]
}

fn median<T: VoxelMath>(tree: &mut Tree<T>, width: i32, iterations: i32) {
    for _ in 0..iterations {
        pass(tree, |t, c| median_at(t, c, width));
    }
}

/// `GeometryNodeGridMean`: `iterations` separable box filters of half-width `width`.
#[must_use]
pub fn grid_mean(value: &GeoData, width: i32, iterations: i32) -> GeoData {
    edit_grid(value, |grid| {
        if width <= 0 || iterations <= 0 {
            return;
        }
        match &mut grid.data {
            GridStorage::Float(t) => mean(t, width, iterations),
            GridStorage::Int(t) => mean(t, width, iterations),
            GridStorage::Vec3(t) => mean(t, width, iterations),
            GridStorage::Bool(_) => {}
        }
    })
}

/// `GeometryNodeGridMedian`: `iterations` median filters over `(2 * width + 1)^3` boxes.
#[must_use]
pub fn grid_median(value: &GeoData, width: i32, iterations: i32) -> GeoData {
    edit_grid(value, |grid| {
        if width <= 0 || iterations <= 0 {
            return;
        }
        match &mut grid.data {
            GridStorage::Float(t) => median(t, width, iterations),
            GridStorage::Int(t) => median(t, width, iterations),
            GridStorage::Vec3(t) => median(t, width, iterations),
            GridStorage::Bool(_) => {}
        }
    })
}
