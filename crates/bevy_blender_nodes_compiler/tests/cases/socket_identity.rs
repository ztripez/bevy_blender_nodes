//! Blender repeats display names, including on the two operands of Math > Multiply.

#![allow(clippy::float_cmp)]

use super::{link, mod_input, node, sock};
use bevy_blender_nodes_compiler::{analyze_project, eval_full_geometry, lower_blender_material};
use bevy_blender_nodes_ir::{
    AlphaModeIr, DiagnosticSeverity, DriverExprIr, GeoTreeIr, InputSourceIr, MaterialIr,
    ModifierInputDriverIr, NodeSocketIr, ProjectIr, RawShaderTreeIr, ShaderSocketDriverIr,
    SocketValue, ValueType,
};
use openpbr_core::{SurfaceSampleCtx, math::evaluate_openpbr};
use std::collections::BTreeMap;

fn value(id: &str, name: &str, default: f32) -> NodeSocketIr {
    NodeSocketIr {
        identifier: id.into(),
        ..sock(name, "NodeSocketFloat", Some(SocketValue::Float(default)))
    }
}

fn driver(id: &str, param: &str) -> ShaderSocketDriverIr {
    ShaderSocketDriverIr {
        array_index: None,
        node_name: "Math.001".into(),
        socket_name: "Value".into(),
        socket_identifier: id.into(),
        variables: BTreeMap::from([("v".into(), param.into())]),
        expr: DriverExprIr::Var("v".into()),
    }
}

