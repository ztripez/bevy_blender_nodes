//! Dual-backend (interpreter == generated Rust SSA plugin) fixtures for Wave 4 Track 4:
//! `NodeEnableOutput`, dynamic string/list ops, color models, instance pivot transforms,
//! `ObjectInfo`, scene/image/bone/camera inputs, and `GeometryNodeStringToCurves`.

use super::{Case, case, node, sock, store, two_quads, value};
use bevy_blender_nodes_ir::{
    ArmatureBoneIr, BezierPointIr, BezierSplineIr, CameraInfoIr, FontAtlasIr, FontGlyphIr,
    GeoImageIr, GraphNodeIr, MeshIr, ProjectIr, PrototypeCollectionIr, PrototypeEntryIr,
    PrototypePivotIr, SocketValue,
};
use std::collections::BTreeMap;

const IDENTITY_MAT4: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

const SHIFT_X1_MAT4: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0,
];

pub(super) fn all() -> Vec<Case> {
    vec![
        spatial_scene_strings_and_enable(),
        spatial_scene_color_and_instances(),
        spatial_scene_image_bone_camera_text(),
    ]
}

fn string_enable_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "EnOn",
            "NodeEnableOutput",
            &[("data_type", "FLOAT")],
            vec![
                value("Enable", SocketValue::Bool(true)),
                value("Value", SocketValue::Float(4.5)),
            ],
            vec![sock("Value", "Float")],
        ),
        node(
            "EnOff",
            "NodeEnableOutput",
            &[("data_type", "FLOAT")],
            vec![
                value("Enable", SocketValue::Bool(false)),
                value("Value", SocketValue::Float(9.0)),
            ],
            vec![sock("Value", "Float")],
        ),
        node(
            "Split",
            "FunctionNodeSplitString",
            &[],
            vec![
                value("String", SocketValue::Str("3.25;42;AbC".into())),
                value("Separator", SocketValue::Str(";".into())),
            ],
            vec![sock("List", "String")],
        ),
        node(
            "Get0",
            "GeometryNodeListGetItem",
            &[("socket_type", "STRING")],
            vec![sock("List", "String"), value("Index", SocketValue::Int(0))],
            vec![sock("Value", "String")],
        ),
        node(
            "Get1",
            "GeometryNodeListGetItem",
            &[("socket_type", "STRING")],
            vec![sock("List", "String"), value("Index", SocketValue::Int(1))],
            vec![sock("Value", "String")],
        ),
        node(
            "Get2",
            "GeometryNodeListGetItem",
            &[("socket_type", "STRING")],
            vec![sock("List", "String"), value("Index", SocketValue::Int(2))],
            vec![sock("Value", "String")],
        ),
        node(
            "ToF",
            "FunctionNodeStringToValue",
            &[("data_type", "FLOAT")],
            vec![sock("String", "String")],
            vec![sock("Value", "Float"), sock("Length", "Int")],
        ),
        node(
            "ToI",
            "FunctionNodeStringToValue",
            &[("data_type", "INT")],
            vec![
                sock("String", "String"),
                value("Base", SocketValue::Int(10)),
            ],
            vec![sock("Value", "Int"), sock("Length", "Int")],
        ),
        node(
            "Upper",
            "FunctionNodeSetStringCase",
            &[],
            vec![
                sock("String", "String"),
                value("Case", SocketValue::Str("Uppercase".into())),
            ],
            vec![sock("String", "String")],
        ),
        node(
            "CmpStr",
            "FunctionNodeCompare",
            &[("data_type", "STRING"), ("operation", "EQUAL")],
            vec![
                sock("A", "String"),
                value("B", SocketValue::Str("ABC".into())),
            ],
            vec![sock("Result", "Bool")],
        ),
        store("en_on", "POINT", "FLOAT", "Float"),
        store("en_off", "POINT", "FLOAT", "Float"),
        store("val_f", "POINT", "FLOAT", "Float"),
        store("val_i", "POINT", "INT", "Int"),
        store("cmp_ok", "POINT", "BOOLEAN", "Bool"),
    ]
}

