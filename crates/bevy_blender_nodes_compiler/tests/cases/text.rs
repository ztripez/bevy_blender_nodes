//! String to Curves and runtime string nodes diagnose what they cannot lay out or evaluate.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::analyze_project;
use bevy_blender_nodes_ir::{
    CurveObjectIr, DiagnosticSeverity, FontIr, GeoTreeIr, GlyphIr, GraphNodeIr, NodeLinkIr,
    NodeSocketIr, ProjectIr, SocketValue,
};

fn text(value: &str) -> SocketValue {
    SocketValue::Str(value.into())
}

fn geo(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

/// Diagnostics of `severity` for `nodes` whose `result` feeds the group output, with a font
/// `Exported` that has an `a` glyph.
fn report(
    mut nodes: Vec<GraphNodeIr>,
    mut links: Vec<NodeLinkIr>,
    result: (&str, &str),
    severity: DiagnosticSeverity,
) -> String {
    nodes.push(node(
        "Out",
        "NodeGroupOutput",
        &[],
        vec![geo("Geometry")],
        vec![],
    ));
    links.push(link(result.0, result.1, "Out", "Geometry", 0));
    let mut project = ProjectIr::new("text", "Tree");
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes,
        links,
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let glyph = GlyphIr {
        width: Some(0.5),
        outline: CurveObjectIr::default(),
    };
    project.fonts.insert(
        "Exported".into(),
        FontIr {
            builtin: true,
            ascent: 0.8,
            descent: 0.2,
            glyphs: [(u32::from('a'), glyph)].into_iter().collect(),
        },
    );
    analyze_project(&project)
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == severity)
        .map(|d| [d.node.as_str(), d.message.as_str()].join(": "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn string_to_curves(string: NodeSocketIr, font: &str) -> GraphNodeIr {
    node(
        "Text",
        "GeometryNodeStringToCurves",
        &[],
        vec![
            string,
            sock("Size", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
            sock("Align X", "NodeSocketMenu", Some(text("Left"))),
            sock("Font", "NodeSocketFont", Some(text(font))),
        ],
        vec![
            geo("Curve Instances"),
            sock("Remainder", "NodeSocketString", None),
        ],
    )
}

fn literal(value: &str) -> NodeSocketIr {
    sock("String", "NodeSocketString", Some(text(value)))
}

fn errors(nodes: Vec<GraphNodeIr>, links: Vec<NodeLinkIr>) -> String {
    report(
        nodes,
        links,
        ("Text", "Curve Instances"),
        DiagnosticSeverity::Error,
    )
}

#[test]
fn string_to_curves_needs_an_exported_font_with_every_glyph() {
    assert_eq!(
        errors(vec![string_to_curves(literal("aa"), "Exported")], vec![]),
        ""
    );
    let missing = errors(vec![string_to_curves(literal("a"), "Other")], vec![]);
    assert!(
        missing.contains("font `Other` was not exported"),
        "{missing}"
    );
    let glyphs = errors(vec![string_to_curves(literal("ab"), "Exported")], vec![]);
    assert!(glyphs.contains("no exported glyph for ['b']"), "{glyphs}");
}

#[test]
fn string_to_curves_rejects_a_linked_menu_and_warns_for_runtime_strings() {
    let menu = node(
        "Menu",
        "FunctionNodeInputString",
        &[("string", text("Center"))],
        vec![],
        vec![sock("String", "NodeSocketString", None)],
    );
    let linked = errors(
        vec![menu, string_to_curves(literal("a"), "Exported")],
        vec![link("Menu", "String", "Text", "Align X", 0)],
    );
    assert!(
        linked.contains("linked `Align X` input is unsupported"),
        "{linked}"
    );

    let size = node(
        "Size",
        "GeometryNodeAttributeDomainSize",
        &[("component", text("MESH"))],
        vec![geo("Geometry")],
        vec![sock("Point Count", "NodeSocketInt", None)],
    );
    let number = node(
        "Number",
        "FunctionNodeValueToString",
        &[("data_type", text("INT"))],
        vec![sock("Value", "NodeSocketInt", None)],
        vec![sock("String", "NodeSocketString", None)],
    );
    let warnings = report(
        vec![
            size,
            number,
            string_to_curves(sock("String", "NodeSocketString", None), "Exported"),
        ],
        vec![
            link("Size", "Point Count", "Number", "Value", 0),
            link("Number", "String", "Text", "String", 0),
        ],
        ("Text", "Curve Instances"),
        DiagnosticSeverity::Warning,
    );
    assert!(warnings.contains("computed at runtime"), "{warnings}");
}

#[test]
fn string_to_curves_rejects_a_list_of_strings() {
    let list = node(
        "List",
        "GeometryNodeFieldToList",
        &[],
        vec![
            sock("Count", "NodeSocketInt", Some(SocketValue::Int(3))),
            sock("Field_0", "NodeSocketInt", Some(SocketValue::Int(1))),
        ],
        vec![sock("List_0", "NodeSocketInt", None)],
    );
    let number = node(
        "Number",
        "FunctionNodeValueToString",
        &[("data_type", text("INT"))],
        vec![sock("Value", "NodeSocketInt", None)],
        vec![sock("String", "NodeSocketString", None)],
    );
    let found = errors(
        vec![
            list,
            number,
            string_to_curves(sock("String", "NodeSocketString", None), "Exported"),
        ],
        vec![
            link("List", "List_0", "Number", "Value", 0),
            link("Number", "String", "Text", "String", 0),
        ],
    );
    assert!(
        found.contains("Text: list operands of string nodes are unsupported"),
        "{found}"
    );
}
