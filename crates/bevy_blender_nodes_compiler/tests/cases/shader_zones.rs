//! Repeat zones, closures and bundles in shader trees.

use super::shader_support::*;
use super::{link, node, sock};
use bevy_blender_nodes_ir::{GraphNodeIr, NodeLinkIr, NodeSocketIr, SocketValue};
use bevy_math::Vec3;
use openpbr_core::SurfaceSampleCtx;

fn item(identifier: &str, name: &str, bl_idname: &str, value: Option<SocketValue>) -> NodeSocketIr {
    let mut socket = sock(name, bl_idname, value);
    socket.identifier = identifier.into();
    socket
}

fn number(identifier: &str, name: &str, value: f32) -> NodeSocketIr {
    item(
        identifier,
        name,
        "NodeSocketFloat",
        Some(SocketValue::Float(value)),
    )
}

fn add(name: &str) -> GraphNodeIr {
    node(
        name,
        "ShaderNodeMath",
        &[("operation", text("ADD"))],
        vec![
            number("Value", "Value", 0.0),
            number("Value_001", "Value", 0.0),
        ],
        vec![out("Value", "NodeSocketFloat")],
    )
}

fn evaluated(nodes: Vec<GraphNodeIr>, links: Vec<NodeLinkIr>, from: (&str, &str)) -> Vec3 {
    let lowered = emission(nodes, links, from);
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    sample(&lowered, &SurfaceSampleCtx::standard_test())
}

/// `total = 1; repeat: total += Iteration + 1`.
fn repeat_nodes(iterations: f32) -> (Vec<GraphNodeIr>, Vec<NodeLinkIr>) {
    let mut input = node(
        "In",
        "GeometryNodeRepeatInput",
        &[],
        vec![
            number("Iterations", "Iterations", iterations),
            number("Item_0", "Total", 1.0),
        ],
        vec![
            out("Iteration", "NodeSocketInt"),
            item("Item_0", "Total", "NodeSocketFloat", None),
        ],
    );
    input.paired_output_node = Some("Out".into());
    let output = node(
        "Out",
        "GeometryNodeRepeatOutput",
        &[],
        vec![number("Item_0", "Total", 0.0)],
        vec![item("Item_0", "Total", "NodeSocketFloat", None)],
    );
    let mut step = add("Step");
    step.inputs[1] = number("Value_001", "Value", 1.0);
    let links = vec![
        link("In", "Iteration", "Step", "Value", 0),
        link("In", "Item_0", "Sum", "Value", 0),
        link("Step", "Value", "Sum", "Value_001", 0),
        link("Sum", "Value", "Out", "Item_0", 0),
    ];
    (vec![input, output, step, add("Sum")], links)
}

#[test]
fn repeat_zone_is_unrolled() {
    for (iterations, expected) in [(0.0, 1.0), (1.0, 2.0), (4.0, 11.0)] {
        let (nodes, links) = repeat_nodes(iterations);
        close(
            evaluated(nodes, links, ("Out", "Item_0")),
            Vec3::splat(expected),
        );
    }
    let (nodes, links) = repeat_nodes(1000.0);
    let lowered = emission(nodes, links, ("Out", "Item_0"));
    assert_ne!(errors(&lowered), [] as [String; 0]);
}

#[test]
fn closure_is_inlined_with_its_arguments() {
    let mut input = node(
        "In",
        "NodeClosureInput",
        &[],
        vec![],
        vec![item("Item_0", "X", "NodeSocketFloat", None)],
    );
    input.paired_output_node = Some("Closure".into());
    let body = node(
        "Closure",
        "NodeClosureOutput",
        &[],
        vec![number("Item_0", "Y", 0.0)],
        vec![out("Closure", "NodeSocketClosure")],
    );
    let evaluate = node(
        "Eval",
        "NodeEvaluateClosure",
        &[],
        vec![
            item("Closure", "Closure", "NodeSocketClosure", None),
            number("Item_0", "X", 2.5),
        ],
        vec![item("Item_0", "Y", "NodeSocketFloat", None)],
    );
    let links = vec![
        link("Closure", "Closure", "Eval", "Closure", 0),
        link("In", "Item_0", "Double", "Value", 0),
        link("In", "Item_0", "Double", "Value_001", 0),
        link("Double", "Value", "Closure", "Item_0", 0),
    ];
    let nodes = vec![input, body, evaluate, add("Double")];
    close(
        evaluated(nodes, links, ("Eval", "Item_0")),
        Vec3::splat(5.0),
    );
}

#[test]
fn bundles_carry_values_and_shaders() {
    let combine = node(
        "Combine",
        "NodeCombineBundle",
        &[],
        vec![
            number("Item_0", "Gain", 3.0),
            item("Item_1", "Look", "NodeSocketShader", None),
        ],
        vec![out("Bundle", "NodeSocketBundle")],
    );
    let separate = || {
        node(
            "Separate",
            "NodeSeparateBundle",
            &[],
            vec![item("Bundle", "Bundle", "NodeSocketBundle", None)],
            vec![
                item("Item_0", "Look", "NodeSocketShader", None),
                item("Item_1", "Gain", "NodeSocketFloat", None),
            ],
        )
    };
    let bundle = link("Combine", "Bundle", "Separate", "Bundle", 0);
    close(
        evaluated(
            vec![combine.clone(), separate()],
            vec![bundle.clone()],
            ("Separate", "Item_1"),
        ),
        Vec3::splat(3.0),
    );
    let emit = node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.2, 0.4, 0.6]), float("Strength", 1.0)],
        vec![shader_out()],
    );
    let lowered = lower(
        vec![emit, combine, separate()],
        vec![
            link("Emit", "BSDF", "Combine", "Item_1", 0),
            bundle,
            link("Separate", "Item_0", "Output", "Surface", 0),
        ],
    );
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    close(
        sample(&lowered, &SurfaceSampleCtx::standard_test()),
        Vec3::new(0.2, 0.4, 0.6),
    );
}

#[test]
fn joined_bundles_keep_the_first_duplicate() {
    let combine = |name: &str, items: &[(&str, f32)]| {
        node(
            name,
            "NodeCombineBundle",
            &[],
            items
                .iter()
                .enumerate()
                .map(|(i, (item_name, value))| number(&format!("Item_{i}"), item_name, *value))
                .collect(),
            vec![out("Bundle", "NodeSocketBundle")],
        )
    };
    let join = node(
        "Join",
        "NodeJoinBundle",
        &[],
        vec![item("Bundle", "Bundle", "NodeSocketBundle", None)],
        vec![out("Bundle", "NodeSocketBundle")],
    );
    let separate = node(
        "Separate",
        "NodeSeparateBundle",
        &[],
        vec![item("Bundle", "Bundle", "NodeSocketBundle", None)],
        vec![
            item("Item_0", "A", "NodeSocketFloat", None),
            item("Item_1", "B", "NodeSocketFloat", None),
        ],
    );
    let nodes = vec![
        combine("First", &[("A", 2.0)]),
        combine("Second", &[("A", 7.0), ("B", 3.0)]),
        join,
        separate,
    ];
    let links = vec![
        link("Second", "Bundle", "Join", "Bundle", 1),
        link("First", "Bundle", "Join", "Bundle", 0),
        link("Join", "Bundle", "Separate", "Bundle", 0),
    ];
    for (socket, expected) in [("Item_0", 2.0), ("Item_1", 3.0)] {
        close(
            evaluated(nodes.clone(), links.clone(), ("Separate", socket)),
            Vec3::splat(expected),
        );
    }
}
