//! Integration tests for Track 5 geometry nodes: 4x4 matrices, transforms, SVD, and utilities.

#![allow(clippy::float_cmp)]

use super::{link, node, sock};
use anyhow::{Result, bail};
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
};
use bevy_blender_nodes_core::{
    AttrValue, align_euler_to_vector, blackbody_temperature_to_rgb, combine_transform,
    hash_value_color, hash_value_float, hash_value_int, hash_value_mat4, hash_value_quat,
    hash_value_string, hash_value_vec3, invert_matrix, matrix_determinant, matrix_svd,
    project_point, quaternion_to_rotation, radial_tiling, rotate_euler, rotation_to_axis_angle,
    rotation_to_quaternion_elem, separate_transform, transform_direction, transform_point,
};
use bevy_blender_nodes_ir::{AttrDomainIr, DynamicItemIr, GeoTreeIr, ProjectIr, SocketValue};
use bevy_math::{Mat4, Quat, Vec3};
use std::f32::consts::FRAC_PI_2;

#[test]
fn matrix_core_helpers_match_blender_edge_cases() {
    let q_z90 = Quat::from_rotation_z(FRAC_PI_2);
    let m = combine_transform(Vec3::new(1.0, 2.0, 3.0), q_z90, Vec3::new(2.0, 3.0, 4.0));
    let (t, r, s) = separate_transform(m);
    assert!(t.abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-6));
    assert!(s.abs_diff_eq(Vec3::new(2.0, 3.0, 4.0), 1e-6));
    assert!((r * Vec3::X).abs_diff_eq(Vec3::Y, 1e-5));

    // Negative scale keeps unsigned magnitudes and matches Blender's Euler-XYZ quaternion sign.
    let neg_x = Mat4::from_scale(Vec3::new(-2.0, 3.0, 4.0));
    let (_, rx, sx) = separate_transform(neg_x);
    assert!(sx.abs_diff_eq(Vec3::new(2.0, 3.0, 4.0), 1e-6));
    assert!((rx - Quat::from_xyzw(0.0, 0.0, 1.0, 0.0)).length() < 1e-5);

    // Near-singular vs strictly singular inverse.
    let tiny = Mat4::from_scale(Vec3::new(1e-38, 1.0, 1.0));
    assert!(invert_matrix(tiny).1);
    let zero = Mat4::ZERO;
    let (inv_zero, ok_zero) = invert_matrix(zero);
    assert!(!ok_zero);
    assert_eq!(inv_zero, Mat4::IDENTITY);

    // Project point perspective divide.
    let persp = Mat4::from_cols(
        bevy_math::Vec4::new(1.0, 0.0, 0.0, 0.0),
        bevy_math::Vec4::new(0.0, 1.0, 0.0, 0.0),
        bevy_math::Vec4::new(0.0, 0.0, 1.0, 2.0),
        bevy_math::Vec4::new(5.0, 6.0, 7.0, 3.0),
    );
    let p = project_point(Vec3::new(1.0, 2.0, 3.0), persp);
    assert!(p.abs_diff_eq(Vec3::new(6.0 / 9.0, 8.0 / 9.0, 10.0 / 9.0), 1e-6));
    assert!(
        transform_point(Vec3::new(1.0, 0.0, 0.0), m).abs_diff_eq(Vec3::new(1.0, 4.0, 3.0), 1e-5)
    );
    assert!(
        transform_direction(Vec3::new(1.0, 0.0, 0.0), m)
            .abs_diff_eq(Vec3::new(0.0, 2.0, 0.0), 1e-5)
    );

    // SVD matches BLI_svd_m3 reconstruction & singular value ordering.
    let mat = Mat4::from_cols(
        bevy_math::Vec4::new(7.1093, 0.6504, -6.5637, 0.0),
        bevy_math::Vec4::new(-8.4783, 9.1748, -8.1405, 0.0),
        bevy_math::Vec4::new(-3.9555, 3.5759, 5.6635, 0.0),
        bevy_math::Vec4::W,
    );
    let (u, sv, v) = matrix_svd(mat);
    assert!(sv.x >= sv.y && sv.y >= sv.z && sv.z >= 0.0);
    assert!((sv - Vec3::new(15.016_58, 11.849_72, 3.311_90)).length() < 1e-3);
    let diag = Mat4::from_scale(sv);
    let recon = u * diag * v.transpose();
    for c in 0..3 {
        assert!((recon.col(c) - mat.col(c)).length() < 1e-4);
    }
    assert!(
        (matrix_determinant(mat) - (sv.x * sv.y * sv.z)).abs() < 1e-2
            || (matrix_determinant(mat) + (sv.x * sv.y * sv.z)).abs() < 1e-2
    );
}

