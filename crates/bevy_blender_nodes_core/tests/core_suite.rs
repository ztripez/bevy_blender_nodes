//! Integration tests for `bevy_blender_nodes_core`: curves, mesh ops, multi-domain attributes,
//! point distribution, PCG32 hashing, and Z-up/Y-up affine conjugation.
// The expected values are exactly representable, so bit equality is intended.
#![allow(clippy::float_cmp)]

use bevy_blender_nodes_core::domain::mesh_ops;
use bevy_blender_nodes_core::{
    AttrColumn, CoordSpace, DistributeMode, DistributeOptions, EvaluatedCurve,
    blender_mat4_to_bevy_trs, blender_matrix_to_bevy_transform, blender_pos_to_bevy, curve_to_mesh,
    distribute_points_on_faces, extrude_faces, mesh_cube, mesh_grid, random_value_float,
    scale_elements_faces, set_material_index, subdivide_mesh, zup_trs_to_mat4,
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

#[test]
fn curve_domain_counts_survive_sampling_and_local_edits() {
    let path = EvaluatedCurve::bezier_segment(7, Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE);
    assert_eq!(path.splines[0].polyline.len(), 8);
    assert_eq!(path.control_point_count(), 2);
    let circle = EvaluatedCurve::circle(7, 1.);
    assert_eq!(circle.splines[0].polyline.len(), 8);
    assert_eq!(circle.control_point_count(), 7);
    let mut both = path;
    both.splines.extend(circle.splines);
    let edited = both
        .reverse()
        .with_tilts(|_, _, t| t)
        .with_radii(|_, _, t| 1. + t);
    assert_eq!(edited.control_point_count(), 9);
    assert_eq!(edited.resample_count(5).control_point_count(), 10);
}

#[test]
fn curve_to_mesh_sweeps_closed_profile_with_caps() {
    let path = EvaluatedCurve::bezier_segment(
        16,
        Vec3::ZERO,
        Vec3::new(0.0, 0.0, 0.5),
        Vec3::new(0.5, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.5),
    );
    let profile = EvaluatedCurve::circle(8, 0.12);
    let swept = curve_to_mesh(&path, Some(&profile), 1.0, true);
    assert!(swept.points.len() >= 16 * 8);
    assert!(swept.points.face_count() > 15 * 8);
    let parts = swept.triangulate_by_material(CoordSpace::BevyYUp);
    assert_eq!(parts.len(), 1);
    assert!(parts[0].indices.len() >= 3);
}

#[test]
fn extrude_subdivide_and_multi_domain_attributes_preserve_topology() {
    let base = mesh_cube(Vec3::ONE, 2, 2, 2);
    assert_eq!(base.points.len(), 8);
    assert_eq!(base.points.face_count(), 6);

    let sub = subdivide_mesh(base, 1);
    assert_eq!(sub.points.face_count(), 24);

    let (mut extruded, top_mask, side_mask) = extrude_faces(sub, |_f, normal| normal.z > 0.5, 0.25);
    assert!(top_mask.iter().any(|&b| b));
    assert!(side_mask.iter().any(|&b| b));

    let fc = extruded.points.face_count();
    extruded.points.attributes.insert(
        (AttrDomainIr::Face, "wear".to_string()),
        AttrColumn::Float(vec![0.75; fc]),
    );

    let scaled = scale_elements_faces(
        extruded,
        |f| top_mask.get(f).copied().unwrap_or(false),
        |_| 0.85,
    );
    let with_top_mat = set_material_index(
        scaled,
        |f| side_mask.get(f).copied().unwrap_or(false),
        |_| 1,
    );
    let parts = with_top_mat.triangulate_by_material(CoordSpace::BevyYUp);
    assert_eq!(parts.len(), 2);
    assert!(parts[0].custom_vec3_attrs.contains_key("wear"));
}

#[test]
fn procedural_tangents_follow_rotated_and_mirrored_uvs() {
    for (space, expected_t, fallback) in [
        (CoordSpace::AuthoringZUp, Vec3::Y, Vec3::X),
        (CoordSpace::BevyYUp, Vec3::NEG_Z, Vec3::Z),
    ] {
        for (v_scale, sign) in [(-1.0, 1.0), (1.0, -1.0)] {
            let mut plane = mesh_ops::mesh_grid_with_attrs(2.0, 2.0, 2, 2, Some("uv"));
            let Some(AttrColumn::Vec3(uvs)) = plane
                .points
                .attributes
                .get(&(AttrDomainIr::Corner, "uv".into()))
            else {
                panic!("the grid's UV Map output");
            };
            plane.points.corner_uvs = uvs.iter().map(|uv| [uv.y, uv.x * v_scale]).collect();
            let parts = plane.triangulate_by_material(space);
            for [x, y, z, w] in &parts[0].tangents {
                assert!(Vec3::new(*x, *y, *z).distance(expected_t) < 1e-6);
                assert_eq!(*w, sign);
            }
            plane.points.corner_uvs.fill([0.0, 0.0]);
            let parts = plane.triangulate_by_material(space);
            for [x, y, z, w] in &parts[0].tangents {
                assert_eq!(Vec3::new(*x, *y, *z), fallback);
                assert_eq!(*w, 1.0);
            }
        }
    }
}

#[test]
fn poisson_disk_and_random_scatter_respect_minimum_distance_and_determinism() {
    let grid = mesh_grid(2.0, 2.0, 5, 5);
    let options = DistributeOptions {
        mode: DistributeMode::Poisson {
            distance_min: 0.25,
            density_max: 25.0,
        },
        seed: 42,
        legacy_normal: false,
        normal_attr: None,
        rotation_attr: None,
    };
    let weights = vec![1.0; grid.points.face_corners.len()];
    let scatter_a = distribute_points_on_faces(&grid, &weights, &options);
    let scatter_b = distribute_points_on_faces(&grid, &weights, &options);
    assert!(!scatter_a.points.is_empty());
    assert_eq!(scatter_a.points.positions, scatter_b.points.positions);

    for (i, &p) in scatter_a.points.positions.iter().enumerate() {
        for &q in &scatter_a.points.positions[(i + 1)..] {
            assert!(
                p.distance(q) >= 0.249,
                "Poisson disk violated min distance: {p} vs {q}"
            );
        }
    }

    let r0 = random_value_float(0.0, 1.0, 13, 47);
    let r1 = random_value_float(0.0, 1.0, 13, 703);
    let r2 = random_value_float(0.0, 1.0, 13, 47);
    assert!((r0 - r2).abs() <= f32::EPSILON);
    assert!((r0 - r1).abs() > 1e-4);
}

#[test]
fn zup_mat4_conjugation_matches_direct_transform_conversion() {
    let t = Vec3::new(0.25, -0.4, 1.1);
    let eul = Vec3::new(0.3, -0.5, 1.2);
    let sc = Vec3::new(0.8, 1.3, 0.6);

    let (t_direct, q_direct, s_direct) = blender_matrix_to_bevy_transform(t, eul, sc);
    let mat = zup_trs_to_mat4(t, eul, sc);
    let Some((t_mat, q_mat, s_mat)) = blender_mat4_to_bevy_trs(mat) else {
        panic!("expected non-degenerate transform");
    };

    assert!(t_direct.distance(t_mat) < 1e-6);
    assert!(s_direct.distance(s_mat) < 1e-6);
    let v_blend = Vec3::new(0.1, -0.2, 0.35);
    let v_bevy = blender_pos_to_bevy(v_blend);
    let p1 = t_direct + q_direct * (s_direct * v_bevy);
    let p2 = t_mat + q_mat * (s_mat * v_bevy);
    assert!(p1.distance(p2) < 1e-6);
}

#[test]
fn tangent_mask_preserves_other_streams_and_defaults_missing_slots_to_full() {
    let mut surface = mesh_grid(3., 1., 4, 2)
        .store_attribute(
            "point",
            AttrColumn::Float((0..8).map(|i| i as f32).collect()),
        )
        .store_attribute("override", AttrColumn::Float(vec![42.; 8]))
        .store_attribute_on(
            AttrDomainIr::Corner,
            "override",
            AttrColumn::Int((0..12).collect()),
        )
        .store_attribute_on(
            AttrDomainIr::Face,
            "unsupported",
            AttrColumn::Int(vec![4; 3]),
        )
        .store_attribute("_extrude_top", AttrColumn::Bool(vec![true; 8]));
    surface.points.face_materials = vec![2, 0, 1];
    surface.points.face_smooth = vec![true, false, true];
    for space in [CoordSpace::BevyYUp, CoordSpace::AuthoringZUp] {
        let expected = surface.triangulate_by_material(space);
        let masked = surface.triangulate_with_tangent_mask(space, &[false, true]);
        assert_eq!(masked.len(), 3);
        for (part, full) in masked.iter().zip(&expected) {
            assert_eq!(part.material_index, full.material_index);
            assert_eq!(part.positions, full.positions);
            assert_eq!(part.normals, full.normals);
            assert_eq!(part.uvs, full.uvs);
            assert_eq!(part.indices, full.indices);
            assert_eq!(part.custom_vec3_attrs, full.custom_vec3_attrs);
            assert_eq!(full.tangents.len(), full.positions.len());
            if part.material_index == 0 {
                assert_eq!(part.tangents.len(), 0);
            } else {
                assert_eq!(part.tangents, full.tangents);
            }
            assert_eq!(part.custom_vec3_attrs.len(), 3);
            let start = [4, 8, 0][usize::from(part.material_index)];
            for (name, data) in &part.custom_vec3_attrs {
                assert_eq!(data.len(), part.positions.len());
                for (i, attr) in data.iter().enumerate() {
                    let value =
                        surface
                            .points
                            .attr_on_domain(AttrDomainIr::Corner, name, start + i);
                    assert_eq!(*attr, value.as_vec3().to_array());
                }
            }
        }
    }
}
