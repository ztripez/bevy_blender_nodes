//! Compiler, interpreter, and codegen tests for Wave 4 Track 4:
//! `NodeEnableOutput`, dynamic string/list operations, HSV/HSL/Alpha color conversion,
//! instance pivot transforms, `ObjectInfo` transforms & `As Instance`, scene/image/bone/camera
//! inputs, `GetAttributeNames`, and `GeometryNodeStringToCurves`.

use super::{node, sock};
use bevy_blender_nodes_compiler::{analyze_project, eval_full_geometry};
use bevy_blender_nodes_core::AttrColumn;
use bevy_blender_nodes_ir::{
    ArmatureBoneIr, AttrDomainIr, BezierPointIr, BezierSplineIr, CameraInfoIr, FontAtlasIr,
    FontGlyphIr, GeoImageIr, GeoTreeIr, GraphNodeIr, MeshIr, NodeLinkIr, NodeSocketIr, ProjectIr,
    PrototypeCollectionIr, PrototypeEntryIr, PrototypePivotIr, SocketValue,
};
use bevy_math::{Mat4, Vec3};
use std::collections::BTreeMap;

fn link(a: &str, b: &str, c: &str, d: &str) -> NodeLinkIr {
    super::link(a, b, c, d, 0)
}

fn geo_sock(name: &str) -> NodeSocketIr {
    sock(name, "NodeSocketGeometry", None)
}

fn int_sock(name: &str, v: i32) -> NodeSocketIr {
    sock(name, "NodeSocketInt", Some(SocketValue::Int(v)))
}

fn float_sock(name: &str, v: f32) -> NodeSocketIr {
    sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)))
}

fn bool_sock(name: &str, v: bool) -> NodeSocketIr {
    sock(name, "NodeSocketBool", Some(SocketValue::Bool(v)))
}

fn vec_sock(name: &str, v: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)))
}

fn str_sock(name: &str, v: &str) -> NodeSocketIr {
    sock(name, "NodeSocketString", Some(SocketValue::Str(v.into())))
}

fn single_point_mesh() -> MeshIr {
    MeshIr {
        positions: vec![[0.0, 0.0, 0.0]],
        ..MeshIr::default()
    }
}

fn store_node(id: &str, data_type: &str, attr: &str, val_sock: NodeSocketIr) -> GraphNodeIr {
    node(
        id,
        "GeometryNodeStoreNamedAttribute",
        &[
            ("domain", SocketValue::Str("POINT".into())),
            ("data_type", SocketValue::Str(data_type.into())),
        ],
        vec![
            geo_sock("Geometry"),
            bool_sock("Selection", true),
            str_sock("Name", attr),
            val_sock,
        ],
        vec![geo_sock("Geometry")],
    )
}

fn eval_clean(project: &ProjectIr) -> bevy_blender_nodes_core::GeoData {
    let bundle = analyze_project(project);
    assert!(
        bundle.report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        bundle.report.diagnostics
    );
    eval_full_geometry(&bundle, &BTreeMap::new())
}

fn synthetic_font_atlas() -> FontAtlasIr {
    let rect_glyph = |w: f32, h: f32| {
        let mk_pt = |x: f32, y: f32| BezierPointIr {
            co: [x, y, 0.0],
            handle_left: [x, y, 0.0],
            handle_right: [x, y, 0.0],
            handle_left_type: Some("VECTOR".into()),
            handle_right_type: Some("VECTOR".into()),
            radius: 1.0,
            tilt: 0.0,
        };
        FontGlyphIr {
            advance: w + 0.1,
            splines: vec![BezierSplineIr {
                spline_type: Some("BEZIER".into()),
                resolution_u: 1,
                cyclic: true,
                points: vec![mk_pt(0.0, 0.0), mk_pt(w, 0.0), mk_pt(w, h), mk_pt(0.0, h)],
                order_u: Some(4),
                knots_mode: Some("NORMAL".into()),
                weights: Vec::new(),
            }],
        }
    };
    let mut glyphs = BTreeMap::new();
    glyphs.insert("A".into(), rect_glyph(0.6, 0.8));
    glyphs.insert("B".into(), rect_glyph(0.5, 0.8));
    glyphs.insert(
        " ".into(),
        FontGlyphIr {
            advance: 0.3,
            splines: Vec::new(),
        },
    );
    FontAtlasIr {
        name: "Bfont Regular".into(),
        ascent: 0.8,
        descent: 0.2,
        glyphs,
    }
}

