//! Grid editing nodes, checked against the `OpenVDB` behaviour Blender 5.2 relies on.

#![allow(clippy::float_cmp)]

use bevy_blender_nodes_core::GeoData;
use bevy_blender_nodes_core::grid::tree::{Leaf, Tile, Tree};
use bevy_blender_nodes_core::grid::{
    AdvectLimiter, AdvectScheme, CsgOperation, GridClass, GridStorage, GridValue, GridValueType,
    PruneMode, VolumeGrid, advect_grid, clip_grid, convert_grid, grid_background, grid_transform,
    grid_value, prune_grid, sdf_grid_boolean, sdf_grid_fillet, sdf_grid_laplacian, sdf_grid_mean,
    sdf_grid_mean_curvature, sdf_grid_median, sdf_grid_offset, set_grid_background,
    set_grid_transform, set_grid_transform_valid, socket_grid,
};
use bevy_math::{DMat4, IVec3, Mat4, Vec3};
use std::sync::Arc;

fn float_grid(tree: Tree<f32>) -> GeoData {
    grid_value(Arc::new(VolumeGrid::float(
        tree,
        DMat4::IDENTITY,
        GridClass::Unknown,
    )))
}

fn float_tree(value: &GeoData) -> Tree<f32> {
    let Some(grid) = socket_grid(value) else {
        panic!("null grid")
    };
    match &grid.data {
        GridStorage::Float(tree) => tree.clone(),
        _ => panic!("not a float grid"),
    }
}

#[test]
fn set_background_replaces_old_background_and_its_negation() {
    let mut tree = Tree::new(3.0);
    tree.set_off(IVec3::ZERO, 3.0);
    tree.set_off(IVec3::X, -3.0);
    tree.set_off(IVec3::Y, 1.0);
    tree.set_on(IVec3::Z, 3.0);
    let out = float_tree(&set_grid_background(
        &float_grid(tree.clone()),
        GridValue::Float(5.0),
        false,
    ));
    assert_eq!(out.background(), 5.0);
    assert_eq!(out.probe(IVec3::ZERO), (5.0, false));
    assert_eq!(out.probe(IVec3::X), (-5.0, false));
    assert_eq!(out.probe(IVec3::Y), (1.0, false));
    assert_eq!(out.probe(IVec3::Z), (3.0, true));
    assert_eq!(out.value(IVec3::splat(100)), 5.0);

    let all = float_tree(&set_grid_background(
        &float_grid(tree),
        GridValue::Float(5.0),
        true,
    ));
    assert_eq!(all.probe(IVec3::Y), (5.0, false));
    assert_eq!(all.probe(IVec3::Z), (3.0, true));
}

#[test]
fn a_null_grid_stays_null() {
    let null = GeoData::default();
    assert!(socket_grid(&set_grid_background(&null, GridValue::Float(1.0), true)).is_none());
    assert!(!set_grid_transform_valid(&null, Mat4::IDENTITY));
    assert_eq!(grid_transform(&null), Mat4::IDENTITY);
    assert_eq!(grid_background(&null), GridValue::Float(0.0));
}

#[test]
fn set_transform_rejects_singular_and_projective_matrices() {
    let grid = float_grid(Tree::new(2.0));
    let scale = Mat4::from_scale(Vec3::new(0.5, 2.0, 1.0));
    assert!(set_grid_transform_valid(&grid, scale));
    assert_eq!(grid_transform(&set_grid_transform(&grid, scale)), scale);

    let singular = Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
    assert!(!set_grid_transform_valid(&grid, singular));
    assert_eq!(
        grid_transform(&set_grid_transform(&grid, singular)),
        Mat4::IDENTITY
    );
    let mut projective = Mat4::IDENTITY;
    projective.x_axis.w = 0.5;
    assert!(!set_grid_transform_valid(&grid, projective));
    assert_eq!(grid_background(&grid), GridValue::Float(2.0));
}

