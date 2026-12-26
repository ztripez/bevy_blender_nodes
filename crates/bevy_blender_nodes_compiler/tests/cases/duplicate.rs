//! Blender 5.3 Duplicate Elements comparisons, including a sparse selection.

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
    eval_regions,
};
use bevy_blender_nodes_core::{
    AttrColumn, AttrValue, EvaluatedCurve, GeoData, InstanceSource, curve_to_mesh, curve_to_points,
};
use bevy_blender_nodes_ir::{
    AttrDomainIr as Domain, AttributeValuesIr as Values, GeoTreeIr, MeshIr, NamedAttributeIr,
    ProjectIr, SocketValue,
};
use bevy_math::Vec3;
use std::sync::Arc;

fn sites() -> MeshIr {
    let attr = |name: &str, domain, values| NamedAttributeIr {
        name: name.into(),
        domain,
        values,
    };
    MeshIr {
        positions: (0..6).map(|i| [i as f32, 0., 0.]).collect(),
        edges: vec![[0, 2], [0, 1], [1, 2], [3, 5], [3, 4], [4, 5]],
        face_offsets: vec![0, 3, 6],
        face_corners: vec![0, 1, 2, 3, 4, 5],
        face_materials: vec![1, 2],
        shade_smooth: vec![true, false],
        corner_uvs: (0..6).map(|i| [i as f32, 1.]).collect(),
        attributes: vec![
            attr("id", Domain::Point, Values::Int(vec![5, 8, 20, 3, -4, -1])),
            attr("site", Domain::Point, Values::Int((100..106).collect())),
            attr("n", Domain::Point, Values::Int(vec![2, 13, 0, 1, 3, -1])),
            attr(
                "keep",
                Domain::Point,
                Values::Bool(vec![true, false, true, false, true, true]),
            ),
            attr("edge", Domain::Edge, Values::Int((10..16).collect())),
            attr("corner", Domain::Corner, Values::Int((50..56).collect())),
        ],
        ..MeshIr::default()
    }
}

