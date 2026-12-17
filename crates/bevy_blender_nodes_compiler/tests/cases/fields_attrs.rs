//! Dual-backend unit & codegen tests for Track 4 (`geo-fields-attrs`).

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::{analyze_project, codegen::generate_plugin, eval_full_geometry};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::{
    AlphaModeIr, AttrDomainIr as Domain, AttributeValuesIr as Values, DynamicItemIr, GeoTreeIr,
    GraphNodeIr, MaterialIr, MeshIr, NamedAttributeIr, ProjectIr, SocketValue,
};
use std::collections::BTreeMap;

fn make_mat(name: &str) -> MaterialIr {
    MaterialIr {
        name: name.into(),
        double_sided: false,
        alpha_mode: AlphaModeIr::Opaque,
        textures: Vec::new(),
        raw_blender_tree: None,
        openpbr: None,
        expressions: None,
    }
}

fn check_codegen(bundle: &bevy_blender_nodes_compiler::CompiledAssetBundle, module: &str) -> Result<()> {
    let errors: Vec<_> = bundle
        .report
        .diagnostics
        .iter()
        .filter(|d| matches!(d.severity, bevy_blender_nodes_ir::DiagnosticSeverity::Error))
        .collect();
    assert!(errors.is_empty(), "unexpected diagnostics: {errors:?}");
    let files = generate_plugin(bundle, module, None, None)?;
    syn::parse_file(&files.lib_rs)?;
    Ok(())
}

fn store_attr_node(name: &str, data_type: &str, domain: &str, attr: &str, val_sock: &str) -> GraphNodeIr {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    let val_def = (val_sock == "NodeSocketFloat").then_some(SocketValue::Float(9.0));
    node(
        name,
        "GeometryNodeStoreNamedAttribute",
        &[
            ("data_type", SocketValue::Str(data_type.into())),
            ("domain", SocketValue::Str(domain.into())),
        ],
        vec![
            geom(),
            sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
            sock("Name", "NodeSocketString", Some(SocketValue::Str(attr.into()))),
            sock("Value", val_sock, val_def),
        ],
        vec![geom()],
    )
}

fn mesh_line_node(name: &str, count: i32, offset: [f32; 3]) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeMeshLine",
        &[
            ("mode", SocketValue::Str("OFFSET".into())),
            ("count_mode", SocketValue::Str("TOTAL".into())),
        ],
        vec![
            sock("Count", "NodeSocketInt", Some(SocketValue::Int(count))),
            sock("Start Location", "NodeSocketVector", Some(SocketValue::Vec3([0.; 3]))),
            sock("Offset", "NodeSocketVector", Some(SocketValue::Vec3(offset))),
        ],
        vec![sock("Mesh", "NodeSocketGeometry", None)],
    )
}

fn line_grid_project(name: &str) -> ProjectIr {
    let mut project = ProjectIr::new(name, "Main");
    project.input_mesh = Some(MeshIr {
        positions: vec![[0., 0., 0.], [1., 0., 0.], [2., 0., 0.], [3., 0., 0.]],
        edges: vec![[0, 1], [1, 2], [2, 3]],
        face_offsets: vec![0],
        face_corners: vec![],
        attributes: vec![
            NamedAttributeIr {
                name: "weight".into(),
                domain: Domain::Point,
                values: Values::Float(vec![0.0, 2.0, 4.0, 6.0]),
            },
            NamedAttributeIr {
                name: "src_tag".into(),
                domain: Domain::Point,
                values: Values::Int(vec![10, 20, 30, 40]),
            },
        ],
        ..MeshIr::default()
    });
    project
}

fn capture_node() -> GraphNodeIr {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    let mut cap = node(
        "Cap",
        "GeometryNodeCaptureAttribute",
        &[("domain", SocketValue::Str("POINT".into()))],
        vec![
            geom(),
            sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
            sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
            sock("Value_001", "NodeSocketInt", Some(SocketValue::Int(0))),
            sock("__extend__", "NodeSocketVirtual", None),
        ],
        vec![
            geom(),
            sock("Selection", "NodeSocketBool", None),
            sock("Attribute", "NodeSocketFloat", None),
            sock("Attribute_001", "NodeSocketInt", None),
            sock("__extend__", "NodeSocketVirtual", None),
        ],
    );
    cap.dynamic_items = vec![
        DynamicItemIr { identifier: "Value".into(), name: "weight".into(), data_type: "FLOAT".into() },
        DynamicItemIr { identifier: "Value_001".into(), name: "index".into(), data_type: "INT".into() },
    ];
    cap
}

