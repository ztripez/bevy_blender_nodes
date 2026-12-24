//! Test the hierarchy itself independently of the exporter and generated plugins.

use bevy_blender_nodes_core::{
    AttrColumn, AttrValue, GeoData, InstanceSource, PlacedInstance, mesh_cube, mesh_line,
    mesh_to_points,
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use std::{cell::RefCell, collections::BTreeMap, f32::consts::FRAC_PI_2, sync::Arc};

fn place(sites: &GeoData, prototype: &GeoData) -> GeoData {
    sites.instance_on_points(
        Some(prototype),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::ONE,
    )
}

#[test]
fn depth_is_evaluated_once_per_parent_and_existing_instances_come_first() {
    let vertex = mesh_line(1, Vec3::Z, Vec3::ZERO);
    let children =
        mesh_line(2, Vec3::Y, Vec3::Y).store_attribute("piece", AttrColumn::Int(vec![4, 5]));
    let parents = mesh_line(4, Vec3::ZERO, Vec3::X)
        .store_attribute("site", AttrColumn::Int(vec![7, 8, 9, 10]))
        .store_attribute("piece", AttrColumn::Int(vec![-1; 4]));
    let base = place(&parents, &place(&children, &vertex));
    let calls = RefCell::new(Vec::new());
    let result = base
        .clone()
        .realize_instances(&BTreeMap::new(), &BTreeMap::new(), |i| {
            calls.borrow_mut().push(i);
            [Some(-1), Some(1), Some(0), None][i]
        });
    assert_eq!(calls.into_inner(), [0, 1, 2, 3]);
    let ids: Vec<_> = result
        .instances
        .iter()
        .map(|instance| {
            (
                instance.attributes["site"].as_i32(),
                instance.attributes["piece"].as_i32(),
            )
        })
        .collect();
    assert_eq!(ids, [(7, -1), (9, -1), (8, 4), (8, 5)]);
    assert_eq!(result.instances[3].position_zup, Vec3::new(1., 2., 0.));
    assert_eq!(
        result.points.positions,
        [Vec3::new(3., 1., 1.), Vec3::new(3., 2., 1.)]
    );
    assert_eq!(result.points.attr_i32("site", 0), 10);
    assert_eq!(result.points.attr_i32("piece", 1), 5);
    assert_eq!(base.instances.len(), 4);
}

#[test]
fn a_transformed_pick_consumes_no_extra_depth_and_scales_in_the_parent_frame() {
    let vertex = mesh_line(1, Vec3::X, Vec3::ZERO);
    let rotated = place(&mesh_line(1, Vec3::X, Vec3::ZERO), &vertex).rotate_instances(
        |_| true,
        |_| Vec3::Z * FRAC_PI_2,
        true,
    );
    let picked = mesh_line(1, Vec3::Y, Vec3::ZERO).instance_on_points(
        Some(&rotated),
        |_, _| true,
        true,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::new(2., 3., 4.),
    );
    let result = picked.realize_instances(&BTreeMap::new(), &BTreeMap::new(), |_| Some(1));
    assert!(result.instances.is_empty());
    assert_eq!(result.points.len(), 1);
    assert!(result.points.positions[0].distance(Vec3::new(2., 4., 0.)) < 1e-5);
}

#[test]
fn empty_references_disappear_and_base_geometry_keeps_point_radii() {
    let sites = mesh_line(1, Vec3::X, Vec3::ZERO);
    let mut scene = mesh_to_points(&sites, AttrDomainIr::Point, 0.25);
    let child = mesh_to_points(&sites, AttrDomainIr::Point, 0.5);
    scene
        .instances
        .extend(place(&sites, &GeoData::default()).instances);
    scene.instances.extend(place(&sites, &child).instances);
    let result = scene.realize_inline_instances();
    assert!(result.instances.is_empty());
    assert_eq!(result.points.positions, [Vec3::X, 2. * Vec3::X]);
    assert_eq!(result.points.radii, [0.25, 0.5]);
}

#[test]
fn child_attributes_override_the_parent_only_on_that_child() {
    let site = mesh_line(1, Vec3::ZERO, Vec3::ZERO);
    let first = site
        .clone()
        .store_attribute("piece", AttrColumn::Int(vec![3]));
    let children = GeoData::join(&[place(&site, &first), place(&site, &site)]);
    let parent = site.store_attribute("piece", AttrColumn::Int(vec![7]));
    let result = place(&parent, &children).realize_inline_instances();
    assert_eq!(result.points.attr_i32("piece", 0), 3);
    assert_eq!(result.points.attr_i32("piece", 1), 7);
}

/// Realizing copies shared points and faces straight into the result. It must give exactly what
/// moving a copy of each child and joining the copies gives.
#[test]
fn placing_while_joining_equals_joining_moved_copies() {
    let line = mesh_line(3, Vec3::X, Vec3::new(0.3, 0.1, -0.2));
    let mut cube = mesh_cube(Vec3::new(1., 2., 3.), 2, 3, 2)
        .store_attribute_on(AttrDomainIr::Face, "f", AttrColumn::Int((0..16).collect()))
        .store_attribute("own", AttrColumn::Float(vec![0.5; 28]));
    cube.points.face_smooth = (0..cube.points.face_count()).map(|f| f % 3 == 0).collect();
    cube.points.face_materials = vec![2; cube.points.face_count()];
    let mut painted = mesh_cube(Vec3::ONE, 2, 2, 2);
    painted.points.corner_uvs = vec![[0.25, 0.75]; painted.points.face_corners.len()];
    let cloud = mesh_to_points(&line, AttrDomainIr::Point, 0.25);
    let mixed = GeoData::join(&[&cube, &cloud]);
    let children = [line, cube, cloud, painted, mixed, GeoData::default()].map(Arc::new);

    for count in 0..14 {
        let instances: Vec<PlacedInstance> = (0..count)
            .map(|i| {
                let v = i as f32;
                let mut attributes = BTreeMap::from([("own".to_owned(), AttrValue::Float(v))]);
                if i % 2 == 0 {
                    attributes.insert("tint".to_owned(), AttrValue::Color([v, 0., 1., 0.5]));
                }
                PlacedInstance {
                    position_zup: Vec3::new(v, -0.7 * v, 0.1),
                    rotation_euler_zup: Vec3::new(0.3 * v, 0.2, -1.1 * v),
                    scale_zup: Vec3::new(1. + 0.1 * v, 0.9, if i % 5 == 4 { -1.3 } else { 1.3 }),
                    source: InstanceSource::InlineGeometry(Arc::clone(
                        &children[i % children.len()],
                    )),
                    attributes,
                }
            })
            .collect();
        let moved: Vec<GeoData> = instances
            .iter()
            .map(|instance| {
                let InstanceSource::InlineGeometry(child) = &instance.source else {
                    unreachable!("every instance holds its geometry");
                };
                let mut child = GeoData::clone(child);
                for (name, value) in &instance.attributes {
                    let AttrValue::Float(own) = *value else {
                        continue;
                    };
                    for table in [Some(&mut child.points), child.point_cloud.as_deref_mut()]
                        .into_iter()
                        .flatten()
                    {
                        let n = table.len();
                        if n > 0 {
                            table
                                .attributes
                                .entry((AttrDomainIr::Point, name.clone()))
                                .or_insert_with(|| AttrColumn::Float(vec![own; n]));
                        }
                    }
                }
                if let Some(AttrValue::Color(tint)) = instance.attributes.get("tint") {
                    for table in [Some(&mut child.points), child.point_cloud.as_deref_mut()]
                        .into_iter()
                        .flatten()
                        .filter(|table| !table.is_empty())
                    {
                        let column = AttrColumn::Color(vec![*tint; table.len()]);
                        table
                            .attributes
                            .insert((AttrDomainIr::Point, "tint".to_owned()), column);
                    }
                }
                child.transform_geometry(
                    instance.position_zup,
                    instance.rotation_euler_zup,
                    instance.scale_zup,
                )
            })
            .collect();
        let expected = GeoData::join(&moved);
        let actual = GeoData {
            instances,
            ..GeoData::default()
        }
        .realize_inline_instances();
        assert_eq!(
            format!("{actual:?}"),
            format!("{expected:?}"),
            "{count} instances"
        );
    }
}
