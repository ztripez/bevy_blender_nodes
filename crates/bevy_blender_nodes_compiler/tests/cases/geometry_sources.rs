//! Real Blender identifiers, typed function inputs and instance boundaries.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{analyze_project, eval_full_geometry};
use bevy_blender_nodes_core::{AttrColumn, GeoData, InstanceSource};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, ProjectIr, SocketValue};
use bevy_math::Vec3;
use std::collections::BTreeMap;
use std::sync::Arc;

#[test]
fn boxes_skip_instance_origins_and_remain_shared() {
    let source = Arc::new(GeoData::from_point_fields(1, |_, _| (Vec3::X, 0.25)));
    let mut group = GeoData::geometry_to_instances([source.clone(), source.clone()]);
    group.instances[1].position_zup = Vec3::splat(100.);
    assert_eq!(group.bounds(true), None);
    assert_eq!(source.bounds(false), Some((Vec3::X, Vec3::X)));
    let (boxes, min, max) = group.bounding_box_with_radius(true);
    assert!(boxes.points.is_empty());
    assert_eq!((min, max), (Vec3::ZERO, Vec3::ZERO));
    let [a, b] = boxes.instances.as_slice() else {
        panic!("expected two boxes")
    };
    assert_eq!(b.position_zup, Vec3::splat(100.));
    let (InstanceSource::InlineGeometry(first), InstanceSource::InlineGeometry(second)) =
        (&a.source, &b.source)
    else {
        panic!("expected inline references")
    };
    assert!(Arc::ptr_eq(first, second));
    assert_eq!(
        first.bounds(false),
        Some((Vec3::X - Vec3::splat(0.25), Vec3::X + Vec3::splat(0.25)))
    );
}

#[test]
fn wildcard_filters_named_attributes_recursively() {
    let mut source = GeoData::from_point_fields(1, |_, _| (Vec3::ZERO, 0.25));
    for name in [
        "temp_left_x",
        "temp_right_x",
        "temp_left_y",
        "_cap_2_hidden",
    ] {
        source = source.store_attribute(name, AttrColumn::Int(vec![4]));
    }
    let source = source.remove_attribute("temp_*_x");
    assert_eq!(source.points.attributes.len(), 4);
    let nested = GeoData::geometry_to_instances([Arc::new(source)])
        .remove_attribute_pattern("temp_*_x", true);
    let InstanceSource::InlineGeometry(child) = &nested.instances[0].source else {
        panic!()
    };
    assert_eq!(child.points.attributes.len(), 2);
    let cleared = (**child).clone().remove_attribute_pattern("*", true);
    assert!(
        cleared
            .points
            .attributes
            .contains_key(&(AttrDomainIr::Point, "_cap_2_hidden".into()))
    );
    assert_eq!(cleared.points.attributes.len(), 1);
}

fn cloud_box_value_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    use SocketValue::{Bool, Float, Int, Vec4};
    let color = || sock("Color", "NodeSocketColor", Some(Vec4([0.8; 4])));
    let count = |name| sock(name, "NodeSocketInt", Some(Int(1)));
    let radius = || sock("Use Radius", "NodeSocketBool", Some(Bool(false)));
    vec![
        node(
            "Count",
            "FunctionNodeInputInt",
            &[("integer", Int(2))],
            vec![],
            vec![count("Integer")],
        ),
        node(
            "Padding",
            "FunctionNodeInputBool",
            &[("boolean", Bool(true))],
            vec![],
            vec![radius()],
        ),
        node(
            "Color",
            "FunctionNodeInputColor",
            &[("value", Vec4([-1., 0.25, 4., 1.]))],
            vec![],
            vec![color()],
        ),
        node(
            "Power",
            "ShaderNodeValue",
            &[],
            vec![],
            vec![sock("Value", "NodeSocketFloat", Some(Float(0.5)))],
        ),
        node(
            "Gamma",
            "ShaderNodeGamma",
            &[],
            vec![color(), sock("Gamma", "NodeSocketFloat", None)],
            vec![color()],
        ),
    ]
}

