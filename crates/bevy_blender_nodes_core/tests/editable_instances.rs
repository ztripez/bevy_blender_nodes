//! Converting packed geometry for field evaluation must preserve its instance hierarchy.

use bevy_blender_nodes_core::{AttrColumn, GeoData, InstanceSource, PlacedInstance, mesh_line};
use bevy_blender_nodes_ir::{
    AttrDomainIr, AttributeValuesIr, MeshIr, NamedAttributeIr, PrototypeCollectionIr,
    PrototypeEntryIr, PrototypePartIr, PrototypePivotIr,
};
use bevy_math::Vec3;
use std::{collections::BTreeMap, f32::consts::FRAC_PI_2, sync::Arc};

fn object(index: u32, origin: [f32; 3]) -> PrototypeEntryIr {
    PrototypeEntryIr {
        index,
        name: "Shelf".into(),
        pivot: Some(PrototypePivotIr::Object),
        parts: vec![PrototypePartIr {
            name: "Shelf".into(),
            local_translation: origin,
            local_rotation_euler: [0., 0., FRAC_PI_2],
            local_scale: [2., 1., 1.],
            material_index: 0,
            mesh_id: 0,
            transform_drivers: vec![],
            shape_key_drivers: vec![],
        }],
    }
}

fn library() -> (
    BTreeMap<String, PrototypeCollectionIr>,
    BTreeMap<String, MeshIr>,
) {
    // Blender allows an object and a collection to have the same name.
    let parent = PrototypeCollectionIr {
        collection_name: "Rack".into(),
        entries: vec![
            PrototypeEntryIr {
                index: 0,
                name: "Shelf".into(),
                pivot: Some(PrototypePivotIr::Collection([0., 1., 3.])),
                parts: vec![],
            },
            object(1, [1., 2., 0.]),
        ],
        binary_pack_file: None,
    };
    let child = PrototypeCollectionIr {
        collection_name: "Shelf".into(),
        entries: vec![object(0, [0., 2., 0.])],
        binary_pack_file: None,
    };
    let mesh = MeshIr {
        name: "Shelf".into(),
        positions: vec![[0., 0., 0.], [1., 0., 0.]],
        edges: vec![[0, 1]],
        attributes: vec![NamedAttributeIr {
            domain: AttrDomainIr::Point,
            name: "tag".into(),
            values: AttributeValuesIr::Int(vec![4, 7]),
        }],
        ..MeshIr::default()
    };
    (
        BTreeMap::from([("Rack".into(), parent), ("Shelf".into(), child)]),
        BTreeMap::from([("Shelf".into(), mesh)]),
    )
}

fn inline(instance: &PlacedInstance) -> &Arc<GeoData> {
    let InstanceSource::InlineGeometry(geometry) = &instance.source else {
        panic!("source was not converted")
    };
    geometry
}

#[test]
fn editable_static_sources_keep_frames_attributes_and_shared_references() {
    let (collections, meshes) = library();
    let children = GeoData::from_collection("Rack", 2, true)
        .translate_instances(|_| true, |_| Vec3::X, true)
        .rotate_instances(|i| i == 1, |_| Vec3::Z * FRAC_PI_2, true)
        .scale_instances(|_| true, |_| Vec3::splat(1.5));
    let sites =
        mesh_line(2, Vec3::Y, 8. * Vec3::X).store_attribute("site", AttrColumn::Int(vec![10, 11]));
    let scene = sites.instance_on_points(
        Some(&children),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::Z * FRAC_PI_2,
        |_, _| Vec3::splat(2.),
    );
    let expected = scene.realize_instances(&collections, &meshes, |_| None);
    let editable = scene.editable_instances(&collections, &meshes);
    assert_eq!(editable.instances.len(), 2);
    assert!(Arc::ptr_eq(
        inline(&editable.instances[0]),
        inline(&editable.instances[1])
    ));
    let refs = &inline(&editable.instances[0]).instances;
    assert_eq!(refs.len(), 2);
    for (i, instance) in refs.iter().enumerate() {
        let origin = children.instances[i].origin_zup(&collections);
        assert!(instance.position_zup.distance(origin) < 1e-6);
    }
    let nested = &inline(&refs[0]).instances;
    assert_eq!(nested.len(), 1);
    assert!(Arc::ptr_eq(inline(&nested[0]), inline(&refs[1])));
    let actual = editable.realize_inline_instances();
    assert_eq!(actual.points.len(), 8);
    assert_eq!(actual.points.attributes, expected.points.attributes);
    assert_eq!(actual.points.edges, expected.points.edges);
    for (a, b) in actual
        .points
        .positions
        .iter()
        .zip(&expected.points.positions)
    {
        assert!(a.distance(*b) < 1e-5, "{a:?} vs {b:?}");
    }
}

#[test]
fn sort_operates_on_local_source_fields_once_per_shared_object() {
    let (collections, meshes) = library();
    let prototypes = GeoData::from_collection("Rack", 2, true);
    let picked = mesh_line(2, Vec3::ZERO, Vec3::X * 5.)
        .instance_on_points(
            Some(&prototypes),
            |_, _| true,
            true,
            |_, _| 1,
            |_, _| Vec3::Z * FRAC_PI_2,
            |_, _| Vec3::splat(2.),
        )
        .translate_instances(|i| i == 1, |_| Vec3::X, true);
    let expected = picked.realize_instances(&collections, &meshes, |_| None);
    let converted = picked.editable_instances(&collections, &meshes);
    let calls = std::cell::Cell::new(0);
    let sorted = converted.sort_elements(AttrDomainIr::Point, |g, i| {
        calls.set(calls.get() + 1);
        Some((0, -g.points.positions[i].x))
    });
    assert_eq!(calls.get(), 2);
    assert!(Arc::ptr_eq(
        inline(&sorted.instances[0]),
        inline(&sorted.instances[1])
    ));
    let actual = sorted.realize_inline_instances();
    assert_eq!(actual.points.edges, [[1, 0], [3, 2]]);
    assert_eq!(
        [0, 1, 2, 3].map(|i| actual.points.attr_i32("tag", i)),
        [7, 4, 7, 4]
    );
    for (i, &source) in [1, 0, 3, 2].iter().enumerate() {
        assert!(actual.points.positions[i].distance(expected.points.positions[source]) < 1e-5);
    }
}

#[test]
fn missing_sources_remain_packed_for_direct_callers() {
    let (collections, _) = library();
    let geometry = GeoData::from_collection("Rack", 2, true);
    let converted = geometry.editable_instances(&collections, &BTreeMap::new());
    assert!(matches!(
        converted.instances[1].source,
        InstanceSource::CollectionEntry { .. }
    ));
    assert_eq!(converted.instances[1].position_zup, Vec3::ZERO);
    let untouched = geometry.editable_instances(&BTreeMap::new(), &BTreeMap::new());
    assert_eq!(untouched.instances.len(), 2);
    assert_eq!(untouched.instances[0].position_zup, Vec3::ZERO);
}
