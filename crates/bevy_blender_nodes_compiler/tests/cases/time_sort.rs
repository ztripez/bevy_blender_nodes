//! Timeline values are per asset. The artist's own similarly named sockets stay independent.

use super::{link, mod_input, node, sock};
use bevy_blender_nodes_compiler::{analyze_project, default_param_map, eval_full_geometry};
use bevy_blender_nodes_ir::{GeoTreeIr, InputSourceIr, ProjectIr, SocketValue, ValueType};
use bevy_math::Vec3;

fn timeline(properties: &[(&str, SocketValue)]) -> ProjectIr {
    let mut project = ProjectIr::new("TimeStudy", "Clock");
    let float = |name| sock(name, "NodeSocketFloat", Some(SocketValue::Float(0.)));
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let vector = |name| sock(name, "NodeSocketVector", Some(SocketValue::Vec3([0.; 3])));
    let mut seconds = float("Seconds");
    seconds.name = "Translated label".into();
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Clock",
                "GeometryNodeInputSceneTime",
                properties,
                vec![],
                vec![seconds, float("Frame")],
            ),
            node(
                "Vector",
                "ShaderNodeCombineXYZ",
                &[],
                vec![float("X"), float("Y"), float("Z")],
                vec![vector("Vector")],
            ),
            node(
                "Line",
                "GeometryNodeMeshLine",
                &[],
                vec![
                    sock("Count", "NodeSocketInt", Some(SocketValue::Int(2))),
                    vector("Start Location"),
                    vector("Offset"),
                ],
                vec![geometry("Mesh")],
            ),
            node(
                "Sort",
                "GeometryNodeSortElements",
                &[],
                vec![
                    geometry("Geometry"),
                    sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                    sock("Group ID", "NodeSocketInt", Some(SocketValue::Int(0))),
                    float("Sort Weight"),
                ],
                vec![geometry("Geometry")],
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
            link("Clock", "Frame", "Vector", "X", 0),
            link("Clock", "Seconds", "Vector", "Y", 0),
            link("Vector", "Vector", "Line", "Start Location", 0),
            link("Line", "Mesh", "Sort", "Geometry", 0),
            link("Clock", "Seconds", "Sort", "Sort Weight", 0),
            link("Sort", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn shared_scene_clock_supports_fractional_and_negative_frames() {
    let mut project = timeline(&[
        ("scene_frame", SocketValue::Float(24.25)),
        ("scene_fps", SocketValue::Float(30. / 1.001)),
    ]);
    project.inputs.push(mod_input(
        "Scene Frame",
        "scene_frame",
        ValueType::Float,
        SocketValue::Float(77.),
    ));
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    assert_eq!(bundle.project.inputs.len(), 2);
    let frame = &bundle.project.inputs[1];
    assert_eq!(frame.source, InputSourceIr::SceneFrame);
    assert_eq!(frame.rust_ident, "scene_frame_2");
    assert!(
        bundle
            .report
            .inputs
            .iter()
            .any(|i| i.input.source == InputSourceIr::SceneFrame && i.affects_cpu_creation)
    );
    let mut params = default_param_map(&bundle.project);
    for (f, s) in [(24.25, 0.809_141_7), (-2.75, -0.091_758_34)] {
        let p = eval_full_geometry(&bundle, &params).points.positions[0];
        assert!((p - Vec3::new(f, s, 0.)).length() < 1e-6, "{p:?}");
        params.insert(frame.name.clone(), -2.75);
    }
    let reanalyzed = analyze_project(&bundle.project);
    assert_eq!(reanalyzed.project.inputs, bundle.project.inputs);
}

#[test]
fn older_exports_use_blender_defaults_and_unused_clocks_are_omitted() {
    let mut project = timeline(&[]);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let p = eval_full_geometry(&bundle, &default_param_map(&bundle.project))
        .points
        .positions[0];
    assert!((p - Vec3::new(1., 1. / 24., 0.)).length() < 1e-6);
    for tree in project.geo_trees.values_mut() {
        tree.links.retain(|l| l.from_node != "Clock");
    }
    let disconnected = analyze_project(&project);
    assert_eq!(disconnected.project.inputs, project.inputs);
    assert!(!disconnected.report.has_errors());
}

#[test]
fn invalid_clock_or_sort_domain_produces_a_diagnostic() {
    let invalid_rate = analyze_project(&timeline(&[("scene_fps", SocketValue::Float(0.))]));
    assert!(
        invalid_rate
            .report
            .diagnostics
            .iter()
            .any(|d| d.node == "Clock" && d.message.contains("frame rate"))
    );
    let mut project = timeline(&[]);
    for n in project.geo_trees.values_mut().flat_map(|t| &mut t.nodes) {
        if n.name == "Sort" {
            n.properties
                .insert("domain".into(), SocketValue::Str("CORNER".into()));
        }
    }
    assert!(
        analyze_project(&project)
            .report
            .diagnostics
            .iter()
            .any(|d| d.node == "Sort" && d.message.contains("CORNER"))
    );
}
