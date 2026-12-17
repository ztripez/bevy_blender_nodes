//! Integration tests for Track 5 geometry nodes: 4x4 matrices, transforms, SVD, and utilities.

use super::{link, node, sock};
use anyhow::{Result, bail};
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
};
use bevy_blender_nodes_core::{
    AttrValue, combine_transform, invert_matrix, matrix_determinant, matrix_svd, project_point,
    separate_transform, transform_direction, transform_point,
};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, ProjectIr, SocketValue};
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
    assert!(transform_point(Vec3::new(1.0, 0.0, 0.0), m).abs_diff_eq(Vec3::new(1.0, 4.0, 3.0), 1e-5));
    assert!(
        transform_direction(Vec3::new(1.0, 0.0, 0.0), m).abs_diff_eq(Vec3::new(0.0, 2.0, 0.0), 1e-5)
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
    assert!((matrix_determinant(mat) - (sv.x * sv.y * sv.z)).abs() < 1e-2
        || (matrix_determinant(mat) + (sv.x * sv.y * sv.z)).abs() < 1e-2);
}

fn matrix_store_node(name: &str, data_type: &str, attr: &str, val_type: &str) -> bevy_blender_nodes_ir::GraphNodeIr {
    let default_val = match val_type {
        "FLOAT" => sock("Value", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
        "BOOLEAN" => sock("Value", "NodeSocketBool", Some(SocketValue::Bool(false))),
        "FLOAT4X4" => sock("Value", "NodeSocketMatrix", None),
        _ => sock("Value", "NodeSocketVector", Some(SocketValue::Vec3([0.0; 3]))),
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
            sock("Name", "NodeSocketString", Some(SocketValue::Str(attr.into()))),
            default_val,
        ],
        vec![sock("Geometry", "NodeSocketGeometry", None)],
    )
}

