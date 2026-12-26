//! Material slots of meshes. Expected values come from Blender 5.2.

use bevy_blender_nodes_core::{
    AttrColumn, CoordSpace, EvaluatedCurve, GeoData, curve_to_mesh,
    domain::{
        MeshField,
        mesh_boolean::{MeshBooleanOperation, MeshBooleanParams, MeshBooleanSolver, mesh_boolean},
    },
    mesh_cube, mesh_grid, mesh_line, set_material_index,
};
use bevy_blender_nodes_ir::AttrDomainIr::{Face, Point};
use bevy_math::Vec3;

const EMPTY: u16 = 0;
const ZINC: u16 = 1;
const AMBER: u16 = 2;
const MOSS: u16 = 3;

/// Four quads in a row with these material slots and slot numbers.
fn row(slots: &[u16], numbers: [u16; 4]) -> GeoData {
    let mut row = mesh_grid(4., 1., 5, 2);
    row.points.material_slots = slots.to_vec();
    row.points.face_materials = numbers.to_vec();
    row
}

fn three() -> GeoData {
    row(&[ZINC, AMBER, MOSS], [0, 1, 2, 1])
}

/// A row whose numbers partly go past its slots.
fn beyond() -> GeoData {
    row(&[ZINC, MOSS], [5, 1, 0, 2])
}

fn bare() -> GeoData {
    row(&[], [0; 4])
}

#[track_caller]
fn check(geo: &GeoData, slots: &[u16], numbers: &[u16]) {
    assert_eq!(geo.points.material_slots, slots);
    assert_eq!(geo.points.face_materials, numbers);
}

#[test]
fn a_join_lists_each_material_once_in_the_order_of_the_meshes() {
    let join = |a: GeoData, b: GeoData| GeoData::join(&[a, b]);
    let reversed = || row(&[MOSS, AMBER], [0, 1, 1, 0]);
    check(
        &join(three(), reversed()),
        &[ZINC, AMBER, MOSS],
        &[0, 1, 2, 1, 2, 1, 1, 2],
    );
    check(
        &join(reversed(), three()),
        &[MOSS, AMBER, ZINC],
        &[0, 1, 1, 0, 2, 1, 0, 1],
    );
    // A mesh without slots brings an empty one, even when it has no faces.
    check(
        &join(three(), bare()),
        &[ZINC, AMBER, MOSS, EMPTY],
        &[0, 1, 2, 1, 3, 3, 3, 3],
    );
    let line = mesh_line(2, Vec3::ZERO, Vec3::X);
    check(
        &join(line, three()),
        &[EMPTY, ZINC, AMBER, MOSS],
        &[1, 2, 3, 2],
    );
}

#[test]
fn a_join_moves_numbers_past_the_slots_to_the_first_slot() {
    let joined = GeoData::join(&[three(), beyond()]);
    check(&joined, &[ZINC, AMBER, MOSS], &[0, 1, 2, 1, 0, 2, 0, 0]);
}

