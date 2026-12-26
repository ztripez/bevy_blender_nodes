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
        displacement_method: None,
        textures: Vec::new(),
        raw_blender_tree: None,
        openpbr: None,
        expressions: None,
    }
}

fn check_codegen(
    bundle: &bevy_blender_nodes_compiler::CompiledAssetBundle,
    module: &str,
) -> Result<()> {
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

fn store_attr_node(
    name: &str,
    data_type: &str,
    domain: &str,
    attr: &str,
    val_sock: &str,
) -> GraphNodeIr {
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
            sock(
                "Name",
                "NodeSocketString",
                Some(SocketValue::Str(attr.into())),
            ),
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
            sock(
                "Start Location",
                "NodeSocketVector",
                Some(SocketValue::Vec3([0.; 3])),
            ),
            sock(
                "Offset",
                "NodeSocketVector",
                Some(SocketValue::Vec3(offset)),
            ),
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
        DynamicItemIr {
            identifier: "Value".into(),
            name: "weight".into(),
            data_type: "FLOAT".into(),
        },
        DynamicItemIr {
            identifier: "Value_001".into(),
            name: "index".into(),
            data_type: "INT".into(),
        },
    ];
    cap
}

fn named_attr_node(name: &str, attr: &str, data_type: &str, out_ty: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeInputNamedAttribute",
        &[("data_type", SocketValue::Str(data_type.into()))],
        vec![sock(
            "Name",
            "NodeSocketString",
            Some(SocketValue::Str(attr.into())),
        )],
        vec![
            sock("Attribute", out_ty, None),
            sock("Exists", "NodeSocketBool", None),
        ],
    )
}

fn cap_exists_tree() -> GeoTreeIr {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node("In", "NodeGroupInput", &[], vec![], vec![geom()]),
            node(
                "Idx",
                "GeometryNodeInputIndex",
                &[],
                vec![],
                vec![sock("Index", "NodeSocketInt", None)],
            ),
            node(
                "Mod",
                "FunctionNodeCompare",
                &[
                    ("data_type", SocketValue::Str("INT".into())),
                    ("operation", SocketValue::Str("EQUAL".into())),
                ],
                vec![
                    sock("A", "NodeSocketInt", Some(SocketValue::Int(0))),
                    sock("B", "NodeSocketInt", Some(SocketValue::Int(0))),
                ],
                vec![sock("Result", "NodeSocketBool", None)],
            ),
            node(
                "MathMod",
                "ShaderNodeMath",
                &[("operation", SocketValue::Str("MODULO".into()))],
                vec![
                    sock("Value", "NodeSocketFloat", None),
                    sock(
                        "Value_001",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(2.0)),
                    ),
                ],
                vec![sock("Value", "NodeSocketFloat", None)],
            ),
            named_attr_node("ReadW", "weight", "FLOAT", "NodeSocketFloat"),
            named_attr_node("ReadMiss", "absent", "FLOAT", "NodeSocketFloat"),
            capture_node(),
            store_attr_node(
                "StoreExists",
                "BOOLEAN",
                "POINT",
                "w_exists",
                "NodeSocketBool",
            ),
            store_attr_node(
                "StoreMiss",
                "BOOLEAN",
                "POINT",
                "m_exists",
                "NodeSocketBool",
            ),
            store_attr_node(
                "StoreCapSel",
                "BOOLEAN",
                "POINT",
                "cap_sel",
                "NodeSocketBool",
            ),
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
    }
}

#[test]
fn input_named_attr_exists_and_capture_multi_item_with_selection() -> Result<()> {
    let mut project = line_grid_project("CapAndExists");
    let tree = cap_exists_tree();
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    check_codegen(&bundle, "cap_exists")?;
    let out: GeoData = eval_full_geometry(&bundle, &BTreeMap::new());
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "w_exists".into())),
        Some(&AttrColumn::Bool(vec![true; 4]))
    );
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "m_exists".into())),
        Some(&AttrColumn::Bool(vec![false; 4]))
    );
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "cap_sel".into())),
        Some(&AttrColumn::Bool(vec![true, false, true, false]))
    );
    assert_eq!(
        out.points.attributes.get(&(Domain::Point, "cap_i".into())),
        Some(&AttrColumn::Int(vec![0, 0, 2, 0]))
    );
    Ok(())
}