#[test]
fn grids_convert_on_the_link() {
    let mut tree = Tree::new(0.0);
    tree.set_on(IVec3::ZERO, 2.7);
    let int = convert_grid(&float_grid(tree), GridValueType::Int);
    let Some(grid) = socket_grid(&int) else {
        panic!("null grid")
    };
    assert_eq!(grid.value_type(), GridValueType::Int);
    match &grid.data {
        GridStorage::Int(t) => assert_eq!(t.probe(IVec3::ZERO), (2, true)),
        _ => panic!("not an int grid"),
    }
}

#[test]
fn clip_clears_voxels_outside_the_box() {
    let mut tree = Tree::new(0.0);
    tree.insert_tile(Tile {
        origin: IVec3::ZERO,
        value: 1.0,
        active: true,
    });
    tree.set_on(IVec3::splat(20), 2.0);
    let out = float_tree(&clip_grid(
        &float_grid(tree),
        IVec3::splat(2),
        IVec3::splat(10),
    ));
    assert_eq!(out.probe(IVec3::splat(2)), (1.0, true));
    assert_eq!(out.probe(IVec3::splat(7)), (1.0, true));
    assert_eq!(out.probe(IVec3::new(1, 3, 3)), (0.0, false));
    assert_eq!(out.probe(IVec3::splat(20)), (0.0, false));
    assert_eq!(out.active_voxel_count(), 6 * 6 * 6);
}

#[test]
fn prune_inactive_drops_inactive_leaves() {
    let mut tree = Tree::new(0.0);
    tree.set_off(IVec3::ZERO, 4.0);
    tree.set_on(IVec3::splat(8), 1.0);
    tree.set_off(IVec3::splat(9), 4.0);
    let out = float_tree(&prune_grid(
        &float_grid(tree),
        PruneMode::Inactive,
        GridValue::Float(0.0),
    ));
    assert!(out.leaf(IVec3::ZERO).is_none());
    assert_eq!(out.probe(IVec3::ZERO), (0.0, false));
    assert_eq!(out.probe(IVec3::splat(9)), (4.0, false));
    assert_eq!(out.probe(IVec3::splat(8)), (1.0, true));
}

#[test]
fn prune_threshold_merges_near_constant_leaves_to_their_median() {
    let mut tree = Tree::new(0.0);
    let mut leaf = Leaf::filled(IVec3::ZERO, 1.0, true);
    leaf.values[0] = 1.004;
    leaf.values[1] = 0.998;
    tree.insert_leaf(leaf);
    let mut rough = Leaf::filled(IVec3::splat(8), 1.0, true);
    rough.values[3] = 1.5;
    tree.insert_leaf(rough);
    let out = float_tree(&prune_grid(
        &float_grid(tree),
        PruneMode::Threshold,
        GridValue::Float(0.01),
    ));
    let Some(tile) = out.tile(IVec3::ZERO) else {
        panic!("not merged into a tile")
    };
    assert_eq!((tile.value, tile.active), (1.0, true));
    assert!(out.leaf(IVec3::splat(8)).is_some());
}

#[test]
fn prune_sdf_turns_inactive_leaves_into_inside_or_outside_tiles() {
    let mut tree = Tree::new(0.3);
    tree.insert_leaf(Leaf::filled(IVec3::ZERO, -0.2, false));
    tree.insert_leaf(Leaf::filled(IVec3::new(8, 0, 0), 0.1, false));
    tree.set_on(IVec3::new(16, 0, 0), 0.0);
    let out = float_tree(&prune_grid(
        &float_grid(tree),
        PruneMode::Sdf,
        GridValue::Float(0.0),
    ));
    let Some(inside) = out.tile(IVec3::ZERO) else {
        panic!("no inside tile")
    };
    assert_eq!((inside.value, inside.active), (-0.3, false));
    assert!(out.leaf(IVec3::new(8, 0, 0)).is_none());
    assert!(out.tile(IVec3::new(8, 0, 0)).is_none());
    assert_eq!(out.probe(IVec3::new(16, 0, 0)), (0.0, true));
}