#[test]
fn a_join_keeps_the_number_of_slots_of_the_first_mesh() {
    let twice = row(&[AMBER, AMBER, ZINC], [1, 2, 0, 1]);
    let joined = GeoData::join(&[twice, row(&[AMBER], [0; 4])]);
    check(&joined, &[AMBER, ZINC, ZINC], &[0, 1, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn set_material_takes_the_first_slot_with_the_material_or_a_new_one() {
    let all = [true; 4];
    let some = [true, false, true, false];
    check(
        &three().set_material(AMBER, &all),
        &[ZINC, AMBER, MOSS],
        &[1; 4],
    );
    check(&bare().set_material(AMBER, &all), &[AMBER], &[0; 4]);
    // The faces that are left out keep a slot that shows no material.
    check(
        &bare().set_material(AMBER, &some),
        &[EMPTY, AMBER],
        &[1, 0, 1, 0],
    );
    check(
        &bare().set_material(AMBER, &[false; 4]),
        &[EMPTY, AMBER],
        &[0; 4],
    );
    check(&bare().set_material(EMPTY, &some), &[EMPTY], &[0; 4]);
}

#[test]
fn replace_material_changes_every_slot_with_it() {
    let empty_first = row(&[EMPTY, MOSS], [1, 0, 1, 0]);
    let replaced = empty_first.replace_material(Some(EMPTY), MOSS);
    check(&replaced, &[MOSS, MOSS], &[1, 0, 1, 0]);
    let unknown = three().replace_material(None, MOSS);
    check(&unknown, &[ZINC, AMBER, MOSS], &[0, 1, 2, 1]);
}

#[test]
fn material_fields_read_the_slots_of_the_mesh() {
    let mesh = beyond().points;
    let read = |field: MeshField, domain, count| -> Vec<_> {
        (0..count)
            .map(|i| field.read(&mesh, domain, i, |_| 0.))
            .collect()
    };
    let numbers = read(MeshField::MaterialIndex, Face, 4);
    let numbers: Vec<_> = numbers.iter().map(|v| v.as_i32()).collect();
    assert_eq!(numbers, [5, 1, 0, 2]);
    // The points come in pairs along the row.
    let means = read(MeshField::MaterialIndex, Point, 10);
    let means: Vec<_> = means.iter().step_by(2).map(|v| v.as_i32()).collect();
    assert_eq!(means, [5, 3, 1, 1, 2]);
    // Only faces with a slot of their own are selected, not those that show the last slot.
    let moss = read(MeshField::MaterialSelection(MOSS.into()), Face, 4);
    let moss: Vec<_> = moss.iter().map(|v| v.as_bool()).collect();
    assert_eq!(moss, [false, true, false, false]);
}

#[test]
fn faces_past_the_last_slot_show_the_last_material() {
    let shown = |geo: &GeoData| -> Vec<u16> {
        let parts = geo.triangulate_by_material(CoordSpace::BevyYUp);
        parts.iter().map(|part| part.material_index).collect()
    };
    assert_eq!(shown(&beyond()), [ZINC, MOSS]);
    assert_eq!(shown(&row(&[], [2; 4])), [EMPTY]);
    // Set Material Index alone does not give a mesh a material.
    let cube = set_material_index(mesh_cube(Vec3::ONE, 2, 2, 2), |_| true, |face| face as u16);
    assert_eq!(shown(&cube), [EMPTY]);
}

#[test]
fn the_material_index_attribute_holds_the_slot_numbers() {
    let stored = three().store_attribute_on(
        Face,
        "material_index",
        AttrColumn::Int(vec![0, 1, -3, 70_000]),
    );
    check(&stored, &[ZINC, AMBER, MOSS], &[0, 1, 0, 32_767]);
    assert!(stored.points.attributes.is_empty());
}

#[test]
fn some_nodes_make_a_mesh_without_slots() {
    check(&three().bounding_box().0, &[], &[0; 6]);
    let copies = three().duplicate_elements(Face, None, |_, face| (face % 2 == 0).then_some(2));
    check(&copies, &[], &[0, 0, 2, 2]);
}

#[test]
fn mesh_boolean_leaves_out_the_empty_slots_of_a_union() {
    let mut first = mesh_cube(Vec3::ONE, 2, 2, 2);
    first.points.material_slots = vec![EMPTY, MOSS];
    first.points.face_materials = vec![1, 0, 1, 0, 1, 0];
    let mut second =
        mesh_cube(Vec3::ONE, 2, 2, 2).transform_geometry(Vec3::splat(0.4), Vec3::ZERO, Vec3::ONE);
    second.points.material_slots.clear();
    for (solver, numbered) in [
        // The Float solver finds the new slot of each face, the other ones keep the number.
        (MeshBooleanSolver::Float, 0),
        (MeshBooleanSolver::Exact, 3),
        (MeshBooleanSolver::Manifold, 3),
    ] {
        let params = MeshBooleanParams {
            operation: MeshBooleanOperation::Union,
            solver,
            self_intersection: false,
            hole_tolerant: false,
            intersecting_edges: None,
        };
        let union = mesh_boolean(None, &[&first, &second], &params);
        assert_eq!(union.points.material_slots, [MOSS]);
        let numbers = &union.points.face_materials;
        assert_eq!(numbers.len(), 12);
        assert_eq!(
            numbers.iter().filter(|&&number| number == 1).count(),
            numbered
        );
    }
}

#[test]
fn a_mesh_from_a_curve_has_the_materials_of_the_curve() {
    let line = || EvaluatedCurve::line(Vec3::ZERO, Vec3::Z);
    let profile = EvaluatedCurve::circle(4, 1.);
    let amber = GeoData::from_curves(line().into()).set_material(AMBER, &[]);
    let swept = |geo: &GeoData| {
        let curves = geo.curves.as_ref().unwrap_or_else(|| panic!("no curves"));
        curve_to_mesh(curves, Some(&profile), &[], false)
    };
    check(&swept(&amber), &[AMBER], &[0; 4]);
    // Joined curves have the materials of the first one.
    let plain = GeoData::from_curves(line().into());
    let joined = GeoData::join(&[amber.clone(), plain.clone()]);
    check(&swept(&joined), &[AMBER], &[0; 8]);
    let joined = GeoData::join(&[plain, amber]);
    check(&swept(&joined), &[], &[0; 8]);
}