fn attr_edit_nodes() -> Vec<GraphNodeIr> {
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
                sock(
                    "Mode",
                    "NodeSocketMenu",
                    Some(SocketValue::Str("Prefix".into())),
                ),
                sock(
                    "Old",
                    "NodeSocketString",
                    Some(SocketValue::Str("src_".into())),
                ),
                sock(
                    "New",
                    "NodeSocketString",
                    Some(SocketValue::Str("dst_".into())),
                ),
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
            vec![
                geom(),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock("ID", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![geom()],
        ),
        node(
            "RepMat",
            "GeometryNodeReplaceMaterial",
            &[],
            vec![
                geom(),
                sock(
                    "Old",
                    "NodeSocketMaterial",
                    Some(SocketValue::Str("MatA".into())),
                ),
                sock(
                    "New",
                    "NodeSocketMaterial",
                    Some(SocketValue::Str("MatB".into())),
                ),
            ],
            vec![geom()],
        ),
    ]
}

fn sample_nearest_nodes() -> Vec<GraphNodeIr> {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    vec![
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
            vec![
                geom(),
                sock(
                    "Sample Position",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
            ],
            vec![sock("Index", "NodeSocketInt", None)],
        ),
        node(
            "SampleEdgeLinked",
            "GeometryNodeSampleNearest",
            &[("domain", SocketValue::Str("EDGE".into()))],
            vec![
                geom(),
                sock(
                    "Sample Position",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
            ],
            vec![sock("Index", "NodeSocketInt", None)],
        ),
        store_attr_node("StoreNear", "INT", "POINT", "near_edge", "NodeSocketInt"),
        store_attr_node(
            "StoreNearLinked",
            "INT",
            "POINT",
            "near_edge_linked",
            "NodeSocketInt",
        ),
        node("Out", "NodeGroupOutput", &[], vec![geom()], vec![]),
    ]
}

fn attr_ops_nodes() -> Vec<GraphNodeIr> {
    let mut nodes = attr_edit_nodes();
    nodes.extend(sample_nearest_nodes());
    nodes
}

#[test]
fn blur_rename_set_id_replace_material_and_sample_nearest_domains() -> Result<()> {
    let mut project = line_grid_project("AttrOps");
    project.materials = vec![make_mat(""), make_mat("MatA"), make_mat("MatB")];
    if let Some(m) = &mut project.input_mesh {
        m.face_offsets = vec![0, 4];
        m.face_corners = vec![0, 1, 2, 3];
        m.material_slots = Some(vec![1]);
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
            link(
                "SamplePos",
                "Vector",
                "SampleEdgeLinked",
                "Sample Position",
                0,
            ),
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
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "blurred".into())),
        Some(&AttrColumn::Float(vec![1.0, 2.0, 4.0, 5.0]))
    );
    assert!(
        out.points
            .attributes
            .contains_key(&(Domain::Point, "dst_tag".into()))
    );
    assert!(
        !out.points
            .attributes
            .contains_key(&(Domain::Point, "src_tag".into()))
    );
    assert_eq!(
        out.points.attributes.get(&(Domain::Point, "id".into())),
        Some(&AttrColumn::Int(vec![77; 4]))
    );
    assert_eq!(out.points.material_slots, vec![2]);
    assert_eq!(out.points.face_materials, vec![0]);
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "near_edge".into())),
        Some(&AttrColumn::Int(vec![0, 0, 1, 2]))
    );
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "near_edge_linked".into())),
        Some(&AttrColumn::Int(vec![2; 4]))
    );
    Ok(())
}

