//! Pure-Rust regression tests mirroring core Blender upstream Geometry Nodes & Shader Nodes tests.
//! Runs in `cargo test` without requiring a Blender installation.

use super::{assert_valid_shader_syntax, link, node, sock};
use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project, default_param_map, eval_full_geometry, eval_regions,
};
use bevy_blender_nodes_core::GeoData;
use bevy_blender_nodes_ir::{
    AlphaModeIr, GeoTreeIr, MaterialIr, ProjectIr, RawShaderTreeIr, SocketValue,
};
use bevy_math::{Vec2, Vec3};
use openpbr_core::{SurfaceSampleCtx, math::eval_input_f32, math::eval_input_vec3};
use std::collections::BTreeMap;

#[path = "arc_star.rs"]
mod arc_star;
#[path = "bit_compare.rs"]
mod bit_compare;

fn eval_and_check_regions(project: &ProjectIr) -> GeoData {
    let bundle = analyze_project(project);
    assert!(
        !bundle.report.has_errors(),
        "unexpected diagnostics on `{}`: {:?}",
        project.asset_name,
        bundle.report.diagnostics
    );
    let params = default_param_map(project);
    let full = eval_full_geometry(&bundle, &params);
    let mut boundary = RegionCache::default();
    eval_regions(&bundle, &mut boundary, &params);
    let staged = eval_regions(&bundle, &mut boundary, &params);
    assert_eq!(
        full.points.positions.len(),
        staged.points.positions.len(),
        "vertex count of the evaluation by region mismatch on `{}`",
        project.asset_name
    );
    assert_eq!(
        full.points.face_offsets, staged.points.face_offsets,
        "face_offsets of the evaluation by region mismatch on `{}`",
        project.asset_name
    );
    assert_eq!(
        full.points.face_corners, staged.points.face_corners,
        "face_corners of the evaluation by region mismatch on `{}`",
        project.asset_name
    );
    full
}

fn single_node_project(
    name: &str,
    bl_idname: &str,
    props: &[(&str, SocketValue)],
    inputs: Vec<bevy_blender_nodes_ir::NodeSocketIr>,
    out_socket: &str,
) -> ProjectIr {
    let mut project = ProjectIr::new(name, "ParityTree");
    let geo_sock = |n| sock(n, "NodeSocketGeometry", None);
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node("Op", bl_idname, props, inputs, vec![geo_sock(out_socket)]),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Geometry")],
                vec![],
            ),
        ],
        links: vec![link("Op", out_socket, "Output", "Geometry", 0)],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn parity_integer_multiply_add_preserves_the_third_socket() {
    let int = |n, v| sock(n, "NodeSocketInt", Some(SocketValue::Int(v)));
    let mut project = single_node_project(
        "IntegerCount",
        "GeometryNodeMeshCube",
        &[],
        vec![
            sock(
                "Size",
                "NodeSocketVector",
                Some(SocketValue::Vec3([1.0; 3])),
            ),
            int("Vertices X", 2),
            int("Vertices Y", 2),
            int("Vertices Z", 2),
        ],
        "Mesh",
    );
    let tree = project
        .geo_trees
        .get_mut("ParityTree")
        .unwrap_or_else(|| panic!("fixture geometry tree missing"));
    tree.nodes.push(node(
        "Count",
        "FunctionNodeIntegerMath",
        &[("operation", SocketValue::Str("MULTIPLY_ADD".into()))],
        vec![int("Value", -2), int("Value_001", -4), int("Value_002", -3)],
        vec![int("Value", 0)],
    ));
    tree.links
        .push(link("Count", "Value", "Op", "Vertices X", 0));
    let geometry = eval_and_check_regions(&project);
    assert_eq!(
        geometry
            .mesh_points()
            .unwrap_or_else(|| panic!("expected a mesh"))
            .positions
            .len(),
        5 * 2 * 2
    );
}