fn matrix_store_node(
    name: &str,
    data_type: &str,
    attr: &str,
    val_type: &str,
) -> bevy_blender_nodes_ir::GraphNodeIr {
    let default_val = match val_type {
        "FLOAT" => sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
        "BOOLEAN" => sock("Value", "NodeSocketBool", Some(SocketValue::Bool(false))),
        "FLOAT4X4" => sock("Value", "NodeSocketMatrix", None),
        _ => sock(
            "Value",
            "NodeSocketVector",
            Some(SocketValue::Vec3([0.0; 3])),
        ),
    };
    node(
        name,
        "GeometryNodeStoreNamedAttribute",
        &[
            ("domain", SocketValue::Str("POINT".into())),
            ("data_type", SocketValue::Str(data_type.into())),
        ],
        vec![
            sock("Geometry", "NodeSocketGeometry", None),
            sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
            sock(
                "Name",
                "NodeSocketString",
                Some(SocketValue::Str(attr.into())),
            ),
            default_val,
        ],
        vec![sock("Geometry", "NodeSocketGeometry", None)],
    )
}

fn matrix_source_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let f = |name, v| sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let v3 = |name, v: [f32; 3]| sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)));
    let m_out = |name| sock(name, "NodeSocketMatrix", None);
    let combine_mat_inputs = vec![
        f("Column 1 Row 1", 2.0),
        f("Column 1 Row 2", 0.0),
        f("Column 1 Row 3", 0.0),
        f("Column 1 Row 4", 0.0),
        f("Column 2 Row 1", 0.0),
        f("Column 2 Row 2", 3.0),
        f("Column 2 Row 3", 0.0),
        f("Column 2 Row 4", 0.0),
        f("Column 3 Row 1", 0.0),
        f("Column 3 Row 2", 0.0),
        f("Column 3 Row 3", 4.0),
        f("Column 3 Row 4", 0.0),
        f("Column 4 Row 1", 10.0),
        f("Column 4 Row 2", 20.0),
        f("Column 4 Row 3", 30.0),
        f("Column 4 Row 4", 1.0),
    ];
    vec![
        node(
            "Line",
            "GeometryNodeMeshLine",
            &[("mode", SocketValue::Str("OFFSET".into()))],
            vec![
                sock("Count", "NodeSocketInt", Some(SocketValue::Int(2))),
                v3("Start Location", [0.0; 3]),
                v3("Offset", [1.0, 0.0, 0.0]),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "CombMat",
            "FunctionNodeCombineMatrix",
            &[],
            combine_mat_inputs,
            vec![m_out("Matrix")],
        ),
        node(
            "CombXf",
            "FunctionNodeCombineTransform",
            &[],
            vec![
                v3("Translation", [1.0, 2.0, 3.0]),
                sock(
                    "Rotation",
                    "NodeSocketRotation",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
                v3("Scale", [2.0, 1.0, 1.0]),
            ],
            vec![m_out("Transform")],
        ),
    ]
}

fn matrix_operation_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let m_out = |name| sock(name, "NodeSocketMatrix", None);
    let m_in = |name| sock(name, "NodeSocketMatrix", None);
    let sep_mat_outs: Vec<_> = (1..=4)
        .flat_map(|c| {
            (1..=4).map(move |r| sock(&format!("Column {c} Row {r}"), "NodeSocketFloat", None))
        })
        .collect();

    vec![
        node(
            "MulMat",
            "FunctionNodeMatrixMultiply",
            &[],
            vec![m_in("Matrix"), m_in("Matrix_001")],
            vec![m_out("Matrix")],
        ),
        node(
            "InvMat",
            "FunctionNodeInvertMatrix",
            &[],
            vec![m_in("Matrix")],
            vec![m_out("Matrix"), sock("Invertible", "NodeSocketBool", None)],
        ),
        node(
            "TransMat",
            "FunctionNodeTransposeMatrix",
            &[],
            vec![m_in("Matrix")],
            vec![m_out("Matrix")],
        ),
        node(
            "DetMat",
            "FunctionNodeMatrixDeterminant",
            &[],
            vec![m_in("Matrix")],
            vec![sock("Determinant", "NodeSocketFloat", None)],
        ),
        node(
            "SepMat",
            "FunctionNodeSeparateMatrix",
            &[],
            vec![m_in("Matrix")],
            sep_mat_outs,
        ),
    ]
}

