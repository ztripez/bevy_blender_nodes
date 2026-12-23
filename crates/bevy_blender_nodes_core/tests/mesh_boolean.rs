//! `GeometryNodeMeshBoolean` on the Manifold port and the robust engine.

use bevy_blender_nodes_core::{
    AttrColumn, GeoData,
    domain::{
        mesh_boolean::{
            MeshBooleanError, MeshBooleanOperation, MeshBooleanParams, MeshBooleanSolver,
            mesh_boolean, try_mesh_boolean,
        },
        mesh_ops::mesh_cube_with_attrs,
    },
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

/// A cube whose `UV Map` output is also its UV map, so both kinds of corner UVs are carried.
fn cube(size: f32, offset: Vec3) -> GeoData {
    let mut cube = mesh_cube_with_attrs(Vec3::splat(size), 2, 2, 2, Some("uv"));
    if let Some(AttrColumn::Vec3(uvs)) = cube
        .points
        .attributes
        .get(&(AttrDomainIr::Corner, "uv".into()))
    {
        cube.points.corner_uvs = uvs.iter().map(|uv| [uv.x, uv.y]).collect();
    }
    cube.transform_geometry_mat4(bevy_math::Mat4::from_translation(offset))
}

fn params(
    operation: MeshBooleanOperation,
    solver: MeshBooleanSolver,
) -> MeshBooleanParams<'static> {
    MeshBooleanParams {
        operation,
        solver,
        self_intersection: false,
        hole_tolerant: false,
        intersecting_edges: Some("isect"),
    }
}

fn volume(geo: &GeoData) -> f32 {
    let pt = &geo.points;
    let mut v = 0.0;
    for f in 0..pt.face_count() {
        let c = &pt.face_corners[pt.face_offsets[f] as usize..pt.face_offsets[f + 1] as usize];
        let p0 = pt.positions[c[0] as usize];
        for k in 1..c.len() - 1 {
            let (p1, p2) = (pt.positions[c[k] as usize], pt.positions[c[k + 1] as usize]);
            v += p0.dot(p1.cross(p2)) / 6.0;
        }
    }
    v
}

fn isect_count(geo: &GeoData) -> usize {
    match geo
        .points
        .attributes
        .get(&(AttrDomainIr::Edge, "isect".into()))
    {
        Some(AttrColumn::Bool(v)) => v.iter().filter(|&&b| b).count(),
        _ => usize::MAX,
    }
}

#[test]
fn difference_of_overlapping_cubes_keeps_polygons() {
    let a = cube(2.0, Vec3::ZERO);
    let b = cube(2.0, Vec3::new(1.0, 1.0, 1.0));
    for solver in [
        MeshBooleanSolver::Manifold,
        MeshBooleanSolver::Exact,
        MeshBooleanSolver::Float,
    ] {
        let out = mesh_boolean(
            Some(&a),
            &[&b],
            &params(MeshBooleanOperation::Difference, solver),
        );
        let pt = &out.points;
        // A cube with one corner notch: 9 faces (3 L-shaped hexagons and 6 squares).
        assert_eq!(pt.face_count(), 9, "{solver:?}");
        assert_eq!(pt.len(), 14, "{solver:?}");
        assert_eq!(pt.edges.len(), 21, "{solver:?}");
        assert!((volume(&out) - 7.0).abs() < 1e-4, "{solver:?}");
        // Each notch square meets two outer faces of the first cube.
        assert_eq!(isect_count(&out), 6, "{solver:?}");
        assert_eq!(pt.corner_uvs.len(), pt.face_corners.len());
        let uv = pt
            .attributes
            .get(&(AttrDomainIr::Corner, "uv".into()))
            .map(AttrColumn::len);
        assert_eq!(uv, Some(pt.face_corners.len()));
    }
}

#[test]
fn union_and_intersection_volumes() {
    let a = cube(2.0, Vec3::ZERO);
    let b = cube(2.0, Vec3::new(1.0, 0.5, 0.25));
    let union = mesh_boolean(
        None,
        &[&a, &b],
        &params(MeshBooleanOperation::Union, MeshBooleanSolver::Manifold),
    );
    assert!((volume(&union) - (16.0 - 1.0 * 1.5 * 1.75)).abs() < 1e-3);
    let inter = mesh_boolean(
        None,
        &[&a, &b],
        &params(MeshBooleanOperation::Intersect, MeshBooleanSolver::Exact),
    );
    assert!((volume(&inter) - 1.0 * 1.5 * 1.75).abs() < 1e-3);
    assert_eq!(inter.points.face_count(), 6);
}

#[test]
fn difference_ignores_mesh_1_for_union_and_uses_instances() {
    let a = cube(2.0, Vec3::ZERO);
    let b = cube(2.0, Vec3::new(3.0, 0.0, 0.0));
    let instanced = GeoData::geometry_to_instances([std::sync::Arc::new(b)]);
    let union = mesh_boolean(
        Some(&cube(10.0, Vec3::ZERO)),
        &[&a, &instanced],
        &params(MeshBooleanOperation::Union, MeshBooleanSolver::Manifold),
    );
    assert!((volume(&union) - 16.0).abs() < 1e-3);
    assert_eq!(union.points.face_count(), 12);
    assert!(union.instances.is_empty());
}

#[test]
fn manifold_solver_rejects_open_meshes() {
    let a = cube(2.0, Vec3::ZERO);
    let mut open = cube(2.0, Vec3::splat(0.5));
    let pt = &mut open.points;
    pt.face_offsets.pop();
    pt.face_corners
        .truncate(*pt.face_offsets.last().unwrap_or(&0) as usize);
    pt.corner_uvs.truncate(pt.face_corners.len());
    pt.face_materials.truncate(5);
    pt.face_smooth.truncate(5);
    pt.attributes.clear();
    let err = try_mesh_boolean(
        Some(&a),
        &[&open],
        &params(
            MeshBooleanOperation::Difference,
            MeshBooleanSolver::Manifold,
        ),
    );
    assert_eq!(err.err(), Some(MeshBooleanError::NonManifold(vec![1])));
    let empty = mesh_boolean(
        Some(&a),
        &[&open],
        &params(MeshBooleanOperation::Difference, MeshBooleanSolver::Exact),
    );
    assert_eq!(empty.points.face_count(), 0);
}

#[test]
fn self_intersecting_union_with_robust_engine() {
    let a = cube(2.0, Vec3::ZERO);
    let b = cube(2.0, Vec3::new(1.0, 0.0, 0.0));
    let joined = GeoData::join(&[a, b]);
    let out = mesh_boolean(
        None,
        &[&joined],
        &MeshBooleanParams {
            self_intersection: true,
            ..params(MeshBooleanOperation::Union, MeshBooleanSolver::Exact)
        },
    );
    assert!((volume(&out) - 12.0).abs() < 1e-3, "{}", volume(&out));
}