fn cloud_box_geometry_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    use SocketValue::{Bool, Float, Int, Str};
    let geo = |name| sock(name, "NodeSocketGeometry", None);
    let count = |name| sock(name, "NodeSocketInt", Some(Int(1)));
    let radius = || sock("Use Radius", "NodeSocketBool", Some(Bool(false)));
    vec![
        node(
            "Points",
            "GeometryNodePoints",
            &[],
            vec![
                count("Count"),
                sock("Position", "NodeSocketVector", None),
                sock("Radius", "NodeSocketFloat", Some(Float(0.25))),
            ],
            vec![geo("Points")],
        ),
        node(
            "Box",
            "GeometryNodeBoundBox",
            &[],
            vec![geo("Geometry"), radius()],
            vec![geo("Bounding Box")],
        ),
        node(
            "Remove",
            "GeometryNodeRemoveAttribute",
            &[],
            vec![
                geo("Geometry"),
                sock(
                    "Pattern Mode",
                    "NodeSocketMenu",
                    Some(Str("Wildcard".into())),
                ),
                sock("Name", "NodeSocketString", Some(Str("tmp*".into()))),
            ],
            vec![geo("Geometry")],
        ),
        node(
            "Wrap",
            "GeometryNodeGeometryToInstance",
            &[],
            vec![geo("Geometry")],
            vec![geo("Instances")],
        ),
        node(
            "Output",
            "NodeGroupOutput",
            &[],
            vec![geo("Geometry")],
            vec![],
        ),
    ]
}

fn cloud_box_tree() -> GeoTreeIr {
    let mut nodes = cloud_box_value_nodes();
    nodes.extend(cloud_box_geometry_nodes());
    GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("Count", "Integer", "Points", "Count", 0),
            link("Color", "Color", "Gamma", "Color", 0),
            link("Power", "Value", "Gamma", "Gamma", 0),
            link("Gamma", "Color", "Points", "Position", 0),
            link("Padding", "Use Radius", "Box", "Use Radius", 0),
            link("Points", "Points", "Box", "Geometry", 0),
            link("Box", "Bounding Box", "Remove", "Geometry", 0),
            link("Points", "Points", "Wrap", "Geometry", 1),
            link("Remove", "Geometry", "Wrap", "Geometry", 0),
            link("Wrap", "Instances", "Output", "Geometry", 0),
        ],
    }
}

#[test]
fn typed_inputs_feed_gamma_cloud_box_and_instance() {
    use SocketValue::Str;
    let mut project = ProjectIr::new("CloudBox", "Root");
    let mut tree = cloud_box_tree();
    project.geo_trees.insert(tree.name.clone(), tree.clone());
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let result = eval_full_geometry(&bundle, &BTreeMap::default());
    assert_eq!(result.instances.len(), 2);
    let InstanceSource::InlineGeometry(first) = &result.instances[0].source else {
        panic!()
    };
    let InstanceSource::InlineGeometry(second) = &result.instances[1].source else {
        panic!()
    };
    assert_eq!(first.points.len(), 8);
    assert_eq!(second.points.len(), 2);
    let center = Vec3::new(-1., 0.5, 2.);
    assert_eq!(
        first.bounds(false),
        Some((center - Vec3::splat(0.25), center + Vec3::splat(0.25)))
    );
    tree.nodes
        .iter_mut()
        .find(|n| n.name == "Remove")
        .unwrap_or_else(|| panic!("missing Remove node"))
        .inputs[2]
        .default_value = Some(Str("bad**".into()));
    project.geo_trees.insert(tree.name.clone(), tree);
    assert!(analyze_project(&project).report.has_errors());
}

#[test]
fn instance_fields_and_selected_point_radii_use_local_domains() {
    use bevy_blender_nodes_core::AttrValue;
    let mut group = GeoData::geometry_to_instances((0..4).map(|_| Arc::default()));
    for (i, instance) in group.instances.iter_mut().enumerate() {
        instance.position_zup = Vec3::X * (i as f32);
        instance.scale_zup = Vec3::new(-1., 2., 3.);
        instance
            .attributes
            .insert("id".into(), AttrValue::Int(i as i32 + 10));
    }
    group.instances[3]
        .attributes
        .insert("last".into(), AttrValue::Bool(true));
    let cloud = group.instances_to_points(|g, i| {
        let inst = &g.instances[i];
        let (rotation, scale) = inst.rotation_scale_zup(&BTreeMap::default());
        assert_eq!(scale, Vec3::new(-1., -2., -3.));
        assert!((rotation * Vec3::Y + Vec3::Y).length() < 1e-6);
        (i % 2 == 1).then_some((inst.position_zup, 0.5))
    });
    let updated = cloud
        .set_point_radius(|g, i| (i == 1).then(|| g.domain_radius(AttrDomainIr::Point, 0) * 2.));
    assert_eq!(updated.points.positions, [Vec3::X, 3. * Vec3::X]);
    assert_eq!(updated.points.radii, [0.5, 1.]);
    assert_eq!(updated.points.attr_i32("id", 0), 11);
    assert_eq!(updated.points.attr_i32("id", 1), 13);
    assert!(!updated.points.attr_bool("last", 0));
    assert!(updated.points.attr_bool("last", 1));
}