fn matrix_query_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let v3 = |name, v: [f32; 3]| sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)));
    let m_out = |name| sock(name, "NodeSocketMatrix", None);
    let m_in = |name| sock(name, "NodeSocketMatrix", None);
    let g_in = || sock("Geometry", "NodeSocketGeometry", None);
    let g_out = || sock("Geometry", "NodeSocketGeometry", None);
    vec![
        node(
            "SepXf",
            "FunctionNodeSeparateTransform",
            &[],
            vec![m_in("Transform")],
            vec![
                sock("Translation", "NodeSocketVector", None),
                sock("Rotation", "NodeSocketRotation", None),
                sock("Scale", "NodeSocketVector", None),
            ],
        ),
        node(
            "Svd",
            "FunctionNodeMatrixSVD",
            &[],
            vec![m_in("Matrix")],
            vec![m_out("U"), sock("S", "NodeSocketVector", None), m_out("V")],
        ),
        node(
            "XfPt",
            "FunctionNodeTransformPoint",
            &[],
            vec![v3("Vector", [1.0, 2.0, 3.0]), m_in("Transform")],
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
        node(
            "XfDir",
            "FunctionNodeTransformDirection",
            &[],
            vec![v3("Direction", [1.0, 0.0, 0.0]), m_in("Transform")],
            vec![sock("Direction", "NodeSocketVector", None)],
        ),
        node(
            "ProjPt",
            "FunctionNodeProjectPoint",
            &[],
            vec![v3("Vector", [1.0, 2.0, 3.0]), m_in("Transform")],
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
        node(
            "XfGeo",
            "GeometryNodeTransform",
            &[],
            vec![
                g_in(),
                sock(
                    "Mode",
                    "NodeSocketMenu",
                    Some(SocketValue::Str("Matrix".into())),
                ),
                v3("Translation", [0.0; 3]),
                sock(
                    "Rotation",
                    "NodeSocketRotation",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
                v3("Scale", [1.0; 3]),
                m_in("Transform"),
            ],
            vec![g_out()],
        ),
    ]
}

fn matrix_compute_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let mut nodes = matrix_source_nodes();
    nodes.extend(matrix_operation_nodes());
    nodes.extend(matrix_query_nodes());
    nodes
}

fn build_matrix_nodes_tree() -> GeoTreeIr {
    let mut nodes = matrix_compute_nodes();
    nodes.extend([
        matrix_store_node("StoreDet", "FLOAT", "det", "FLOAT"),
        matrix_store_node("StoreOk", "BOOLEAN", "ok", "BOOLEAN"),
        matrix_store_node("StoreElem", "FLOAT", "elem41", "FLOAT"),
        matrix_store_node("StorePt", "FLOAT_VECTOR", "xfpt", "VECTOR"),
        matrix_store_node("StoreDir", "FLOAT_VECTOR", "xfdir", "VECTOR"),
        matrix_store_node("StoreProj", "FLOAT_VECTOR", "proj", "VECTOR"),
        matrix_store_node("StoreS", "FLOAT_VECTOR", "svd_s", "VECTOR"),
        matrix_store_node("StoreScale", "FLOAT_VECTOR", "sep_sc", "VECTOR"),
        matrix_store_node("StoreMat", "FLOAT4X4", "u_mat", "FLOAT4X4"),
        node(
            "Output",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![],
        ),
    ]);
    GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("CombMat", "Matrix", "MulMat", "Matrix", 0),
            link("CombXf", "Transform", "MulMat", "Matrix_001", 0),
            link("MulMat", "Matrix", "InvMat", "Matrix", 0),
            link("InvMat", "Matrix", "TransMat", "Matrix", 0),
            link("MulMat", "Matrix", "DetMat", "Matrix", 0),
            link("TransMat", "Matrix", "SepMat", "Matrix", 0),
            link("CombMat", "Matrix", "SepXf", "Transform", 0),
            link("CombMat", "Matrix", "Svd", "Matrix", 0),
            link("CombMat", "Matrix", "XfPt", "Transform", 0),
            link("CombMat", "Matrix", "XfDir", "Transform", 0),
            link("CombMat", "Matrix", "ProjPt", "Transform", 0),
            link("Line", "Mesh", "XfGeo", "Geometry", 0),
            link("CombXf", "Transform", "XfGeo", "Transform", 0),
            link("XfGeo", "Geometry", "StoreDet", "Geometry", 0),
            link("DetMat", "Determinant", "StoreDet", "Value", 0),
            link("StoreDet", "Geometry", "StoreOk", "Geometry", 0),
            link("InvMat", "Invertible", "StoreOk", "Value", 0),
            link("StoreOk", "Geometry", "StoreElem", "Geometry", 0),
            link("SepMat", "Column 1 Row 4", "StoreElem", "Value", 0),
            link("StoreElem", "Geometry", "StorePt", "Geometry", 0),
            link("XfPt", "Vector", "StorePt", "Value", 0),
            link("StorePt", "Geometry", "StoreDir", "Geometry", 0),
            link("XfDir", "Direction", "StoreDir", "Value", 0),
            link("StoreDir", "Geometry", "StoreProj", "Geometry", 0),
            link("ProjPt", "Vector", "StoreProj", "Value", 0),
            link("StoreProj", "Geometry", "StoreS", "Geometry", 0),
            link("Svd", "S", "StoreS", "Value", 0),
            link("StoreS", "Geometry", "StoreScale", "Geometry", 0),
            link("SepXf", "Scale", "StoreScale", "Value", 0),
            link("StoreScale", "Geometry", "StoreMat", "Geometry", 0),
            link("Svd", "U", "StoreMat", "Value", 0),
            link("StoreMat", "Geometry", "Output", "Geometry", 0),
        ],
    }
}

