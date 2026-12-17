//! Bezier handle, normal mode, NURBS and Points of Curve nodes in both evaluators.

#![allow(clippy::float_cmp)]

use super::{link, node, sock};
use anyhow::{Context, Result};
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, default_param_map, eval_creation_boundary,
    eval_dynamic_from_boundary, eval_full_geometry,
};
use bevy_blender_nodes_core::GeoData;
use bevy_blender_nodes_ir::{
    AttrDomainIr as Domain, GeoTreeIr, GraphNodeIr, NodeSocketIr, ProjectIr, SocketValue,
};
use bevy_math::Vec3;

fn geometry(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn text(name: &str, value: &str) -> (String, SocketValue) {
    (name.into(), SocketValue::Str(value.into()))
}

fn vector(name: &str, value: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(value)))
}

fn int(name: &str, value: i32) -> NodeSocketIr {
    sock(name, "NodeSocketInt", Some(SocketValue::Int(value)))
}

/// One geometry node of the chain with its geometry socket name.
fn setter(
    name: &str,
    kind: &str,
    socket: &str,
    props: &[(&str, &str)],
    mut inputs: Vec<NodeSocketIr>,
) -> (GraphNodeIr, String) {
    let props: Vec<_> = props.iter().map(|(k, v)| text(k, v)).collect();
    let props: Vec<_> = props.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    inputs.insert(0, geometry(socket));
    (
        node(name, kind, &props, inputs, vec![geometry(socket)]),
        socket.into(),
    )
}

/// A field node, the store's data type and the output to read.
struct Read {
    store: &'static str,
    domain: &'static str,
    data_type: &'static str,
    output: &'static str,
    field: GraphNodeIr,
}

fn read(
    store: &'static str,
    data_type: &'static str,
    kind: &str,
    output: &'static str,
    props: &[(&str, &str)],
    inputs: Vec<NodeSocketIr>,
) -> Read {
    let props: Vec<_> = props.iter().map(|(k, v)| text(k, v)).collect();
    let props: Vec<_> = props.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    Read {
        store,
        domain: "POINT",
        data_type,
        output,
        field: node(
            &format!("field_{store}"),
            kind,
            &props,
            inputs,
            vec![sock(output, "NodeSocketFloat", None)],
        ),
    }
}

fn bezier_source() -> GraphNodeIr {
    node(
        "Source",
        "GeometryNodeCurvePrimitiveBezierSegment",
        &[],
        vec![
            int("Resolution", 4),
            vector("Start", [0.; 3]),
            vector("Start Handle", [0., 1., 0.]),
            vector("End Handle", [3., 1., 0.]),
            vector("End", [3., 0., 0.]),
        ],
        vec![geometry("Curve")],
    )
}

fn project(setters: Vec<(GraphNodeIr, String)>, reads: Vec<Read>) -> ProjectIr {
    let mut tree = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes: vec![
            bezier_source(),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![],
    };
    let mut source = ("Source".to_string(), "Curve".to_string());
    for (node, socket) in setters {
        tree.links
            .push(link(&source.0, &source.1, &node.name, &socket, 0));
        source = (node.name.clone(), socket);
        tree.nodes.push(node);
    }
    for read in reads {
        let field = read.field.name.clone();
        tree.nodes.push(read.field);
        tree.nodes.push(node(
            read.store,
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str(read.domain.into())),
                ("data_type", SocketValue::Str(read.data_type.into())),
            ],
            vec![
                geometry("Geometry"),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str(read.store.into())),
                ),
                sock("Value", "NodeSocketFloat", None),
            ],
            vec![geometry("Geometry")],
        ));
        tree.links.extend([
            link(&source.0, &source.1, read.store, "Geometry", 0),
            link(&field, read.output, read.store, "Value", 0),
        ]);
        source = (read.store.into(), "Geometry".into());
    }
    tree.links
        .push(link(&source.0, &source.1, "Output", "Geometry", 0));
    let mut input = ProjectIr::new("CurveNodes", "Root");
    input.geo_trees.insert(tree.name.clone(), tree);
    input
}