fn transfer_node(name: &str, mode: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeTransferAttributes",
        &[],
        vec![
            sock("Target", "NodeSocketGeometry", None),
            sock(
                "Target Point ID",
                "NodeSocketInt",
                Some(SocketValue::Int(0)),
            ),
            sock("Source", "NodeSocketGeometry", None),
            sock(
                "Source Point ID",
                "NodeSocketInt",
                Some(SocketValue::Int(0)),
            ),
            sock(
                "Pattern Mode",
                "NodeSocketMenu",
                Some(SocketValue::Str(mode.into())),
            ),
            sock("Attribute Names", "NodeSocketString", None),
            sock(
                "Exclude Names",
                "NodeSocketBool",
                Some(SocketValue::Bool(false)),
            ),
        ],
        vec![sock("Target", "NodeSocketGeometry", None)],
    )
}

fn transfer_tree() -> GeoTreeIr {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            mesh_line_node("SrcLine", 3, [1., 0., 0.]),
            mesh_line_node("TgtLine", 3, [0., 1., 0.]),
            node(
                "Idx",
                "GeometryNodeInputIndex",
                &[],
                vec![],
                vec![sock("Index", "NodeSocketInt", None)],
            ),
            store_attr_node("StoreSrc", "INT", "POINT", "tag_val", "NodeSocketInt"),
            store_attr_node(
                "StoreOther",
                "FLOAT",
                "POINT",
                "float_val",
                "NodeSocketFloat",
            ),
            node(
                "FTL",
                "GeometryNodeFieldToList",
                &[],
                vec![
                    sock("Count", "NodeSocketInt", Some(SocketValue::Int(1))),
                    sock(
                        "Field_0",
                        "NodeSocketString",
                        Some(SocketValue::Str("tag_*".into())),
                    ),
                ],
                vec![sock("List_0", "NodeSocketString", None)],
            ),
            transfer_node("Transfer", "Wildcard"),
            node(
                "GetNames",
                "GeometryNodeGetAttributeNames",
                &[],
                vec![
                    geom(),
                    sock(
                        "Filter Data Type",
                        "NodeSocketBool",
                        Some(SocketValue::Bool(true)),
                    ),
                    sock(
                        "Data Type",
                        "NodeSocketMenu",
                        Some(SocketValue::Str("Float".into())),
                    ),
                    sock(
                        "Filter Domain",
                        "NodeSocketBool",
                        Some(SocketValue::Bool(true)),
                    ),
                    sock(
                        "Domain",
                        "NodeSocketMenu",
                        Some(SocketValue::Str("Point".into())),
                    ),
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
    }
}

#[test]
fn transfer_attributes_with_field_to_list_and_get_attribute_names() -> Result<()> {
    let mut project = ProjectIr::new("TransferTest", "Main");
    let tree = transfer_tree();
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    check_codegen(&bundle, "transfer_test")?;
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "tag_val".into())),
        Some(&AttrColumn::Int(vec![0, 1, 2]))
    );
    assert_eq!(
        out.points
            .attributes
            .get(&(Domain::Point, "float_val".into())),
        Some(&AttrColumn::Float(vec![9.0; 3]))
    );
    Ok(())
}