#[test]
fn sample_grid_interpolates_like_openvdb_samplers() {
    use bevy_blender_nodes_core::grid::{GridInterpolation, sample_grid, sample_grid_index};
    let mut tree = Tree::new(0.0);
    for x in -2..4 {
        for y in -2..4 {
            for z in -2..4 {
                tree.set_on(IVec3::new(x, y, z), x as f32 + 2.0 * y as f32);
            }
        }
    }
    let grid = grid_value(Arc::new(VolumeGrid::float(
        tree,
        DMat4::from_scale(bevy_math::DVec3::splat(0.5)),
        GridClass::Unknown,
    )));
    let p = Vec3::new(0.25, 0.1, 0.3);
    // Index position (0.5, 0.2, 0.6): linear data is reproduced by both interpolating samplers.
    let lin = sample_grid(&grid, p, GridInterpolation::TriLinear).as_f32();
    let quad = sample_grid(&grid, p, GridInterpolation::TriQuadratic).as_f32();
    assert!((lin - 0.9).abs() < 1e-5, "{lin}");
    assert!((quad - 0.9).abs() < 1e-5, "{quad}");
    assert_eq!(
        sample_grid(&grid, p, GridInterpolation::Nearest),
        GridValue::Float(1.0)
    );
    assert_eq!(
        sample_grid_index(&grid, IVec3::new(1, 1, 0)),
        GridValue::Float(3.0)
    );
    assert_eq!(
        sample_grid_index(&grid, IVec3::splat(50)),
        GridValue::Float(0.0)
    );
}

#[test]
fn dilate_and_erode_follow_the_connectivity() {
    use bevy_blender_nodes_core::grid::{Connectivity, TilePolicy, dilate_erode_grid};
    let mut tree = Tree::new(0.0);
    tree.set_on(IVec3::ZERO, 1.0);
    let grid = float_grid(tree);
    let count = |c, steps| {
        float_tree(&dilate_erode_grid(&grid, c, TilePolicy::Preserve, steps)).active_voxel_count()
    };
    assert_eq!(count(Connectivity::Face, 1), 7);
    assert_eq!(count(Connectivity::FaceEdge, 1), 19);
    assert_eq!(count(Connectivity::FaceEdgeVertex, 1), 27);
    assert_eq!(count(Connectivity::Face, 2), 25);
    let dilated = dilate_erode_grid(&grid, Connectivity::FaceEdgeVertex, TilePolicy::Ignore, 2);
    // New voxels keep the background value.
    assert_eq!(float_tree(&dilated).probe(IVec3::splat(2)), (0.0, true));
    let eroded = dilate_erode_grid(
        &dilated,
        Connectivity::FaceEdgeVertex,
        TilePolicy::Ignore,
        -1,
    );
    assert_eq!(float_tree(&eroded).active_voxel_count(), 27);
}

#[test]
fn erosion_treats_active_tiles_as_active_neighbours() {
    use bevy_blender_nodes_core::grid::{
        Connectivity, TilePolicy, dilate_erode_grid, voxelize_grid,
    };
    let mut tree = Tree::new(0.0);
    tree.insert_tile(Tile {
        origin: IVec3::ZERO,
        value: 1.0,
        active: true,
    });
    tree.set_on(IVec3::new(8, 0, 0), 1.0);
    let grid = float_grid(tree);
    let ignore = float_tree(&dilate_erode_grid(
        &grid,
        Connectivity::Face,
        TilePolicy::Ignore,
        -1,
    ));
    assert!(ignore.tile(IVec3::ZERO).is_some_and(|t| t.active));
    assert!(!ignore.is_on(IVec3::new(8, 0, 0)));
    let preserve = float_tree(&dilate_erode_grid(
        &grid,
        Connectivity::Face,
        TilePolicy::Preserve,
        -1,
    ));
    assert_eq!(preserve.active_voxel_count(), 6 * 6 * 6);
    let voxelized = float_tree(&voxelize_grid(&grid));
    assert!(voxelized.tile(IVec3::ZERO).is_none());
    assert_eq!(voxelized.active_voxel_count(), 513);
}