#[test]
fn all_matrix_nodes_and_transform_matrix_mode_compile_and_evaluate() -> Result<()> {
    let mut project = ProjectIr::new("MatrixNodes", "Root");
    project
        .geo_trees
        .insert("Root".into(), build_matrix_nodes_tree());
    let bundle = analyze_project(&project);
    if !bundle.report.diagnostics.is_empty() {
        bail!("unexpected diagnostics: {:?}", bundle.report.diagnostics);
    }

    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    assert!(geo.points.positions[0].abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-5));
    assert!(geo.points.positions[1].abs_diff_eq(Vec3::new(3.0, 2.0, 3.0), 1e-5));
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "det", 0)
            .as_f32()
            - 48.0)
            .abs()
            < 1e-4
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "ok", 0)
            .as_bool()
    );
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "elem41", 0)
            .as_f32()
            + 3.0)
            .abs()
            < 1e-4
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "xfpt", 0)
            .as_vec3()
            .abs_diff_eq(Vec3::new(12.0, 26.0, 42.0), 1e-5)
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "xfdir", 0)
            .as_vec3()
            .abs_diff_eq(Vec3::new(2.0, 0.0, 0.0), 1e-5)
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "proj", 0)
            .as_vec3()
            .abs_diff_eq(Vec3::new(12.0, 26.0, 42.0), 1e-5)
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "svd_s", 0)
            .as_vec3()
            .abs_diff_eq(Vec3::new(4.0, 3.0, 2.0), 1e-5)
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "sep_sc", 0)
            .as_vec3()
            .abs_diff_eq(Vec3::new(2.0, 3.0, 4.0), 1e-5)
    );
    assert!(matches!(
        geo.points.attr_on_domain(AttrDomainIr::Point, "u_mat", 0),
        AttrValue::Mat4(_)
    ));

    let generated = generate_plugin(&bundle, "matrix_nodes", None, None)?;
    assert!(generated.lib_rs.contains("transform_geometry_mat4"));
    assert!(generated.lib_rs.contains("matrix_svd"));
    Ok(())
}