fn stats_field_nodes() -> Vec<GraphNodeIr> {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    vec![
        node("In", "NodeGroupInput", &[], vec![], vec![geom()]),
        named_attr_node("ReadW", "w", "FLOAT", "NodeSocketFloat"),
        named_attr_node("ReadGrp", "grp", "INT", "NodeSocketInt"),
        node(
            "Accum",
            "GeometryNodeAccumulateField",
            &[
                ("data_type", SocketValue::Str("FLOAT".into())),
                ("domain", SocketValue::Str("POINT".into())),
            ],
            vec![
                sock("Value", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                sock("Group Index", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![
                sock("Leading", "NodeSocketFloat", None),
                sock("Trailing", "NodeSocketFloat", None),
                sock("Total", "NodeSocketFloat", None),
            ],
        ),
        node(
            "AtIdx",
            "GeometryNodeFieldAtIndex",
            &[
                ("data_type", SocketValue::Str("FLOAT".into())),
                ("domain", SocketValue::Str("POINT".into())),
            ],
            vec![
                sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Index", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![sock("Value", "NodeSocketFloat", None)],
        ),
        node(
            "Idx",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![sock("Index", "NodeSocketInt", None)],
        ),
        node(
            "SubIdx",
            "FunctionNodeIntegerMath",
            &[("operation", SocketValue::Str("SUBTRACT".into()))],
            vec![
                sock("Value", "NodeSocketInt", Some(SocketValue::Int(3))),
                sock("Value_001", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![sock("Value", "NodeSocketInt", None)],
        ),
        node(
            "OnDom",
            "GeometryNodeFieldOnDomain",
            &[
                ("data_type", SocketValue::Str("FLOAT".into())),
                ("domain", SocketValue::Str("POINT".into())),
            ],
            vec![sock(
                "Value",
                "NodeSocketFloat",
                Some(SocketValue::Float(0.0)),
            )],
            vec![sock("Value", "NodeSocketFloat", None)],
        ),
    ]
}

fn stats_summary_nodes() -> Vec<GraphNodeIr> {
    let geom = || sock("Geometry", "NodeSocketGeometry", None);
    vec![
        node(
            "Avg",
            "GeometryNodeFieldAverage",
            &[
                ("data_type", SocketValue::Str("FLOAT".into())),
                ("domain", SocketValue::Str("POINT".into())),
            ],
            vec![
                sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Group Index", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![
                sock("Mean", "NodeSocketFloat", None),
                sock("Median", "NodeSocketFloat", None),
            ],
        ),
        node(
            "MinMax",
            "GeometryNodeFieldMinAndMax",
            &[
                ("data_type", SocketValue::Str("FLOAT".into())),
                ("domain", SocketValue::Str("POINT".into())),
            ],
            vec![
                sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Group Index", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![
                sock("Min", "NodeSocketFloat", None),
                sock("Max", "NodeSocketFloat", None),
            ],
        ),
        node(
            "Var",
            "GeometryNodeFieldVariance",
            &[
                ("data_type", SocketValue::Str("FLOAT".into())),
                ("domain", SocketValue::Str("POINT".into())),
            ],
            vec![
                sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Group Index", "NodeSocketInt", Some(SocketValue::Int(0))),
            ],
            vec![
                sock("Standard Deviation", "NodeSocketFloat", None),
                sock("Variance", "NodeSocketFloat", None),
            ],
        ),
        store_attr_node("SLead", "FLOAT", "POINT", "lead", "NodeSocketFloat"),
        store_attr_node("STrail", "FLOAT", "POINT", "trail", "NodeSocketFloat"),
        store_attr_node("STotal", "FLOAT", "POINT", "total", "NodeSocketFloat"),
        store_attr_node("SAt", "FLOAT", "POINT", "at_idx", "NodeSocketFloat"),
        store_attr_node("SFace", "FLOAT", "FACE", "face_avg", "NodeSocketFloat"),
        store_attr_node("SMean", "FLOAT", "POINT", "mean", "NodeSocketFloat"),
        store_attr_node("SMed", "FLOAT", "POINT", "median", "NodeSocketFloat"),
        store_attr_node("SMin", "FLOAT", "POINT", "min_v", "NodeSocketFloat"),
        store_attr_node("SMax", "FLOAT", "POINT", "max_v", "NodeSocketFloat"),
        store_attr_node("SStd", "FLOAT", "POINT", "stddev", "NodeSocketFloat"),
        store_attr_node("SVar", "FLOAT", "POINT", "variance", "NodeSocketFloat"),
        node("Out", "NodeGroupOutput", &[], vec![geom()], vec![]),
    ]
}

fn stats_graph_nodes() -> Vec<GraphNodeIr> {
    let mut nodes = stats_field_nodes();
    nodes.extend(stats_summary_nodes());
    nodes
}

fn stats_graph_links() -> Vec<bevy_blender_nodes_ir::NodeLinkIr> {
    vec![
        link("ReadW", "Attribute", "Accum", "Value", 0),
        link("ReadGrp", "Attribute", "Accum", "Group Index", 0),
        link("Idx", "Index", "SubIdx", "Value_001", 0),
        link("ReadW", "Attribute", "AtIdx", "Value", 0),
        link("SubIdx", "Value", "AtIdx", "Index", 0),
        link("ReadW", "Attribute", "OnDom", "Value", 0),
        link("ReadW", "Attribute", "Avg", "Value", 0),
        link("ReadGrp", "Attribute", "Avg", "Group Index", 0),
        link("ReadW", "Attribute", "MinMax", "Value", 0),
        link("ReadGrp", "Attribute", "MinMax", "Group Index", 0),
        link("ReadW", "Attribute", "Var", "Value", 0),
        link("ReadGrp", "Attribute", "Var", "Group Index", 0),
        link("In", "Geometry", "SLead", "Geometry", 0),
        link("Accum", "Leading", "SLead", "Value", 0),
        link("SLead", "Geometry", "STrail", "Geometry", 0),
        link("Accum", "Trailing", "STrail", "Value", 0),
        link("STrail", "Geometry", "STotal", "Geometry", 0),
        link("Accum", "Total", "STotal", "Value", 0),
        link("STotal", "Geometry", "SAt", "Geometry", 0),
        link("AtIdx", "Value", "SAt", "Value", 0),
        link("SAt", "Geometry", "SFace", "Geometry", 0),
        link("OnDom", "Value", "SFace", "Value", 0),
        link("SFace", "Geometry", "SMean", "Geometry", 0),
        link("Avg", "Mean", "SMean", "Value", 0),
        link("SMean", "Geometry", "SMed", "Geometry", 0),
        link("Avg", "Median", "SMed", "Value", 0),
        link("SMed", "Geometry", "SMin", "Geometry", 0),
        link("MinMax", "Min", "SMin", "Value", 0),
        link("SMin", "Geometry", "SMax", "Geometry", 0),
        link("MinMax", "Max", "SMax", "Value", 0),
        link("SMax", "Geometry", "SStd", "Geometry", 0),
        link("Var", "Standard Deviation", "SStd", "Value", 0),
        link("SStd", "Geometry", "SVar", "Geometry", 0),
        link("Var", "Variance", "SVar", "Value", 0),
        link("SVar", "Geometry", "Out", "Geometry", 0),
    ]
}

#[test]
fn field_eval_accumulate_at_index_on_domain_and_stats() -> Result<()> {
    let mut project = ProjectIr::new("FieldStats", "Main");
    project.input_mesh = Some(MeshIr {
        positions: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
        edges: vec![[0, 1], [1, 2], [2, 3], [3, 0]],
        face_offsets: vec![0, 4],
        face_corners: vec![0, 1, 2, 3],
        attributes: vec![
            NamedAttributeIr {
                name: "w".into(),
                domain: Domain::Point,
                values: Values::Float(vec![1.0, 3.0, 2.0, 6.0]),
            },
            NamedAttributeIr {
                name: "grp".into(),
                domain: Domain::Point,
                values: Values::Int(vec![0, 0, 1, 1]),
            },
        ],
        ..MeshIr::default()
    });
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: stats_graph_nodes(),
        links: stats_graph_links(),
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    check_codegen(&bundle, "field_stats")?;
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    let get_f = |dom, k: &str| out.points.attributes.get(&(dom, k.into()));
    assert_eq!(
        get_f(Domain::Point, "lead"),
        Some(&AttrColumn::Float(vec![1.0, 4.0, 2.0, 8.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "trail"),
        Some(&AttrColumn::Float(vec![0.0, 1.0, 0.0, 2.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "total"),
        Some(&AttrColumn::Float(vec![4.0, 4.0, 8.0, 8.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "at_idx"),
        Some(&AttrColumn::Float(vec![6.0, 2.0, 3.0, 1.0]))
    );
    assert_eq!(
        get_f(Domain::Face, "face_avg"),
        Some(&AttrColumn::Float(vec![3.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "mean"),
        Some(&AttrColumn::Float(vec![2.0, 2.0, 4.0, 4.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "median"),
        Some(&AttrColumn::Float(vec![2.0, 2.0, 4.0, 4.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "min_v"),
        Some(&AttrColumn::Float(vec![1.0, 1.0, 2.0, 2.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "max_v"),
        Some(&AttrColumn::Float(vec![3.0, 3.0, 6.0, 6.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "stddev"),
        Some(&AttrColumn::Float(vec![1.0, 1.0, 2.0, 2.0]))
    );
    assert_eq!(
        get_f(Domain::Point, "variance"),
        Some(&AttrColumn::Float(vec![1.0, 1.0, 4.0, 4.0]))
    );

    let t1 = bevy_math::Mat4::from_translation(bevy_math::Vec3::new(1.0, 2.0, 0.0));
    let t2 = bevy_math::Mat4::from_translation(bevy_math::Vec3::new(3.0, -1.0, 4.0));
    let acc_mat = out.accumulate_field_mat4(
        Domain::Point,
        Domain::Point,
        3,
        bevy_blender_nodes_core::AccumulateMode::Leading,
        |i| i32::from(i >= 2),
        |i| if i % 2 == 0 { t1 } else { t2 },
    );
    assert!((acc_mat.w_axis.truncate() - bevy_math::Vec3::new(4.0, 1.0, 4.0)).length() < 1e-5);
    Ok(())
}

#[test]
fn delete_and_separate_mesh_domains() {
    use bevy_blender_nodes_core::DeleteMode;

    // 1. Direct core truth-table checks for DeleteGeometry & SeparateGeometry across domains/modes.
    let grid = make_two_quad_mesh_for_tier1c();
    let del_pt_only_face =
        grid.clone()
            .delete_geometry(Domain::Point, DeleteMode::OnlyFace, |_, i| i == 0);
    assert_eq!(del_pt_only_face.points.len(), 6);
    assert_eq!(del_pt_only_face.points.edges.len(), 7);
    assert_eq!(del_pt_only_face.points.face_count(), 1);

    let del_pt_edge_face =
        grid.clone()
            .delete_geometry(Domain::Point, DeleteMode::EdgeFace, |_, i| i == 0);
    assert_eq!(del_pt_edge_face.points.len(), 6);
    assert_eq!(del_pt_edge_face.points.edges.len(), 5);
    assert_eq!(del_pt_edge_face.points.face_count(), 1);

    let del_edge_all = grid
        .clone()
        .delete_geometry(Domain::Edge, DeleteMode::All, |_, e| e < 2);
    assert_eq!(del_edge_all.points.edges.len(), 5);
    assert_eq!(del_edge_all.points.len(), 6);

    let del_face_all = grid
        .clone()
        .delete_geometry(Domain::Face, DeleteMode::All, |_, f| f == 0);
    assert_eq!(del_face_all.points.face_count(), 1);
    assert_eq!(del_face_all.points.len(), 4);
    let del_face_ef = grid
        .clone()
        .delete_geometry(Domain::Face, DeleteMode::EdgeFace, |_, f| f == 0);
    assert_eq!(del_face_ef.points.len(), 6);
    assert_eq!(del_face_ef.points.edges.len(), 4);

    let (sep_f0, sep_f1) = grid.separate_geometry(Domain::Face, |_, f| f == 0);
    assert_eq!(sep_f0.points.face_count(), 1);
    assert_eq!(sep_f1.points.face_count(), 1);
}

#[test]
fn merge_and_delete_on_point_clouds_and_curves() {
    use bevy_blender_nodes_core::{DeleteMode, EvaluatedCurve, EvaluatedSpline, MergeDistanceMode};
    use bevy_math::Vec3;

    // Point cloud MergeByDistance(All + Selection) & MergeByDistance(Connected ignored on cloud).
    let cloud =
        GeoData::from_point_fields(4, |_, i| (Vec3::new((i % 2) as f32 * 0.05, 0.0, 0.0), 1.0));
    let cloud_merged =
        cloud
            .clone()
            .merge_by_distance_with_mode(MergeDistanceMode::All, 0.2, |_, i| i < 3);
    assert_eq!(cloud_merged.points.len(), 2);
    let cloud_conn =
        cloud.merge_by_distance_with_mode(MergeDistanceMode::Connected, 1.0, |_, _| true);
    assert_eq!(cloud_conn.points.len(), 4);

    let two_splines = GeoData::from_curves(std::sync::Arc::new(EvaluatedCurve::from(vec![
        EvaluatedSpline::from_polyline(
            vec![Vec3::ZERO, Vec3::X, Vec3::X * 2.0, Vec3::X * 3.0],
            vec![1.0; 4],
            vec![0.0; 4],
            true,
        ),
        EvaluatedSpline::from_polyline(
            vec![Vec3::Y, Vec3::Y * 2.0],
            vec![1.0; 2],
            vec![0.0; 2],
            false,
        ),
    ])));
    let del_curve = two_splines
        .clone()
        .delete_geometry(Domain::Curve, DeleteMode::All, |_, c| c == 0);
    assert_eq!(del_curve.domain_len(Domain::Curve), 1);
    // Blender 5.3 keeps the spline whole and cyclic, and ignores the mesh delete mode.
    for mode in [DeleteMode::All, DeleteMode::OnlyFace] {
        let del_ctrl = two_splines
            .clone()
            .delete_geometry(Domain::Point, mode, |_, i| i == 1);
        assert!(
            del_ctrl
                .curves
                .as_ref()
                .is_some_and(|c| c.splines[0].cyclic)
        );
        assert_eq!(
            del_ctrl.curves.as_ref().map(|c| c.control_point_count()),
            Some(5)
        );
    }
}

fn merge_source_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "Grid",
            "GeometryNodeMeshGrid",
            &[],
            vec![
                sock("Size X", "NodeSocketFloat", Some(SocketValue::Float(2.0))),
                sock("Size Y", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                sock("Vertices X", "NodeSocketInt", Some(SocketValue::Int(3))),
                sock("Vertices Y", "NodeSocketInt", Some(SocketValue::Int(2))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "Idx",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![sock("Index", "NodeSocketInt", None)],
        ),
        node(
            "Mod",
            "ShaderNodeMath",
            &[("operation", SocketValue::Str("MODULO".into()))],
            vec![
                sock("Value", "NodeSocketFloat", None),
                sock(
                    "Value_001",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(2.0)),
                ),
            ],
            vec![sock("Value", "NodeSocketFloat", None)],
        ),
        node(
            "SelLt",
            "FunctionNodeCompare",
            &[
                ("data_type", SocketValue::Str("INT".into())),
                ("operation", SocketValue::Str("LESS_THAN".into())),
            ],
            vec![
                sock("A", "NodeSocketInt", None),
                sock("B", "NodeSocketInt", Some(SocketValue::Int(4))),
            ],
            vec![sock("Result", "NodeSocketBool", None)],
        ),
        node(
            "MergePts",
            "GeometryNodeMergePoints",
            &[],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", None),
                sock("Merge ID", "NodeSocketInt", None),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
    ]
}

fn delete_branch_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "Grid2",
            "GeometryNodeMeshGrid",
            &[],
            vec![
                sock("Size X", "NodeSocketFloat", Some(SocketValue::Float(0.2))),
                sock("Size Y", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                sock("Vertices X", "NodeSocketInt", Some(SocketValue::Int(3))),
                sock("Vertices Y", "NodeSocketInt", Some(SocketValue::Int(2))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "MergeDist",
            "GeometryNodeMergeByDistance",
            &[("mode", SocketValue::Str("CONNECTED".into()))],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", None),
                sock(
                    "Mode",
                    "NodeSocketMenu",
                    Some(SocketValue::Str("Connected".into())),
                ),
                sock("Distance", "NodeSocketFloat", Some(SocketValue::Float(0.5))),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "SepFace",
            "GeometryNodeSeparateGeometry",
            &[("domain", SocketValue::Str("FACE".into()))],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", None),
            ],
            vec![
                sock("Selection", "NodeSocketGeometry", None),
                sock("Inverted", "NodeSocketGeometry", None),
            ],
        ),
        node(
            "DelEdge",
            "GeometryNodeDeleteGeometry",
            &[
                ("domain", SocketValue::Str("EDGE".into())),
                ("mode", SocketValue::Str("ONLY_FACE".into())),
            ],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", None),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "Join",
            "GeometryNodeJoinGeometry",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "Out",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![],
        ),
    ]
}

fn merge_delete_links() -> Vec<bevy_blender_nodes_ir::NodeLinkIr> {
    vec![
        link("Idx", "Index", "Mod", "Value", 0),
        link("Idx", "Index", "SelLt", "A", 0),
        link("Grid", "Mesh", "MergePts", "Geometry", 0),
        link("SelLt", "Result", "MergePts", "Selection", 0),
        link("Mod", "Value", "MergePts", "Merge ID", 0),
        link("Grid2", "Mesh", "MergeDist", "Geometry", 0),
        link("SelLt", "Result", "MergeDist", "Selection", 0),
        link("MergeDist", "Geometry", "SepFace", "Geometry", 0),
        link("SelLt", "Result", "SepFace", "Selection", 0),
        link("Grid2", "Mesh", "DelEdge", "Geometry", 0),
        link("SelLt", "Result", "DelEdge", "Selection", 0),
        link("MergePts", "Geometry", "Join", "Geometry", 0),
        link("SepFace", "Selection", "Join", "Geometry", 0),
        link("DelEdge", "Geometry", "Join", "Geometry", 0),
        link("Join", "Geometry", "Out", "Geometry", 0),
    ]
}

#[test]
fn merge_points_and_delete_geometry_compile_and_evaluate() -> Result<()> {
    // 2. Compiled dual-backend tests for MergePoints, MergeByDistance(Connected + Selection), DeleteGeometry(EDGE), SeparateGeometry(FACE).
    let mut project = line_grid_project("Tier1CMergeDelete");
    let mut nodes = merge_source_nodes();
    nodes.extend(delete_branch_nodes());
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes,
        links: merge_delete_links(),
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        bundle.report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        bundle.report.diagnostics
    );
    check_codegen(&bundle, "tier1c_merge_delete")?;
    let out = eval_full_geometry(&bundle, &BTreeMap::new());
    // MergePts: 4 selected verts merged into 2 + 2 unselected = 4 verts; SepFace(4 verts, 2 tris) + DelEdge(6 verts, 7 edges, 0 faces).
    assert_eq!(out.points.len(), 14);
    Ok(())
}

fn make_two_quad_mesh_for_tier1c() -> GeoData {
    use bevy_blender_nodes_core::PointTable;
    use bevy_math::Vec3;
    let mut pt = PointTable {
        positions: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 1.0, 0.0),
        ],
        normals: vec![Vec3::Z; 6],
        edges: vec![[0, 1], [1, 2], [2, 3], [3, 0], [1, 4], [4, 5], [5, 2]],
        face_offsets: vec![0, 4, 8],
        face_corners: vec![0, 1, 2, 3, 1, 4, 5, 2],
        face_materials: vec![0, 0],
        face_smooth: vec![false, false],
        ..PointTable::default()
    };
    pt.attributes.insert(
        (Domain::Corner, "corner_tag".into()),
        AttrColumn::Float((0..8).map(|i| i as f32).collect()),
    );
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}