fn multiply() -> RawShaderTreeIr {
    RawShaderTreeIr {
        name: "Wet finish".into(),
        interface_inputs: vec![],
        interface_outputs: vec![],
        nodes: vec![
            node(
                "Math.001",
                "ShaderNodeMath",
                &[("operation", SocketValue::Str("MULTIPLY".into()))],
                vec![value("Value", "Value", 1.), value("Value_001", "Value", 1.)],
                vec![value("Value", "Value", 0.)],
            ),
            node(
                "BSDF",
                "ShaderNodeBsdfPrincipled",
                &[],
                vec![value("Coat Weight", "Coat Weight", 0.)],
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
        links: vec![
            link("Math.001", "Value", "BSDF", "Coat Weight", 0),
            link("BSDF", "BSDF", "Output", "Surface", 0),
        ],
        driven_inputs: BTreeMap::new(),
        drivers: vec![],
    }
}

fn material(tree: RawShaderTreeIr) -> MaterialIr {
    MaterialIr {
        name: "Steel".into(),
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        double_sided: false,
        textures: vec![],
        raw_blender_tree: Some(tree),
        openpbr: None,
        expressions: None,
    }
}

fn check_coat(tree: RawShaderTreeIr, groups: &BTreeMap<String, RawShaderTreeIr>, scale: f32) {
    let result = lower_blender_material(&material(tree), groups);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    for rain in [0., 0.25, 0.5, 0.75, 1.] {
        let ctx = SurfaceSampleCtx {
            params: BTreeMap::from([("Rain".into(), rain), ("Retention".into(), 0.375)]),
            ..Default::default()
        };
        let eval = evaluate_openpbr(&result.surface, &result.expressions, &ctx);
        assert!(
            (eval.coat_weight - rain * scale).abs() < 1e-6,
            "rain={rain} scale={scale} coat={}",
            eval.coat_weight
        );
    }
}

#[test]
fn math_operands_are_independent_for_both_driver_formats() {
    for id in ["Value", "Value_001"] {
        let mut tree = multiply();
        tree.drivers.push(driver(id, "Rain"));
        check_coat(tree.clone(), &BTreeMap::new(), 1.);
        tree.drivers.clear();
        tree.driven_inputs
            .insert(format!("Math.001.{id}"), "Rain".into());
        check_coat(tree, &BTreeMap::new(), 1.);
    }
    let mut tree = multiply();
    tree.drivers = vec![driver("Value_001", "Retention"), driver("Value", "Rain")];
    check_coat(tree.clone(), &BTreeMap::new(), 0.375);
    tree.drivers.remove(0);
    tree.nodes.push(node(
        "Factor",
        "ShaderNodeValue",
        &[],
        vec![],
        vec![value("Value", "Value", 0.375)],
    ));
    let mut edge = link("Factor", "Value", "Math.001", "Value_001", 0);
    edge.to_socket_name = "Value".into();
    tree.links.push(edge);
    check_coat(tree, &BTreeMap::new(), 0.375);
}

fn pigment_via_group() -> (RawShaderTreeIr, BTreeMap<String, RawShaderTreeIr>) {
    let mut tree = multiply();
    let color = |name| {
        sock(
            name,
            "NodeSocketColor",
            Some(SocketValue::Vec4([0.1, 0.375, 0.7, 1.])),
        )
    };
    let mut pigment = color("Pigment");
    pigment.identifier = "Socket_3".into();
    let output = color("Albedo");
    tree.nodes[0] = node(
        "Group.001",
        "ShaderNodeGroup",
        &[("node_tree", SocketValue::Str("Leaf".into()))],
        vec![pigment.clone()],
        vec![output.clone()],
    );
    tree.nodes[1].inputs = vec![color("Base Color")];
    tree.links[0] = link("Group.001", "Albedo", "BSDF", "Base Color", 0);
    let group = RawShaderTreeIr {
        name: "Leaf".into(),
        nodes: vec![
            node("Input", "NodeGroupInput", &[], vec![], vec![pigment]),
            node("Output", "NodeGroupOutput", &[], vec![output], vec![]),
        ],
        links: vec![link("Input", "Socket_3", "Output", "Albedo", 0)],
        interface_inputs: vec![],
        interface_outputs: vec![],
        drivers: vec![],
        driven_inputs: BTreeMap::new(),
    };
    (tree, BTreeMap::from([("Leaf".into(), group)]))
}

#[test]
fn color_drivers_combine_independent_channels_and_preserve_defaults() -> anyhow::Result<()> {
    let (mut tree, groups) = pigment_via_group();
    let channel = |index: u8, expression: &str| {
        serde_json::from_value(serde_json::json!({
            "node_name": "Group.001", "socket_identifier": "Socket_3", "socket_name": "Pigment",
            "array_index": index, "variables": {"s": "Senescence"}, "expr": expression
        }))
    };
    tree.drivers = vec![channel(2, "1 - s")?, channel(0, "s * 0.5")?];
    for drive_green in [false, true] {
        if drive_green {
            tree.drivers.push(channel(1, "s")?);
        }
        let result = lower_blender_material(&material(tree.clone()), &groups);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        for s in [0., 0.25, 0.5, 0.75, 1.] {
            let ctx = SurfaceSampleCtx {
                params: BTreeMap::from([("Senescence".into(), s)]),
                ..Default::default()
            };
            let actual = evaluate_openpbr(&result.surface, &result.expressions, &ctx).base_color;
            let green = if drive_green { s } else { 0.375 };
            let expected = bevy_math::Vec3::new(s * 0.5, green, 1. - s);
            assert!(
                actual.abs_diff_eq(expected, 1e-6),
                "{actual:?} != {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn shader_channels_reject_duplicates_alpha_scalar_and_whole_socket_conflicts() {
    let (mut tree, groups) = pigment_via_group();
    let mut channel = driver("Socket_3", "Senescence");
    channel.node_name = "Group.001".into();
    channel.array_index = Some(0);
    let mut whole = channel.clone();
    whole.array_index = None;
    let mut alpha = channel.clone();
    alpha.array_index = Some(3);
    for (drivers, reason) in [
        (vec![channel.clone(), channel.clone()], "duplicate"),
        (vec![whole.clone(), channel.clone()], "duplicate"),
        (vec![channel.clone(), whole], "duplicate"),
        (vec![alpha], "channel 3"),
    ] {
        tree.drivers = drivers;
        let result = lower_blender_material(&material(tree.clone()), &groups);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.message.contains(reason)),
            "{:?}",
            result.diagnostics
        );
    }
    let mut scalar = multiply();
    scalar.drivers.push(ShaderSocketDriverIr {
        array_index: Some(0),
        ..driver("Value", "Rain")
    });
    let result = lower_blender_material(&material(scalar), &groups);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("color or vector"))
    );
}

#[test]
fn drivers_require_one_unambiguous_target() {
    let mut tree = multiply();
    for id in ["", "removed_socket"] {
        tree.drivers = vec![driver(id, "Rain")];
        let result = lower_blender_material(&material(tree.clone()), &BTreeMap::new());
        assert!(result.diagnostics.iter().any(|d| d.node == "Math.001"
            && d.severity == DiagnosticSeverity::Error
            && d.message.contains("socket")));
    }
    tree.drivers = vec![driver("Value", "Rain"), driver("Value", "Retention")];
    let result = lower_blender_material(&material(tree.clone()), &BTreeMap::new());
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("duplicate"))
    );
    tree.nodes[0].inputs[1].name = "Scale".into();
    tree.drivers = vec![driver("", "Rain")];
    check_coat(tree, &BTreeMap::new(), 1.);
}