#[test]
fn enable_output_gates_geometry_and_scalars() {
    let tree = GeoTreeIr {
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
                "EnTrue",
                "NodeEnableOutput",
                &[("data_type", SocketValue::Str("FLOAT".into()))],
                vec![bool_sock("Enable", true), float_sock("Value", 7.5)],
                vec![float_sock("Value", 0.0)],
            ),
            node(
                "EnFalse",
                "NodeEnableOutput",
                &[("data_type", SocketValue::Str("FLOAT".into()))],
                vec![bool_sock("Enable", false), float_sock("Value", 9.0)],
                vec![float_sock("Value", 0.0)],
            ),
            store_node("S1", "FLOAT", "en_true", float_sock("Value", 0.0)),
            store_node("S2", "FLOAT", "en_false", float_sock("Value", 0.0)),
            node(
                "EnGeoOff",
                "NodeEnableOutput",
                &[("data_type", SocketValue::Str("GEOMETRY".into()))],
                vec![bool_sock("Enable", false), geo_sock("Value")],
                vec![geo_sock("Value")],
            ),
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![geo_sock("Geometry")],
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
            link("In", "Geometry", "S1", "Geometry"),
            link("EnTrue", "Value", "S1", "Value"),
            link("S1", "Geometry", "S2", "Geometry"),
            link("EnFalse", "Value", "S2", "Value"),
            link("S2", "Geometry", "EnGeoOff", "Value"),
            link("S2", "Geometry", "Join", "Geometry"),
            link("EnGeoOff", "Value", "Join", "Geometry"),
            link("Join", "Geometry", "Out", "Geometry"),
        ],
    };
    let mut project = ProjectIr::new("EnableTest", "Main");
    project.input_mesh = Some(single_point_mesh());
    project.geo_trees.insert("Main".into(), tree);

    let geo = eval_clean(&project);
    assert_eq!(geo.points.len(), 1);
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "en_true".into())),
        Some(&AttrColumn::Float(vec![7.5]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "en_false".into())),
        Some(&AttrColumn::Float(vec![0.0]))
    );
}