fn matrix_compute_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let f = |name, v| sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let v3 = |name, v: [f32; 3]| sock(name, "NodeSocketVector", Some(SocketValue::Vec3(v)));
    let m_out = |name| sock(name, "NodeSocketMatrix", None);
    let m_in = |name| sock(name, "NodeSocketMatrix", None);
    let g_in = || sock("Geometry", "NodeSocketGeometry", None);
    let g_out = || sock("Geometry", "NodeSocketGeometry", None);

    let combine_mat_inputs = vec![
        f("Column 1 Row 1", 2.0), f("Column 1 Row 2", 0.0), f("Column 1 Row 3", 0.0), f("Column 1 Row 4", 0.0),
        f("Column 2 Row 1", 0.0), f("Column 2 Row 2", 3.0), f("Column 2 Row 3", 0.0), f("Column 2 Row 4", 0.0),
        f("Column 3 Row 1", 0.0), f("Column 3 Row 2", 0.0), f("Column 3 Row 3", 4.0), f("Column 3 Row 4", 0.0),
        f("Column 4 Row 1", 10.0), f("Column 4 Row 2", 20.0), f("Column 4 Row 3", 30.0), f("Column 4 Row 4", 1.0),
    ];
    let sep_mat_outs: Vec<_> = (1..=4)
        .flat_map(|c| (1..=4).map(move |r| sock(&format!("Column {c} Row {r}"), "NodeSocketFloat", None)))
        .collect();

    vec![
        node(
            "Line", "GeometryNodeMeshLine", &[("mode", SocketValue::Str("OFFSET".into()))],
            vec![sock("Count", "NodeSocketInt", Some(SocketValue::Int(2))), v3("Start Location", [0.0; 3]), v3("Offset", [1.0, 0.0, 0.0])],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node("CombMat", "FunctionNodeCombineMatrix", &[], combine_mat_inputs, vec![m_out("Matrix")]),
        node("CombXf", "FunctionNodeCombineTransform", &[], vec![v3("Translation", [1.0, 2.0, 3.0]), sock("Rotation", "NodeSocketRotation", Some(SocketValue::Vec3([0.0; 3]))), v3("Scale", [2.0, 1.0, 1.0])], vec![m_out("Transform")]),
        node("MulMat", "FunctionNodeMatrixMultiply", &[], vec![m_in("Matrix"), m_in("Matrix_001")], vec![m_out("Matrix")]),
        node("InvMat", "FunctionNodeInvertMatrix", &[], vec![m_in("Matrix")], vec![m_out("Matrix"), sock("Invertible", "NodeSocketBool", None)]),
        node("TransMat", "FunctionNodeTransposeMatrix", &[], vec![m_in("Matrix")], vec![m_out("Matrix")]),
        node("DetMat", "FunctionNodeMatrixDeterminant", &[], vec![m_in("Matrix")], vec![sock("Determinant", "NodeSocketFloat", None)]),
        node("SepMat", "FunctionNodeSeparateMatrix", &[], vec![m_in("Matrix")], sep_mat_outs),
        node("SepXf", "FunctionNodeSeparateTransform", &[], vec![m_in("Transform")], vec![sock("Translation", "NodeSocketVector", None), sock("Rotation", "NodeSocketRotation", None), sock("Scale", "NodeSocketVector", None)]),
        node("Svd", "FunctionNodeMatrixSVD", &[], vec![m_in("Matrix")], vec![m_out("U"), sock("S", "NodeSocketVector", None), m_out("V")]),
        node("XfPt", "FunctionNodeTransformPoint", &[], vec![v3("Vector", [1.0, 2.0, 3.0]), m_in("Transform")], vec![sock("Vector", "NodeSocketVector", None)]),
        node("XfDir", "FunctionNodeTransformDirection", &[], vec![v3("Direction", [1.0, 0.0, 0.0]), m_in("Transform")], vec![sock("Direction", "NodeSocketVector", None)]),
        node("ProjPt", "FunctionNodeProjectPoint", &[], vec![v3("Vector", [1.0, 2.0, 3.0]), m_in("Transform")], vec![sock("Vector", "NodeSocketVector", None)]),
        node("XfGeo", "GeometryNodeTransform", &[], vec![g_in(), sock("Mode", "NodeSocketMenu", Some(SocketValue::Str("Matrix".into()))), v3("Translation", [0.0; 3]), sock("Rotation", "NodeSocketRotation", Some(SocketValue::Vec3([0.0; 3]))), v3("Scale", [1.0; 3]), m_in("Transform")], vec![g_out()]),
    ]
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
        node("Output", "NodeGroupOutput", &[], vec![sock("Geometry", "NodeSocketGeometry", None)], vec![]),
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
    project.geo_trees.insert("Root".into(), build_matrix_nodes_tree());
    let bundle = analyze_project(&project);
    if !bundle.report.diagnostics.is_empty() {
        bail!("unexpected diagnostics: {:?}", bundle.report.diagnostics);
    }

    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    assert!(geo.points.positions[0].abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-5));
    assert!(geo.points.positions[1].abs_diff_eq(Vec3::new(3.0, 2.0, 3.0), 1e-5));
    assert!((geo.points.attr_on_domain(AttrDomainIr::Point, "det", 0).as_f32() - 48.0).abs() < 1e-4);
    assert!(geo.points.attr_on_domain(AttrDomainIr::Point, "ok", 0).as_bool());
    assert!((geo.points.attr_on_domain(AttrDomainIr::Point, "elem41", 0).as_f32() + 3.0).abs() < 1e-4);
    assert!(geo.points.attr_on_domain(AttrDomainIr::Point, "xfpt", 0).as_vec3().abs_diff_eq(Vec3::new(12.0, 26.0, 42.0), 1e-5));
    assert!(geo.points.attr_on_domain(AttrDomainIr::Point, "xfdir", 0).as_vec3().abs_diff_eq(Vec3::new(2.0, 0.0, 0.0), 1e-5));
    assert!(geo.points.attr_on_domain(AttrDomainIr::Point, "proj", 0).as_vec3().abs_diff_eq(Vec3::new(12.0, 26.0, 42.0), 1e-5));
    assert!(geo.points.attr_on_domain(AttrDomainIr::Point, "svd_s", 0).as_vec3().abs_diff_eq(Vec3::new(4.0, 3.0, 2.0), 1e-5));
    assert!(geo.points.attr_on_domain(AttrDomainIr::Point, "sep_sc", 0).as_vec3().abs_diff_eq(Vec3::new(2.0, 3.0, 4.0), 1e-5));
    assert!(matches!(geo.points.attr_on_domain(AttrDomainIr::Point, "u_mat", 0), AttrValue::Mat4(_)));

    let generated = generate_plugin(&bundle, "matrix_nodes", None, None)?;
    assert!(generated.lib_rs.contains("transform_geometry_mat4"));
    assert!(generated.lib_rs.contains("matrix_svd"));
    Ok(())
}
