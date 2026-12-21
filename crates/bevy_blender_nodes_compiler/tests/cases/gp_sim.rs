//! Compiler, interpreter, and codegen tests for Grease Pencil Geometry Nodes,
//! `LAYER` domain operations, and explicit diagnostics for `DeformCurvesOnSurface` / `XPBDSolver`.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, eval_full_geometry, generate_bevy_plugin_crate,
};
use bevy_blender_nodes_core::{AttrColumn, GreasePencilDepthOrder};
use bevy_blender_nodes_ir::{
    AttrDomainIr, BezierPointIr, BezierSplineIr, DiagnosticSeverity, GeoTreeIr,
    GreasePencilLayerIr, GreasePencilObjectIr, MeshIr, NodeSocketIr, ProjectIr, SocketValue,
};
use std::{collections::BTreeMap, path::Path};

fn geo_sock(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn bool_sock(name: &str, v: bool) -> NodeSocketIr {
    sock(name, "NodeSocketBool", Some(SocketValue::Bool(v)))
}

fn int_sock(name: &str, v: i32) -> NodeSocketIr {
    sock(name, "NodeSocketInt", Some(SocketValue::Int(v)))
}

fn float_sock(name: &str, v: f32) -> NodeSocketIr {
    sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)))
}

fn vec_sock(name: &str, v: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)))
}

fn str_sock(name: &str, v: &str) -> NodeSocketIr {
    sock(
        name,
        "NodeSocketString",
        Some(SocketValue::Str(v.to_string())),
    )
}

fn poly_line(pts: &[[f32; 3]]) -> BezierSplineIr {
    BezierSplineIr {
        spline_type: Some("POLY".into()),
        resolution_u: 1,
        cyclic: false,
        order_u: None,
        knots_mode: None,
        weights: Vec::new(),
        points: pts
            .iter()
            .copied()
            .map(|co| BezierPointIr {
                co,
                handle_left: co,
                handle_right: co,
                radius: 1.0,
                tilt: 0.0,
                handle_left_type: None,
                handle_right_type: None,
            })
            .collect(),
    }
}

fn sample_gp_object() -> GreasePencilObjectIr {
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let translate_y2 = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 1.0,
    ];
    GreasePencilObjectIr {
        name: "Sketch".into(),
        depth_order: Some("2D".into()),
        layers: vec![
            GreasePencilLayerIr {
                name: "Lines".into(),
                opacity: 0.8,
                local_transform: identity,
                splines: vec![poly_line(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]])],
                attributes: Vec::new(),
            },
            GreasePencilLayerIr {
                name: "Fills".into(),
                opacity: 0.5,
                local_transform: translate_y2,
                splines: vec![poly_line(&[[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]])],
                attributes: Vec::new(),
            },
            GreasePencilLayerIr {
                name: "Lines".into(),
                opacity: 0.4,
                local_transform: identity,
                splines: vec![poly_line(&[[2.0, 0.0, 0.0], [3.0, 0.0, 0.0]])],
                attributes: Vec::new(),
            },
        ],
        attributes: Vec::new(),
    }
}

fn project_with_gp(tree: GeoTreeIr) -> ProjectIr {
    let mut project = ProjectIr::new("gp_test", "Main");
    project.input_grease_pencil = Some(sample_gp_object());
    project.geo_trees.insert("Main".into(), tree);
    project
}