#[test]
fn shader_groups_keep_ids_separate_from_labels_and_reject_missing_outputs() {
    let mut tree = multiply();
    let inputs = vec![
        value("Socket_0", "Value", 1.),
        value("Socket_1", "Value", 0.),
    ];
    let outputs = vec![
        value("Socket_2", "Socket_3", 0.),
        value("Socket_3", "Result", 0.),
    ];
    tree.nodes[0] = node(
        "Math.001",
        "ShaderNodeGroup",
        &[("node_tree", SocketValue::Str("Nested".into()))],
        inputs.clone(),
        outputs.clone(),
    );
    tree.links[0].from_socket = "Socket_3".into();
    tree.drivers = vec![driver("Socket_0", "Rain")];
    let mut group = RawShaderTreeIr {
        name: "Nested".into(),
        nodes: vec![
            node("Input", "NodeGroupInput", &[], vec![], inputs),
            node("Output", "NodeGroupOutput", &[], outputs, vec![]),
        ],
        links: vec![link("Input", "Socket_0", "Output", "Socket_3", 0)],
        interface_inputs: vec![],
        interface_outputs: vec![],
        drivers: vec![],
        driven_inputs: BTreeMap::new(),
    };
    group.links[0].from_socket_name = "Value".into();
    let groups = BTreeMap::from([("Nested".into(), group)]);
    check_coat(tree.clone(), &groups, 1.);
    tree.nodes[0].outputs[1].identifier = "Missing".into();
    tree.links[0].from_socket = "Missing".into();
    let result = lower_blender_material(&material(tree), &groups);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error && d.message.contains("Missing"))
    );
}

#[test]
fn geometry_groups_and_modifiers_bind_by_id_even_when_labels_collide() {
    let mut project = ProjectIr::new("Rows", "Root");
    for (name, field, id) in [
        ("Count", "count", "Socket_1"),
        ("Socket_1", "other", "Socket_2"),
    ] {
        let mut input = mod_input(name, field, ValueType::Int, SocketValue::Int(3));
        input.source = InputSourceIr::ModifierSocket {
            identifier: id.into(),
        };
        project.inputs.push(input);
    }
    project.modifier_drivers.push(ModifierInputDriverIr {
        socket_identifier: "Socket_1".into(),
        socket_name: "Stale name".into(),
        variables: BTreeMap::new(),
        expr: DriverExprIr::Literal(7.),
    });
    let count = sock("Count", "NodeSocketInt", Some(SocketValue::Int(1)));
    let mesh = sock("Mesh", "NodeSocketGeometry", None);
    let inputs = vec![
        value("Socket_4", "Count", 1.),
        value("Socket_5", "Socket_4", 2.),
    ];
    let mut outputs = vec![mesh.clone(), mesh.clone()];
    outputs[0].identifier = "Socket_6".into();
    outputs[0].name = "Socket_7".into();
    outputs[1].identifier = "Socket_7".into();
    let nested = GeoTreeIr {
        name: "Nested".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("Input", "NodeGroupInput", &[], vec![], inputs.clone()),
            node(
                "Line",
                "GeometryNodeMeshLine",
                &[],
                vec![count],
                vec![mesh.clone()],
            ),
            node("Output", "NodeGroupOutput", &[], outputs.clone(), vec![]),
        ],
        links: vec![
            link("Input", "Socket_4", "Line", "Count", 0),
            link("Line", "Mesh", "Output", "Socket_7", 0),
        ],
    };
    let root = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: project.inputs.clone(),
        nodes: vec![
            node(
                "Input",
                "NodeGroupInput",
                &[],
                vec![],
                vec![
                    value("Socket_1", "Count", 3.),
                    value("Socket_2", "Socket_1", 3.),
                ],
            ),
            node(
                "Group",
                "GeometryNodeGroup",
                &[("node_tree", SocketValue::Str("Nested".into()))],
                inputs,
                outputs,
            ),
            node("Output", "NodeGroupOutput", &[], vec![mesh], vec![]),
        ],
        links: vec![
            link("Input", "Socket_1", "Group", "Socket_4", 0),
            link("Group", "Socket_7", "Output", "Mesh", 0),
        ],
    };
    project.geo_trees.insert(root.name.clone(), root);
    project.geo_trees.insert(nested.name.clone(), nested);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    assert_eq!(
        eval_full_geometry(&bundle, &BTreeMap::new())
            .points
            .positions
            .len(),
        7
    );
    project.modifier_drivers[0].socket_identifier = "gone".into();
    project.modifier_drivers[0].socket_name = "Count".into();
    assert!(analyze_project(&project).report.has_errors());
}