fn scaled<T: Copy>(tree: Tree<T>, wrap: impl Fn(Tree<T>) -> GridStorage) -> GeoData {
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: DMat4::from_scale(bevy_math::DVec3::splat(0.5)),
        data: wrap(tree),
    }))
}

fn fill<T: Copy>(background: T, f: impl Fn(Vec3) -> T) -> Tree<T> {
    let mut tree = Tree::new(background);
    for x in -4..4 {
        for y in -4..4 {
            for z in -4..4 {
                let c = IVec3::new(x, y, z);
                tree.set_on(c, f(c.as_vec3() * 0.5));
            }
        }
    }
    tree
}

#[test]
fn grid_operators_use_central_differences_in_world_space() {
    use bevy_blender_nodes_core::grid::{
        grid_curl, grid_divergence, grid_gradient, grid_laplacian,
    };
    let scalar = scaled(fill(0.0, |w| w.x * w.x + 2.0 * w.y), GridStorage::Float);
    let c = IVec3::new(1, 1, 1);
    let gradient = match &socket_grid(&grid_gradient(&scalar)).map(|g| g.data.clone()) {
        Some(GridStorage::Vec3(t)) => t.probe(c),
        _ => panic!("gradient is not a vector grid"),
    };
    assert!(
        gradient.0.abs_diff_eq(Vec3::new(1.0, 2.0, 0.0), 1e-5),
        "{gradient:?}"
    );
    assert!(gradient.1);
    let laplacian = float_tree(&grid_laplacian(&scalar)).value(c);
    assert!((laplacian - 2.0).abs() < 1e-4, "{laplacian}");

    let field = scaled(
        fill(Vec3::ZERO, |w| Vec3::new(w.x - w.y, w.y * w.z + w.x, 0.0)),
        GridStorage::Vec3,
    );
    let divergence = float_tree(&grid_divergence(&field)).value(c);
    assert!((divergence - 1.5).abs() < 1e-5, "{divergence}");
    let curl = match &socket_grid(&grid_curl(&field)).map(|g| g.data.clone()) {
        Some(GridStorage::Vec3(t)) => t.value(c),
        _ => panic!("curl is not a vector grid"),
    };
    assert!(
        curl.abs_diff_eq(Vec3::new(-0.5, 0.0, 2.0), 1e-5),
        "{curl:?}"
    );
}

#[test]
fn mean_and_median_filter_active_leaf_voxels() {
    use bevy_blender_nodes_core::grid::{grid_mean, grid_median};
    let mut tree = Tree::new(0.0);
    for x in 0..5 {
        tree.set_on(IVec3::new(x, 0, 0), if x == 2 { 9.0 } else { 0.0 });
    }
    let grid = float_grid(tree);
    let mean = float_tree(&grid_mean(&grid, 1, 1));
    // The X pass spreads the spike; the Y and Z passes then average with empty background.
    assert!((mean.value(IVec3::new(2, 0, 0)) - 1.0 / 3.0).abs() < 1e-6);
    assert!((mean.value(IVec3::new(1, 0, 0)) - 1.0 / 3.0).abs() < 1e-6);
    assert_eq!(mean.value(IVec3::new(0, 0, 0)), 0.0);
    let median = float_tree(&grid_median(&grid, 1, 1));
    assert_eq!(median.value(IVec3::new(2, 0, 0)), 0.0);
    assert_eq!(
        float_tree(&grid_mean(&grid, 0, 3)).value(IVec3::new(2, 0, 0)),
        9.0
    );
}

