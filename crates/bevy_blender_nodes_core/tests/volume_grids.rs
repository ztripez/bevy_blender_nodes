//! Sparse grid construction and meshing against geometry evaluated by Blender 5.2.0.

use bevy_blender_nodes_core::{
    GeoData,
    grid::{VolumeResolution, volume_cube, volume_cube_positions, volume_to_mesh},
};
use bevy_math::Vec3;

/// Vertex positions and polygons of a golden mesh.
struct Golden {
    positions: Vec<Vec3>,
    faces: Vec<Vec<u32>>,
}

fn golden(text: &str) -> Golden {
    let mut out = Golden {
        positions: Vec::new(),
        faces: Vec::new(),
    };
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let kind = words.next();
        let numbers: Vec<f32> = words.clone().filter_map(|w| w.parse().ok()).collect();
        match kind {
            Some("v") => out
                .positions
                .push(Vec3::new(numbers[0], numbers[1], numbers[2])),
            Some("f") => out
                .faces
                .push(words.filter_map(|w| w.parse().ok()).collect()),
            _ => {}
        }
    }
    out
}

fn assert_mesh(geo: &GeoData, expected: &str) {
    let expected = golden(expected);
    let mesh = &geo.points;
    assert_eq!(mesh.positions.len(), expected.positions.len(), "vertices");
    for (i, (got, want)) in mesh.positions.iter().zip(&expected.positions).enumerate() {
        assert!(got.abs_diff_eq(*want, 1e-5), "vertex {i}: {got} != {want}");
    }
    let faces: Vec<Vec<u32>> = mesh
        .face_offsets
        .windows(2)
        .map(|w| mesh.face_corners[w[0] as usize..w[1] as usize].to_vec())
        .collect();
    assert_eq!(faces, expected.faces);
}

#[derive(Clone, Copy)]
struct Cube {
    resolution: [i32; 3],
    extent: f32,
}

impl Cube {
    fn geo(self, density: impl Fn(Vec3) -> f32) -> GeoData {
        let (min, max) = (Vec3::splat(-self.extent), Vec3::splat(self.extent));
        let densities: Vec<f32> = volume_cube_positions(self.resolution, min, max)
            .into_iter()
            .map(density)
            .collect();
        volume_cube(&densities, self.resolution, min, max, 0.0)
    }
}

fn sphere(position: Vec3) -> f32 {
    1.0 - position.length()
}

#[test]
fn a_sampled_sphere_meshes_like_blender() {
    let cube = Cube {
        resolution: [5, 5, 5],
        extent: 1.3,
    };
    let mesh = volume_to_mesh(&cube.geo(sphere), VolumeResolution::Grid, 0.1, 0.0);
    assert_mesh(&mesh, include_str!("fixtures/volume/sphere_small.txt"));
}

#[test]
fn constant_blocks_stored_as_tiles_mesh_like_blender() {
    let cube = Cube {
        resolution: [10, 9, 8],
        extent: 1.0,
    };
    let mesh = volume_to_mesh(&cube.geo(|_| 1.0), VolumeResolution::Grid, 0.1, 0.0);
    assert_mesh(&mesh, include_str!("fixtures/volume/constant_tiles.txt"));
}

#[test]
fn adaptivity_collapses_flat_regions_like_blender() {
    let cube = Cube {
        resolution: [13, 12, 11],
        extent: 1.3,
    };
    let mesh = volume_to_mesh(&cube.geo(sphere), VolumeResolution::Grid, 0.1, 0.4);
    assert_mesh(&mesh, include_str!("fixtures/volume/sphere_adaptive.txt"));
}

#[test]
fn voxel_amount_resamples_like_blender() {
    let cube = Cube {
        resolution: [10, 10, 10],
        extent: 1.3,
    };
    let mesh = volume_to_mesh(&cube.geo(sphere), VolumeResolution::Amount(6.0), 0.1, 0.0);
    assert_mesh(&mesh, include_str!("fixtures/volume/sphere_amount.txt"));
}

#[test]
fn voxel_size_resamples_like_blender() {
    let cube = Cube {
        resolution: [10, 10, 10],
        extent: 1.3,
    };
    let mesh = volume_to_mesh(&cube.geo(sphere), VolumeResolution::Size(0.7), 0.1, 0.0);
    assert_mesh(&mesh, include_str!("fixtures/volume/sphere_size.txt"));
}

/// `Distribute Points in Grid` takes a float grid; Blender converts a boolean topology grid on
/// the link, so every active `true` voxel gets a grid point.
#[test]
fn distribute_points_in_grid_converts_non_float_grids() {
    use bevy_blender_nodes_core::grid::{
        DistributeVolumeMode, cube_grid_topology, distribute_points_in_grid,
    };
    let topology = cube_grid_topology(Vec3::splat(-1.0), Vec3::splat(1.0), [2, 2, 2], [0, 0, 0]);
    let points = distribute_points_in_grid(
        &topology,
        DistributeVolumeMode::Grid,
        0.0,
        0,
        Vec3::ONE,
        0.5,
    );
    assert_eq!(points.points.positions.len(), 8);
}