#[test]
fn parity_vector_math_in_geometry_and_materials() {
    use bevy_blender_nodes_core::{BlenderVecMathOp, eval_blender_vec_math};
    use bevy_math::Vec3 as V;
    let a = V::new(-1.5, 0.0, 0.5);
    let b = V::new(0.5, 0.0, 2.0);
    let c = V::new(-0.5, -0.5, 1.0);
    let cases = [
        ("POWER", a, b, V::new(0.0, 1.0, 0.25)),
        ("POWER", a, V::splat(3.0), V::new(-3.375, 0.0, 0.125)),
        ("SIGN", a, b, V::new(-1.0, 0.0, 1.0)),
        ("ROUND", a, b, V::new(-1.0, 0.0, 1.0)),
        ("SNAP", a, V::new(1.0, 1.0, 0.0), V::new(-2.0, 0.0, 0.0)),
        ("WRAP", a, b, V::new(-0.5, -0.5, 1.5)),
        ("WRAP", a, c, c),
        ("FACEFORWARD", a, b, -a),
        ("FACEFORWARD", a, -b, a),
        (
            "REFRACT",
            V::X * 2.0,
            V::Z * 2.0,
            V::X - V::Z * 0.75_f32.sqrt(),
        ),
    ];
    for (mode, a, b, expected) in cases {
        let op = BlenderVecMathOp::from_blender_str(mode)
            .unwrap_or_else(|| panic!("unknown vector operation {mode}"));
        let (actual, _) = eval_blender_vec_math(op, a, b, c, 0.5);
        assert!(
            actual.abs_diff_eq(expected, 1e-6),
            "{mode} geometry {actual}"
        );

        let mut project = super::armored_crate_fixture();
        let geo = project
            .geo_trees
            .get_mut("CrateTree")
            .unwrap_or_else(|| panic!("fixture geometry tree missing"));
        let math = geo
            .nodes
            .iter_mut()
            .find(|n| n.name == "ScaleOffset")
            .unwrap_or_else(|| panic!("fixture node missing"));
        math.properties
            .insert("operation".into(), SocketValue::Str(mode.into()));
        for (socket, v) in math.inputs.iter_mut().zip([a, b, c]) {
            socket.default_value = Some(SocketValue::Vec3(v.to_array()));
        }
        math.inputs[3].default_value = Some(SocketValue::Float(0.5));
        let shader = project.materials[0]
            .raw_blender_tree
            .as_mut()
            .unwrap_or_else(|| panic!("material graph missing"));
        shader.links.retain(|edge| edge.from_node != "Bump");
        shader.nodes.push(math.clone());
        shader.links.push(link(
            "ScaleOffset",
            "Vector",
            "Principled BSDF",
            "Base Color",
            0,
        ));
        let bundle = analyze_project(&project);
        assert!(
            !bundle.report.has_errors(),
            "{mode}: {:?}",
            bundle.report.diagnostics
        );
        assert!(bundle.report.hoisted_gpu_vertex_set_position, "{mode}");
        assert_valid_shader_syntax(&bundle);
        let mat = &bundle.materials[0];
        let actual = eval_input_vec3(
            &mat.surface.base_color,
            &mat.expressions,
            &SurfaceSampleCtx::standard_test(),
        );
        assert!(
            actual.abs_diff_eq(expected, 1e-6),
            "{mode} material {actual}"
        );
    }
}