fn build_string_ops_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "In",
            "NodeGroupInput",
            &[],
            vec![],
            vec![geo_sock("Geometry")],
        ),
        node(
            "Split",
            "FunctionNodeSplitString",
            &[],
            vec![
                str_sock("String", "12.5,10,hello"),
                str_sock("Separator", ","),
            ],
            vec![sock("List", "NodeSocketString", None)],
        ),
        node(
            "Len",
            "GeometryNodeListLength",
            &[("data_type", SocketValue::Str("STRING".into()))],
            vec![sock("List", "NodeSocketString", None)],
            vec![int_sock("Length", 0)],
        ),
        node(
            "Get0",
            "GeometryNodeListGetItem",
            &[("socket_type", SocketValue::Str("STRING".into()))],
            vec![sock("List", "NodeSocketString", None), int_sock("Index", 0)],
            vec![str_sock("Value", "")],
        ),
        node(
            "Get1",
            "GeometryNodeListGetItem",
            &[("socket_type", SocketValue::Str("STRING".into()))],
            vec![sock("List", "NodeSocketString", None), int_sock("Index", 1)],
            vec![str_sock("Value", "")],
        ),
        node(
            "ParseF",
            "FunctionNodeStringToValue",
            &[("data_type", SocketValue::Str("FLOAT".into()))],
            vec![str_sock("String", "")],
            vec![float_sock("Value", 0.0), int_sock("Length", 0)],
        ),
        node(
            "ParseI",
            "FunctionNodeStringToValue",
            &[("data_type", SocketValue::Str("INT".into()))],
            vec![str_sock("String", ""), int_sock("Base", 16)],
            vec![int_sock("Value", 0), int_sock("Length", 0)],
        ),
        node(
            "AttrNames",
            "GeometryNodeGetAttributeNames",
            &[],
            vec![
                geo_sock("Geometry"),
                bool_sock("Filter Data Type", false),
                str_sock("Data Type", "FLOAT"),
                bool_sock("Filter Domain", false),
                str_sock("Domain", "POINT"),
            ],
            vec![sock("Names", "NodeSocketString", None)],
        ),
        node(
            "NamesLen",
            "GeometryNodeListLength",
            &[("data_type", SocketValue::Str("STRING".into()))],
            vec![sock("List", "NodeSocketString", None)],
            vec![int_sock("Length", 0)],
        ),
        store_node("S0", "INT", "split_len", int_sock("Value", 0)),
        store_node("S1", "FLOAT", "parsed_f", float_sock("Value", 0.0)),
        store_node("S2", "INT", "parsed_i", int_sock("Value", 0)),
        store_node("S3", "INT", "attr_count", int_sock("Value", 0)),
        node(
            "Out",
            "NodeGroupOutput",
            &[],
            vec![geo_sock("Geometry")],
            vec![],
        ),
    ]
}

#[test]
fn split_string_string_to_value_and_attr_names_work_at_runtime() {
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: build_string_ops_nodes(),
        links: vec![
            link("Split", "List", "Len", "List"),
            link("Split", "List", "Get0", "List"),
            link("Split", "List", "Get1", "List"),
            link("Get0", "Value", "ParseF", "String"),
            link("Get1", "Value", "ParseI", "String"),
            link("In", "Geometry", "S0", "Geometry"),
            link("Len", "Length", "S0", "Value"),
            link("S0", "Geometry", "S1", "Geometry"),
            link("ParseF", "Value", "S1", "Value"),
            link("S1", "Geometry", "S2", "Geometry"),
            link("ParseI", "Value", "S2", "Value"),
            link("S2", "Geometry", "AttrNames", "Geometry"),
            link("AttrNames", "Names", "NamesLen", "List"),
            link("S2", "Geometry", "S3", "Geometry"),
            link("NamesLen", "Length", "S3", "Value"),
            link("S3", "Geometry", "Out", "Geometry"),
        ],
    };
    let mut project = ProjectIr::new("StringOpsTest", "Main");
    project.input_mesh = Some(single_point_mesh());
    project.geo_trees.insert("Main".into(), tree);

    let geo = eval_clean(&project);
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "split_len".into())),
        Some(&AttrColumn::Int(vec![3]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "parsed_f".into())),
        Some(&AttrColumn::Float(vec![12.5]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "parsed_i".into())),
        Some(&AttrColumn::Int(vec![16]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "attr_count".into())),
        Some(&AttrColumn::Int(vec![4]))
    );
}