fn build_gp_styling_tree() -> GeoTreeIr {
    GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![geo_sock("Geometry")],
            ),
            node(
                "SelLines",
                "GeometryNodeInputNamedLayerSelection",
                &[],
                vec![str_sock("Name", "Lines")],
                vec![bool_sock("Selection", false)],
            ),
            node(
                "Merge",
                "GeometryNodeMergeLayers",
                &[("mode", SocketValue::Str("MERGE_BY_NAME".into()))],
                vec![geo_sock("Grease Pencil"), bool_sock("Selection", true)],
                vec![geo_sock("Grease Pencil")],
            ),
            node(
                "SetColor",
                "GeometryNodeSetGreasePencilColor",
                &[("mode", SocketValue::Str("STROKE".into()))],
                vec![
                    geo_sock("Grease Pencil"),
                    bool_sock("Selection", true),
                    vec_sock("Color", [0.2, 0.4, 0.8]),
                    float_sock("Opacity", 0.75),
                ],
                vec![geo_sock("Grease Pencil")],
            ),
            node(
                "SetFill",
                "GeometryNodeSetGreasePencilColor",
                &[("mode", SocketValue::Str("FILL".into()))],
                vec![
                    geo_sock("Grease Pencil"),
                    bool_sock("Selection", true),
                    vec_sock("Color", [1.0, 0.5, 0.0]),
                    float_sock("Opacity", 0.25),
                ],
                vec![geo_sock("Grease Pencil")],
            ),
            node(
                "SetSoft",
                "GeometryNodeSetGreasePencilSoftness",
                &[],
                vec![
                    geo_sock("Grease Pencil"),
                    bool_sock("Selection", true),
                    float_sock("Softness", 0.6),
                ],
                vec![geo_sock("Grease Pencil")],
            ),
            node(
                "SetDepth",
                "GeometryNodeSetGreasePencilDepth",
                &[("depth_order", SocketValue::Str("3D".into()))],
                vec![geo_sock("Grease Pencil")],
                vec![geo_sock("Grease Pencil")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Geometry", "Merge", "Grease Pencil", 0),
            link("Merge", "Grease Pencil", "SetColor", "Grease Pencil", 0),
            link("SelLines", "Selection", "SetColor", "Selection", 0),
            link("SetColor", "Grease Pencil", "SetFill", "Grease Pencil", 0),
            link("SetFill", "Grease Pencil", "SetSoft", "Grease Pencil", 0),
            link("SelLines", "Selection", "SetSoft", "Selection", 0),
            link("SetSoft", "Grease Pencil", "SetDepth", "Grease Pencil", 0),
            link("SetDepth", "Grease Pencil", "Out", "Geometry", 0),
        ],
    }
}

#[test]
fn gp_merge_color_depth_softness_and_named_layer_selection() {
    let bundle = analyze_project(&project_with_gp(build_gp_styling_tree()));
    assert!(
        !bundle.report.has_errors(),
        "diagnostics: {:?}",
        bundle.report.diagnostics
    );
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    let Some(gp) = out.grease_pencil.as_deref() else {
        panic!("expected Grease Pencil output");
    };
    assert_eq!(gp.depth_order, GreasePencilDepthOrder::Order3D);
    assert_eq!(gp.layer_count(), 2);
    assert_eq!(gp.layers[0].name, "Lines");
    assert_eq!(gp.layers[1].name, "Fills");
    let lines_strokes = gp.layers[0]
        .strokes
        .as_deref()
        .map_or(0, |c| c.splines.len());
    assert_eq!(lines_strokes, 2);
    let lines_soft = gp.layers[0].strokes.as_deref().and_then(|c| {
        c.splines[0]
            .attributes
            .get(&(AttrDomainIr::Curve, "softness".into()))
    });
    assert_eq!(lines_soft, Some(&AttrColumn::Float(vec![0.6])));
    let fills_soft = gp.layers[1].strokes.as_deref().and_then(|c| {
        c.splines[0]
            .attributes
            .get(&(AttrDomainIr::Curve, "softness".into()))
    });
    assert_eq!(fills_soft, Some(&AttrColumn::Float(vec![0.0])));
    let files = generate_bevy_plugin_crate(&bundle, "gp_ops_gen", Path::new("../.."));
    assert!(files.is_ok(), "codegen failed: {:?}", files.err());
}