/// A narrow band sphere of radius 6 voxels with a half-width of 3 voxels.
fn sphere_level_set(class: GridClass) -> GeoData {
    let mut tree = Tree::new(1.5);
    for x in -10..=10 {
        for y in -10..=10 {
            for z in -10..=10 {
                let c = IVec3::new(x, y, z);
                let d = (c.as_vec3().length() - 6.0) * 0.5;
                if d.abs() < 1.5 {
                    tree.set_on(c, d);
                } else if d < 0.0 {
                    tree.set_off(c, -1.5);
                }
            }
        }
    }
    grid_value(Arc::new(VolumeGrid {
        class,
        transform: DMat4::from_scale(bevy_math::DVec3::splat(0.5)),
        data: GridStorage::Float(tree),
    }))
}

#[test]
fn sdf_filters_need_a_level_set() {
    let fog = sphere_level_set(GridClass::Unknown);
    assert!(socket_grid(&sdf_grid_offset(&fog, 0.5)).is_none());
    assert!(socket_grid(&sdf_grid_mean(&fog, 1, 1)).is_none());
    let sdf = sphere_level_set(GridClass::LevelSet);
    let same = float_tree(&sdf_grid_fillet(&sdf, 0));
    assert_eq!(
        same.value(IVec3::new(12, 0, 0)),
        float_tree(&sdf).value(IVec3::new(12, 0, 0))
    );
}

#[test]
fn sdf_filters_keep_a_renormalized_narrow_band() {
    let sdf = sphere_level_set(GridClass::LevelSet);
    let surface = |tree: &Tree<f32>| {
        // Where the distance changes sign along +X, in world units.
        let x = (0..20)
            .find(|&x| tree.value(IVec3::new(x + 1, 0, 0)) >= 0.0)
            .unwrap_or(0);
        let a = tree.value(IVec3::new(x, 0, 0));
        let b = tree.value(IVec3::new(x + 1, 0, 0));
        (x as f32 + a / (a - b)) * 0.5
    };
    let original = surface(&float_tree(&sdf));
    assert!((original - 3.0).abs() < 0.01);

    let grown = float_tree(&sdf_grid_offset(&sdf, 0.5));
    assert!((surface(&grown) - 3.5).abs() < 0.05, "{}", surface(&grown));
    let shrunk = float_tree(&sdf_grid_offset(&sdf, -0.5));
    assert!(
        (surface(&shrunk) - 2.5).abs() < 0.05,
        "{}",
        surface(&shrunk)
    );

    for tree in [
        float_tree(&sdf_grid_mean(&sdf, 1, 1)),
        float_tree(&sdf_grid_median(&sdf, 1, 1)),
        float_tree(&sdf_grid_laplacian(&sdf, 1)),
        float_tree(&sdf_grid_mean_curvature(&sdf, 1)),
        float_tree(&sdf_grid_fillet(&sdf, 1)),
    ] {
        let s = surface(&tree);
        assert!(s > 2.8 && s <= 3.01, "{s}");
        // The band stays three voxels wide on both sides of the surface.
        assert_eq!(tree.background(), 1.5);
        assert!(tree.value(IVec3::ZERO) < 0.0);
        assert!(tree.probe(IVec3::new(15, 0, 0)).0 >= 1.4);
    }
}

/// A level set sphere of `radius` voxels around `center`, in a 0.5 voxel grid.
fn sphere_at(center: IVec3, radius: f32) -> GeoData {
    let mut tree = Tree::new(1.5);
    let r = radius as i32 + 4;
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                let c = center + IVec3::new(x, y, z);
                let d = ((c - center).as_vec3().length() - radius) * 0.5;
                if d.abs() < 1.5 {
                    tree.set_on(c, d);
                } else if d < 0.0 {
                    tree.set_off(c, -1.5);
                }
            }
        }
    }
    grid_value(Arc::new(VolumeGrid {
        class: GridClass::LevelSet,
        transform: DMat4::from_scale(bevy_math::DVec3::splat(0.5)),
        data: GridStorage::Float(tree),
    }))
}

