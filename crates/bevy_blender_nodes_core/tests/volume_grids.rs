//! Sparse grid construction and meshing against geometry evaluated by Blender 5.2.0.

use bevy_blender_nodes_core::{
    GeoData, PointTable,
    grid::{
        Connectivity, TilePolicy, VolumeResolution, grid_dilate_erode, grid_value,
        mesh_to_sdf_grid, socket_grid, socket_grid_to_mesh, volume_cube, volume_cube_positions,
        volume_to_mesh,
    },
};
use bevy_math::Vec3;
use std::sync::Arc;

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

#[test]
fn erosion_matches_blender() {
    let corners = [(-0.6, -0.5), (0.6, -0.5), (0.6, 0.5), (-0.6, 0.5)];
    let positions: Vec<Vec3> = [-0.4, 0.4]
        .into_iter()
        .flat_map(|z| corners.map(|(x, y)| Vec3::new(x, y, z)))
        .collect();
    let faces: &[&[u32]] = &[
        &[0, 3, 2, 1],
        &[4, 5, 6, 7],
        &[0, 1, 5, 4],
        &[1, 2, 6, 5],
        &[2, 3, 7, 6],
        &[3, 0, 4, 7],
    ];
    let mut face_offsets = vec![0];
    let mut face_corners = Vec::new();
    for face in faces {
        face_corners.extend_from_slice(face);
        face_offsets.push(face_corners.len() as u32);
    }
    let cube_mesh = GeoData {
        points: PointTable {
            positions,
            face_offsets,
            face_corners,
            ..PointTable::default()
        },
        ..GeoData::default()
    };
    let grid = mesh_to_sdf_grid(&cube_mesh, 0.17, 3);
    let Some(vg) = socket_grid(&grid) else {
        panic!("expected sdf grid");
    };
    let eroded = grid_dilate_erode(vg, -2, Connectivity::Face, TilePolicy::Preserve);
    assert_mesh(
        &socket_grid_to_mesh(&grid_value(Arc::new(eroded)), 0.0, 0.0),
        include_str!("fixtures/volume/erode2.txt"),
    );
    let eroded = grid_dilate_erode(vg, -3, Connectivity::FaceEdgeVertex, TilePolicy::Expand);
    assert_mesh(
        &socket_grid_to_mesh(&grid_value(Arc::new(eroded)), 0.0, 0.0),
        include_str!("fixtures/volume/erode3v.txt"),
    );
}