fn named_attr_node(name: &str, attr: &str, data_type: &str, out_ty: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeInputNamedAttribute",
        &[("data_type", SocketValue::Str(data_type.into()))],
        vec![sock("Name", "NodeSocketString", Some(SocketValue::Str(attr.into())))],
        vec![
            sock("Attribute", out_ty, None),
            sock("Exists", "NodeSocketBool", None),
        ],
    )
}

#[test]
fn input_named_attr_exists_and_capture_multi_item_with_selection() -> Result<()> {
    let mut project = line_grid_project("CapAndExists");
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("In", "NodeGroupInput", &[], vec![], vec![geom()]),
            node("Idx", "GeometryNodeInputIndex", &[], vec![], vec![sock("Index", "NodeSocketInt", None)]),
            node(
                "Mod",
                "FunctionNodeCompare",
                &[("data_type", SocketValue::Str("INT".into())), ("operation", SocketValue::Str("EQUAL".into()))],
                vec![sock("A", "NodeSocketInt", Some(SocketValue::Int(0))), sock("B", "NodeSocketInt", Some(SocketValue::Int(0)))],
                vec![sock("Result", "NodeSocketBool", None)],
            ),
            node(
                "MathMod",
                "ShaderNodeMath",
                &[("operation", SocketValue::Str("MODULO".into()))],
                vec![sock("Value", "NodeSocketFloat", None), sock("Value_001", "NodeSocketFloat", Some(SocketValue::Float(2.0)))],
                vec![sock("Value", "NodeSocketFloat", None)],
            ),
            named_attr_node("ReadW", "weight", "FLOAT", "NodeSocketFloat"),
            named_attr_node("ReadMiss", "absent", "FLOAT", "NodeSocketFloat"),
            capture_node(),
            store_attr_node("StoreExists", "BOOLEAN", "POINT", "w_exists", "NodeSocketBool"),
            store_attr_node("StoreMiss", "BOOLEAN", "POINT", "m_exists", "NodeSocketBool"),
            store_attr_node("StoreCapSel", "BOOLEAN", "POINT", "cap_sel", "NodeSocketBool"),
            store_attr_node("StoreCap1", "INT", "POINT", "cap_i", "NodeSocketInt"),
            node("Out", "NodeGroupOutput", &[], vec![geom()], vec![]),
        ],
        links: vec![
            link("Idx", "Index", "MathMod", "Value", 0),
            link("MathMod", "Value", "Mod", "A", 0),
            link("In", "Geometry", "Cap", "Geometry", 0),
            link("Mod", "Result", "Cap", "Selection", 0),
            link("ReadW", "Attribute", "Cap", "Value", 0),
            link("Idx", "Index", "Cap", "Value_001", 0),
            link("Cap", "Geometry", "StoreExists", "Geometry", 0),
            link("ReadW", "Exists", "StoreExists", "Value", 0),
            link("StoreExists", "Geometry", "StoreMiss", "Geometry", 0),
            link("ReadMiss", "Exists", "StoreMiss", "Value", 0),
            link("StoreMiss", "Geometry", "StoreCapSel", "Geometry", 0),
            link("Cap", "Selection", "StoreCapSel", "Value", 0),
            link("StoreCapSel", "Geometry", "StoreCap1", "Geometry", 0),
            link("Cap", "Attribute_001", "StoreCap1", "Value", 0),
            link("StoreCap1", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    check_codegen(&bundle, "cap_exists")?;
    let out: GeoData = eval_full_geometry(&bundle, &BTreeMap::new());
    assert_eq!(out.points.attributes.get(&(Domain::Point, "w_exists".into())), Some(&AttrColumn::Bool(vec![true; 4])));
    assert_eq!(out.points.attributes.get(&(Domain::Point, "m_exists".into())), Some(&AttrColumn::Bool(vec![false; 4])));
    assert_eq!(out.points.attributes.get(&(Domain::Point, "cap_sel".into())), Some(&AttrColumn::Bool(vec![true, false, true, false])));
    assert_eq!(out.points.attributes.get(&(Domain::Point, "cap_i".into())), Some(&AttrColumn::Int(vec![0, 0, 2, 0])));
    Ok(())
}

fn attr_ops_nodes() -> Vec<GraphNodeIr> {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    vec![
        node("In", "NodeGroupInput", &[], vec![], vec![geom()]),
        named_attr_node("ReadW", "weight", "FLOAT", "NodeSocketFloat"),
        node(
            "Blur",
            "GeometryNodeBlurAttribute",
            &[("data_type", SocketValue::Str("FLOAT".into()))],
            vec![
                sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Iterations", "NodeSocketInt", Some(SocketValue::Int(1))),
                sock("Weight", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
            ],
            vec![sock("Value", "NodeSocketFloat", None)],
        ),
        store_attr_node("StoreBlur", "FLOAT", "POINT", "blurred", "NodeSocketFloat"),
        node(
            "Rename",
            "GeometryNodeRenameAttribute",
            &[],
            vec![
                geom(),
                sock("Mode", "NodeSocketMenu", Some(SocketValue::Str("Prefix".into()))),
                sock("Old", "NodeSocketString", Some(SocketValue::Str("src_".into()))),
                sock("New", "NodeSocketString", Some(SocketValue::Str("dst_".into()))),
                sock("Overwrite", "NodeSocketBool", Some(SocketValue::Bool(true))),
            ],
            vec![geom()],
        ),
        node(
            "IdConst",
            "FunctionNodeInputInt",
            &[("integer", SocketValue::Int(77))],
            vec![],
            vec![sock("Integer", "NodeSocketInt", None)],
        ),
        node(
            "SetID",
            "GeometryNodeSetID",
            &[],
            vec![geom(), sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))), sock("ID", "NodeSocketInt", Some(SocketValue::Int(0)))],
            vec![geom()],
        ),
        node(
            "RepMat",
            "GeometryNodeReplaceMaterial",
            &[],
            vec![geom(), sock("Old", "NodeSocketMaterial", Some(SocketValue::Str("MatA".into()))), sock("New", "NodeSocketMaterial", Some(SocketValue::Str("MatB".into())))],
            vec![geom()],
        ),
        node(
            "SamplePos",
            "FunctionNodeInputVector",
            &[("vector", SocketValue::Vec3([2.4, 0.0, 0.0]))],
            vec![],
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
        node(
            "SampleEdge",
            "GeometryNodeSampleNearest",
            &[("domain", SocketValue::Str("EDGE".into()))],
            vec![geom(), sock("Sample Position", "NodeSocketVector", Some(SocketValue::Vec3([0.0; 3])))],
            vec![sock("Index", "NodeSocketInt", None)],
        ),
        node(
            "SampleEdgeLinked",
            "GeometryNodeSampleNearest",
            &[("domain", SocketValue::Str("EDGE".into()))],
            vec![geom(), sock("Sample Position", "NodeSocketVector", Some(SocketValue::Vec3([0.0; 3])))],
            vec![sock("Index", "NodeSocketInt", None)],
        ),
        store_attr_node("StoreNear", "INT", "POINT", "near_edge", "NodeSocketInt"),
        store_attr_node("StoreNearLinked", "INT", "POINT", "near_edge_linked", "NodeSocketInt"),
        node("Out", "NodeGroupOutput", &[], vec![geom()], vec![]),
    ]
}