#[test]
fn tier21_core_rotations_hash_blackbody_radial_tiling() {
    let al_auto = align_euler_to_vector(
        Vec3::new(0.3, -0.4, 0.5),
        0.7,
        Vec3::new(1.0, 2.0, -0.5),
        0,
        0,
    );
    assert!(al_auto.abs_diff_eq(Vec3::new(0.218_375_25, 0.031_970_34, 0.929_252_9), 1e-5));

    let al_piv = align_euler_to_vector(
        Vec3::new(0.3, -0.4, 0.5),
        0.7,
        Vec3::new(1.0, 2.0, -0.5),
        0,
        3,
    );
    assert!(al_piv.abs_diff_eq(Vec3::new(0.128_168_73, -0.479_555, 0.898_908_5), 1e-5));

    let re_eo = rotate_euler(
        Vec3::new(0.3, -0.4, 0.5),
        Vec3::new(0.2, 0.6, -0.1),
        Vec3::Z,
        0.0,
        false,
        false,
    );
    assert!(re_eo.abs_diff_eq(Vec3::new(0.728_592_34, 0.069_059_8, 0.264_264_02), 1e-5));

    let re_al = rotate_euler(
        Vec3::new(0.3, -0.4, 0.5),
        Vec3::ZERO,
        Vec3::new(1.0, 2.0, 3.0),
        0.8,
        true,
        true,
    );
    assert!(re_al.abs_diff_eq(Vec3::new(0.297_736_1, -0.168_681_23, 1.268_195_6), 1e-5));

    let q_neg = quaternion_to_rotation(-0.5, 0.0, 0.0, 0.5);
    assert!((rotation_to_quaternion_elem(q_neg, 0) + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
    let (ax, ang) = rotation_to_axis_angle(q_neg);
    assert!(ax.abs_diff_eq(Vec3::Z, 1e-5));
    assert!((ang - 3.0 * FRAC_PI_2).abs() < 1e-5);
    let (ax0, ang0) = rotation_to_axis_angle(Quat::IDENTITY);
    assert_eq!(ax0, Vec3::Y);
    assert_eq!(ang0, 0.0);

    assert_eq!(hash_value_string("hello", 7), 587_471_635);
    assert_ne!(hash_value_float(0.0, 1), hash_value_float(-0.0, 1));
    let _ = (
        hash_value_int(42, 7),
        hash_value_vec3(Vec3::ONE, 3),
        hash_value_color([0.1, 0.2, 0.3, 0.4], 5),
        hash_value_quat(Quat::IDENTITY, 2),
        hash_value_mat4(Mat4::IDENTITY, 9),
    );

    let bb_low = blackbody_temperature_to_rgb(500.0);
    assert!((bb_low[0] - 5.413_859_4).abs() < 1e-4 && bb_low[3] == 1.0);
    let bb_hi = blackbody_temperature_to_rgb(20000.0);
    assert!((bb_hi[2] - 1.566_307_7).abs() < 1e-4);

    let (sc, sid, sw, srot) = radial_tiling(Vec3::new(-2.0, -2.0, 0.0), 5.0, 0.5, false);
    assert_eq!(sid, 3.0);
    assert!((sw - 0.643_141_3).abs() < 1e-4);
    assert!((srot - 4.398_23).abs() < 1e-4);
    assert!((sc.x + 1.202_824_4).abs() < 1e-3);
}

fn menu_switch_node() -> bevy_blender_nodes_ir::GraphNodeIr {
    let mut msw = node(
        "MenuSw",
        "GeometryNodeMenuSwitch",
        &[("data_type", SocketValue::Str("FLOAT".into()))],
        vec![
            sock("Menu", "NodeSocketMenu", Some(SocketValue::Str("A".into()))),
            sock("Item_0", "NodeSocketFloat", Some(SocketValue::Float(10.0))),
            sock("Item_1", "NodeSocketFloat", Some(SocketValue::Float(25.0))),
        ],
        vec![
            sock("Output", "NodeSocketFloat", None),
            sock("Item_0", "NodeSocketBool", None),
            sock("Item_1", "NodeSocketBool", None),
        ],
    );
    msw.dynamic_items = vec![
        DynamicItemIr {
            name: "A".into(),
            identifier: "Item_0".into(),
            data_type: "FLOAT".into(),
        },
        DynamicItemIr {
            name: "B".into(),
            identifier: "Item_1".into(),
            data_type: "FLOAT".into(),
        },
    ];
    msw
}

fn tier21_menu_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "Grid",
            "GeometryNodeMeshGrid",
            &[],
            vec![
                sock("Size X", "NodeSocketFloat", Some(SocketValue::Float(2.0))),
                sock("Size Y", "NodeSocketFloat", Some(SocketValue::Float(2.0))),
                sock("Vertices X", "NodeSocketInt", Some(SocketValue::Int(2))),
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
            "Mod2",
            "FunctionNodeIntegerMath",
            &[("operation", SocketValue::Str("MODULO".into()))],
            vec![
                sock("Value", "NodeSocketInt", Some(SocketValue::Int(0))),
                sock("Value_001", "NodeSocketInt", Some(SocketValue::Int(2))),
            ],
            vec![sock("Value", "NodeSocketInt", None)],
        ),
        node(
            "SwMenu",
            "GeometryNodeSwitch",
            &[("input_type", SocketValue::Str("MENU".into()))],
            vec![
                sock("Switch", "NodeSocketBool", Some(SocketValue::Bool(false))),
                sock(
                    "False",
                    "NodeSocketMenu",
                    Some(SocketValue::Str("A".into())),
                ),
                sock("True", "NodeSocketMenu", Some(SocketValue::Str("B".into()))),
            ],
            vec![sock("Output", "NodeSocketMenu", None)],
        ),
        menu_switch_node(),
        node(
            "InMenu",
            "FunctionNodeInputMenu",
            &[("value", SocketValue::Str("B".into()))],
            vec![],
            vec![sock("Menu", "NodeSocketMenu", None)],
        ),
        node(
            "IntVec",
            "FunctionNodeInputIntVector",
            &[
                ("vector", SocketValue::Vec3([4.0, 5.0, 9.0])),
                ("vector_dimensions", SocketValue::Int(2)),
            ],
            vec![],
            vec![sock("Vector", "NodeSocketIntVector", None)],
        ),
    ]
}

