//! Grease Pencil nodes and `LAYER` domain codegen parity fixtures.

use super::{Case, case, links, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{
    BezierPointIr, BezierSplineIr, GeoTreeIr, GreasePencilLayerIr, GreasePencilObjectIr, ProjectIr,
    SocketValue,
};

pub(super) fn all() -> Vec<Case> {
    vec![grease_pencil_ops_and_layers(), list_broadcast_ops()]
}

fn poly(pts: &[[f32; 3]]) -> BezierSplineIr {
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

fn sample_gp() -> GreasePencilObjectIr {
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    GreasePencilObjectIr {
        name: "Sketch".into(),
        depth_order: Some("2D".into()),
        layers: vec![
            GreasePencilLayerIr {
                name: "Lines".into(),
                opacity: 0.9,
                local_transform: identity,
                splines: vec![poly(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]])],
                attributes: Vec::new(),
            },
            GreasePencilLayerIr {
                name: "Fills".into(),
                opacity: 0.5,
                local_transform: identity,
                splines: vec![poly(&[[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]])],
                attributes: Vec::new(),
            },
            GreasePencilLayerIr {
                name: "Lines".into(),
                opacity: 0.4,
                local_transform: identity,
                splines: vec![poly(&[[2.0, 0.0, 0.0], [3.0, 0.0, 0.0]])],
                attributes: Vec::new(),
            },
        ],
        attributes: Vec::new(),
    }
}

fn gp_ops_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "In",
            "NodeGroupInput",
            &[],
            vec![],
            vec![sock("Geometry", "Geometry")],
        ),
        node(
            "ToCurves",
            "GeometryNodeGreasePencilToCurves",
            &[],
            vec![
                sock("Grease Pencil", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value("Layers as Instances", SocketValue::Bool(true)),
            ],
            vec![sock("Curves", "Geometry")],
        ),
        node(
            "ToGp",
            "GeometryNodeCurvesToGreasePencil",
            &[],
            vec![
                sock("Curves", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value("Instances as Layers", SocketValue::Bool(true)),
            ],
            vec![sock("Grease Pencil", "Geometry")],
        ),
        node(
            "SelLines",
            "GeometryNodeInputNamedLayerSelection",
            &[],
            vec![value("Name", SocketValue::Str("Lines".into()))],
            vec![sock("Selection", "Bool")],
        ),
        node(
            "Merge",
            "GeometryNodeMergeLayers",
            &[("mode", "MERGE_BY_NAME")],
            vec![
                sock("Grease Pencil", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
            ],
            vec![sock("Grease Pencil", "Geometry")],
        ),
        node(
            "SetColor",
            "GeometryNodeSetGreasePencilColor",
            &[("mode", "STROKE")],
            vec![
                sock("Grease Pencil", "Geometry"),
                sock("Selection", "Bool"),
                value("Color", SocketValue::Vec3([0.25, 0.5, 0.75])),
                value("Opacity", SocketValue::Float(0.8)),
            ],
            vec![sock("Grease Pencil", "Geometry")],
        ),
        node(
            "SetSoft",
            "GeometryNodeSetGreasePencilSoftness",
            &[],
            vec![
                sock("Grease Pencil", "Geometry"),
                sock("Selection", "Bool"),
                value("Softness", SocketValue::Float(0.4)),
            ],
            vec![sock("Grease Pencil", "Geometry")],
        ),
        node(
            "SetDepth",
            "GeometryNodeSetGreasePencilDepth",
            &[("depth_order", "3D")],
            vec![sock("Grease Pencil", "Geometry")],
            vec![sock("Grease Pencil", "Geometry")],
        ),
        node(
            "LayerCount",
            "GeometryNodeAttributeDomainSize",
            &[("component", "GREASEPENCIL")],
            vec![sock("Geometry", "Geometry")],
            vec![sock("Layer Count", "Int")],
        ),
        store("n_layers", "LAYER", "INT", "Int"),
        node(
            "Out",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "Geometry")],
            vec![],
        ),
    ]
}

fn grease_pencil_ops_and_layers() -> Case {
    let wires = &[
        ("In.Geometry", "ToCurves.Grease Pencil"),
        ("ToCurves.Curves", "ToGp.Curves"),
        ("ToGp.Grease Pencil", "Merge.Grease Pencil"),
        ("Merge.Grease Pencil", "SetColor.Grease Pencil"),
        ("SelLines.Selection", "SetColor.Selection"),
        ("SetColor.Grease Pencil", "SetSoft.Grease Pencil"),
        ("SelLines.Selection", "SetSoft.Selection"),
        ("SetSoft.Grease Pencil", "SetDepth.Grease Pencil"),
        ("SetDepth.Grease Pencil", "LayerCount.Geometry"),
        ("SetDepth.Grease Pencil", "n_layers.Geometry"),
        ("LayerCount.Layer Count", "n_layers.Value"),
        ("n_layers.Geometry", "Out.Geometry"),
    ];
    let mut project = ProjectIr::new("grease_pencil_ops_and_layers", "Tree");
    project.input_grease_pencil = Some(sample_gp());
    project.geo_trees.insert(
        "Tree".to_string(),
        GeoTreeIr {
            name: "Tree".to_string(),
            interface_inputs: vec![],
            nodes: gp_ops_nodes(),
            links: links(wires),
        },
    );
    Case { project }
}

fn list_broadcast_ops() -> Case {
    let nodes = vec![
        node(
            "Idx",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![sock("Index", "Int")],
        ),
        node(
            "ListA",
            "GeometryNodeFieldToList",
            &[],
            vec![
                value("Count", SocketValue::Int(3)),
                sock("Field_0", "Float"),
            ],
            vec![sock("List_0", "Float")],
        ),
        node(
            "ListB",
            "GeometryNodeFieldToList",
            &[],
            vec![
                value("Count", SocketValue::Int(6)),
                value("Field_0", SocketValue::Float(10.0)),
            ],
            vec![sock("List_0", "Float")],
        ),
        node(
            "Add",
            "ShaderNodeMath",
            &[("operation", "ADD")],
            vec![sock("Value", "Float"), sock("Value_001", "Float")],
            vec![sock("Value", "Float")],
        ),
        node(
            "IdxList",
            "GeometryNodeFieldToList",
            &[],
            vec![value("Count", SocketValue::Int(6)), sock("Field_0", "Int")],
            vec![sock("List_0", "Int")],
        ),
        node(
            "Gather",
            "GeometryNodeListGetItem",
            &[("socket_type", "FLOAT")],
            vec![sock("List", "Float"), sock("Index", "Int")],
            vec![sock("Value", "Float")],
        ),
        node(
            "Pick",
            "GeometryNodeListGetItem",
            &[("socket_type", "FLOAT")],
            vec![sock("List", "Float"), sock("Index", "Int")],
            vec![sock("Value", "Float")],
        ),
        store("list_val", "POINT", "FLOAT", "Float"),
    ];
    let wires = &[
        ("Idx.Index", "ListA.Field_0"),
        ("ListA.List_0", "Add.Value"),
        ("ListB.List_0", "Add.Value_001"),
        ("Idx.Index", "IdxList.Field_0"),
        ("Add.Value", "Gather.List"),
        ("IdxList.List_0", "Gather.Index"),
        ("Gather.Value", "Pick.List"),
        ("Idx.Index", "Pick.Index"),
        ("In.Geometry", "list_val.Geometry"),
        ("Pick.Value", "list_val.Value"),
        ("list_val.Geometry", "Out.Geometry"),
    ];
    case("list_broadcast_ops", two_quads(vec![]), nodes, wires)
}