fn spatial_scene_strings_and_enable() -> Case {
    case(
        "spatial_scene_strings_and_enable",
        two_quads(vec![]),
        string_enable_nodes(),
        &[
            ("Split.List", "Get0.List"),
            ("Split.List", "Get1.List"),
            ("Split.List", "Get2.List"),
            ("Get0.Value", "ToF.String"),
            ("Get1.Value", "ToI.String"),
            ("Get2.Value", "Upper.String"),
            ("Upper.String", "CmpStr.A"),
            ("In.Geometry", "en_on.Geometry"),
            ("EnOn.Value", "en_on.Value"),
            ("en_on.Geometry", "en_off.Geometry"),
            ("EnOff.Value", "en_off.Value"),
            ("en_off.Geometry", "val_f.Geometry"),
            ("ToF.Value", "val_f.Value"),
            ("val_f.Geometry", "val_i.Geometry"),
            ("ToI.Value", "val_i.Value"),
            ("val_i.Geometry", "cmp_ok.Geometry"),
            ("CmpStr.Result", "cmp_ok.Value"),
            ("cmp_ok.Geometry", "Out.Geometry"),
        ],
    )
}

fn color_instance_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "CombHsv",
            "FunctionNodeCombineColor",
            &[("mode", "HSV")],
            vec![
                value("Red", SocketValue::Float(1.0 / 3.0)),
                value("Green", SocketValue::Float(1.0)),
                value("Blue", SocketValue::Float(0.5)),
                value("Alpha", SocketValue::Float(0.4)),
            ],
            vec![sock("Color", "Color")],
        ),
        node(
            "SepHsl",
            "FunctionNodeSeparateColor",
            &[("mode", "HSL")],
            vec![sock("Color", "Color")],
            vec![
                sock("Red", "Float"),
                sock("Green", "Float"),
                sock("Blue", "Float"),
                sock("Alpha", "Float"),
            ],
        ),
        node(
            "Obj",
            "GeometryNodeObjectInfo",
            &[("transform_space", "RELATIVE")],
            vec![
                value("Object", SocketValue::Str("Marker".into())),
                value("As Instance", SocketValue::Bool(true)),
            ],
            vec![
                sock("Transform", "Matrix"),
                sock("Location", "Vector"),
                sock("Rotation", "Rotation"),
                sock("Scale", "Vector"),
                sock("Geometry", "Geometry"),
            ],
        ),
        node(
            "Rot",
            "GeometryNodeRotateInstances",
            &[],
            vec![
                sock("Instances", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value(
                    "Rotation",
                    SocketValue::Vec3([0.0, 0.0, std::f32::consts::FRAC_PI_2]),
                ),
                value("Pivot Point", SocketValue::Vec3([0.0, 0.0, 0.0])),
                value("Local Space", SocketValue::Bool(false)),
            ],
            vec![sock("Instances", "Geometry")],
        ),
        node(
            "Scale",
            "GeometryNodeScaleInstances",
            &[],
            vec![
                sock("Instances", "Geometry"),
                value("Selection", SocketValue::Bool(true)),
                value("Scale", SocketValue::Vec3([2.0, 2.0, 2.0])),
                value("Center", SocketValue::Vec3([0.0, 0.0, 0.0])),
                value("Local Space", SocketValue::Bool(false)),
            ],
            vec![sock("Instances", "Geometry")],
        ),
        node(
            "Realize",
            "GeometryNodeRealizeInstances",
            &[],
            vec![sock("Geometry", "Geometry")],
            vec![sock("Geometry", "Geometry")],
        ),
        store("hsl_l", "POINT", "FLOAT", "Float"),
        store("col_a", "POINT", "FLOAT", "Float"),
    ]
}