fn tier21_rotation_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "AlEul",
            "FunctionNodeAlignEulerToVector",
            &[
                ("axis", SocketValue::Str("X".into())),
                ("pivot_axis", SocketValue::Str("AUTO".into())),
            ],
            vec![
                sock(
                    "Rotation",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.3, -0.4, 0.5])),
                ),
                sock("Factor", "NodeSocketFloat", Some(SocketValue::Float(0.7))),
                sock(
                    "Vector",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([1.0, 2.0, -0.5])),
                ),
            ],
            vec![sock("Rotation", "NodeSocketVector", None)],
        ),
        node(
            "RotEul",
            "FunctionNodeRotateEuler",
            &[
                ("rotation_type", SocketValue::Str("EULER".into())),
                ("space", SocketValue::Str("OBJECT".into())),
            ],
            vec![
                sock(
                    "Rotation",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.3, -0.4, 0.5])),
                ),
                sock(
                    "Rotate By",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.2, 0.6, -0.1])),
                ),
            ],
            vec![sock("Rotation", "NodeSocketVector", None)],
        ),
        node(
            "Q2R",
            "FunctionNodeQuaternionToRotation",
            &[],
            vec![
                sock("W", "NodeSocketFloat", Some(SocketValue::Float(-0.5))),
                sock("X", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Y", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                sock("Z", "NodeSocketFloat", Some(SocketValue::Float(0.5))),
            ],
            vec![sock("Rotation", "NodeSocketRotation", None)],
        ),
        node(
            "R2Q",
            "FunctionNodeRotationToQuaternion",
            &[],
            vec![sock("Rotation", "NodeSocketRotation", None)],
            vec![
                sock("W", "NodeSocketFloat", None),
                sock("X", "NodeSocketFloat", None),
                sock("Y", "NodeSocketFloat", None),
                sock("Z", "NodeSocketFloat", None),
            ],
        ),
        node(
            "R2AA",
            "FunctionNodeRotationToAxisAngle",
            &[],
            vec![sock("Rotation", "NodeSocketRotation", None)],
            vec![
                sock("Axis", "NodeSocketVector", None),
                sock("Angle", "NodeSocketFloat", None),
            ],
        ),
    ]
}

