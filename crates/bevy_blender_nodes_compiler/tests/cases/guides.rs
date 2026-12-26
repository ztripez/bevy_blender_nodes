//! A linked curve supplies per-spline fields to a mesh in a different domain.
use super::{link, mod_input, node, sock};
use anyhow::{Context, Result};
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
};
use bevy_blender_nodes_core::EvaluatedSpline;
use bevy_blender_nodes_ir::{
    AttrDomainIr, AttributeValuesIr, BezierPointIr, BezierSplineIr, CurveObjectIr, GeoTreeIr,
    NamedAttributeIr, NodeSocketIr, ProjectIr, SocketValue, ValueType,
};
use bevy_math::Vec3;

fn geometry(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn point(co: [f32; 3], radius: f32) -> BezierPointIr {
    BezierPointIr {
        co,
        handle_left: co,
        handle_right: co,
        radius,
        ..Default::default()
    }
}

fn guide_project(space: &str) -> ProjectIr {
    let mut project = ProjectIr::new("Studio", "Layout");
    let input = mod_input(
        "Source",
        "source",
        ValueType::Object,
        SocketValue::Str("Guide".into()),
    );
    project.inputs.push(input);
    let spline = |points| BezierSplineIr {
        resolution_u: 1,
        cyclic: false,
        points,
        ..Default::default()
    };
    project.referenced_curves.insert(
        "Guide".into(),
        CurveObjectIr {
            material_slots: vec![],
            without_radius: false,
            name: "Guide".into(),
            splines: vec![
                spline(vec![point([0.; 3], 0.25), point([2., 0., 0.], 0.75)]),
                spline(vec![
                    point([0.; 3], 0.25),
                    point([0., 3., 0.], 0.75),
                    point([0., 3., 2.], 1.25),
                ]),
            ],
            attributes: vec![],
        },
    );
    // Scale X by 3, Z by 1.5 and add a translation in the host's axes.
    project.object_relative_transforms.insert(
        "Guide".into(),
        [
            3., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.5, 0., 7., 8., 9., 1.,
        ],
    );
    let obj = |name| {
        sock(
            name,
            "NodeSocketObject",
            Some(SocketValue::Str("Unused".into())),
        )
    };
    let group = GeoTreeIr {
        name: "Bind".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("In", "NodeGroupInput", &[], vec![], vec![obj("Socket_8")]),
            node(
                "Info",
                "GeometryNodeObjectInfo",
                &[("transform_space", SocketValue::Str(space.into()))],
                vec![obj("Object")],
                vec![geometry("Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Socket_2")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Socket_8", "Info", "Object", 0),
            link("Info", "Geometry", "Out", "Socket_2", 0),
        ],
    };
    let tree = GeoTreeIr {
        name: "Layout".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("In", "NodeGroupInput", &[], vec![], vec![obj("Source")]),
            node(
                "Guide",
                "GeometryNodeGroup",
                &[("node_tree", SocketValue::Str("Bind".into()))],
                vec![obj("Socket_8")],
                vec![geometry("Socket_2")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Source", "Guide", "Socket_8", 0),
            link("Guide", "Socket_2", "Out", "Geometry", 0),
        ],
    };
    for tree in [group, tree] {
        project.geo_trees.insert(tree.name.clone(), tree);
    }
    project
}

fn measure(tree: &mut GeoTreeIr) {
    let vector = |name| sock(name, "NodeSocketVector", Some(SocketValue::Vec3([0.; 3])));
    let integer = |name| sock(name, "NodeSocketInt", None);
    let float = |name| sock(name, "NodeSocketFloat", None);
    let mut count = integer("Point Count");
    count.name = "Translated count".into();
    tree.nodes.extend([
        node(
            "Line",
            "GeometryNodeMeshLine",
            &[],
            vec![
                sock("Count", "NodeSocketInt", Some(SocketValue::Int(3))),
                vector("Start Location"),
                vector("Offset"),
            ],
            vec![geometry("Mesh")],
        ),
        node(
            "Index",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![integer("Index")],
        ),
        node(
            "Metrics",
            "GeometryNodeSplineLength",
            &[],
            vec![],
            vec![float("Length"), count],
        ),
        node(
            "Radius",
            "GeometryNodeInputRadius",
            &[],
            vec![],
            vec![float("Radius")],
        ),
        node(
            "Along",
            "GeometryNodeSampleCurve",
            &[],
            vec![
                geometry("Curves"),
                float("Value"),
                sock("Factor", "NodeSocketFloat", Some(SocketValue::Float(0.5))),
                integer("Curve Index"),
            ],
            vec![float("Value")],
        ),
        node(
            "Vector",
            "ShaderNodeCombineXYZ",
            &[],
            vec![float("X"), float("Y"), float("Z")],
            vec![vector("Vector")],
        ),
        node(
            "Set",
            "GeometryNodeSetPosition",
            &[],
            vec![geometry("Geometry"), vector("Position")],
            vec![geometry("Geometry")],
        ),
    ]);
    tree.links.retain(|l| l.to_node != "Out");
    tree.links.extend([
        link("Guide", "Socket_2", "Along", "Curves", 0),
        link("Radius", "Radius", "Along", "Value", 0),
        link("Index", "Index", "Along", "Curve Index", 0),
        link("Along", "Value", "Vector", "Z", 0),
        link("Line", "Mesh", "Set", "Geometry", 0),
        link("Vector", "Vector", "Set", "Position", 0),
        link("Set", "Geometry", "Out", "Geometry", 0),
    ]);
    for (field, axis, value, clamp) in [
        ("Length", "X", float("Value"), false),
        ("Point Count", "Y", integer("Value"), true),
    ] {
        tree.nodes.push(node(
            axis,
            "GeometryNodeSampleIndex",
            &[
                ("domain", SocketValue::Str("CURVE".into())),
                ("clamp", SocketValue::Bool(clamp)),
            ],
            vec![geometry("Geometry"), value.clone(), integer("Index")],
            vec![value],
        ));
        tree.links.extend([
            link("Guide", "Socket_2", axis, "Geometry", 0),
            link("Metrics", field, axis, "Value", 0),
            link("Index", "Index", axis, "Index", 0),
            link(axis, "Value", "Vector", axis, 0),
        ]);
    }
}

#[test]
fn linked_guide_fields_use_the_selected_spline_and_clamp_setting() -> Result<()> {
    for (space, x, y, radius) in [("ORIGINAL", 2., 5., 2. / 3.), ("RELATIVE", 6., 6., 0.75)] {
        let mut project = guide_project(space);
        measure(project.geo_trees.get_mut("Layout").context("layout")?);
        let bundle = analyze_project(&project);
        assert!(
            !bundle.report.has_errors(),
            "{:?}",
            bundle.report.diagnostics
        );
        let params = default_param_map(&project);
        assert!(!params.contains_key("Source"));
        let points = eval_full_geometry(&bundle, &params).points.positions;
        assert_eq!(points.len(), 3);
        assert_eq!(points[0], Vec3::new(x, 2., 0.5));
        assert!(points[1].distance(Vec3::new(y, 3., radius)) < 1e-6);
        assert_eq!(points[2], Vec3::new(0., 3., 0.));
        let files = generate_plugin(&bundle, "test_guide", None, None)?;
        syn::parse_file(&files.lib_rs)?;
        assert!(!files.lib_rs.contains("pub source:"));
    }
    Ok(())
}

#[test]
fn relative_bindings_need_a_transform_but_empty_object_sockets_are_valid() -> Result<()> {
    let mut project = guide_project("RELATIVE");
    let bundle = analyze_project(&project);
    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    let curves = geo.curves.context("evaluated guide")?;
    assert_eq!(curves.splines[0].polyline[0], Vec3::new(7., 8., 9.));
    project.object_relative_transforms.clear();
    assert!(
        analyze_project(&project)
            .report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Re-export"))
    );
    project.inputs[0].default_value = SocketValue::Str(String::new());
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors());
    assert!(
        eval_full_geometry(&bundle, &default_param_map(&project))
            .curves
            .is_none()
    );
    Ok(())
}

#[test]
fn curve_attributes_that_do_not_fit_the_splines_are_diagnosed() {
    let mut project = guide_project("ORIGINAL");
    let guide = project.referenced_curves.get_mut("Guide");
    let Some(guide) = guide else {
        panic!("guide curve")
    };
    // Five control points, but four values.
    guide.attributes.push(NamedAttributeIr {
        name: "weight".into(),
        domain: AttrDomainIr::Point,
        values: AttributeValuesIr::Float(vec![1.0; 4]),
    });
    let bundle = analyze_project(&project);
    assert!(
        bundle
            .report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("`weight` has 4 values for 5 elements")),
        "{:?}",
        bundle.report.diagnostics
    );
}

#[test]
fn sample_curve_interpolates_tangents_and_preserves_bezier_endpoint_handles() {
    let mut a = point([0.; 3], 1.);
    let mut b = point([1., 1., 0.], 1.);
    a.handle_right = [1., 0., 0.];
    b.handle_left = [1., 0., 0.];
    let curve = EvaluatedSpline::from_bezier_ir(&BezierSplineIr {
        resolution_u: 4,
        cyclic: false,
        points: vec![a, b],
        ..Default::default()
    });
    assert_eq!(curve.sample_full_factor(0.).tangent, Vec3::X);
    assert_eq!(curve.sample_full_factor(1.).tangent, Vec3::Y);
    let poly = EvaluatedSpline::from_polyline(
        vec![Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y],
        vec![],
        vec![],
        false,
    );
    let halfway = poly.sample_full_factor(0.25).tangent;
    assert!(halfway.distance(Vec3::new(0.923_879_5, 0.382_683_43, 0.)) < 1e-6);
}