fn spatial_scene_color_and_instances() -> Case {
    let mut c = case(
        "spatial_scene_color_and_instances",
        two_quads(vec![]),
        color_instance_nodes(),
        &[
            ("CombHsv.Color", "SepHsl.Color"),
            ("Obj.Geometry", "Rot.Instances"),
            ("Rot.Instances", "Scale.Instances"),
            ("Scale.Instances", "Realize.Geometry"),
            ("Realize.Geometry", "hsl_l.Geometry"),
            ("SepHsl.Blue", "hsl_l.Value"),
            ("hsl_l.Geometry", "col_a.Geometry"),
            ("SepHsl.Alpha", "col_a.Value"),
            ("col_a.Geometry", "Out.Geometry"),
        ],
    );
    if let Some(obj_node) = c
        .project
        .geo_trees
        .get_mut("Tree")
        .and_then(|t| t.nodes.iter_mut().find(|n| n.name == "Obj"))
    {
        obj_node.inputs[0].bl_idname = "NodeSocketObject".into();
    }
    c.project.referenced_meshes.insert(
        "Marker".into(),
        MeshIr {
            positions: vec![[0.0, 0.0, 0.0]],
            ..MeshIr::default()
        },
    );
    c.project
        .object_world_transforms
        .insert("Marker".into(), SHIFT_X1_MAT4);
    c.project
        .object_relative_transforms
        .insert("Marker".into(), SHIFT_X1_MAT4);
    c
}

fn synthetic_font() -> FontAtlasIr {
    let mk_pt = |x: f32, y: f32| BezierPointIr {
        co: [x, y, 0.0],
        handle_left: [x, y, 0.0],
        handle_right: [x, y, 0.0],
        handle_left_type: Some("VECTOR".into()),
        handle_right_type: Some("VECTOR".into()),
        radius: 1.0,
        tilt: 0.0,
    };
    let mut glyphs = BTreeMap::new();
    glyphs.insert(
        "A".into(),
        FontGlyphIr {
            advance: 0.7,
            splines: vec![BezierSplineIr {
                spline_type: Some("BEZIER".into()),
                resolution_u: 1,
                cyclic: true,
                points: vec![
                    mk_pt(0.0, 0.0),
                    mk_pt(0.6, 0.0),
                    mk_pt(0.6, 0.8),
                    mk_pt(0.0, 0.8),
                ],
                order_u: Some(4),
                knots_mode: Some("NORMAL".into()),
                weights: Vec::new(),
            }],
        },
    );
    FontAtlasIr {
        name: "Bfont Regular".into(),
        ascent: 0.8,
        descent: 0.2,
        glyphs,
    }
}

fn image_bone_camera_text_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "Img",
            "GeometryNodeInputImage",
            &[("image", "Tex")],
            vec![],
            vec![sock("Image", "Image")],
        ),
        node(
            "ImgTex",
            "GeometryNodeImageTexture",
            &[("interpolation", "Closest"), ("extension", "REPEAT")],
            vec![
                sock("Image", "Image"),
                value("Vector", SocketValue::Vec3([0.5, 0.5, 0.0])),
            ],
            vec![sock("Color", "Color"), sock("Alpha", "Float")],
        ),
        node(
            "Bone",
            "GeometryNodeBoneInfo",
            &[("transform_space", "ORIGINAL")],
            vec![
                value("Armature", SocketValue::Str("Rig".into())),
                value("Bone Name", SocketValue::Str("Root".into())),
            ],
            vec![sock("Rest Length", "Float"), sock("Exists", "Bool")],
        ),
        node(
            "ActCam",
            "GeometryNodeInputActiveCamera",
            &[],
            vec![],
            vec![sock("Active Camera", "Object")],
        ),
        node(
            "CamInfo",
            "GeometryNodeCameraInfo",
            &[],
            vec![sock("Camera", "Object")],
            vec![sock("Focal Length", "Float")],
        ),
        node(
            "STC",
            "GeometryNodeStringToCurves",
            &[],
            vec![
                value("String", SocketValue::Str("AA".into())),
                value("Size", SocketValue::Float(1.0)),
                value("Align X", SocketValue::Str("Left".into())),
                value("Align Y", SocketValue::Str("Top Baseline".into())),
                value("Pivot Point", SocketValue::Str("Midpoint".into())),
                value("Character Spacing", SocketValue::Float(1.0)),
                value("Word Spacing", SocketValue::Float(1.0)),
                value("Line Spacing", SocketValue::Float(1.0)),
                value("Overflow", SocketValue::Str("Overflow".into())),
                value("Text Box Width", SocketValue::Float(0.0)),
                value("Text Box Height", SocketValue::Float(0.0)),
            ],
            vec![
                sock("Curve Instances", "Geometry"),
                sock("Remainder", "String"),
                sock("Line", "Int"),
                sock("Word", "Int"),
                sock("Pivot Point", "Vector"),
            ],
        ),
        node(
            "Realize",
            "GeometryNodeRealizeInstances",
            &[],
            vec![sock("Geometry", "Geometry")],
            vec![sock("Geometry", "Geometry")],
        ),
        node(
            "C2M",
            "GeometryNodeCurveToMesh",
            &[],
            vec![sock("Curve", "Geometry")],
            vec![sock("Mesh", "Geometry")],
        ),
        store("tex_a", "POINT", "FLOAT", "Float"),
        store("bone_l", "POINT", "FLOAT", "Float"),
        store("cam_f", "POINT", "FLOAT", "Float"),
    ]
}