#[test]
fn combine_and_separate_color_support_hsv_hsl_and_alpha() {
    let tree = GeoTreeIr {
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
                "CombHsv",
                "FunctionNodeCombineColor",
                &[("mode", SocketValue::Str("HSV".into()))],
                vec![
                    float_sock("Red", 1.0 / 3.0),
                    float_sock("Green", 1.0),
                    float_sock("Blue", 0.5),
                    float_sock("Alpha", 0.25),
                ],
                vec![sock("Color", "NodeSocketColor", None)],
            ),
            node(
                "SepHsl",
                "FunctionNodeSeparateColor",
                &[("mode", SocketValue::Str("HSL".into()))],
                vec![sock("Color", "NodeSocketColor", None)],
                vec![
                    float_sock("Red", 0.0),
                    float_sock("Green", 0.0),
                    float_sock("Blue", 0.0),
                    float_sock("Alpha", 0.0),
                ],
            ),
            store_node("SL", "FLOAT", "lightness", float_sock("Value", 0.0)),
            store_node("SA", "FLOAT", "alpha", float_sock("Value", 0.0)),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("CombHsv", "Color", "SepHsl", "Color"),
            link("In", "Geometry", "SL", "Geometry"),
            link("SepHsl", "Blue", "SL", "Value"),
            link("SL", "Geometry", "SA", "Geometry"),
            link("SepHsl", "Alpha", "SA", "Value"),
            link("SA", "Geometry", "Out", "Geometry"),
        ],
    };
    let mut project = ProjectIr::new("ColorModelTest", "Main");
    project.input_mesh = Some(single_point_mesh());
    project.geo_trees.insert("Main".into(), tree);

    let geo = eval_clean(&project);
    let Some(AttrColumn::Float(l_col)) = geo
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "lightness".into()))
    else {
        panic!("missing lightness attr");
    };
    let Some(AttrColumn::Float(a_col)) = geo
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "alpha".into()))
    else {
        panic!("missing alpha attr");
    };
    assert!((l_col[0] - 0.25).abs() < 1e-5, "got {}", l_col[0]);
    assert!((a_col[0] - 0.25).abs() < 1e-5, "got {}", a_col[0]);
}

#[test]
fn rotate_scale_instances_and_object_info_as_instance() {
    let mut project = ProjectIr::new("InstancePivotTest", "Main");
    project
        .referenced_meshes
        .insert("Target".into(), single_point_mesh());
    project.object_world_transforms.insert(
        "Target".into(),
        Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)).to_cols_array(),
    );
    project.object_relative_transforms.insert(
        "Target".into(),
        Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)).to_cols_array(),
    );
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Obj",
                "GeometryNodeObjectInfo",
                &[("transform_space", SocketValue::Str("RELATIVE".into()))],
                vec![
                    sock(
                        "Object",
                        "NodeSocketObject",
                        Some(SocketValue::Str("Target".into())),
                    ),
                    bool_sock("As Instance", true),
                ],
                vec![
                    sock("Transform", "NodeSocketMatrix", None),
                    vec_sock("Location", [0.0; 3]),
                    sock("Rotation", "NodeSocketRotation", None),
                    vec_sock("Scale", [1.0; 3]),
                    geo_sock("Geometry"),
                ],
            ),
            node(
                "Rot",
                "GeometryNodeRotateInstances",
                &[],
                vec![
                    geo_sock("Instances"),
                    bool_sock("Selection", true),
                    vec_sock("Rotation", [0.0, 0.0, std::f32::consts::FRAC_PI_2]),
                    vec_sock("Pivot Point", [0.0, 0.0, 0.0]),
                    bool_sock("Local Space", false),
                ],
                vec![geo_sock("Instances")],
            ),
            node(
                "Scale",
                "GeometryNodeScaleInstances",
                &[],
                vec![
                    geo_sock("Instances"),
                    bool_sock("Selection", true),
                    vec_sock("Scale", [2.0, 2.0, 2.0]),
                    vec_sock("Center", [0.0, 0.0, 0.0]),
                    bool_sock("Local Space", false),
                ],
                vec![geo_sock("Instances")],
            ),
            node(
                "Realize",
                "GeometryNodeRealizeInstances",
                &[],
                vec![geo_sock("Geometry")],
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
            link("Obj", "Geometry", "Rot", "Instances"),
            link("Rot", "Instances", "Scale", "Instances"),
            link("Scale", "Instances", "Realize", "Geometry"),
            link("Realize", "Geometry", "Out", "Geometry"),
        ],
    };
    project.geo_trees.insert("Main".into(), tree);

    let geo = eval_clean(&project);
    assert_eq!(geo.points.len(), 1);
    assert!(
        (geo.points.positions[0] - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-4,
        "got {:?}",
        geo.points.positions[0]
    );
}