#[test]
fn legacy_labels_and_link_metadata_cannot_override_identifiers() {
    let mut tree = multiply();
    tree.nodes[0].inputs[0].identifier = "a".into();
    tree.nodes[0].inputs[1].identifier = "b".into();
    tree.driven_inputs
        .insert("Math.001.Value".into(), "Rain".into());
    let errors = |tree: &RawShaderTreeIr, needle: &str| {
        let result = lower_blender_material(&material(tree.clone()), &BTreeMap::new());
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Error && d.message.contains(needle)),
            "{:?}",
            result.diagnostics
        );
    };
    errors(&tree, "ambiguous");
    tree.nodes[0].inputs[1].name = "Scale".into();
    // Cached edge labels may predate a rename.
    tree.links[1].to_socket_name = "Volume".into();
    check_coat(tree.clone(), &BTreeMap::new(), 1.);
    tree.drivers.push(driver("a", "Retention"));
    errors(&tree, "duplicate");
    tree.drivers.clear();
    tree.links[0].to_socket = "removed".into();
    errors(&tree, "removed");
    tree.nodes[0].inputs[1].identifier = "a".into();
    errors(&tree, "duplicate");
}

#[test]
fn capture_distinguishes_geometry_selection_and_a_value_named_geometry() {
    let geometry = sock("Geometry", "NodeSocketGeometry", None);
    let select = sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true)));
    let mut project = ProjectIr::new("Capture", "Root");
    let tree = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Line",
                "GeometryNodeMeshLine",
                &[],
                vec![sock("Count", "NodeSocketInt", Some(SocketValue::Int(3)))],
                vec![sock("Mesh", "NodeSocketGeometry", None)],
            ),
            node(
                "Capture",
                "GeometryNodeCaptureAttribute",
                &[],
                vec![
                    geometry.clone(),
                    select.clone(),
                    value("Value_2", "Geometry", 0.375),
                ],
                vec![
                    geometry.clone(),
                    select,
                    value("Attribute_2", "Geometry", 0.),
                ],
            ),
            node(
                "Store",
                "GeometryNodeStoreNamedAttribute",
                &[],
                vec![
                    geometry.clone(),
                    sock(
                        "Name",
                        "NodeSocketString",
                        Some(SocketValue::Str("Captured".into())),
                    ),
                    value("Value", "Value", 0.),
                ],
                vec![geometry.clone()],
            ),
            node("Output", "NodeGroupOutput", &[], vec![geometry], vec![]),
        ],
        links: vec![
            link("Line", "Mesh", "Capture", "Geometry", 0),
            link("Capture", "Geometry", "Store", "Geometry", 0),
            link("Capture", "Attribute_2", "Store", "Value", 0),
            link("Store", "Geometry", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let result = eval_full_geometry(&bundle, &BTreeMap::new());
    assert_eq!(result.points.positions.len(), 3);
    assert_eq!(result.points.attr_f32("Captured", 2), 0.375);
}
