//! Packed collection parts become geometry in the pose their drivers give them.

#![allow(clippy::float_cmp)]

use bevy_blender_nodes_core::{
    AttrColumn, GeoData, InstanceSource,
    domain::packed::{MissingPackedMesh, PackedLibrary},
};
use bevy_blender_nodes_ir::{
    AttrDomainIr, DriverExprIr, MeshIr, ObjectTransformDriverIr, PrototypeCollectionIr,
    PrototypeEntryIr, PrototypePartIr, PrototypePivotIr, ShapeKeyDriverIr, TransformChannelIr,
    pack::{AttributeFormatIr, PackedMesh, PackedMorphTarget, PackedVertexAttribute},
};
use bevy_math::Vec3;
use std::{collections::BTreeMap, sync::Arc};

/// A unit square in the XY plane whose `Tall` key moves its far side by 1 m along Y.
fn petal() -> PackedMesh {
    let attribute = |name: &str, data: [f32; 4]| PackedVertexAttribute {
        name: name.into(),
        format: AttributeFormatIr::Float32,
        data: data.into(),
    };
    PackedMesh {
        mesh_id: 7,
        name: "Petal".into(),
        positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
        normals: vec![[0., 0., 1.]; 4],
        uv0: vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
        tangents: vec![[1., 0., 0., 1.]; 4],
        colors: None,
        custom_attributes: vec![
            attribute("age", [1., 2., 3., 4.]),
            attribute("_bbn_baked_ao", [0.5; 4]),
        ],
        morph_targets: vec![PackedMorphTarget {
            name: "Tall".into(),
            position_deltas: vec![[0.; 3], [0.; 3], [0., 1., 0.], [0., 1., 0.]],
        }],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

fn reads(input: &str) -> (BTreeMap<String, String>, DriverExprIr) {
    let variables = BTreeMap::from([("v".to_owned(), input.to_owned())]);
    (variables, DriverExprIr::Var("v".into()))
}

fn transform(channel: TransformChannelIr, input: &str) -> ObjectTransformDriverIr {
    let (variables, expr) = reads(input);
    ObjectTransformDriverIr {
        channel,
        axis: 0,
        variables,
        expr,
    }
}

fn library() -> BTreeMap<String, PrototypeCollectionIr> {
    let (variables, expr) = reads("Growth");
    let part = PrototypePartIr {
        name: "Petal".into(),
        local_translation: [0., 0., 3.],
        local_rotation_euler: [0.; 3],
        local_scale: [1.; 3],
        material_index: 2,
        mesh_id: 7,
        transform_drivers: vec![
            transform(TransformChannelIr::Location, "Shift"),
            transform(TransformChannelIr::HideViewport, "Hidden"),
        ],
        shape_key_drivers: vec![ShapeKeyDriverIr {
            shape_key_name: "Tall".into(),
            variables,
            expr,
        }],
    };
    let entry = PrototypeEntryIr {
        index: 0,
        name: "Petal".into(),
        pivot: Some(PrototypePivotIr::Object),
        parts: vec![part],
    };
    BTreeMap::from([(
        "Parts".to_owned(),
        PrototypeCollectionIr {
            collection_name: "Parts".into(),
            entries: vec![entry],
            binary_pack_file: Some("prototypes.pack".into()),
        },
    )])
}

fn realized(
    geometry: GeoData,
    collections: &BTreeMap<String, PrototypeCollectionIr>,
    meshes: &BTreeMap<String, MeshIr>,
    inputs: [(&str, f32); 3],
) -> Result<GeoData, MissingPackedMesh> {
    let packed = BTreeMap::from([(7, petal())]);
    let library = PackedLibrary {
        collections,
        meshes,
        packed: &packed,
        lookup: &|name| {
            inputs
                .iter()
                .find(|(input, _)| *input == name)
                .map_or(0., |(_, value)| *value)
        },
    };
    Ok(geometry
        .unpack_instances(&library)?
        .realize_instances(collections, meshes, |_| None))
}

const OPEN: [(&str, f32); 3] = [("Shift", 10.), ("Hidden", 0.), ("Growth", 0.5)];

/// Two copies in a group, 100 m apart along Z.
fn grouped() -> GeoData {
    let mut pair = GeoData::from_collection("Parts", 1, true);
    pair.instances.push(pair.instances[0].clone());
    pair.instances[1].position_zup = Vec3::Z * 100.;
    let mut group = GeoData::from_collection("Parts", 1, true);
    group.instances[0].source = InstanceSource::InlineGeometry(Arc::new(pair));
    group
}

#[test]
fn drivers_pose_the_parts_of_nested_instances() -> Result<(), MissingPackedMesh> {
    let collections = library();
    let result = realized(grouped(), &collections, &BTreeMap::new(), OPEN)?;
    assert!(result.instances.is_empty());
    let mesh = &result.points;
    let square = [[10., 0., 3.], [11., 0., 3.], [11., 1.5, 3.], [10., 1.5, 3.]];
    let expected: Vec<Vec3> = [0., 100.]
        .iter()
        .flat_map(|z| square.map(|p| Vec3::from_array(p) + Vec3::Z * *z))
        .collect();
    assert_eq!(mesh.positions, expected);
    assert_eq!(mesh.face_corners, [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
    assert_eq!(mesh.edges.len(), 10);
    assert_eq!(mesh.material_slots, [2]);
    assert_eq!(mesh.face_materials, [0; 4]);
    assert_eq!(mesh.corner_uvs[..3], [[0., 0.], [1., 0.], [1., 1.]]);
    assert_eq!(mesh.face_smooth, [false; 4]);
    let names: Vec<_> = mesh.attributes.keys().cloned().collect();
    assert_eq!(names, [(AttrDomainIr::Point, "age".to_owned())]);
    assert!(matches!(
        mesh.attributes.values().next(),
        Some(AttrColumn::Float(ages)) if ages[..] == [1., 2., 3., 4., 1., 2., 3., 4.]
    ));
    Ok(())
}

#[test]
fn weights_stay_within_the_shape_key_range_and_hidden_parts_vanish() -> Result<(), MissingPackedMesh>
{
    let collections = library();
    let far = [("Shift", 0.), ("Hidden", 0.), ("Growth", 9.)];
    let result = realized(grouped(), &collections, &BTreeMap::new(), far)?;
    assert_eq!(result.points.positions[2], Vec3::new(1., 2., 3.));

    let hidden = [("Shift", 0.), ("Hidden", 1.), ("Growth", 0.)];
    let result = realized(grouped(), &collections, &BTreeMap::new(), hidden)?;
    assert!(result.instances.is_empty() && result.points.positions.is_empty());
    Ok(())
}

#[test]
fn original_polygons_are_used_only_for_parts_without_drivers() -> Result<(), MissingPackedMesh> {
    let quad = MeshIr {
        positions: petal().positions,
        face_offsets: vec![0, 4],
        face_corners: vec![0, 1, 2, 3],
        ..MeshIr::default()
    };
    let meshes = BTreeMap::from([("Petal".to_owned(), quad)]);
    let mut collections = library();
    let driven = realized(grouped(), &collections, &meshes, OPEN)?;
    assert_eq!(driven.points.face_count(), 4);
    assert_eq!(driven.points.positions[0].x, 10.);

    for collection in collections.values_mut() {
        let part = &mut collection.entries[0].parts[0];
        part.transform_drivers.clear();
        part.shape_key_drivers.clear();
    }
    let original = realized(grouped(), &collections, &meshes, OPEN)?;
    assert_eq!(original.points.face_offsets, [0, 4, 8]);
    Ok(())
}

#[test]
fn local_edits_turn_a_part_about_its_driven_origin() -> Result<(), MissingPackedMesh> {
    let collections = library();
    let quarter = std::f32::consts::FRAC_PI_2;
    let plain = GeoData::from_collection("Parts", 1, true);
    let turned = plain.rotate_instances(|_| true, |_| Vec3::Z * quarter, true);
    let result = realized(turned, &collections, &BTreeMap::new(), OPEN)?;
    let far = result.points.positions[1];
    assert!(far.abs_diff_eq(Vec3::new(10., 1., 3.), 1e-6), "{far:?}");
    Ok(())
}

#[test]
fn a_missing_mesh_is_an_error() {
    let mut collections = library();
    for collection in collections.values_mut() {
        collection.entries[0].parts[0].mesh_id = 8;
    }
    let result = realized(grouped(), &collections, &BTreeMap::new(), OPEN);
    assert_eq!(
        result.err().map(|e| e.to_string()),
        Some("no packed mesh 8 for `Petal`".into())
    );
}