fn populate_scene_assets(project: &mut ProjectIr) {
    project.input_mesh = Some(single_point_mesh());
    project.referenced_images.insert(
        "Tex".into(),
        GeoImageIr {
            name: "Tex".into(),
            width: 1,
            height: 1,
            has_alpha: true,
            alpha_mode: "STRAIGHT".into(),
            is_data: false,
            pixels_rgba: vec![0.2, 0.4, 0.6, 0.8],
        },
    );
    let mut bones = BTreeMap::new();
    bones.insert(
        "Root".into(),
        ArmatureBoneIr {
            pose_mat: Mat4::IDENTITY.to_cols_array(),
            rest_mat: Mat4::IDENTITY.to_cols_array(),
            parent_pose_mat: Mat4::IDENTITY.to_cols_array(),
            parent_rest_mat: Mat4::IDENTITY.to_cols_array(),
            transform_pose: Mat4::IDENTITY.to_cols_array(),
            rest_length: 2.5,
        },
    );
    project.referenced_armatures.insert("Rig".into(), bones);
    project.active_camera = Some("Cam".into());
    project.referenced_cameras.insert(
        "Cam".into(),
        CameraInfoIr {
            projection_matrix: Mat4::IDENTITY.to_cols_array(),
            focal_length: 50.0,
            sensor: [36.0, 24.0],
            shift: [0.0, 0.0],
            clip_start: 0.1,
            clip_end: 100.0,
            focus_distance: 10.0,
            is_orthographic: false,
            orthographic_scale: 6.0,
        },
    );
    project.collections.insert(
        "Col".into(),
        PrototypeCollectionIr {
            collection_name: "Col".into(),
            entries: vec![PrototypeEntryIr {
                index: 0,
                name: "ObjA".into(),
                pivot: Some(PrototypePivotIr::Object),
                parts: Vec::new(),
            }],
            binary_pack_file: None,
        },
    );
    project
        .referenced_fonts
        .insert("Bfont Regular".into(), synthetic_font_atlas());
}

fn build_scene_inputs_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "Img",
            "GeometryNodeInputImage",
            &[("image", SocketValue::Str("Tex".into()))],
            vec![],
            vec![sock("Image", "NodeSocketImage", None)],
        ),
        node(
            "ImgInfo",
            "GeometryNodeImageInfo",
            &[],
            vec![sock("Image", "NodeSocketImage", None), int_sock("Frame", 0)],
            vec![
                int_sock("Width", 0),
                int_sock("Height", 0),
                bool_sock("Has Alpha", false),
            ],
        ),
        node(
            "ImgTex",
            "GeometryNodeImageTexture",
            &[
                ("interpolation", SocketValue::Str("Closest".into())),
                ("extension", SocketValue::Str("REPEAT".into())),
            ],
            vec![
                sock("Image", "NodeSocketImage", None),
                vec_sock("Vector", [0.5, 0.5, 0.0]),
            ],
            vec![
                sock("Color", "NodeSocketColor", None),
                float_sock("Alpha", 0.0),
            ],
        ),
        node(
            "Bone",
            "GeometryNodeBoneInfo",
            &[("transform_space", SocketValue::Str("ORIGINAL".into()))],
            vec![
                sock(
                    "Armature",
                    "NodeSocketObject",
                    Some(SocketValue::Str("Rig".into())),
                ),
                str_sock("Bone Name", "Root"),
            ],
            vec![float_sock("Rest Length", 0.0), bool_sock("Exists", false)],
        ),
        node(
            "ActCam",
            "GeometryNodeInputActiveCamera",
            &[],
            vec![],
            vec![sock("Active Camera", "NodeSocketObject", None)],
        ),
        node(
            "CamInfo",
            "GeometryNodeCameraInfo",
            &[],
            vec![sock("Camera", "NodeSocketObject", None)],
            vec![float_sock("Focal Length", 0.0)],
        ),
        node(
            "FontIn",
            "GeometryNodeInputFont",
            &[("font", SocketValue::Str("Bfont Regular".into()))],
            vec![],
            vec![sock("Font", "NodeSocketFont", None)],
        ),
        node(
            "STC",
            "GeometryNodeStringToCurves",
            &[],
            vec![
                str_sock("String", "AB"),
                float_sock("Size", 1.0),
                sock("Font", "NodeSocketFont", None),
                str_sock("Align X", "Left"),
                str_sock("Align Y", "Top Baseline"),
                str_sock("Pivot Point", "Midpoint"),
                float_sock("Character Spacing", 1.0),
                float_sock("Word Spacing", 1.0),
                float_sock("Line Spacing", 1.0),
                str_sock("Overflow", "Overflow"),
                float_sock("Text Box Width", 0.0),
                float_sock("Text Box Height", 0.0),
            ],
            vec![
                geo_sock("Curve Instances"),
                str_sock("Remainder", ""),
                int_sock("Line", 0),
                int_sock("Word", 0),
                vec_sock("Pivot Point", [0.0; 3]),
            ],
        ),
    ]
}