fn tier21_value_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "HashStr",
            "FunctionNodeHashValue",
            &[("data_type", SocketValue::Str("STRING".into()))],
            vec![
                sock(
                    "Value",
                    "NodeSocketString",
                    Some(SocketValue::Str("hello".into())),
                ),
                sock("Seed", "NodeSocketInt", Some(SocketValue::Int(7))),
            ],
            vec![sock("Hash", "NodeSocketInt", None)],
        ),
        node(
            "BB",
            "ShaderNodeBlackbody",
            &[],
            vec![sock(
                "Temperature",
                "NodeSocketFloat",
                Some(SocketValue::Float(800.0)),
            )],
            vec![sock("Color", "NodeSocketColor", None)],
        ),
        node(
            "RT",
            "ShaderNodeRadialTiling",
            &[("normalize", SocketValue::Bool(false))],
            vec![
                sock(
                    "Vector",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([-2.0, -2.0, 0.0])),
                ),
                sock("Sides", "NodeSocketFloat", Some(SocketValue::Float(5.0))),
                sock(
                    "Roundness",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(0.5)),
                ),
            ],
            vec![
                sock("Segment Coordinates", "NodeSocketVector", None),
                sock("Segment ID", "NodeSocketFloat", None),
                sock("Segment Width", "NodeSocketFloat", None),
                sock("Segment Rotation", "NodeSocketFloat", None),
            ],
        ),
    ]
}

fn tier21_compute_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let mut nodes = tier21_menu_nodes();
    nodes.extend(tier21_rotation_nodes());
    nodes.extend(tier21_value_nodes());
    nodes
}

