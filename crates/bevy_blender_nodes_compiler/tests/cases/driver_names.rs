//! A driver may read its variables and Blender's `frame`. Any other name must be reported: at
//! run time it would read as 0.

#![allow(clippy::float_cmp)]

use super::{link, mod_input, node, shader_support, sock};
use anyhow::{Context, Result};
use bevy_blender_nodes_compiler::{
    CompiledAssetBundle, analyze_project, codegen::generate_plugin, default_param_map,
    eval_full_geometry,
};
use bevy_blender_nodes_ir::{
    DiagnosticSeverity, ExecStage, GeoTreeIr, InputSourceIr, ProjectIr, PrototypeCollectionIr,
    RawShaderTreeIr, SocketValue, ValueType,
};
use serde_json::json;
use std::collections::BTreeMap;

/// A mesh line whose `Count` input is driven by `expr`.
fn driven_line(expr: &str, variables: &serde_json::Value) -> Result<ProjectIr> {
    let mut project = ProjectIr::new("Row", "Line");
    let geometry = |name| sock(name, "NodeSocketGeometry", None);
    let count = sock("Count", "NodeSocketInt", Some(SocketValue::Int(1)));
    let tree = GeoTreeIr {
        name: "Line".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("In", "NodeGroupInput", &[], vec![], vec![count.clone()]),
            node(
                "Row",
                "GeometryNodeMeshLine",
                &[],
                vec![count],
                vec![geometry("Mesh")],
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
            link("In", "Count", "Row", "Count", 0),
            link("Row", "Mesh", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project.inputs.push(mod_input(
        "Count",
        "count",
        ValueType::Int,
        SocketValue::Int(1),
    ));
    project.modifier_drivers.push(serde_json::from_value(json!({
        "socket_identifier": "Count", "socket_name": "Count", "variables": variables, "expr": expr,
    }))?);
    Ok(project)
}

fn errors(bundle: &CompiledAssetBundle) -> Vec<String> {
    bundle
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| format!("{}::{} ({}): {}", d.tree, d.node, d.bl_idname, d.message))
        .collect()
}

#[test]
fn a_modifier_driver_reads_the_saved_frame_and_follows_the_scene_frame_input() -> Result<()> {
    let mut project = driven_line("(frame - 1) / 2", &json!({}))?;
    project.scene_frame = Some(9.);
    let bundle = analyze_project(&project);
    assert_eq!(errors(&bundle), [""; 0]);
    let clock = bundle
        .report
        .inputs
        .iter()
        .find(|c| c.input.source == InputSourceIr::SceneFrame)
        .context("the driver needs a Scene Frame input")?;
    assert_eq!(clock.input.name, "Scene Frame");
    assert_eq!(clock.input.default_value, SocketValue::Float(9.));
    assert_eq!(clock.primary_stage, ExecStage::CpuCreation);

    let points =
        |params: &BTreeMap<String, f32>| eval_full_geometry(&bundle, params).points.positions.len();
    let mut params = default_param_map(&bundle.project);
    assert_eq!(points(&params), 4);
    params.insert("Scene Frame".into(), 21.);
    assert_eq!(points(&params), 10);
    // A caller that only knows the exported inputs gets the saved frame, not 0.
    assert_eq!(points(&default_param_map(&project)), 4);

    let again = analyze_project(&bundle.project);
    assert_eq!(again.project, bundle.project);
    Ok(())
}

#[test]
fn drivers_and_scene_time_share_one_input() -> Result<()> {
    // Exports before 0.2.2 state the frame only on such a node.
    let mut project = driven_line("frame", &json!({}))?;
    let tree = project.geo_trees.get_mut("Line").context("tree")?;
    tree.nodes.push(node(
        "Clock",
        "GeometryNodeInputSceneTime",
        &[("scene_frame", SocketValue::Float(6.))],
        vec![],
        vec![sock("Frame", "NodeSocketFloat", None)],
    ));
    // The artist has an input of that name already.
    project.inputs.push(mod_input(
        "Scene Frame",
        "scene_frame",
        ValueType::Float,
        SocketValue::Float(3.),
    ));
    let bundle = analyze_project(&project);
    assert_eq!(errors(&bundle), [""; 0]);
    assert_eq!(bundle.project.inputs.len(), 3);
    let clock = &bundle.project.inputs[2];
    assert_eq!(
        (clock.name.as_str(), &clock.default_value),
        ("Scene Frame 2", &SocketValue::Float(6.))
    );
    let line = eval_full_geometry(&bundle, &default_param_map(&bundle.project));
    assert_eq!(line.points.positions.len(), 6);
    Ok(())
}

#[test]
fn a_driver_variable_named_frame_hides_the_timeline() -> Result<()> {
    let mut project = driven_line("frame", &json!({"frame": "Steps"}))?;
    project.scene_frame = Some(100.);
    project.inputs.push(mod_input(
        "Steps",
        "steps",
        ValueType::Int,
        SocketValue::Int(5),
    ));
    let bundle = analyze_project(&project);
    assert_eq!(errors(&bundle), [""; 0]);
    assert_eq!(bundle.project.inputs, project.inputs);
    let line = eval_full_geometry(&bundle, &default_param_map(&project));
    assert_eq!(line.points.positions.len(), 5);
    Ok(())
}

/// A plant part and a root object with one driver per kind, each with the expression `expr`.
fn driven_parts(expr: &str) -> Result<ProjectIr> {
    let mut project = shader_support::project(RawShaderTreeIr {
        name: "Petal".into(),
        interface_inputs: vec![],
        interface_outputs: vec![],
        nodes: vec![
            node(
                "Skin",
                "ShaderNodeBsdfPrincipled",
                &[],
                vec![sock(
                    "Roughness",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(0.5)),
                )],
                vec![sock("BSDF", "NodeSocketShader", None)],
            ),
            node(
                "Output",
                "ShaderNodeOutputMaterial",
                &[],
                vec![sock("Surface", "NodeSocketShader", None)],
                vec![],
            ),
        ],
        links: vec![link("Skin", "BSDF", "Output", "Surface", 0)],
        driven_inputs: BTreeMap::new(),
        drivers: vec![serde_json::from_value(json!({
            "node_name": "Skin", "socket_identifier": "Roughness", "socket_name": "Roughness",
            "variables": {}, "expr": expr,
        }))?],
    });
    let transform = |channel| json!({"channel": channel, "axis": 2, "variables": {}, "expr": expr});
    project
        .root_drivers
        .push(serde_json::from_value(transform("Location"))?);
    let part = json!({
        "name": "Blossom", "mesh_id": 0, "material_index": 0, "local_translation": [0., 0., 0.],
        "transform_drivers": [transform("Scale")],
        "shape_key_drivers": [{"shape_key_name": "Closed", "variables": {}, "expr": expr}],
    });
    let collection: PrototypeCollectionIr = serde_json::from_value(json!({
        "collection_name": "Parts",
        // Two materials make two parts of one object.
        "entries": [{"index": 0, "name": "Blossom", "parts": [part, part]}],
    }))?;
    project.collections.insert("Parts".into(), collection);
    Ok(project)
}

#[test]
fn object_shape_key_and_shader_drivers_read_the_same_frame() -> Result<()> {
    let mut project = driven_parts("(frame - 1) / 240")?;
    project.scene_frame = Some(169.);
    let bundle = analyze_project(&project);
    assert_eq!(errors(&bundle), [""; 0]);
    let part = &bundle.project.collections["Parts"].entries[0].parts[0];
    let lookup = |name: &str| if name == "Scene Frame" { 169. } else { 0. };
    let key = &part.shape_key_drivers[0];
    assert_eq!(key.expr.eval_with(&key.variables, &lookup), 0.7);
    let transform = &part.transform_drivers[0];
    assert_eq!(transform.expr.eval_with(&transform.variables, &lookup), 0.7);
    let root = &bundle.project.root_drivers[0];
    assert_eq!(root.expr.eval_with(&root.variables, &lookup), 0.7);
    assert!(
        bundle
            .gpu_layout
            .uniform_params
            .contains(&("Scene Frame".into(), 169.))
    );
    let source = generate_plugin(&bundle, "bevy_probe_plugin", None, None)?.lib_rs;
    assert!(source.contains("pub scene_frame: f32,"));
    assert!(source.contains("scene_frame: 169.0_f32"));
    assert!(source.contains("\"Scene Frame\" => "));
    Ok(())
}

#[test]
fn names_without_a_value_are_errors() -> Result<()> {
    let bundle = analyze_project(&driven_parts("fram * 2")?);
    let reason = "the driver reads `fram`, which is neither one of its variables nor `frame`";
    assert_eq!(
        errors(&bundle),
        [
            format!("Probe::Location[2] (Object): {reason}"),
            format!("Blossom::Scale[2] (Object): {reason}"),
            format!("Blossom::Closed (ShapeKey): {reason}"),
            format!("Petal::Skin (ShaderNodeTree): {reason}"),
        ]
    );

    let undeclared = analyze_project(&driven_line("n", &json!({"n": "Lost"}))?);
    assert_eq!(
        errors(&undeclared),
        ["Line::Count (NodesModifier): driver variable `n` reads `Lost`, which is not an input"]
    );
    // The name of an input is no driver variable either. Blender rejects such a driver.
    let raw = analyze_project(&driven_line("Count", &json!({}))?);
    assert_eq!(errors(&raw).len(), 1);
    Ok(())
}

#[test]
fn an_unknown_saved_frame_asks_for_a_new_export() -> Result<()> {
    let bundle = analyze_project(&driven_line("frame", &json!({}))?);
    let found = errors(&bundle);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("export the asset again"), "{found:?}");
    Ok(())
}