/// Evaluates both interpreter stages and returns them with the generated source.
fn evaluate(input: &ProjectIr) -> Result<([GeoData; 2], String)> {
    let bundle = analyze_project(input);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(input);
    let cache = eval_creation_boundary(&bundle, &params);
    let geometries = [
        eval_full_geometry(&bundle, &params),
        eval_dynamic_from_boundary(&bundle, &cache, &params),
    ];
    let code = generate_plugin(&bundle, "test_curve_nodes", None, None)?.lib_rs;
    Ok((geometries, code))
}

fn handle_read(store: &'static str, output: &'static str) -> Read {
    read(
        store,
        "FLOAT_VECTOR",
        "GeometryNodeInputCurveHandlePositions",
        output,
        &[],
        vec![sock(
            "Relative",
            "NodeSocketBool",
            Some(SocketValue::Bool(false)),
        )],
    )
}

fn type_read(store: &'static str, mode: &str, kind: &str) -> Read {
    read(
        store,
        "BOOLEAN",
        "GeometryNodeCurveHandleTypeSelection",
        "Selection",
        &[("mode", mode), ("handle_type", kind)],
        vec![],
    )
}

#[test]
fn moving_an_aligned_handle_keeps_its_partner_opposite() -> Result<()> {
    let setters = vec![setter(
        "Move",
        "GeometryNodeSetCurveHandlePositions",
        "Curve",
        &[("mode", "RIGHT")],
        vec![vector("Offset", [1., 0., 0.])],
    )];
    let reads = vec![
        handle_read("left", "Left"),
        handle_read("right", "Right"),
        type_read("aligned", "LEFT,RIGHT", "ALIGN"),
        read(
            "tangent",
            "FLOAT_VECTOR",
            "GeometryNodeInputTangent",
            "Tangent",
            &[],
            vec![],
        ),
    ];
    let (geometries, code) = evaluate(&project(setters, reads))?;
    let half = std::f32::consts::FRAC_1_SQRT_2;
    for geo in geometries {
        let vec = |name, i| geo.attr_on_domain(Domain::Point, name, i).as_vec3();
        assert_eq!(vec("right", 0), Vec3::new(1., 1., 0.));
        assert!(vec("left", 0).abs_diff_eq(Vec3::new(-half, -half, 0.), 1e-6));
        assert!(vec("tangent", 0).abs_diff_eq(Vec3::new(half, half, 0.), 1e-6));
        assert!(geo.attr_on_domain(Domain::Point, "aligned", 0).as_bool());
    }
    assert!(code.contains("set_handle_positions"));
    assert!(code.contains("curve_handle_position"));
    Ok(())
}

#[test]
fn handle_type_changes_only_the_chosen_side() -> Result<()> {
    let setters = vec![setter(
        "Kind",
        "GeometryNodeCurveSetHandles",
        "Curve",
        &[("mode", "RIGHT"), ("handle_type", "VECTOR")],
        vec![],
    )];
    let reads = vec![
        handle_read("right", "Right"),
        type_read("vector_right", "RIGHT", "VECTOR"),
        type_read("vector_left", "LEFT", "VECTOR"),
        type_read("nothing", "", "VECTOR"),
    ];
    let (geometries, code) = evaluate(&project(setters, reads))?;
    for geo in geometries {
        let flag = |name| geo.attr_on_domain(Domain::Point, name, 0).as_bool();
        assert!(flag("vector_right"));
        assert!(!flag("vector_left"));
        assert!(!flag("nothing"));
        let right = geo.attr_on_domain(Domain::Point, "right", 0).as_vec3();
        assert!(right.abs_diff_eq(Vec3::X, 1e-6));
    }
    assert!(code.contains("set_handle_types"));
    Ok(())
}

