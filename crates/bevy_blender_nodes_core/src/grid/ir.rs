//! Grids exported from `.vdb` files (`GeometryNodeImportVDB`).

use super::tree::{LEAF_DIM, Tile, Tree};
use super::{GridClass, GridStorage, VolumeGrid};
use crate::domain::GeoData;
use bevy_blender_nodes_ir::GridIr;
use bevy_math::{DMat4, IVec3, Vec3};
use std::sync::Arc;

/// Largest tile edge: `OpenVDB`'s lower internal node, split here into `8^3` tiles.
const MAX_TILE: i32 = 128;

fn fill<T: Copy>(
    ir: &GridIr,
    components: usize,
    value: impl Fn(&[f64]) -> T,
) -> Result<Tree<T>, String> {
    let background = value(&ir.background);
    let mut tree = Tree::new(background);
    let blocks = ir.blocks.iter().zip(&ir.active);
    for (i, (&[x, y, z, extent], &active)) in blocks.enumerate() {
        let v = ir
            .values
            .get(i * components..(i + 1) * components)
            .map(&value)
            .ok_or_else(|| format!("grid `{}` has too few values", ir.name))?;
        let origin = IVec3::new(x, y, z);
        match extent {
            1 if active => tree.set_on(origin, v),
            1 => tree.set_off(origin, v),
            LEAF_DIM | MAX_TILE if origin % extent == IVec3::ZERO => {
                let count = extent / LEAF_DIM;
                for dx in 0..count {
                    for dy in 0..count {
                        for dz in 0..count {
                            let offset = IVec3::new(dx, dy, dz) * LEAF_DIM;
                            tree.insert_tile(Tile {
                                origin: origin + offset,
                                value: v,
                                active,
                            });
                        }
                    }
                }
            }
            _ => {
                return Err(format!(
                    "grid `{}` has an unsupported {extent}^3 tile",
                    ir.name
                ));
            }
        }
    }
    Ok(tree)
}

/// The grid of an exported `.vdb` grid record.
///
/// # Errors
///
/// Returns a message for an unknown value type or class, a tile larger than `128^3`, or
/// missing values.
pub fn grid_from_ir(ir: &GridIr) -> Result<VolumeGrid, String> {
    let class = match ir.class.as_str() {
        "UNKNOWN" => GridClass::Unknown,
        "FOG_VOLUME" => GridClass::FogVolume,
        "LEVEL_SET" => GridClass::LevelSet,
        other => {
            return Err(format!(
                "grid `{}` has the unsupported class {other}",
                ir.name
            ));
        }
    };
    let first = |v: &[f64]| v.first().copied().unwrap_or(0.0);
    let data = match ir.value_type.as_str() {
        "FLOAT" => GridStorage::Float(fill(ir, 1, |v| first(v) as f32)?),
        "INT" => GridStorage::Int(fill(ir, 1, |v| first(v) as i32)?),
        "BOOLEAN" => GridStorage::Bool(fill(ir, 1, |v| first(v) != 0.0)?),
        "VECTOR" => GridStorage::Vec3(fill(ir, 3, |v| {
            let at = |i: usize| v.get(i).copied().unwrap_or(0.0) as f32;
            Vec3::new(at(0), at(1), at(2))
        })?),
        other => {
            return Err(format!(
                "grid `{}` has the unsupported type {other}",
                ir.name
            ));
        }
    };
    Ok(VolumeGrid {
        class,
        transform: DMat4::from_cols_array(&ir.transform),
        data,
    })
}

/// The volume geometry of an exported `.vdb` file: each grid under its name.
///
/// # Errors
///
/// Returns the first grid that cannot be read (see [`grid_from_ir`]).
pub fn volume_from_ir(grids: &[GridIr]) -> Result<GeoData, String> {
    let mut geo = GeoData::default();
    for ir in grids {
        geo.named_grids
            .insert(ir.name.clone(), Arc::new(grid_from_ir(ir)?));
    }
    Ok(geo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voxels_and_tiles_become_a_tree() {
        let ir = GridIr {
            name: "density".into(),
            value_type: "FLOAT".into(),
            class: "FOG_VOLUME".into(),
            transform: DMat4::from_scale(bevy_math::DVec3::splat(0.25)).to_cols_array(),
            background: vec![0.5],
            blocks: vec![
                [1, 2, 3, 1],
                [4, 2, 3, 1],
                [16, 16, 16, 8],
                [128, 0, 0, 128],
            ],
            active: vec![true, false, true, true],
            values: vec![2.0, 7.0, 3.0, 1.0],
        };
        let grid = grid_from_ir(&ir).unwrap_or_default();
        let GridStorage::Float(tree) = &grid.data else {
            panic!("a float grid");
        };
        assert_eq!(tree.probe(IVec3::new(1, 2, 3)), (2.0, true));
        assert_eq!(tree.probe(IVec3::new(4, 2, 3)), (7.0, false));
        assert_eq!(tree.probe(IVec3::new(0, 0, 0)), (0.5, false));
        assert_eq!(grid.active_voxel_count(), 1 + 512 + 128 * 128 * 128);
        assert_eq!(grid.class, GridClass::FogVolume);
        let bad = GridIr {
            blocks: vec![[0, 0, 0, 4096]],
            ..ir
        };
        assert!(grid_from_ir(&bad).is_err());
    }
}
