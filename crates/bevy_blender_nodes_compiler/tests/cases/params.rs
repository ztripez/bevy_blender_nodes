//! Exposed Menu, Matrix and String modifier inputs.

use super::{link, mod_input, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, interpreter::eval_geometry_with_inputs,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData, menu_tag};
use bevy_blender_nodes_ir::{
    AttrDomainIr, DiagnosticSeverity, DynamicItemIr, GeoTreeIr, ProjectIr, SocketValue, ValueType,
};
use std::collections::BTreeMap;

fn menu_switch() -> bevy_blender_nodes_ir::GraphNodeIr {
    let mut switch = node(
        "Pick",
        "GeometryNodeMenuSwitch",
        &[("data_type", SocketValue::Str("FLOAT".into()))],
        vec![
            sock("Menu", "NodeSocketMenu", None),
            sock("Item_0", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
            sock("Item_1", "NodeSocketFloat", Some(SocketValue::Float(2.0))),
        ],
        vec![sock("Output", "NodeSocketFloat", None)],
    );
    switch.dynamic_items = ["Down", "Up"]
        .iter()
        .enumerate()
        .map(|(i, name)| DynamicItemIr {
            identifier: format!("Item_{i}"),
            name: (*name).into(),
            data_type: "FLOAT".into(),
        })
        .collect();
    switch
}

/// `Mode` picks a Menu Switch value that is stored under the name in `Label`.
fn project() -> ProjectIr {
    let store = node(
        "Store",
        "GeometryNodeStoreNamedAttribute",
        &[
            ("data_type", SocketValue::Str("FLOAT".into())),
            ("domain", SocketValue::Str("POINT".into())),
        ],
        vec![
            sock("Geometry", "NodeSocketGeometry", None),
            sock("Name", "NodeSocketString", None),
            sock("Value", "NodeSocketFloat", None),
        ],
        vec![sock("Geometry", "NodeSocketGeometry", None)],
    );
    let nodes = vec![
        node(
            "In",
            "NodeGroupInput",
            &[],
            vec![],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Mode", "NodeSocketMenu", None),
                sock("Label", "NodeSocketString", None),
                sock("Xf", "NodeSocketMatrix", None),
            ],
        ),
        node(
            "Cube",
            "GeometryNodeMeshCube",
            &[],
            vec![],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        menu_switch(),
        store,
        node(
            "Out",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![],
        ),
    ];
    let links = vec![
        link("Cube", "Mesh", "Store", "Geometry", 0),
        link("In", "Mode", "Pick", "Menu", 0),
        link("Pick", "Output", "Store", "Value", 0),
        link("In", "Label", "Store", "Name", 0),
        link("Store", "Geometry", "Out", "Geometry", 0),
    ];
    let mut project = ProjectIr::new("params", "Tree");
    project.geo_trees.insert(
        "Tree".into(),
        GeoTreeIr {
            name: "Tree".into(),
            interface_inputs: vec![],
            nodes,
            links,
        },
    );
    project.inputs = vec![
        mod_input(
            "Mode",
            "mode",
            ValueType::Menu,
            SocketValue::Str("Up".into()),
        ),
        mod_input(
            "Label",
            "label",
            ValueType::String,
            SocketValue::Str("named".into()),
        ),
        mod_input(
            "Xf",
            "xf",
            ValueType::Matrix,
            SocketValue::Mat4(bevy_math::Mat4::IDENTITY.to_cols_array()),
        ),
    ];
    project
}

fn stored(geo: &GeoData) -> Vec<f32> {
    match geo
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "named".into()))
    {
        Some(AttrColumn::Float(values)) => values.clone(),
        other => panic!("expected the String input to name a float attribute, got {other:?}"),
    }
}

#[test]
fn menu_matrix_and_string_inputs_become_parameters() {
    let bundle = analyze_project(&project());
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    assert!(
        bundle
            .report
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Warning
                && d.node == "Label"
                && d.message.contains("fixed at its exported value"))
    );

    let default = eval_geometry_with_inputs(&bundle, &BTreeMap::new());
    assert!(stored(&default).iter().all(|v| (*v - 2.0).abs() < 1e-6));
    // A menu tag must stay exact; an `f32` would round it to a different item.
    let down = BTreeMap::from([("Mode".to_owned(), SocketValue::Str("Down".into()))]);
    assert!(
        stored(&eval_geometry_with_inputs(&bundle, &down))
            .iter()
            .all(|v| (*v - 1.0).abs() < 1e-6)
    );

    let files = match generate_plugin(&bundle, "params", None, None) {
        Ok(files) => files,
        Err(error) => panic!("code generation failed: {error}"),
    };
    let lib = &files.lib_rs;
    assert!(lib.contains("pub mode: i32,"), "{lib}");
    assert!(lib.contains("pub xf: Mat4,"), "{lib}");
    assert!(!lib.contains("pub label:"), "{lib}");
    for (item, name) in [("Down", "MODE_DOWN"), ("Up", "MODE_UP")] {
        let constant = format!("pub const {name}: i32 = {}_i32;", menu_tag(item));
        assert!(lib.contains(&constant), "missing {constant}: {lib}");
    }
}