#[test]
fn blur_rename_set_id_replace_material_and_sample_nearest_domains() -> Result<()> {
    let mut project = line_grid_project("AttrOps");
    project.materials = vec![make_mat("MatA"), make_mat("MatB")];
    if let Some(m) = &mut project.input_mesh {
        m.face_offsets = vec![0, 4];
        m.face_corners = vec![0, 1, 2, 3];
        m.face_materials = vec![0];
    }
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: attr_ops_nodes(),
        links: vec![
            link("ReadW", "Attribute", "Blur", "Value", 0),
            link("In", "Geometry", "StoreBlur", "Geometry", 0),
            link("Blur", "Value", "StoreBlur", "Value", 0),
            link("StoreBlur", "Geometry", "Rename", "Geometry", 0),
            link("Rename", "Geometry", "SetID", "Geometry", 0),
            link("IdConst", "Integer", "SetID", "ID", 0),
            link("SetID", "Geometry", "RepMat", "Geometry", 0),
            link("RepMat", "Geometry", "SampleEdge", "Geometry", 0),
            link("RepMat", "Geometry", "SampleEdgeLinked", "Geometry", 0),
            link("SamplePos", "Vector", "SampleEdgeLinked", "Sample Position", 0),
            link("RepMat", "Geometry", "StoreNear", "Geometry", 0),
            link("SampleEdge", "Index", "StoreNear", "Value", 0),
            link("StoreNear", "Geometry", "StoreNearLinked", "Geometry", 0),
            link("SampleEdgeLinked", "Index", "StoreNearLinked", "Value", 0),
            link("StoreNearLinked", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    check_codegen(&bundle, "attr_ops")?;
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    assert_eq!(out.points.attributes.get(&(Domain::Point, "blurred".into())), Some(&AttrColumn::Float(vec![1.0, 2.0, 4.0, 5.0])));
    assert!(out.points.attributes.contains_key(&(Domain::Point, "dst_tag".into())));
    assert!(!out.points.attributes.contains_key(&(Domain::Point, "src_tag".into())));
    assert_eq!(out.points.attributes.get(&(Domain::Point, "id".into())), Some(&AttrColumn::Int(vec![77; 4])));
    assert_eq!(out.points.face_materials, vec![1]);
    assert_eq!(out.points.attributes.get(&(Domain::Point, "near_edge".into())), Some(&AttrColumn::Int(vec![0, 0, 1, 2])));
    assert_eq!(out.points.attributes.get(&(Domain::Point, "near_edge_linked".into())), Some(&AttrColumn::Int(vec![2; 4])));
    Ok(())
}

fn transfer_node(name: &str, mode: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeTransferAttributes",
        &[],
        vec![
            sock("Target", "NodeSocketGeometry", None),
            sock("Target Point ID", "NodeSocketInt", Some(SocketValue::Int(0))),
            sock("Source", "NodeSocketGeometry", None),
            sock("Source Point ID", "NodeSocketInt", Some(SocketValue::Int(0))),
            sock("Pattern Mode", "NodeSocketMenu", Some(SocketValue::Str(mode.into()))),
            sock("Attribute Names", "NodeSocketString", None),
            sock("Exclude Names", "NodeSocketBool", Some(SocketValue::Bool(false))),
        ],
        vec![sock("Target", "NodeSocketGeometry", None)],
    )
}

#[test]
fn transfer_attributes_with_field_to_list_and_get_attribute_names() -> Result<()> {
    let mut project = ProjectIr::new("TransferTest", "Main");
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            mesh_line_node("SrcLine", 3, [1., 0., 0.]),
            mesh_line_node("TgtLine", 3, [0., 1., 0.]),
            node("Idx", "GeometryNodeInputIndex", &[], vec![], vec![sock("Index", "NodeSocketInt", None)]),
            store_attr_node("StoreSrc", "INT", "POINT", "tag_val", "NodeSocketInt"),
            store_attr_node("StoreOther", "FLOAT", "POINT", "float_val", "NodeSocketFloat"),
            node(
                "FTL",
                "GeometryNodeFieldToList",
                &[],
                vec![sock("Count", "NodeSocketInt", Some(SocketValue::Int(1))), sock("Field_0", "NodeSocketString", Some(SocketValue::Str("tag_*".into())))],
                vec![sock("List_0", "NodeSocketString", None)],
            ),
            transfer_node("Transfer", "Wildcard"),
            node(
                "GetNames",
                "GeometryNodeGetAttributeNames",
                &[],
                vec![
                    geom(),
                    sock("Filter Data Type", "NodeSocketBool", Some(SocketValue::Bool(true))),
                    sock("Data Type", "NodeSocketMenu", Some(SocketValue::Str("Float".into()))),
                    sock("Filter Domain", "NodeSocketBool", Some(SocketValue::Bool(true))),
                    sock("Domain", "NodeSocketMenu", Some(SocketValue::Str("Point".into()))),
                ],
                vec![sock("Names", "NodeSocketString", None)],
            ),
            transfer_node("Transfer2", "Exact"),
            node("Out", "NodeGroupOutput", &[], vec![geom()], vec![]),
        ],
        links: vec![
            link("SrcLine", "Mesh", "StoreSrc", "Geometry", 0),
            link("Idx", "Index", "StoreSrc", "Value", 0),
            link("StoreSrc", "Geometry", "StoreOther", "Geometry", 0),
            link("TgtLine", "Mesh", "Transfer", "Target", 0),
            link("StoreOther", "Geometry", "Transfer", "Source", 0),
            link("FTL", "List_0", "Transfer", "Attribute Names", 0),
            link("StoreOther", "Geometry", "GetNames", "Geometry", 0),
            link("Transfer", "Target", "Transfer2", "Target", 0),
            link("StoreOther", "Geometry", "Transfer2", "Source", 0),
            link("GetNames", "Names", "Transfer2", "Attribute Names", 0),
            link("Transfer2", "Target", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    check_codegen(&bundle, "transfer_test")?;
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    assert_eq!(out.points.attributes.get(&(Domain::Point, "tag_val".into())), Some(&AttrColumn::Int(vec![0, 1, 2])));
    assert_eq!(out.points.attributes.get(&(Domain::Point, "float_val".into())), Some(&AttrColumn::Float(vec![9.0; 3])));
    Ok(())
}