#[test]
fn sdf_boolean_combines_distances_like_openvdb_csg() {
    let a = sphere_at(IVec3::ZERO, 6.0);
    let b = sphere_at(IVec3::new(8, 0, 0), 6.0);
    let far = sphere_at(IVec3::splat(500), 3.0);
    let (va, vb) = (float_tree(&a), float_tree(&b));
    let union = float_tree(&sdf_grid_boolean(
        &[a.clone(), b.clone()],
        CsgOperation::Union,
    ));
    let inter = float_tree(&sdf_grid_boolean(
        &[a.clone(), b.clone()],
        CsgOperation::Intersect,
    ));
    let diff = float_tree(&sdf_grid_boolean(
        &[a.clone(), b.clone()],
        CsgOperation::Difference,
    ));
    for x in -8..16 {
        let c = IVec3::new(x, 0, 0);
        if va.is_on(c) && vb.is_on(c) {
            assert_eq!(union.value(c), va.value(c).min(vb.value(c)));
            assert_eq!(inter.value(c), va.value(c).max(vb.value(c)));
            assert_eq!(diff.value(c), va.value(c).max(-vb.value(c)));
        }
    }
    assert!(union.value(IVec3::new(12, 0, 0)) < 0.0);
    assert!(inter.value(IVec3::new(4, 0, 0)) < 0.0);
    assert!(inter.value(IVec3::new(-4, 0, 0)) > 0.0);
    assert!(diff.value(IVec3::new(-4, 0, 0)) < 0.0);
    assert!(diff.value(IVec3::new(6, 0, 0)) > 0.0);

    // Disjoint operands: the union copies the far sphere, the intersection is empty.
    let joined = float_tree(&sdf_grid_boolean(
        &[a.clone(), far.clone()],
        CsgOperation::Union,
    ));
    assert!(joined.value(IVec3::splat(500)) < 0.0);
    let none = float_tree(&sdf_grid_boolean(
        &[a.clone(), far],
        CsgOperation::Intersect,
    ));
    assert_eq!(none.active_voxel_count(), 0);

    // An operand in another transform is rebuilt in the first one's index space.
    let moved = set_grid_transform(
        &b,
        Mat4::from_scale_rotation_translation(
            Vec3::splat(0.25),
            bevy_math::Quat::from_rotation_z(0.3),
            Vec3::new(2.0, 0.0, 0.0),
        ),
    );
    let rebuilt = float_tree(&sdf_grid_boolean(&[a.clone(), moved], CsgOperation::Union));
    assert!(rebuilt.value(IVec3::new(8, 0, 0)) < 0.0);
    assert!(rebuilt.value(IVec3::new(-4, 0, 0)) < 0.0);
    assert!(rebuilt.value(IVec3::new(0, 9, 0)) > 0.0);

    // A negative background is rejected as `OpenVDB` does; a single operand passes through.
    let bad = set_grid_background(&b, GridValue::Float(-1.0), false);
    assert!(socket_grid(&sdf_grid_boolean(&[a.clone(), bad], CsgOperation::Union)).is_none());
    assert_eq!(
        float_tree(&sdf_grid_boolean(
            &[GeoData::default(), a],
            CsgOperation::Union
        ))
        .active_voxel_count(),
        va.active_voxel_count()
    );
}