fn build_gp_layer_domain_tree() -> GeoTreeIr {
    GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![geo_sock("Geometry")],
            ),
            node(
                "ToCurves",
                "GeometryNodeGreasePencilToCurves",
                &[],
                vec![
                    geo_sock("Grease Pencil"),
                    bool_sock("Selection", true),
                    bool_sock("Layers as Instances", true),
                ],
                vec![geo_sock("Curves")],
            ),
            node(
                "ToGp",
                "GeometryNodeCurvesToGreasePencil",
                &[],
                vec![
                    geo_sock("Curves"),
                    bool_sock("Selection", true),
                    bool_sock("Instances as Layers", true),
                ],
                vec![geo_sock("Grease Pencil")],
            ),
            node(
                "StoreLayer",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("LAYER".into())),
                    ("data_type", SocketValue::Str("INT".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "layer_tag"),
                    int_sock("Value", 7),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "LayerCount",
                "GeometryNodeAttributeDomainSize",
                &[("component", SocketValue::Str("GREASEPENCIL".into()))],
                vec![geo_sock("Geometry")],
                vec![int_sock("Layer Count", 0)],
            ),
            node(
                "Dup",
                "GeometryNodeDuplicateElements",
                &[("domain", SocketValue::Str("LAYER".into()))],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    int_sock("Amount", 2),
                ],
                vec![geo_sock("Geometry"), int_sock("Duplicate Index", 0)],
            ),
            node(
                "StoreCount",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("LAYER".into())),
                    ("data_type", SocketValue::Str("INT".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "orig_layers"),
                    int_sock("Value", 0),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Geometry", "ToCurves", "Grease Pencil", 0),
            link("ToCurves", "Curves", "ToGp", "Curves", 0),
            link("ToGp", "Grease Pencil", "StoreLayer", "Geometry", 0),
            link("StoreLayer", "Geometry", "LayerCount", "Geometry", 0),
            link("StoreLayer", "Geometry", "Dup", "Geometry", 0),
            link("Dup", "Geometry", "StoreCount", "Geometry", 0),
            link("LayerCount", "Layer Count", "StoreCount", "Value", 0),
            link("StoreCount", "Geometry", "Out", "Geometry", 0),
        ],
    }
}

#[test]
fn gp_conversion_and_layer_domain_operations() {
    let bundle = analyze_project(&project_with_gp(build_gp_layer_domain_tree()));
    assert!(
        !bundle.report.has_errors(),
        "diagnostics: {:?}",
        bundle.report.diagnostics
    );
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    let Some(gp) = out.grease_pencil.as_deref() else {
        panic!("expected Grease Pencil output");
    };
    assert_eq!(gp.layer_count(), 6);
    assert_eq!(
        gp.attributes.get("layer_tag"),
        Some(&AttrColumn::Int(vec![7; 6]))
    );
    assert_eq!(
        gp.attributes.get("orig_layers"),
        Some(&AttrColumn::Int(vec![3; 6]))
    );
}

#[test]
fn deform_curves_and_xpbd_emit_explicit_diagnostics() {
    for (bl_idname, in_sock, out_sock, needle) in [
        (
            "GeometryNodeDeformCurvesOnSurface",
            "Curves",
            "Curves",
            "Deform Curves on Surface",
        ),
        ("GeometryNodeXPBDSolver", "World", "World", "XPBD Solver"),
    ] {
        let mut project = ProjectIr::new("diag_test", "Main");
        project.input_mesh = Some(MeshIr::default());
        project.geo_trees.insert(
            "Main".into(),
            GeoTreeIr {
                name: "Main".into(),
                interface_inputs: vec![],
                nodes: vec![
                    node(
                        "In",
                        "NodeGroupInput",
                        &[],
                        vec![],
                        vec![geo_sock("Geometry")],
                    ),
                    node(
                        "Target",
                        bl_idname,
                        &[],
                        vec![geo_sock(in_sock)],
                        vec![geo_sock(out_sock)],
                    ),
                    node(
                        "Out",
                        "NodeGroupOutput",
                        &[],
                        vec![geo_sock("Geometry")],
                        vec![],
                    ),
                ],
                links: vec![
                    link("In", "Geometry", "Target", in_sock, 0),
                    link("Target", out_sock, "Out", "Geometry", 0),
                ],
            },
        );
        let bundle = analyze_project(&project);
        assert!(
            bundle.report.diagnostics.iter().any(|d| {
                d.severity == DiagnosticSeverity::Error
                    && d.bl_idname == bl_idname
                    && d.message.contains(needle)
            }),
            "expected explicit error diagnostic for {bl_idname}, got: {:?}",
            bundle.report.diagnostics
        );
    }
}