fn project(domain: &str) -> ProjectIr {
    let mut project = ProjectIr::new("SiteCopies", "Placement");
    project.input_mesh = Some(sites());
    let geometry = || sock("Geometry", "NodeSocketGeometry", None);
    let int = |name| sock(name, "NodeSocketInt", Some(SocketValue::Int(1)));
    let name = |value: &str| {
        sock(
            "Name",
            "NodeSocketString",
            Some(SocketValue::Str(value.into())),
        )
    };
    let data_type = |ty: &str| [("data_type", SocketValue::Str(ty.into()))];
    let read = |key, ty, kind| {
        node(
            key,
            "GeometryNodeInputNamedAttribute",
            &data_type(ty),
            vec![name(key)],
            vec![sock("Attribute", kind, None)],
        )
    };
    let store = |key| {
        node(
            key,
            "GeometryNodeStoreNamedAttribute",
            &data_type("INT"),
            vec![geometry(), name(key), int("Value")],
            vec![geometry()],
        )
    };
    let mut member = int("Duplicate Index");
    member.name = "Translated label".into();
    let tree = GeoTreeIr {
        name: "Placement".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("Input", "NodeGroupInput", &[], vec![], vec![geometry()]),
            read("keep", "BOOLEAN", "NodeSocketBool"),
            read("n", "INT", "NodeSocketInt"),
            node(
                "Copies",
                "GeometryNodeDuplicateElements",
                &[("domain", SocketValue::Str(domain.into()))],
                vec![
                    geometry(),
                    sock("Selection", "NodeSocketBool", None),
                    int("Amount"),
                ],
                vec![geometry(), member],
            ),
            node("ID", "GeometryNodeInputID", &[], vec![], vec![int("ID")]),
            store("member"),
            store("slot"),
            node("Output", "NodeGroupOutput", &[], vec![geometry()], vec![]),
        ],
        links: vec![
            link("Input", "Geometry", "Copies", "Geometry", 0),
            link("keep", "Attribute", "Copies", "Selection", 0),
            link("n", "Attribute", "Copies", "Amount", 0),
            link("Copies", "Geometry", "member", "Geometry", 0),
            link("Copies", "Duplicate Index", "member", "Value", 0),
            link("member", "Geometry", "slot", "Geometry", 0),
            link("ID", "ID", "slot", "Value", 0),
            link("slot", "Geometry", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

fn integers(g: &GeoData, domain: Domain, name: &str, expected: &[i32]) {
    assert_eq!(
        g.points.attributes.get(&(domain, name.into())),
        Some(&AttrColumn::Int(expected.into())),
        "{name}",
    );
}

#[test]
fn linked_selection_amount_and_duplicate_index_match_blender() -> Result<()> {
    let input = project("POINT");
    let bundle = analyze_project(&input);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&input);
    let mut cache = RegionCache::default();
    eval_regions(&bundle, &mut cache, &params);
    for copies in [
        eval_full_geometry(&bundle, &params),
        eval_regions(&bundle, &mut cache, &params),
    ] {
        assert_eq!(
            copies.points.positions,
            [0., 0., 4., 4., 4.].map(|x| Vec3::X * x)
        );
        assert!(copies.points.edges.is_empty() && copies.points.face_corners.is_empty());
        integers(&copies, Domain::Point, "member", &[0, 1, 0, 1, 2]);
        integers(&copies, Domain::Point, "site", &[100, 100, 104, 104, 104]);
        for name in ["id", "slot"] {
            integers(
                &copies,
                Domain::Point,
                name,
                &[5, -604_958, 20, 1_743_257_289, 1_857_703_428],
            );
        }
    }
    let files = generate_plugin(&bundle, "test_site_copies", None, None)?;
    assert_eq!(files.lib_rs.matches(".duplicate_elements(").count(), 1);
    assert!(files.lib_rs.contains(".element_id("));
    Ok(())
}

#[test]
fn point_fields_control_edge_copies_and_endpoint_indices_follow_each_copy() {
    let mut input = project("EDGE");
    let attr = |name: &str, values| NamedAttributeIr {
        name: name.into(),
        domain: Domain::Point,
        values,
    };
    input.input_mesh = Some(MeshIr {
        positions: vec![[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]],
        edges: vec![[0, 1], [1, 2]],
        attributes: vec![
            attr("keep", Values::Bool(vec![true, true, false])),
            attr("n", Values::Int(vec![1, 3, 5])),
        ],
        ..MeshIr::default()
    });
    let bundle = analyze_project(&input);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&input);
    let mut cache = RegionCache::default();
    eval_regions(&bundle, &mut cache, &params);
    for copies in [
        eval_full_geometry(&bundle, &params),
        eval_regions(&bundle, &mut cache, &params),
    ] {
        assert_eq!(copies.points.edges, [[0, 1], [2, 3]]);
        integers(&copies, Domain::Point, "member", &[0, 0, 1, 1]);
    }
}

#[test]
fn mesh_copies_are_disconnected_and_gather_topology_attributes() {
    let mesh = GeoData::from_mesh_ir(&sites());
    let faces = mesh
        .clone()
        .duplicate_elements(Domain::Face, Some("k"), |_, i| (i == 1).then_some(2));
    assert_eq!(faces.points.face_offsets, [0, 3, 6]);
    assert_eq!(faces.points.face_corners, [0, 1, 2, 3, 4, 5]);
    assert_eq!(
        faces.points.edges,
        [[0, 1], [1, 2], [2, 0], [3, 4], [4, 5], [5, 3]]
    );
    assert_eq!(faces.points.face_materials, [2, 2]);
    assert_eq!(faces.points.face_smooth, [false, false]);
    assert_eq!(
        faces.points.corner_uvs,
        mesh.points.corner_uvs[3..].repeat(2)
    );
    integers(&faces, Domain::Edge, "edge", &[14, 15, 13, 14, 15, 13]);
    integers(&faces, Domain::Corner, "corner", &[53, 54, 55, 53, 54, 55]);
    integers(&faces, Domain::Face, "k", &[0, 1]);
    integers(
        &faces,
        Domain::Point,
        "id",
        &[3, -4, -1, -1_304_382_231, 402_250_949, 2_128_903_035],
    );

    let edges = mesh.duplicate_elements(Domain::Edge, Some("k"), |_, i| (i == 1).then_some(2));
    assert_eq!(edges.points.edges, [[0, 1], [2, 3]]);
    assert_eq!(edges.points.face_count(), 0);
    integers(&edges, Domain::Edge, "edge", &[11, 11]);
    integers(&edges, Domain::Edge, "k", &[0, 1]);
    integers(
        &edges,
        Domain::Point,
        "id",
        &[5, 8, -604_958, 1_576_913_366],
    );
}

#[test]
fn cloud_and_mesh_evaluate_independent_indices_and_preserve_missing_ids() {
    let mut mesh = GeoData::from_mesh_ir(&sites()).remove_attribute("id");
    let mut cloud = mesh.points.clone();
    cloud.is_point_cloud = true;
    cloud.radii = vec![0.25; 6];
    mesh.point_cloud = Some(Box::new(cloud));
    let copies = mesh.duplicate_elements(Domain::Point, None, |g, i| {
        (i == 0).then_some(if g.points.is_point_cloud { 3 } else { 2 })
    });
    assert_eq!(copies.points.len(), 2);
    assert_eq!(copies.element_id(Domain::Point, 1), 1);
    let Some(cloud) = copies.cloud_points() else {
        panic!("missing cloud")
    };
    assert_eq!(cloud.radii, [0.25; 3]);
    assert!(!cloud.attributes.contains_key(&(Domain::Point, "id".into())));
}

#[test]
fn instance_copies_keep_references_and_reset_ids() {
    let mut input = GeoData::from_collection("Parts", 2, true);
    input.instances[1].position_zup = Vec3::Y;
    input.instances[1]
        .attributes
        .insert("id".into(), AttrValue::Int(81));
    input.instances[1]
        .attributes
        .insert("key".into(), AttrValue::Int(9));
    let copies =
        input.duplicate_elements(Domain::Instance, Some("k"), |_, i| (i == 1).then_some(2));
    assert_eq!(copies.instances.len(), 2);
    for (i, instance) in copies.instances.iter().enumerate() {
        assert_eq!(instance.position_zup, Vec3::Y);
        assert_eq!(instance.attributes["key"], AttrValue::Int(9));
        assert_eq!(instance.attributes["k"], AttrValue::Int(i as i32));
        assert!(!instance.attributes.contains_key("id"));
        assert_eq!(copies.element_id(Domain::Instance, i), i as i32);
    }
}

#[test]
fn unsupported_duplicate_domain_is_diagnosed() {
    let report = analyze_project(&project("LAYER")).report;
    assert!(report.has_errors());
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.node == "Copies" && d.message.contains("LAYER"))
    );
}