#[test]
fn scene_inputs_image_bone_camera_collection_and_string_to_curves() {
    let mut project = ProjectIr::new("SceneInputsTest", "Main");
    populate_scene_assets(&mut project);
    let mut nodes = build_scene_inputs_nodes();
    nodes.extend([
        node(
            "Realize",
            "GeometryNodeRealizeInstances",
            &[],
            vec![geo_sock("Geometry")],
            vec![geo_sock("Geometry")],
        ),
        node(
            "C2M",
            "GeometryNodeCurveToMesh",
            &[],
            vec![geo_sock("Curve")],
            vec![geo_sock("Mesh")],
        ),
        store_node("SA", "FLOAT", "tex_alpha", float_sock("Value", 0.0)),
        store_node("SB", "FLOAT", "bone_len", float_sock("Value", 0.0)),
        store_node("SC", "FLOAT", "cam_focal", float_sock("Value", 0.0)),
        store_node("SW", "INT", "img_w", int_sock("Value", 0)),
        node(
            "Out",
            "NodeGroupOutput",
            &[],
            vec![geo_sock("Geometry")],
            vec![],
        ),
    ]);
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("Img", "Image", "ImgInfo", "Image"),
            link("Img", "Image", "ImgTex", "Image"),
            link("ActCam", "Active Camera", "CamInfo", "Camera"),
            link("FontIn", "Font", "STC", "Font"),
            link("STC", "Curve Instances", "Realize", "Geometry"),
            link("Realize", "Geometry", "C2M", "Curve"),
            link("C2M", "Mesh", "SA", "Geometry"),
            link("ImgTex", "Alpha", "SA", "Value"),
            link("SA", "Geometry", "SB", "Geometry"),
            link("Bone", "Rest Length", "SB", "Value"),
            link("SB", "Geometry", "SC", "Geometry"),
            link("CamInfo", "Focal Length", "SC", "Value"),
            link("SC", "Geometry", "SW", "Geometry"),
            link("ImgInfo", "Width", "SW", "Value"),
            link("SW", "Geometry", "Out", "Geometry"),
        ],
    };
    project.geo_trees.insert("Main".into(), tree);

    let geo = eval_clean(&project);
    assert_eq!(geo.points.len(), 8);
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "tex_alpha".into())),
        Some(&AttrColumn::Float(vec![0.8; 8]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "bone_len".into())),
        Some(&AttrColumn::Float(vec![2.5; 8]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "cam_focal".into())),
        Some(&AttrColumn::Float(vec![50.0; 8]))
    );
    assert_eq!(
        geo.points
            .attributes
            .get(&(AttrDomainIr::Point, "img_w".into())),
        Some(&AttrColumn::Int(vec![1; 8]))
    );
}