fn tier21_tree() -> GeoTreeIr {
    let mut nodes = tier21_compute_nodes();
    nodes.extend([
        matrix_store_node("StMenuVal", "FLOAT", "msw_v", "FLOAT"),
        matrix_store_node("StMenuBool", "BOOLEAN", "msw_b", "BOOLEAN"),
        matrix_store_node("StHash", "FLOAT", "h_str", "FLOAT"),
        matrix_store_node("StIntVec", "FLOAT_VECTOR", "ivec", "VECTOR"),
        matrix_store_node("StAl", "FLOAT_VECTOR", "al", "VECTOR"),
        matrix_store_node("StRe", "FLOAT_VECTOR", "re", "VECTOR"),
        matrix_store_node("StAng", "FLOAT", "ang", "FLOAT"),
        matrix_store_node("StBb", "FLOAT_VECTOR", "bb", "VECTOR"),
        matrix_store_node("StRtW", "FLOAT", "rtw", "FLOAT"),
        node(
            "Output",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![],
        ),
    ]);
    GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("Idx", "Index", "Mod2", "Value", 0),
            link("Mod2", "Value", "SwMenu", "Switch", 0),
            link("SwMenu", "Output", "MenuSw", "Menu", 0),
            link("Q2R", "Rotation", "R2Q", "Rotation", 0),
            link("Q2R", "Rotation", "R2AA", "Rotation", 0),
            link("Grid", "Mesh", "StMenuVal", "Geometry", 0),
            link("MenuSw", "Output", "StMenuVal", "Value", 0),
            link("StMenuVal", "Geometry", "StMenuBool", "Geometry", 0),
            link("MenuSw", "Item_1", "StMenuBool", "Value", 0),
            link("StMenuBool", "Geometry", "StHash", "Geometry", 0),
            link("HashStr", "Hash", "StHash", "Value", 0),
            link("StHash", "Geometry", "StIntVec", "Geometry", 0),
            link("IntVec", "Vector", "StIntVec", "Value", 0),
            link("StIntVec", "Geometry", "StAl", "Geometry", 0),
            link("AlEul", "Rotation", "StAl", "Value", 0),
            link("StAl", "Geometry", "StRe", "Geometry", 0),
            link("RotEul", "Rotation", "StRe", "Value", 0),
            link("StRe", "Geometry", "StAng", "Geometry", 0),
            link("R2AA", "Angle", "StAng", "Value", 0),
            link("StAng", "Geometry", "StBb", "Geometry", 0),
            link("BB", "Color", "StBb", "Value", 0),
            link("StBb", "Geometry", "StRtW", "Geometry", 0),
            link("RT", "Segment Width", "StRtW", "Value", 0),
            link("StRtW", "Geometry", "Output", "Geometry", 0),
        ],
    }
}

#[test]
fn tier21_nodes_and_dynamic_menu_compile_and_codegen() -> Result<()> {
    let tree = tier21_tree();
    let mut project = ProjectIr::new("Tier21Nodes", "Root");
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    if !bundle.report.diagnostics.is_empty() {
        bail!("unexpected diagnostics: {:?}", bundle.report.diagnostics);
    }
    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "msw_v", 0)
            .as_f32()
            - 10.0)
            .abs()
            < 1e-5
    );
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "msw_v", 1)
            .as_f32()
            - 25.0)
            .abs()
            < 1e-5
    );
    assert!(
        !geo.points
            .attr_on_domain(AttrDomainIr::Point, "msw_b", 0)
            .as_bool()
    );
    assert!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "msw_b", 1)
            .as_bool()
    );
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "h_str", 0)
            .as_f32()
            - 587_471_635_i32 as f32)
            .abs()
            < 128.0
    );
    assert_eq!(
        geo.points
            .attr_on_domain(AttrDomainIr::Point, "ivec", 0)
            .as_vec3(),
        Vec3::new(4.0, 5.0, 0.0)
    );
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "ang", 0)
            .as_f32()
            - 3.0 * FRAC_PI_2)
            .abs()
            < 1e-4
    );
    assert!(
        (geo.points
            .attr_on_domain(AttrDomainIr::Point, "rtw", 0)
            .as_f32()
            - 0.643_141_3)
            .abs()
            < 1e-4
    );

    let generated = generate_plugin(&bundle, "tier21_nodes", None, None)?;
    assert!(generated.lib_rs.contains("align_euler_to_vector"));
    assert!(generated.lib_rs.contains("radial_tiling"));
    assert!(generated.lib_rs.contains("blackbody_temperature_to_rgb"));
    assert!(generated.lib_rs.contains("hash_value_string"));
    Ok(())
}