#[test]
fn spline_socket_domain_and_member_attribute_survive_curve_to_points() -> Result<()> {
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let int = |name, value| sock(name, "NodeSocketInt", Some(SocketValue::Int(value)));
    let position = |name, x| {
        sock(
            name,
            "NodeSocketVector",
            Some(SocketValue::Vec3([x, 0., 0.])),
        )
    };
    let mut project = ProjectIr::new("Rows", "SplineCopies");
    let tree = GeoTreeIr {
        name: "SplineCopies".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Path",
                "GeometryNodeCurvePrimitiveLine",
                &[],
                vec![position("Start", 0.), position("End", 1.)],
                vec![geometry("Curve")],
            ),
            node(
                "Copies",
                "GeometryNodeDuplicateElements",
                &[("domain", SocketValue::Str("SPLINE".into()))],
                vec![geometry("Geometry"), int("Amount", 2)],
                vec![geometry("Geometry"), int("Duplicate Index", 0)],
            ),
            node(
                "Save",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("CURVE".into())),
                    ("data_type", SocketValue::Str("INT".into())),
                ],
                vec![
                    geometry("Geometry"),
                    sock(
                        "Name",
                        "NodeSocketString",
                        Some(SocketValue::Str("member".into())),
                    ),
                    int("Value", 0),
                ],
                vec![geometry("Geometry")],
            ),
            node(
                "Sample",
                "GeometryNodeCurveToPoints",
                &[],
                vec![
                    geometry("Curve"),
                    int("Count", 3),
                    sock("Length", "NodeSocketFloat", Some(SocketValue::Float(1.))),
                ],
                vec![geometry("Points")],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Path", "Curve", "Copies", "Geometry", 0),
            link("Copies", "Geometry", "Save", "Geometry", 0),
            link("Copies", "Duplicate Index", "Save", "Value", 0),
            link("Save", "Geometry", "Sample", "Curve", 0),
            link("Sample", "Points", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let copies = eval_full_geometry(&bundle, &default_param_map(&project));
    integers(&copies, Domain::Point, "member", &[0, 0, 0, 1, 1, 1]);
    let files = generate_plugin(&bundle, "test_spline_copies", None, None)?;
    assert!(
        files
            .lib_rs
            .split_once(".duplicate_elements(")
            .is_some_and(|(_, args)| args.trim_start().starts_with("AttrDomainIr::Curve"))
    );
    Ok(())
}

fn three_lines() -> GeoData {
    let mut curve = EvaluatedCurve::default();
    for x in [0., 2., 4.] {
        curve
            .splines
            .extend(EvaluatedCurve::line(Vec3::X * x, Vec3::X * (x + 1.)).splines);
    }
    GeoData::from_curves(Arc::new(curve))
        .store_attribute("id", AttrColumn::Int(vec![5, 8, 20, 3, -4, -1]))
        .store_attribute("tag", AttrColumn::Int((100..106).collect()))
        .store_attribute("count", AttrColumn::Int(vec![2, 2, 1, 1, 3, 3]))
        .store_attribute_on(Domain::Curve, "orig", AttrColumn::Int(vec![0, 1, 2]))
}

#[test]
fn spline_copies_keep_source_attributes_and_hash_point_ids() -> Result<()> {
    let copies = three_lines().duplicate_elements(Domain::Curve, Some("member"), |g, i| {
        (i > 0).then(|| g.attr_on_domain(Domain::Curve, "count", i).as_i32())
    });
    assert_eq!(copies.domain_len(Domain::Curve), 4);
    let curve = copies
        .curves
        .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
    let wire = curve_to_mesh(&curve, None, &[], false);
    assert_eq!(wire.points.edges, [[0, 1], [2, 3], [4, 5], [6, 7]]);
    for g in [wire, curve_to_points(&curve, None, None)] {
        integers(&g, Domain::Point, "member", &[0, 0, 0, 0, 1, 1, 2, 2]);
        integers(&g, Domain::Point, "orig", &[1, 1, 2, 2, 2, 2, 2, 2]);
        integers(
            &g,
            Domain::Point,
            "tag",
            &[102, 103, 104, 105, 104, 105, 104, 105],
        );
        integers(
            &g,
            Domain::Point,
            "id",
            &[
                20,
                3,
                -4,
                -1,
                402_250_949,
                2_128_903_035,
                312_049_080,
                -1_235_737_129,
            ],
        );
    }
    let evaluated = curve_to_points(&curve, Some(5), None);
    integers(
        &evaluated,
        Domain::Point,
        "tag",
        &[
            102, 102, 103, 103, 103, 104, 104, 105, 105, 105, 104, 104, 105, 105, 105, 104, 104,
            105, 105, 105,
        ],
    );
    let reversed = curve_to_mesh(&curve.reverse(), None, &[], false);
    integers(
        &reversed,
        Domain::Point,
        "tag",
        &[103, 102, 105, 104, 105, 104, 105, 104],
    );
    Ok(())
}

#[test]
fn point_duplicates_on_curves_create_independent_single_point_splines() -> Result<()> {
    let copies = three_lines().duplicate_elements(Domain::Point, Some("member"), |g, i| {
        Some(g.attr_on_domain(Domain::Point, "count", i).as_i32())
    });
    let curve = copies
        .curves
        .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
    assert_eq!(curve.splines.len(), 12);
    assert!(curve.splines.iter().all(|sp| sp.control_point_count == 1));
    let cloud = curve_to_points(&curve, None, None);
    integers(
        &cloud,
        Domain::Point,
        "member",
        &[0, 1, 0, 1, 0, 0, 0, 1, 2, 0, 1, 2],
    );
    integers(
        &cloud,
        Domain::Point,
        "orig",
        &[0, 0, 0, 0, 1, 1, 2, 2, 2, 2, 2, 2],
    );
    Ok(())
}

#[test]
fn shared_inline_geometry_is_duplicated_once_per_prototype() {
    let mesh = Arc::new(GeoData::from_mesh_ir(&sites()));
    let mut instances = GeoData::from_collection("Instances", 2, true);
    for inst in &mut instances.instances {
        inst.source = InstanceSource::InlineGeometry(Arc::clone(&mesh));
    }
    let result = instances.duplicate_elements(Domain::Point, None, |_, _| Some(2));
    let (InstanceSource::InlineGeometry(a), InstanceSource::InlineGeometry(b)) =
        (&result.instances[0].source, &result.instances[1].source)
    else {
        panic!("missing inline reference")
    };
    assert!(Arc::ptr_eq(a, b));
    assert_eq!(a.points.len(), 12);
    assert_eq!(mesh.points.len(), 6);
}

#[test]
fn circular_copies_do_not_emit_the_internal_closing_sample() -> Result<()> {
    let ring = GeoData::from_curves(Arc::new(EvaluatedCurve::circle(4, 1.)));
    let copies = ring.duplicate_elements(Domain::Curve, Some("k"), |_, _| Some(2));
    let curves = copies
        .curves
        .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
    let mesh = curve_to_mesh(&curves, None, &[], false);
    assert_eq!(
        mesh.points.edges,
        [
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 0],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 4]
        ]
    );
    integers(&mesh, Domain::Point, "k", &[0, 0, 0, 0, 1, 1, 1, 1]);
    let points = curve_to_points(&curves, Some(5), None);
    integers(&points, Domain::Point, "k", &[0, 0, 0, 0, 0, 1, 1, 1, 1, 1]);
    let profile = EvaluatedCurve::circle(3, 0.1);
    let swept = curve_to_mesh(&curves, Some(&profile), &[], false);
    assert_eq!(swept.points.len(), 24);
    assert_eq!(swept.points.face_count(), 24);
    assert_eq!(swept.points.attr_i32("k", 11), 0);
    assert_eq!(swept.points.attr_i32("k", 12), 1);
    Ok(())
}

#[test]
fn position_as_amount_uses_curve_centroid_or_control_position() {
    let lines = GeoData::from_curves(Arc::new(EvaluatedCurve::line(2. * Vec3::X, 6. * Vec3::X)));
    for (domain, n) in [(Domain::Curve, 4), (Domain::Point, 8)] {
        let output = lines.clone().duplicate_elements(domain, None, |g, i| {
            Some(g.domain_position(domain, i).x as i32)
        });
        assert_eq!(output.domain_len(Domain::Curve), n);
    }
}
