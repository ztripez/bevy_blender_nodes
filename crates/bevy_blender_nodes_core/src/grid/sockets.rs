//! Grid socket values and the named grids of volume geometry.
//!
//! A grid socket value is carried as geometry holding only that grid, so it flows through the
//! same registers as geometry. A missing grid is Blender's null grid.

use super::tree::Tree;
use super::{GridStorage, GridValueType, VolumeGrid, grid_to_mesh, with_tree};
use crate::GeoData;
use bevy_math::Vec3;
use std::sync::Arc;

/// Reserved grid name of a grid socket value; Blender names cannot contain it.
const SOCKET_GRID: &str = "\0grid";

/// Wraps a grid as a socket value.
#[must_use]
pub fn grid_value(grid: Arc<VolumeGrid>) -> GeoData {
    let mut geo = GeoData::default();
    geo.named_grids.insert(SOCKET_GRID.to_string(), grid);
    geo
}

/// The grid carried by a socket value, `None` for a null grid.
#[must_use]
pub fn socket_grid(value: &GeoData) -> Option<&Arc<VolumeGrid>> {
    value.named_grids.get(SOCKET_GRID)
}

/// `GeometryNodeGridToMesh` on a socket value.
#[must_use]
pub fn socket_grid_to_mesh(value: &GeoData, threshold: f32, adaptivity: f32) -> GeoData {
    socket_grid(value).map_or_else(GeoData::default, |grid| {
        // The `Grid` input is a float grid: Blender converts vector grids on the link.
        if grid.value_type() == GridValueType::Vec3 {
            let converted = VolumeGrid {
                class: grid.class,
                transform: grid.transform,
                data: convert_storage(&grid.data, GridValueType::Float),
            };
            return grid_to_mesh(&converted, threshold, adaptivity);
        }
        grid_to_mesh(grid, threshold, adaptivity)
    })
}

/// `GeometryNodeStoreNamedGrid`: replaces any grid of that name. A null grid changes nothing.
#[must_use]
pub fn store_named_grid(mut volume: GeoData, name: &str, value: &GeoData) -> GeoData {
    if let Some(grid) = socket_grid(value) {
        volume
            .named_grids
            .insert(name.to_string(), Arc::clone(grid));
    }
    volume
}

/// The `Volume` output of `GeometryNodeGetNamedGrid`.
#[must_use]
pub fn remove_named_grid(mut volume: GeoData, name: &str, remove: bool) -> GeoData {
    if remove {
        volume.named_grids.remove(name);
    }
    volume
}

/// The `Grid` output of `GeometryNodeGetNamedGrid`.
///
/// A missing name yields an empty grid of the requested type. A grid of another type is
/// converted like Blender's implicit socket conversions.
#[must_use]
pub fn named_grid(volume: &GeoData, name: &str, value_type: GridValueType) -> GeoData {
    let Some(grid) = volume.named_grids.get(name) else {
        return grid_value(Arc::new(VolumeGrid {
            data: empty_storage(value_type),
            ..VolumeGrid::default()
        }));
    };
    if grid.value_type() == value_type {
        return grid_value(Arc::clone(grid));
    }
    grid_value(Arc::new(VolumeGrid {
        class: grid.class,
        transform: grid.transform,
        data: convert_storage(&grid.data, value_type),
    }))
}

fn empty_storage(value_type: GridValueType) -> GridStorage {
    match value_type {
        GridValueType::Float => GridStorage::Float(Tree::default()),
        GridValueType::Int => GridStorage::Int(Tree::default()),
        GridValueType::Bool => GridStorage::Bool(Tree::default()),
        GridValueType::Vec3 => GridStorage::Vec3(Tree::default()),
    }
}

/// A voxel value that Blender converts implicitly between socket types.
pub(super) trait Voxel: Copy {
    fn to_vec3(self) -> Vec3;
    fn to_float(self) -> f32;
    fn to_int(self) -> i32;
    fn to_bool(self) -> bool;
}

impl Voxel for f32 {
    fn to_vec3(self) -> Vec3 {
        Vec3::splat(self)
    }
    fn to_float(self) -> f32 {
        self
    }
    fn to_int(self) -> i32 {
        self as i32
    }
    fn to_bool(self) -> bool {
        self > 0.0
    }
}

impl Voxel for i32 {
    fn to_vec3(self) -> Vec3 {
        Vec3::splat(self as f32)
    }
    fn to_float(self) -> f32 {
        self as f32
    }
    fn to_int(self) -> i32 {
        self
    }
    fn to_bool(self) -> bool {
        self > 0
    }
}

impl Voxel for bool {
    fn to_vec3(self) -> Vec3 {
        Vec3::splat(self.to_float())
    }
    fn to_float(self) -> f32 {
        f32::from(u8::from(self))
    }
    fn to_int(self) -> i32 {
        i32::from(self)
    }
    fn to_bool(self) -> bool {
        self
    }
}

impl Voxel for Vec3 {
    fn to_vec3(self) -> Vec3 {
        self
    }
    fn to_float(self) -> f32 {
        (self.x + self.y + self.z) / 3.0
    }
    fn to_int(self) -> i32 {
        self.to_float() as i32
    }
    fn to_bool(self) -> bool {
        self != Vec3::ZERO
    }
}

pub(super) fn convert_storage(data: &GridStorage, value_type: GridValueType) -> GridStorage {
    with_tree!(data, tree => match value_type {
        GridValueType::Float => GridStorage::Float(tree.map(Voxel::to_float)),
        GridValueType::Int => GridStorage::Int(tree.map(Voxel::to_int)),
        GridValueType::Bool => GridStorage::Bool(tree.map(Voxel::to_bool)),
        GridValueType::Vec3 => GridStorage::Vec3(tree.map(Voxel::to_vec3)),
    })
}