#[test]
fn advection_traces_voxels_back_along_the_velocity() {
    let mut tree = Tree::new(0.0);
    for x in 0..4 {
        for y in 0..2 {
            tree.set_on(IVec3::new(x, y, 0), 1.0 + x as f32);
        }
    }
    let grid = scaled(tree.clone(), GridStorage::Float);
    // A constant velocity of one unit along X everywhere: two voxels of 0.5 per second.
    let velocity = grid_value(Arc::new(VolumeGrid {
        class: GridClass::Unknown,
        transform: DMat4::IDENTITY,
        data: GridStorage::Vec3(Tree::new(Vec3::X)),
    }));
    for scheme in [
        AdvectScheme::SemiLagrangian,
        AdvectScheme::RungeKutta3,
        AdvectScheme::MacCormack,
        AdvectScheme::Bfecc,
    ] {
        let out = float_tree(&advect_grid(
            &grid,
            &velocity,
            1.0,
            scheme,
            AdvectLimiter::Clamp,
        ));
        for x in -2..8 {
            let c = IVec3::new(x, 1, 0);
            assert_eq!(
                out.value(c),
                tree.value(c - IVec3::new(2, 0, 0)),
                "{scheme:?} {x}"
            );
        }
        assert!(!out.is_on(IVec3::new(0, 0, 0)));
        assert!(out.is_on(IVec3::new(5, 0, 0)));
    }
    let same = float_tree(&advect_grid(
        &grid,
        &GeoData::default(),
        1.0,
        AdvectScheme::RungeKutta3,
        AdvectLimiter::Clamp,
    ));
    assert_eq!(same.active_voxel_count(), tree.active_voxel_count());
}

fn column(plan: &bevy_blender_nodes_core::grid::FieldGridPlan, name: &str) -> Vec<f32> {
    match plan
        .context
        .points
        .attributes
        .get(&(bevy_blender_nodes_ir::AttrDomainIr::Point, name.to_string()))
    {
        Some(bevy_blender_nodes_core::AttrColumn::Float(values)) => values.clone(),
        other => panic!("{name}: expected a float column, got {other:?}"),
    }
}

#[test]
fn grid_functions_run_on_the_union_of_the_input_topologies() {
    use bevy_blender_nodes_core::grid::{field_to_grid_float, grid_function_context};
    // `a` has active voxels at the origin and (1, 0, 0) and an inactive one at (0, 1, 0);
    // `b` has an active voxel at (1, 0, 0) and an active tile in the next block along X.
    let mut a = Tree::new(-1.0);
    a.set_on(IVec3::ZERO, 2.0);
    a.set_on(IVec3::X, 3.0);
    a.set_off(IVec3::Y, 7.0);
    let mut b = Tree::new(10.0);
    b.set_on(IVec3::X, 20.0);
    b.insert_tile(Tile {
        origin: IVec3::new(8, 0, 0),
        value: 30.0,
        active: true,
    });
    let (a, b) = (float_grid(a), float_grid(b));
    let plan = grid_function_context(&[("a", &a), ("b", &b)]);
    // Two voxels, one tile and the background, in that order.
    assert_eq!(plan.sample_count(), 4);
    // An inactive voxel reads the background, a block without a leaf its tile value.
    assert_eq!(column(&plan, "a"), [2.0, 3.0, -1.0, -1.0]);
    assert_eq!(column(&plan, "b"), [10.0, 20.0, 30.0, 10.0]);

    let sums: Vec<f32> = (0..4)
        .map(|i| column(&plan, "a")[i] + column(&plan, "b")[i])
        .collect();
    let out = float_tree(&field_to_grid_float(&plan, &sums));
    assert_eq!(out.probe(IVec3::ZERO), (12.0, true));
    assert_eq!(out.probe(IVec3::X), (23.0, true));
    assert_eq!(out.probe(IVec3::new(9, 3, 1)), (29.0, true));
    assert_eq!(out.probe(IVec3::Y), (9.0, false));
    assert_eq!(out.background(), 9.0);

    let moved = set_grid_transform(&b, Mat4::from_scale(Vec3::splat(2.0)));
    assert!(grid_function_context(&[("a", &a), ("b", &moved)]).is_null());
}