#[test]
fn points_of_curve_sorts_by_weight_and_reports_total() -> Result<()> {
    let points = |store, output, sort, curve: Option<i32>, weighted: bool| {
        let mut inputs = vec![int("Sort Index", sort)];
        if let Some(curve) = curve {
            inputs.push(int("Curve Index", curve));
        }
        if weighted {
            inputs.push(sock("Weights", "NodeSocketFloat", None));
        }
        read(
            store,
            "INT",
            "GeometryNodePointsOfCurve",
            output,
            &[],
            inputs,
        )
    };
    let mut reads = vec![
        points("total", "Total", 0, Some(0), false),
        points("missing", "Total", 0, None, false),
        points("wrapped", "Point Index", -1, Some(0), false),
        points("heavy", "Point Index", 0, Some(0), true),
    ];
    // Weight by negated index so the last point sorts first.
    let mut input = project(vec![], std::mem::take(&mut reads));
    let tree = input.geo_trees.get_mut("Root").context("root tree")?;
    // `Curve Index` is an implicit field, so another curve has to be linked in.
    tree.nodes.push(node(
        "Three",
        "FunctionNodeInputInt",
        &[("integer", SocketValue::Int(3))],
        vec![],
        vec![int("Integer", 3)],
    ));
    let total = tree
        .nodes
        .iter_mut()
        .find(|n| n.name == "field_missing")
        .context("missing read")?;
    total.inputs.push(int("Curve Index", 0));
    tree.links
        .push(link("Three", "Integer", "field_missing", "Curve Index", 0));
    tree.nodes.push(node(
        "Index",
        "GeometryNodeInputIndex",
        &[],
        vec![],
        vec![int("Index", 0)],
    ));
    tree.nodes.push(node(
        "Negate",
        "ShaderNodeMath",
        &[("operation", SocketValue::Str("MULTIPLY".into()))],
        vec![
            sock("Value", "NodeSocketFloat", None),
            sock(
                "Value_001",
                "NodeSocketFloat",
                Some(SocketValue::Float(-1.)),
            ),
        ],
        vec![sock("Value", "NodeSocketFloat", None)],
    ));
    tree.links.extend([
        link("Index", "Index", "Negate", "Value", 0),
        link("Negate", "Value", "field_heavy", "Weights", 0),
    ]);
    let (geometries, code) = evaluate(&input)?;
    for geo in geometries {
        let get = |name| geo.attr_on_domain(Domain::Point, name, 0).as_i32();
        assert_eq!(get("total"), 2);
        assert_eq!(get("missing"), 0);
        assert_eq!(get("wrapped"), 1);
        assert_eq!(get("heavy"), 1);
    }
    assert!(code.contains("point_of_curve"));
    assert!(code.contains("curve_point_total"));
    Ok(())
}

#[test]
fn normal_mode_and_nurbs_settings_apply_to_matching_curves() -> Result<()> {
    let setters = vec![
        setter(
            "Convert",
            "GeometryNodeCurveSplineType",
            "Curve",
            &[("spline_type", "NURBS")],
            vec![],
        ),
        setter(
            "Order",
            "GeometryNodeSetNURBSOrder",
            "Curves",
            &[],
            vec![int("Order", 2)],
        ),
        setter(
            "Weight",
            "GeometryNodeSetNURBSWeight",
            "Curves",
            &[],
            vec![sock(
                "Weight",
                "NodeSocketFloat",
                Some(SocketValue::Float(-3.)),
            )],
        ),
        setter(
            "Normal",
            "GeometryNodeSetCurveNormal",
            "Curve",
            &[],
            vec![
                sock(
                    "Mode",
                    "NodeSocketMenu",
                    Some(SocketValue::Str("FREE".into())),
                ),
                vector("Normal", [0., 1., 0.]),
            ],
        ),
    ];
    let (geometries, code) = evaluate(&project(setters, vec![]))?;
    for geo in geometries {
        let spline = &geo.curves.as_ref().context("curves")?.splines[0];
        assert_eq!(spline.nurbs_order, 2);
        assert!(
            spline
                .nurbs_weights
                .as_ref()
                .context("weights")?
                .iter()
                .all(|&w| w == 0.)
        );
        assert_eq!(
            spline.custom_normals.as_deref(),
            Some(&vec![Vec3::Y; spline.control_point_count][..])
        );
    }
    for method in ["set_nurbs_order", "set_nurbs_weights", "set_curve_normals"] {
        assert!(code.contains(method), "{method}");
    }
    Ok(())
}