#[test]
fn parity_mesh_primitives_cube_grid_line_circle() {
    let float = |n, v| sock(n, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let int = |n, v| sock(n, "NodeSocketInt", Some(SocketValue::Int(v)));
    let vec3 = |n, v| sock(n, "NodeSocketVector", Some(SocketValue::Vec3(v)));

    // Cube (2x2x2) -> 8 verts, 6 quad faces
    let cube = eval_and_check_regions(&single_node_project(
        "ParityCube",
        "GeometryNodeMeshCube",
        &[],
        vec![
            vec3("Size", [2.0, 2.0, 2.0]),
            int("Vertices X", 2),
            int("Vertices Y", 2),
            int("Vertices Z", 2),
        ],
        "Mesh",
    ));
    let cm = cube
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    assert_eq!(cm.positions.len(), 8);
    assert_eq!(cm.face_count(), 6);
    for p in &cm.positions {
        assert!((p.x.abs() - 1.0).abs() < 1e-5);
        assert!((p.y.abs() - 1.0).abs() < 1e-5);
        assert!((p.z.abs() - 1.0).abs() < 1e-5);
    }

    // Grid (3x4) -> 12 verts, 6 quad faces
    let grid = eval_and_check_regions(&single_node_project(
        "ParityGrid",
        "GeometryNodeMeshGrid",
        &[],
        vec![
            float("Size X", 2.0),
            float("Size Y", 3.0),
            int("Vertices X", 3),
            int("Vertices Y", 4),
        ],
        "Mesh",
    ));
    let gm = grid
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    assert_eq!(gm.positions.len(), 12);
    assert_eq!(gm.face_count(), 6);

    // Mesh Line (mirrors mesh_primitives/mesh_line.blend: 10 verts, 9 edges, 0 faces)
    let line = eval_and_check_regions(&single_node_project(
        "ParityLine",
        "GeometryNodeMeshLine",
        &[("mode", SocketValue::Str("OFFSET".into()))],
        vec![
            int("Count", 10),
            vec3("Start Location", [0.0, 0.0, 0.0]),
            vec3("Offset", [0.0, 0.0, 1.0]),
        ],
        "Mesh",
    ));
    let lm = line
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    assert_eq!(lm.positions.len(), 10);
    assert_eq!(lm.edges.len(), 9);
    assert_eq!(lm.face_count(), 0);
    assert!((lm.positions[9] - Vec3::new(0.0, 0.0, 9.0)).length() < 1e-5);

    // Mesh Circle NONE (mirrors mesh_primitives/mesh_circle_empty.blend: 15 verts, 15 edges, 0 faces)
    let circle_empty = eval_and_check_regions(&single_node_project(
        "ParityCircleEmpty",
        "GeometryNodeMeshCircle",
        &[("fill_type", SocketValue::Str("NONE".into()))],
        vec![int("Vertices", 15), float("Radius", 1.0)],
        "Mesh",
    ));
    let cem = circle_empty
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    assert_eq!(cem.positions.len(), 15);
    assert_eq!(cem.edges.len(), 15);
    assert_eq!(cem.face_count(), 0);

    // Mesh Circle TRIANGLE_FAN (mirrors mesh_primitives/mesh_circle_fill.blend: 16 verts, 15 tris)
    let circle_fan = eval_and_check_regions(&single_node_project(
        "ParityCircleFan",
        "GeometryNodeMeshCircle",
        &[("fill_type", SocketValue::Str("TRIANGLE_FAN".into()))],
        vec![int("Vertices", 15), float("Radius", 1.0)],
        "Mesh",
    ));
    let cfm = circle_fan
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    assert_eq!(cfm.positions.len(), 16);
    assert_eq!(cfm.face_count(), 15);
}

#[test]
fn parity_triangulate_all_four_deterministic_quad_methods() {
    let float = |n, v| sock(n, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let int = |n, v| sock(n, "NodeSocketInt", Some(SocketValue::Int(v)));
    let geo = |n| sock(n, "NodeSocketGeometry", None);

    for method in [
        "Shortest Diagonal",
        "Longest Diagonal",
        "Fixed",
        "Fixed Alternate",
    ] {
        let mut project = ProjectIr::new("ParityTriangulate", "Tree");
        let tree = GeoTreeIr {
            name: project.root_geo_tree.clone(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Grid",
                    "GeometryNodeMeshGrid",
                    &[],
                    vec![
                        float("Size X", 2.0),
                        float("Size Y", 1.0),
                        int("Vertices X", 2),
                        int("Vertices Y", 2),
                    ],
                    vec![geo("Mesh")],
                ),
                node(
                    "Tri",
                    "GeometryNodeTriangulate",
                    &[],
                    vec![
                        geo("Mesh"),
                        sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                        sock(
                            "Quad Method",
                            "NodeSocketMenu",
                            Some(SocketValue::Str(method.into())),
                        ),
                    ],
                    vec![geo("Mesh")],
                ),
                node(
                    "Output",
                    "NodeGroupOutput",
                    &[],
                    vec![geo("Geometry")],
                    vec![],
                ),
            ],
            links: vec![
                link("Grid", "Mesh", "Tri", "Mesh", 0),
                link("Tri", "Mesh", "Output", "Geometry", 0),
            ],
        };
        project.geo_trees.insert(tree.name.clone(), tree);
        let out = eval_and_check_regions(&project);
        let m = out
            .mesh_points()
            .unwrap_or_else(|| panic!("expected a mesh"));
        assert_eq!(m.positions.len(), 4, "{method} vert count");
        assert_eq!(m.face_count(), 2, "{method} tri count");
        assert_eq!(m.face_corners.len(), 6, "{method} corner count");
    }
}

#[test]
fn parity_extrude_and_separate_geometry() {
    let float = |n, v| sock(n, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let int = |n, v| sock(n, "NodeSocketInt", Some(SocketValue::Int(v)));
    let geo = |n| sock(n, "NodeSocketGeometry", None);

    let mut project = ProjectIr::new("ParityExtrude", "Tree");
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Grid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    float("Size X", 1.0),
                    float("Size Y", 1.0),
                    int("Vertices X", 2),
                    int("Vertices Y", 2),
                ],
                vec![geo("Mesh")],
            ),
            node(
                "Extrude",
                "GeometryNodeExtrudeMesh",
                &[("mode", SocketValue::Str("FACES".into()))],
                vec![
                    geo("Mesh"),
                    sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                    sock(
                        "Offset",
                        "NodeSocketVector",
                        Some(SocketValue::Vec3([0.0; 3])),
                    ),
                    float("Offset Scale", 1.0),
                    sock(
                        "Individual",
                        "NodeSocketBool",
                        Some(SocketValue::Bool(true)),
                    ),
                ],
                vec![
                    geo("Mesh"),
                    sock("Top", "NodeSocketBool", None),
                    sock("Side", "NodeSocketBool", None),
                ],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geo("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Grid", "Mesh", "Extrude", "Mesh", 0),
            link("Extrude", "Mesh", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let out = eval_and_check_regions(&project);
    let m = out
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    // 1 quad extruded by 1.0 -> 8 vertices, 5 faces (1 top + 4 sides; bottom open).
    assert_eq!(m.positions.len(), 8);
    assert_eq!(m.face_count(), 5);
}

fn parity_sweep_tree(name: String) -> GeoTreeIr {
    let float = |n, v| sock(n, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let int = |n, v| sock(n, "NodeSocketInt", Some(SocketValue::Int(v)));
    let vec3 = |n, v| sock(n, "NodeSocketVector", Some(SocketValue::Vec3(v)));
    let geo = |n| sock(n, "NodeSocketGeometry", None);
    GeoTreeIr {
        name,
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Line",
                "GeometryNodeCurvePrimitiveLine",
                &[],
                vec![vec3("Start", [0.0, 0.0, 0.0]), vec3("End", [0.0, 0.0, 2.0])],
                vec![geo("Curve")],
            ),
            node(
                "Profile",
                "GeometryNodeCurvePrimitiveCircle",
                &[],
                vec![int("Resolution", 8), float("Radius", 0.25)],
                vec![geo("Curve")],
            ),
            node(
                "Sweep",
                "GeometryNodeCurveToMesh",
                &[],
                vec![
                    geo("Curve"),
                    geo("Profile Curve"),
                    float("Scale", 1.0),
                    sock("Fill Caps", "NodeSocketBool", Some(SocketValue::Bool(true))),
                ],
                vec![geo("Mesh")],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![geo("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Line", "Curve", "Sweep", "Curve", 0),
            link("Profile", "Curve", "Sweep", "Profile Curve", 0),
            link("Sweep", "Mesh", "Output", "Geometry", 0),
        ],
    }
}

/// A Principled BSDF shader graph exercising Math, Mix, and `MapRange`.
fn parity_material() -> MaterialIr {
    let float = |n, v| sock(n, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let shader_tree = RawShaderTreeIr {
        name: "ParityMat".to_string(),
        interface_inputs: vec![],
        interface_outputs: vec![],
        nodes: vec![
            node(
                "Val",
                "ShaderNodeValue",
                &[],
                vec![],
                vec![float("Value", 0.25)],
            ),
            node(
                "Add",
                "ShaderNodeMath",
                &[("operation", SocketValue::Str("ADD".into()))],
                vec![float("Value", 0.0), float("Value_001", 0.5)],
                vec![float("Value", 0.0)],
            ),
            node(
                "Mix",
                "ShaderNodeMix",
                &[
                    ("data_type", SocketValue::Str("RGBA".into())),
                    ("blend_type", SocketValue::Str("MIX".into())),
                ],
                vec![
                    float("Factor", 0.5),
                    sock(
                        "A",
                        "NodeSocketColor",
                        Some(SocketValue::Vec4([0.2, 0.4, 0.6, 1.0])),
                    ),
                    sock(
                        "B",
                        "NodeSocketColor",
                        Some(SocketValue::Vec4([0.8, 0.2, 0.4, 1.0])),
                    ),
                ],
                vec![sock("Result", "NodeSocketColor", None)],
            ),
            node(
                "BSDF",
                "ShaderNodeBsdfPrincipled",
                &[],
                vec![
                    sock(
                        "Base Color",
                        "NodeSocketColor",
                        Some(SocketValue::Vec4([0.8, 0.8, 0.8, 1.0])),
                    ),
                    float("Roughness", 0.5),
                    float("Metallic", 0.0),
                ],
                vec![sock("BSDF", "NodeSocketShader", None)],
            ),
            node(
                "Out",
                "ShaderNodeOutputMaterial",
                &[("is_active_output", SocketValue::Bool(true))],
                vec![sock("Surface", "NodeSocketShader", None)],
                vec![],
            ),
        ],
        links: vec![
            link("Val", "Value", "Add", "Value", 0),
            link("Add", "Value", "BSDF", "Roughness", 0),
            link("Mix", "Result", "BSDF", "Base Color", 0),
            link("BSDF", "BSDF", "Out", "Surface", 0),
        ],
        driven_inputs: BTreeMap::new(),
        drivers: vec![],
    };
    MaterialIr {
        name: "ParityMat".to_string(),
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        double_sided: true,
        textures: vec![],
        raw_blender_tree: Some(shader_tree),
        openpbr: None,
        expressions: None,
    }
}

#[test]
fn parity_curve_to_mesh_and_shader_principled_wesl() {
    let mut project = ProjectIr::new("ParityCurveAndShader", "Tree");
    let tree = parity_sweep_tree(project.root_geo_tree.clone());
    project.geo_trees.insert(tree.name.clone(), tree);
    project.materials.push(parity_material());

    let out = eval_and_check_regions(&project);
    let m = out
        .mesh_points()
        .unwrap_or_else(|| panic!("expected a mesh"));
    assert_eq!(m.positions.len(), 16);
    assert_eq!(m.face_count(), 10); // 8 side quads + 2 cap ngons

    let bundle = analyze_project(&project);
    assert_valid_shader_syntax(&bundle);
    let mat = &bundle.materials[0];
    let ctx = SurfaceSampleCtx {
        uv: Vec2::new(0.5, 0.5),
        ..SurfaceSampleCtx::default()
    };
    let rough = eval_input_f32(&mat.surface.specular_roughness, &mat.expressions, &ctx);
    let col = eval_input_vec3(&mat.surface.base_color, &mat.expressions, &ctx);
    assert!(
        (rough - 0.75).abs() < 1e-5,
        "expected roughness 0.75, got {rough}"
    );
    assert!(
        (col - Vec3::new(0.5, 0.3, 0.5)).length() < 1e-5,
        "unexpected base_color {col:?}"
    );
}