fn populate_scene_fixture_assets(project: &mut ProjectIr) {
    project.referenced_images.insert(
        "Tex".into(),
        GeoImageIr {
            name: "Tex".into(),
            width: 1,
            height: 1,
            has_alpha: true,
            alpha_mode: "STRAIGHT".into(),
            is_data: false,
            pixels_rgba: vec![0.1, 0.2, 0.3, 0.75],
        },
    );
    let mut bones = BTreeMap::new();
    bones.insert(
        "Root".into(),
        ArmatureBoneIr {
            pose_mat: IDENTITY_MAT4,
            rest_mat: IDENTITY_MAT4,
            parent_pose_mat: IDENTITY_MAT4,
            parent_rest_mat: IDENTITY_MAT4,
            transform_pose: IDENTITY_MAT4,
            rest_length: 3.0,
        },
    );
    project.referenced_armatures.insert("Rig".into(), bones);
    project.active_camera = Some("Cam".into());
    project.referenced_cameras.insert(
        "Cam".into(),
        CameraInfoIr {
            projection_matrix: IDENTITY_MAT4,
            focal_length: 35.0,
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
                name: "ItemA".into(),
                pivot: Some(PrototypePivotIr::Object),
                parts: Vec::new(),
            }],
            binary_pack_file: None,
        },
    );
    project
        .referenced_fonts
        .insert("Bfont Regular".into(), synthetic_font());
}

fn spatial_scene_image_bone_camera_text() -> Case {
    let mut c = case(
        "spatial_scene_image_bone_camera_text",
        two_quads(vec![]),
        image_bone_camera_text_nodes(),
        &[
            ("Img.Image", "ImgTex.Image"),
            ("ActCam.Active Camera", "CamInfo.Camera"),
            ("STC.Curve Instances", "Realize.Geometry"),
            ("Realize.Geometry", "C2M.Curve"),
            ("C2M.Mesh", "tex_a.Geometry"),
            ("ImgTex.Alpha", "tex_a.Value"),
            ("tex_a.Geometry", "bone_l.Geometry"),
            ("Bone.Rest Length", "bone_l.Value"),
            ("bone_l.Geometry", "cam_f.Geometry"),
            ("CamInfo.Focal Length", "cam_f.Value"),
            ("cam_f.Geometry", "Out.Geometry"),
        ],
    );
    if let Some(bone_node) = c
        .project
        .geo_trees
        .get_mut("Tree")
        .and_then(|t| t.nodes.iter_mut().find(|n| n.name == "Bone"))
    {
        bone_node.inputs[0].bl_idname = "NodeSocketObject".into();
    }
    populate_scene_fixture_assets(&mut c.project);
    c
}
