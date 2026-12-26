//! Mesh inputs must be evaluated on their source domain before interpolation.
// The expected values are exactly representable, so bit equality is intended.
#![allow(clippy::float_cmp)]
use bevy_blender_nodes_core::{
    domain::MeshField as M, mesh_cone, mesh_cube, mesh_cylinder, mesh_grid,
};
use bevy_blender_nodes_ir::AttrDomainIr::{Corner, Edge, Face, Point};
use bevy_math::Vec3;

#[test]
fn shared_edges_and_face_neighbors() {
    let mut m = mesh_grid(4., 2., 3, 2).points;
    m.face_materials = vec![2, 6];
    m.material_slots = vec![0, 0, 9, 0, 0, 0, 8];
    m.face_smooth = vec![true, false];
    let read = |field: M, domain, i| field.read(&m, domain, i, |_| 0.001);
    let common = (0..m.edges.len())
        .find(|&e| read(M::EdgeFaces, Edge, e).as_i32() == 2)
        .unwrap_or_else(|| panic!("missing interior edge"));
    let [a, b] = m.edges[common];
    assert_eq!(read(M::EdgeVertex(false), Edge, common).as_i32(), a as i32);
    assert_eq!(
        read(M::EdgePosition(true), Edge, common).as_vec3(),
        m.positions[b as usize]
    );
    assert_eq!(read(M::VertexEdges, Point, a as usize).as_i32(), 3);
    assert_eq!(read(M::VertexFaces, Point, b as usize).as_i32(), 2);
    assert_eq!(read(M::FaceArea, Face, 0).as_f32(), 4.);
    assert_eq!(read(M::FaceSize, Face, 0).as_i32(), 4);
    assert_eq!(read(M::FaceNeighbors, Face, 0).as_i32(), 1);
    assert_eq!(read(M::MaterialIndex, Point, a as usize).as_i32(), 4);
    assert_eq!(read(M::MaterialIndex, Corner, 5).as_i32(), 6);
    assert!(read(M::MaterialSelection(8), Point, a as usize).as_bool());
    assert!(read(M::FaceSmooth, Face, 0).as_bool());
    assert!(!read(M::FaceSmooth, Face, 1).as_bool());
    assert_eq!(read(M::EdgeAngle(false), Edge, common).as_f32(), 0.);
    assert!(read(M::Planar, Face, 0).as_bool());
    m.positions[a as usize].z = 1.;
    assert!(!M::Planar.read(&m, Face, 0, |_| 0.001).as_bool());
    assert!(M::Planar.read(&m, Face, 0, |_| 10.).as_bool());
}

#[test]
fn convex_box_edges_are_positive() {
    let m = mesh_cube(Vec3::ONE, 2, 2, 2).points;
    assert_eq!(m.edges.len(), 12);
    for e in 0..m.edges.len() {
        let angle = M::EdgeAngle(true).read(&m, Edge, e, |_| 0.).as_f32();
        assert!(
            (angle - std::f32::consts::FRAC_PI_2).abs() < 1e-5,
            "edge {e}: {angle}"
        );
    }
}

/// Blender's `calculate_cone_edges` lists each ring, then the edges joining it to the next ring,
/// with fan edges to a tip or center vertex before the top ring and after the bottom ring.
#[test]
fn cone_edges_follow_blender_ring_order() {
    let cylinder = mesh_cylinder(4, 1, 1., 2.).points;
    assert_eq!(
        cylinder.edges,
        [
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 0],
            [0, 4],
            [1, 5],
            [2, 6],
            [3, 7],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 4],
        ]
    );
    let cone = mesh_cone(3, 1, 0., 1., 2.).points;
    assert_eq!(cone.edges, [[0, 1], [0, 2], [0, 3], [1, 2], [2, 3], [3, 1]]);
}

/// Blender's primitives have no UV map: their UVs exist only as the `UV Map` output. Joined
/// after them, a mesh with a UV map keeps its UVs on its own corners and theirs are zero.
#[test]
fn primitives_have_no_uv_map_and_join_with_zero_uvs() {
    let grid = mesh_grid(1., 1., 2, 2);
    assert!(grid.points.corner_uvs.is_empty());
    let mut painted = mesh_grid(1., 1., 2, 2);
    painted.points.corner_uvs = vec![[0.5, 0.25]; 4];
    let joined = bevy_blender_nodes_core::GeoData::join(&[grid, painted]);
    let expected: Vec<[f32; 2]> = [[0.0, 0.0]; 4]
        .into_iter()
        .chain([[0.5, 0.25]; 4])
        .collect();
    assert_eq!(joined.points.corner_uvs, expected);
}

/// Blender's signed edge angle tests concavity with the vertex opposite the edge in the second
/// face's triangle that holds it: here vertex 5 of triangle (0, 5, 1), below the first face, so
/// the fold is convex although the face's other vertex 4 is above it.
#[test]
fn signed_edge_angle_uses_the_triangle_holding_the_edge() {
    let m = bevy_blender_nodes_core::PointTable {
        positions: vec![
            Vec3::ZERO,
            Vec3::Y,
            Vec3::new(-1., 1., 0.),
            Vec3::NEG_X,
            Vec3::new(1., 0., 0.5),
            Vec3::new(1., 1., -0.5),
        ],
        edges: vec![[0, 1], [1, 2], [2, 3], [3, 0], [0, 4], [4, 5], [5, 1]],
        face_offsets: vec![0, 4, 8],
        face_corners: vec![0, 1, 2, 3, 0, 4, 5, 1],
        ..Default::default()
    };
    let read = |signed| M::EdgeAngle(signed).read(&m, Edge, 0, |_| 0.).as_f32();
    let unsigned = read(false);
    assert!(unsigned > 0.1);
    assert_eq!(read(true), unsigned);
}

/// Raycasts hit Blender's `corner_tris`: this folded quad splits along 1-3, not 0-2, into
/// triangles (0, 1, 3) and (1, 2, 3), so a ray through (0.5, 0.4), inside the fan triangle
/// (0, 1, 2), misses it, while one through (0.8, 0.15) hits the upward triangle (0, 1, 3).
#[test]
fn raycasts_hit_blender_corner_triangles() {
    let quad = bevy_blender_nodes_core::GeoData {
        points: bevy_blender_nodes_core::PointTable {
            positions: vec![
                Vec3::ZERO,
                Vec3::X,
                Vec3::new(1., 1., 0.),
                Vec3::new(2., 0.5, 0.),
            ],
            face_offsets: vec![0, 4],
            face_corners: vec![0, 1, 2, 3],
            ..Default::default()
        },
        ..Default::default()
    };
    let ray = |x, y| quad.raycast_surface(7, Vec3::new(x, y, 5.), Vec3::NEG_Z, 10.);
    assert!(!ray(0.5, 0.4).is_hit);
    let hit = ray(0.8, 0.15);
    assert!(hit.is_hit);
    assert_eq!(hit.normal, Vec3::Z);
}

/// Blender's Bounding Box is `create_cuboid_mesh(scale, 2, 2, 2, "uv_map")`: a box that stores
/// its UVs as `uv_map`.
#[test]
fn bounding_boxes_store_their_uv_map() {
    let (bbox, _, _) = mesh_grid(2., 2., 3, 3).bounding_box_with_radius(false);
    let uv = bbox.points.attributes.get(&(Corner, "uv_map".into()));
    assert_eq!(uv.map(bevy_blender_nodes_core::AttrColumn::len), Some(24));
}
