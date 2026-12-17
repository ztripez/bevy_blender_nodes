//! Compiler, interpreter, two-stage evaluation, and codegen tests for Track 2 mesh primitives,
//! mesh topology queries, and mesh operations.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::{
    analyze_project, default_param_map, eval_creation_boundary, eval_dynamic_from_boundary,
    eval_full_geometry, generate_bevy_plugin_crate,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, NodeSocketIr, ProjectIr, SocketValue};
use bevy_math::Vec3;
use std::path::Path;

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
    sock(
        name,
        "NodeSocketString",
        Some(SocketValue::Str(v.to_string())),
    )
}

#[allow(clippy::too_many_arguments)]
fn eval_store_prim_attr(
    name: &str,
    prim_bl_idname: &str,
    props: &[(&str, SocketValue)],
    inputs: Vec<NodeSocketIr>,
    outputs: Vec<NodeSocketIr>,
    prim_out_sock: &str,
    store_domain: &str,
    store_data_type: &str,
) -> GeoData {
    let mut project = ProjectIr::new(name, "PrimTree");
    let store_val = match store_data_type {
        "BOOLEAN" => bool_sock("Value", false),
        _ => vec_sock("Value", [0.0; 3]),
    };
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node("Prim", prim_bl_idname, props, inputs, outputs),
            node(
                "Store",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str(store_domain.to_string())),
                    ("data_type", SocketValue::Str(store_data_type.to_string())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "test_attr"),
                    store_val,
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
            link("Prim", "Mesh", "Store", "Geometry", 0),
            link("Prim", prim_out_sock, "Store", "Value", 0),
            link("Store", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project
        .geo_trees
        .insert(project.root_geo_tree.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "unexpected diagnostics on `{name}`: {:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&project);
    let full = eval_full_geometry(&bundle, &params);
    let boundary = eval_creation_boundary(&bundle, &params);
    let staged = eval_dynamic_from_boundary(&bundle, &boundary, &params);
    assert_eq!(full.points.positions, staged.points.positions);
    assert_eq!(full.points.face_offsets, staged.points.face_offsets);
    assert_eq!(full.points.face_corners, staged.points.face_corners);

    let generated = generate_bevy_plugin_crate(
        &bundle,
        "prim_probe",
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    );
    assert!(
        generated.is_ok(),
        "codegen failed for `{name}`: {:?}",
        generated.err()
    );
    full
}

#[test]
fn mesh_primitives_export_blender52_uv_maps() {
    let cube = eval_store_prim_attr(
        "CubeUV",
        "GeometryNodeMeshCube",
        &[],
        vec![
            vec_sock("Size", [1.0, 1.0, 1.0]),
            int_sock("Vertices X", 2),
            int_sock("Vertices Y", 2),
            int_sock("Vertices Z", 2),
        ],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(cube.points.positions.len(), 8);
    assert_eq!(cube.points.face_count(), 6);
    assert_eq!(cube.points.face_corners.len(), 24);
    assert!(matches!(
        cube.points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 24 && v.iter().any(|c| c.x > 0.5 && c.y > 0.25)
    ));

    let grid = eval_store_prim_attr(
        "GridUV",
        "GeometryNodeMeshGrid",
        &[],
        vec![
            float_sock("Size X", 2.0),
            float_sock("Size Y", 3.0),
            int_sock("Vertices X", 3),
            int_sock("Vertices Y", 2),
        ],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(grid.points.positions.len(), 6);
    assert_eq!(grid.points.face_count(), 2);
    assert!(matches!(
        grid.points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 8 && (v[0] - Vec3::ZERO).length() < 1e-6
    ));

    let uv_sphere = eval_store_prim_attr(
        "UVSphereUV",
        "GeometryNodeMeshUVSphere",
        &[],
        vec![
            int_sock("Segments", 5),
            int_sock("Rings", 4),
            float_sock("Radius", 1.0),
        ],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(uv_sphere.points.positions.len(), 17);
    assert_eq!(uv_sphere.points.face_count(), 20);
    assert!(matches!(
        uv_sphere
            .points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 70
    ));

    let ico = eval_store_prim_attr(
        "IcoUV",
        "GeometryNodeMeshIcoSphere",
        &[],
        vec![float_sock("Radius", 1.0), int_sock("Subdivisions", 2)],
        vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
        "UV Map",
        "CORNER",
        "FLOAT_VECTOR",
    );
    assert_eq!(ico.points.positions.len(), 42);
    assert_eq!(ico.points.face_count(), 80);
    assert!(matches!(
        ico.points
            .attributes
            .get(&(AttrDomainIr::Corner, "test_attr".to_string())),
        Some(AttrColumn::Vec3(v)) if v.len() == 240
    ));
}

#[test]
fn mesh_cone_and_cylinder_selections_and_fill_modes() {
    let cone = eval_store_prim_attr(
        "ConeTop",
        "GeometryNodeMeshCone",
        &[("fill_type", SocketValue::Str("TRIANGLE_FAN".to_string()))],
        vec![
            int_sock("Vertices", 6),
            int_sock("Side Segments", 2),
            int_sock("Fill Segments", 2),
            float_sock("Radius Top", 0.5),
            float_sock("Radius Bottom", 1.0),
            float_sock("Depth", 2.0),
        ],
        vec![
            geo_sock("Mesh"),
            bool_sock("Top", false),
            bool_sock("Bottom", false),
            bool_sock("Side", false),
            vec_sock("UV Map", [0.0; 3]),
        ],
        "Top",
        "FACE",
        "BOOLEAN",
    );
    assert!(matches!(
        cone.points
            .attributes
            .get(&(AttrDomainIr::Face, "test_attr".to_string())),
        Some(AttrColumn::Bool(flags)) if flags.iter().filter(|&&b| b).count() == 12
    ));

    let cyl = eval_store_prim_attr(
        "CylSide",
        "GeometryNodeMeshCylinder",
        &[("fill_type", SocketValue::Str("NONE".to_string()))],
        vec![
            int_sock("Vertices", 8),
            int_sock("Side Segments", 2),
            float_sock("Radius", 1.0),
            float_sock("Depth", 2.0),
        ],
        vec![
            geo_sock("Mesh"),
            bool_sock("Top", false),
            bool_sock("Side", false),
            bool_sock("Bottom", false),
            vec_sock("UV Map", [0.0; 3]),
        ],
        "Side",
        "FACE",
        "BOOLEAN",
    );
    assert_eq!(cyl.points.face_count(), 16);
    assert!(matches!(
        cyl.points
            .attributes
            .get(&(AttrDomainIr::Face, "test_attr".to_string())),
        Some(AttrColumn::Bool(flags)) if flags.len() == 16 && flags.iter().all(|&b| b)
    ));
}

#[test]
fn mesh_circle_triangle_fan_matches_blender_indices() {
    let mut project = ProjectIr::new("CircleFan", "CircleTree");
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Circle",
                "GeometryNodeMeshCircle",
                &[("fill_type", SocketValue::Str("TRIANGLE_FAN".to_string()))],
                vec![int_sock("Vertices", 4), float_sock("Radius", 1.0)],
                vec![geo_sock("Mesh")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geo_sock("Mesh")],
                vec![],
            ),
        ],
        links: vec![link("Circle", "Mesh", "Out", "Mesh", 0)],
    };
    project
        .geo_trees
        .insert(project.root_geo_tree.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors());
    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    assert_eq!(geo.points.positions.len(), 5);
    assert_eq!(geo.points.edges.len(), 8);
    assert_eq!(&geo.points.edges[4..], &[[4, 0], [4, 1], [4, 2], [4, 3]]);
    assert_eq!(&geo.points.face_corners[0..3], &[0, 1, 4]);
}

fn run_two_stage_and_codegen(name: &str, tree: GeoTreeIr) -> GeoData {
    let mut project = ProjectIr::new(name, &tree.name);
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "unexpected diagnostics on `{name}`: {:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&project);
    let full = eval_full_geometry(&bundle, &params);
    let boundary = eval_creation_boundary(&bundle, &params);
    let staged = eval_dynamic_from_boundary(&bundle, &boundary, &params);
    assert_eq!(full.points.positions, staged.points.positions);
    assert_eq!(full.points.edges, staged.points.edges);
    assert_eq!(full.points.face_offsets, staged.points.face_offsets);
    assert_eq!(full.points.face_corners, staged.points.face_corners);

    let generated = generate_bevy_plugin_crate(
        &bundle,
        "mesh_ops_probe",
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    );
    assert!(
        generated.is_ok(),
        "codegen failed for `{name}`: {:?}",
        generated.err()
    );
    full
}

#[test]
fn split_edges_cube_detaches_all_faces() {
    // Split Edges on all edges of a 2x2x2 cube -> 6 disconnected quads = 24 verts, 24 edges, 6 faces.
    let split = run_two_stage_and_codegen(
        "SplitCube",
        GeoTreeIr {
            name: "SplitTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Cube",
                    "GeometryNodeMeshCube",
                    &[],
                    vec![
                        vec_sock("Size", [1.0, 1.0, 1.0]),
                        int_sock("Vertices X", 2),
                        int_sock("Vertices Y", 2),
                        int_sock("Vertices Z", 2),
                    ],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "Split",
                    "GeometryNodeSplitEdges",
                    &[],
                    vec![geo_sock("Mesh"), bool_sock("Selection", true)],
                    vec![geo_sock("Mesh")],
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
                link("Cube", "Mesh", "Split", "Mesh", 0),
                link("Split", "Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(split.points.positions.len(), 24);
    assert_eq!(split.points.edges.len(), 24);
    assert_eq!(split.points.face_count(), 6);
}

#[test]
fn dual_mesh_cube_becomes_octahedron() {
    let dual = run_two_stage_and_codegen(
        "DualCube",
        GeoTreeIr {
            name: "DualTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Cube",
                    "GeometryNodeMeshCube",
                    &[],
                    vec![
                        vec_sock("Size", [2.0, 2.0, 2.0]),
                        int_sock("Vertices X", 2),
                        int_sock("Vertices Y", 2),
                        int_sock("Vertices Z", 2),
                    ],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "Dual",
                    "GeometryNodeDualMesh",
                    &[],
                    vec![geo_sock("Mesh"), bool_sock("Keep Boundaries", false)],
                    vec![geo_sock("Dual Mesh")],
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
                link("Cube", "Mesh", "Dual", "Mesh", 0),
                link("Dual", "Dual Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(dual.points.positions.len(), 6);
    assert_eq!(dual.points.edges.len(), 12);
    assert_eq!(dual.points.face_count(), 8);
}

#[test]
fn extrude_mesh_region_and_edges_modes() {
    // Extrude Mesh FACES region (`Individual = false`) on 3x3 grid: 4 faces -> 8 side faces + 4 top faces = 12 faces.
    let extrude_region = run_two_stage_and_codegen(
        "ExtrudeRegion",
        GeoTreeIr {
            name: "ExtrudeRegionTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Grid",
                    "GeometryNodeMeshGrid",
                    &[],
                    vec![
                        float_sock("Size X", 2.0),
                        float_sock("Size Y", 2.0),
                        int_sock("Vertices X", 3),
                        int_sock("Vertices Y", 3),
                    ],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "Extrude",
                    "GeometryNodeExtrudeMesh",
                    &[("mode", SocketValue::Str("FACES".into()))],
                    vec![
                        geo_sock("Mesh"),
                        bool_sock("Selection", true),
                        vec_sock("Offset", [0.0, 0.0, 0.0]),
                        float_sock("Offset Scale", 1.0),
                        bool_sock("Individual", false),
                    ],
                    vec![
                        geo_sock("Mesh"),
                        bool_sock("Top", false),
                        bool_sock("Side", false),
                    ],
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
                link("Grid", "Mesh", "Extrude", "Mesh", 0),
                link("Extrude", "Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(extrude_region.points.face_count(), 12);

    // Extrude Mesh EDGES on a 2x2 grid: 4 edges -> 4 new side quads = 5 faces total.
    let extrude_edges = run_two_stage_and_codegen(
        "ExtrudeEdges",
        GeoTreeIr {
            name: "ExtrudeEdgesTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Grid",
                    "GeometryNodeMeshGrid",
                    &[],
                    vec![
                        float_sock("Size X", 1.0),
                        float_sock("Size Y", 1.0),
                        int_sock("Vertices X", 2),
                        int_sock("Vertices Y", 2),
                    ],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "Extrude",
                    "GeometryNodeExtrudeMesh",
                    &[("mode", SocketValue::Str("EDGES".into()))],
                    vec![
                        geo_sock("Mesh"),
                        bool_sock("Selection", true),
                        vec_sock("Offset", [0.0, 0.0, 1.0]),
                        float_sock("Offset Scale", 1.0),
                    ],
                    vec![
                        geo_sock("Mesh"),
                        bool_sock("Top", false),
                        bool_sock("Side", false),
                    ],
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
                link("Grid", "Mesh", "Extrude", "Mesh", 0),
                link("Extrude", "Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(extrude_edges.points.positions.len(), 8);
    assert_eq!(extrude_edges.points.face_count(), 5);
}

#[test]
fn triangulate_ngon_beauty_and_clip() {
    let tri = run_two_stage_and_codegen(
        "TriangulateNgon",
        GeoTreeIr {
            name: "TriTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Circle",
                    "GeometryNodeMeshCircle",
                    &[("fill_type", SocketValue::Str("NGON".into()))],
                    vec![int_sock("Vertices", 6), float_sock("Radius", 1.0)],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "Tri",
                    "GeometryNodeTriangulate",
                    &[],
                    vec![
                        geo_sock("Mesh"),
                        bool_sock("Selection", true),
                        sock(
                            "Quad Method",
                            "NodeSocketMenu",
                            Some(SocketValue::Str("Beauty".into())),
                        ),
                        sock(
                            "N-gon Method",
                            "NodeSocketMenu",
                            Some(SocketValue::Str("Beauty".into())),
                        ),
                    ],
                    vec![geo_sock("Mesh")],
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
                link("Circle", "Mesh", "Tri", "Mesh", 0),
                link("Tri", "Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(tri.points.positions.len(), 6);
    assert_eq!(tri.points.face_count(), 4);
    assert_eq!(tri.points.edges.len(), 9);
}

#[test]
fn subdivide_and_subdivision_surface_and_mesh_to_curve() {
    let sub = run_two_stage_and_codegen(
        "SubdivideCube",
        GeoTreeIr {
            name: "SubdivideTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Cube",
                    "GeometryNodeMeshCube",
                    &[],
                    vec![
                        vec_sock("Size", [2.0, 2.0, 2.0]),
                        int_sock("Vertices X", 2),
                        int_sock("Vertices Y", 2),
                        int_sock("Vertices Z", 2),
                    ],
                    vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
                ),
                node(
                    "Subdiv",
                    "GeometryNodeSubdivideMesh",
                    &[],
                    vec![geo_sock("Mesh"), int_sock("Level", 1)],
                    vec![geo_sock("Mesh")],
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
                link("Cube", "Mesh", "Subdiv", "Mesh", 0),
                link("Subdiv", "Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(sub.points.positions.len(), 26);
    assert_eq!(sub.points.edges.len(), 48);
    assert_eq!(sub.points.face_count(), 24);

    let subsurf = run_two_stage_and_codegen(
        "SubsurfCube",
        GeoTreeIr {
            name: "SubsurfTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Cube",
                    "GeometryNodeMeshCube",
                    &[],
                    vec![
                        vec_sock("Size", [2.0, 2.0, 2.0]),
                        int_sock("Vertices X", 2),
                        int_sock("Vertices Y", 2),
                        int_sock("Vertices Z", 2),
                    ],
                    vec![geo_sock("Mesh"), vec_sock("UV Map", [0.0; 3])],
                ),
                node(
                    "Subsurf",
                    "GeometryNodeSubdivisionSurface",
                    &[],
                    vec![
                        geo_sock("Mesh"),
                        int_sock("Level", 1),
                        float_sock("Edge Crease", 0.0),
                        float_sock("Vertex Crease", 0.0),
                        bool_sock("Limit Surface", false),
                    ],
                    vec![geo_sock("Mesh")],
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
                link("Cube", "Mesh", "Subsurf", "Mesh", 0),
                link("Subsurf", "Mesh", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(subsurf.points.positions.len(), 26);
    assert_eq!(subsurf.points.face_count(), 24);
    assert!(
        subsurf
            .points
            .positions
            .iter()
            .take(8)
            .all(|p| (p.x.abs() - 5.0 / 9.0).abs() < 1e-4),
        "expected cube corner at 5/9"
    );
}

#[test]
fn mesh_to_curve_faces_mode() {
    let curves = run_two_stage_and_codegen(
        "MeshToCurveFaces",
        GeoTreeIr {
            name: "M2CTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Grid",
                    "GeometryNodeMeshGrid",
                    &[],
                    vec![
                        float_sock("Size X", 2.0),
                        float_sock("Size Y", 2.0),
                        int_sock("Vertices X", 3),
                        int_sock("Vertices Y", 3),
                    ],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "M2C",
                    "GeometryNodeMeshToCurve",
                    &[("mode", SocketValue::Str("FACES".into()))],
                    vec![geo_sock("Mesh"), bool_sock("Selection", true)],
                    vec![geo_sock("Curve")],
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
                link("Grid", "Mesh", "M2C", "Mesh", 0),
                link("M2C", "Curve", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(curves.curves.as_ref().map_or(0, |c| c.splines.len()), 4);
}

fn topology_query_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "Cube",
            "GeometryNodeMeshCube",
            &[],
            vec![
                vec_sock("Size", [2.0, 2.0, 2.0]),
                int_sock("Vertices X", 2),
                int_sock("Vertices Y", 2),
                int_sock("Vertices Z", 2),
            ],
            vec![geo_sock("Mesh")],
        ),
        node(
            "Cov",
            "GeometryNodeCornersOfVertex",
            &[],
            vec![
                int_sock("Vertex Index", 0),
                float_sock("Weights", 0.0),
                int_sock("Sort Index", 0),
            ],
            vec![int_sock("Corner Index", 0), int_sock("Total", 0)],
        ),
        node(
            "Island",
            "GeometryNodeInputMeshIsland",
            &[],
            vec![],
            vec![int_sock("Island Index", 0), int_sock("Island Count", 0)],
        ),
        node(
            "Ocf",
            "GeometryNodeOffsetCornerInFace",
            &[],
            vec![int_sock("Corner Index", 0), int_sock("Offset", 1)],
            vec![int_sock("Corner Index", 0)],
        ),
    ]
}

fn topology_store_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "StoreCov",
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("POINT".into())),
                ("data_type", SocketValue::Str("INT".into())),
            ],
            vec![
                geo_sock("Geometry"),
                bool_sock("Selection", true),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str("cov_tot".into())),
                ),
                int_sock("Value", 0),
            ],
            vec![geo_sock("Geometry")],
        ),
        node(
            "StoreIsl",
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("FACE".into())),
                ("data_type", SocketValue::Str("INT".into())),
            ],
            vec![
                geo_sock("Geometry"),
                bool_sock("Selection", true),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str("isl_cnt".into())),
                ),
                int_sock("Value", 0),
            ],
            vec![geo_sock("Geometry")],
        ),
        node(
            "StoreOcf",
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("CORNER".into())),
                ("data_type", SocketValue::Str("INT".into())),
            ],
            vec![
                geo_sock("Geometry"),
                bool_sock("Selection", true),
                sock(
                    "Name",
                    "NodeSocketString",
                    Some(SocketValue::Str("next_c".into())),
                ),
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
    ]
}

fn topology_query_tree() -> GeoTreeIr {
    let mut nodes = topology_query_nodes();
    nodes.extend(topology_store_nodes());
    GeoTreeIr {
        name: "TopoTree".into(),
        interface_inputs: vec![],
        nodes,
        links: vec![
            link("Cube", "Mesh", "StoreCov", "Geometry", 0),
            link("Cov", "Total", "StoreCov", "Value", 0),
            link("StoreCov", "Geometry", "StoreIsl", "Geometry", 0),
            link("Island", "Island Count", "StoreIsl", "Value", 0),
            link("StoreIsl", "Geometry", "StoreOcf", "Geometry", 0),
            link("Ocf", "Corner Index", "StoreOcf", "Value", 0),
            link("StoreOcf", "Geometry", "Out", "Geometry", 0),
        ],
    }
}

#[test]
fn topology_queries_and_face_group_boundaries() {
    let geo = run_two_stage_and_codegen("TopoQueries", topology_query_tree());
    assert!(matches!(
        geo.points.attributes.get(&(AttrDomainIr::Point, "cov_tot".into())),
        Some(AttrColumn::Int(v)) if v.iter().all(|&x| x == 3)
    ));
    assert!(matches!(
        geo.points.attributes.get(&(AttrDomainIr::Face, "isl_cnt".into())),
        Some(AttrColumn::Int(v)) if v.iter().all(|&x| x == 1)
    ));
    assert!(matches!(
        geo.points.attributes.get(&(AttrDomainIr::Corner, "next_c".into())),
        Some(AttrColumn::Int(v)) if v[0] == 1 && v[3] == 0
    ));
}

#[test]
fn separate_edge_domain_and_face_group_boundaries() {
    let sep = run_two_stage_and_codegen(
        "FaceGroupSep",
        GeoTreeIr {
            name: "FgTree".into(),
            interface_inputs: vec![],
            nodes: vec![
                node(
                    "Grid",
                    "GeometryNodeMeshGrid",
                    &[],
                    vec![
                        float_sock("Size X", 2.0),
                        float_sock("Size Y", 2.0),
                        int_sock("Vertices X", 3),
                        int_sock("Vertices Y", 3),
                    ],
                    vec![geo_sock("Mesh")],
                ),
                node(
                    "Idx",
                    "GeometryNodeInputIndex",
                    &[],
                    vec![],
                    vec![int_sock("Index", 0)],
                ),
                node(
                    "Mod",
                    "FunctionNodeIntegerMath",
                    &[("operation", SocketValue::Str("DIVIDE".into()))],
                    vec![
                        int_sock("Value", 0),
                        sock("Value_001", "NodeSocketInt", Some(SocketValue::Int(2))),
                    ],
                    vec![int_sock("Value", 0)],
                ),
                node(
                    "Fg",
                    "GeometryNodeMeshFaceSetBoundaries",
                    &[],
                    vec![int_sock("Face Set", 0)],
                    vec![bool_sock("Boundary Edges", false)],
                ),
                node(
                    "E2F",
                    "GeometryNodeEdgesToFaceGroups",
                    &[],
                    vec![bool_sock("Boundary Edges", false)],
                    vec![int_sock("Face Group ID", 0)],
                ),
                node(
                    "Store",
                    "GeometryNodeStoreNamedAttribute",
                    &[
                        ("domain", SocketValue::Str("FACE".into())),
                        ("data_type", SocketValue::Str("INT".into())),
                    ],
                    vec![
                        geo_sock("Geometry"),
                        bool_sock("Selection", true),
                        sock(
                            "Name",
                            "NodeSocketString",
                            Some(SocketValue::Str("fg_id".into())),
                        ),
                        int_sock("Value", 0),
                    ],
                    vec![geo_sock("Geometry")],
                ),
                node(
                    "Sep",
                    "GeometryNodeSeparateGeometry",
                    &[("domain", SocketValue::Str("EDGE".into()))],
                    vec![geo_sock("Geometry"), bool_sock("Selection", true)],
                    vec![geo_sock("Selection"), geo_sock("Inverted")],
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
                link("Idx", "Index", "Mod", "Value", 0),
                link("Mod", "Value", "Fg", "Face Set", 0),
                link("Fg", "Boundary Edges", "E2F", "Boundary Edges", 0),
                link("Grid", "Mesh", "Store", "Geometry", 0),
                link("E2F", "Face Group ID", "Store", "Value", 0),
                link("Store", "Geometry", "Sep", "Geometry", 0),
                link("Fg", "Boundary Edges", "Sep", "Selection", 0),
                link("Sep", "Selection", "Out", "Geometry", 0),
            ],
        },
    );
    assert_eq!(sep.points.face_count(), 0);
    assert_eq!(sep.points.edges.len(), 2);
}

#[test]
fn convex_hull_handles_3d_2d_1d_and_point_clouds() {
    use bevy_blender_nodes_core::convex_hull_points;

    let mut cube_pts = vec![
        Vec3::new(0., 0., 0.),
        Vec3::new(1., 0., 0.),
        Vec3::new(1., 1., 0.),
        Vec3::new(0., 1., 0.),
        Vec3::new(0., 0., 1.),
        Vec3::new(1., 0., 1.),
        Vec3::new(1., 1., 1.),
        Vec3::new(0., 1., 1.),
        Vec3::new(0.5, 0.5, 0.5),
    ];
    let cube_hull = convex_hull_points(&cube_pts);
    assert_eq!(cube_hull.positions.len(), 8);
    assert_eq!(cube_hull.face_count(), 6);
    assert_eq!(cube_hull.edges.len(), 12);

    cube_pts.truncate(4);
    let quad_hull = convex_hull_points(&cube_pts);
    assert_eq!(quad_hull.positions.len(), 4);
    assert_eq!(quad_hull.face_count(), 1);

    let line_hull = convex_hull_points(&[
        Vec3::new(0., 0., 0.),
        Vec3::new(1., 0., 0.),
        Vec3::new(3., 0., 0.),
    ]);
    assert_eq!(line_hull.positions.len(), 2);
    assert_eq!(line_hull.edges.len(), 1);
    assert_eq!(line_hull.face_count(), 0);

    let mut project = ProjectIr::new("ConvexHullGraph", "Main");
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Cube",
                "GeometryNodeMeshCube",
                &[],
                vec![
                    vec_sock("Size", [2., 2., 2.]),
                    int_sock("Vertices X", 3),
                    int_sock("Vertices Y", 3),
                    int_sock("Vertices Z", 3),
                ],
                vec![geo_sock("Mesh")],
            ),
            node(
                "Hull",
                "GeometryNodeConvexHull",
                &[],
                vec![geo_sock("Geometry")],
                vec![geo_sock("Convex Hull")],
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
            link("Cube", "Mesh", "Hull", "Geometry", 0),
            link("Hull", "Convex Hull", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert("Main".into(), tree);
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let Ok(generated) = generate_bevy_plugin_crate(&bundle, "hull_graph", Path::new("../.."))
    else {
        panic!("codegen should succeed");
    };
    assert!(generated.lib_rs.contains("convex_hull("));
    let out = eval_full_geometry(&bundle, &std::collections::BTreeMap::new());
    assert_eq!(out.points.positions.len(), 8);
    assert_eq!(out.points.face_count(), 6);
}

fn build_set_normal_tree() -> GeoTreeIr {
    GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Grid",
                "GeometryNodeMeshGrid",
                &[],
                vec![
                    float_sock("Size X", 2.0),
                    float_sock("Size Y", 2.0),
                    int_sock("Vertices X", 2),
                    int_sock("Vertices Y", 2),
                ],
                vec![geo_sock("Mesh")],
            ),
            node(
                "SetSharp",
                "GeometryNodeSetMeshNormal",
                &[("mode", SocketValue::Str("SHARPNESS".into()))],
                vec![
                    geo_sock("Mesh"),
                    bool_sock("Remove Custom", true),
                    bool_sock("Edge Sharpness", true),
                    bool_sock("Face Sharpness", false),
                ],
                vec![geo_sock("Mesh")],
            ),
            node(
                "ConstY",
                "ShaderNodeCombineXYZ",
                &[],
                vec![
                    float_sock("X", 0.0),
                    float_sock("Y", 1.0),
                    float_sock("Z", 0.0),
                ],
                vec![vec_sock("Vector", [0.0; 3])],
            ),
            node(
                "SetFree",
                "GeometryNodeSetMeshNormal",
                &[
                    ("mode", SocketValue::Str("FREE".into())),
                    ("domain", SocketValue::Str("POINT".into())),
                ],
                vec![geo_sock("Mesh"), vec_sock("Custom Normal", [0.0, 0.0, 0.0])],
                vec![geo_sock("Mesh")],
            ),
            node(
                "ReadN",
                "GeometryNodeInputNormal",
                &[],
                vec![],
                vec![vec_sock("Normal", [0.0; 3])],
            ),
            node(
                "Store",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("FLOAT_VECTOR".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "read_normal"),
                    vec_sock("Value", [0.0; 3]),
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
            link("Grid", "Mesh", "SetSharp", "Mesh", 0),
            link("SetSharp", "Mesh", "SetFree", "Mesh", 0),
            link("ConstY", "Vector", "SetFree", "Custom Normal", 0),
            link("SetFree", "Mesh", "Store", "Geometry", 0),
            link("ReadN", "Normal", "Store", "Value", 0),
            link("Store", "Geometry", "Out", "Geometry", 0),
        ],
    }
}

#[test]
fn set_mesh_normal_sharpness_and_free_custom_normals() {
    let mut project = ProjectIr::new("SetMeshNormalTest", "Main");
    project
        .geo_trees
        .insert("Main".into(), build_set_normal_tree());
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let Ok(generated) = generate_bevy_plugin_crate(&bundle, "set_normal_test", Path::new("../.."))
    else {
        panic!("codegen should succeed");
    };
    assert!(generated.lib_rs.contains("set_mesh_normal_sharpness("));
    assert!(generated.lib_rs.contains("set_mesh_normal_free("));

    let out = eval_full_geometry(&bundle, &std::collections::BTreeMap::new());
    assert_eq!(out.points.face_smooth, vec![true]);
    assert_eq!(
        out.points
            .attributes
            .get(&(AttrDomainIr::Edge, "sharp_edge".into())),
        Some(&AttrColumn::Bool(vec![true; 4]))
    );
    assert_eq!(
        out.points
            .attributes
            .get(&(AttrDomainIr::Point, "read_normal".into())),
        Some(&AttrColumn::Vec3(vec![Vec3::Y; 4]))
    );
}

fn build_edge_paths_tree() -> GeoTreeIr {
    GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes: edge_paths_nodes(),
        links: edge_paths_links(),
    }
}

fn edge_paths_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    let mut nodes = edge_paths_setup_nodes();
    nodes.extend(edge_paths_store_nodes());
    nodes
}

fn edge_paths_setup_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "Grid",
            "GeometryNodeMeshGrid",
            &[],
            vec![
                float_sock("Size X", 2.0),
                float_sock("Size Y", 2.0),
                int_sock("Vertices X", 3),
                int_sock("Vertices Y", 3),
            ],
            vec![geo_sock("Mesh")],
        ),
        node(
            "Idx",
            "GeometryNodeInputIndex",
            &[],
            vec![],
            vec![int_sock("Index", 0)],
        ),
        node(
            "IsEnd",
            "FunctionNodeCompare",
            &[
                ("data_type", SocketValue::Str("INT".into())),
                ("operation", SocketValue::Str("EQUAL".into())),
            ],
            vec![int_sock("A", 0), int_sock("B", 8)],
            vec![bool_sock("Result", false)],
        ),
        node(
            "IsStart",
            "FunctionNodeCompare",
            &[
                ("data_type", SocketValue::Str("INT".into())),
                ("operation", SocketValue::Str("EQUAL".into())),
            ],
            vec![int_sock("A", 0), int_sock("B", 0)],
            vec![bool_sock("Result", false)],
        ),
        node(
            "Paths",
            "GeometryNodeInputShortestEdgePaths",
            &[],
            vec![bool_sock("End Vertex", false), float_sock("Edge Cost", 1.0)],
            vec![
                int_sock("Next Vertex Index", 0),
                float_sock("Total Cost", 0.0),
            ],
        ),
        node(
            "PathSel",
            "GeometryNodeEdgePathsToSelection",
            &[],
            vec![
                bool_sock("Start Vertices", true),
                int_sock("Next Vertex Index", -1),
            ],
            vec![bool_sock("Selection", false)],
        ),
    ]
}

fn edge_paths_store_nodes() -> Vec<bevy_blender_nodes_ir::GraphNodeIr> {
    vec![
        node(
            "StoreCost",
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("POINT".into())),
                ("data_type", SocketValue::Str("FLOAT".into())),
            ],
            vec![
                geo_sock("Geometry"),
                bool_sock("Selection", true),
                str_sock("Name", "path_cost"),
                float_sock("Value", 0.0),
            ],
            vec![geo_sock("Geometry")],
        ),
        node(
            "StoreEdgeSel",
            "GeometryNodeStoreNamedAttribute",
            &[
                ("domain", SocketValue::Str("EDGE".into())),
                ("data_type", SocketValue::Str("BOOLEAN".into())),
            ],
            vec![
                geo_sock("Geometry"),
                bool_sock("Selection", true),
                str_sock("Name", "path_edge"),
                bool_sock("Value", false),
            ],
            vec![geo_sock("Geometry")],
        ),
        node(
            "ToCurves",
            "GeometryNodeEdgePathsToCurves",
            &[],
            vec![
                geo_sock("Mesh"),
                bool_sock("Start Vertices", true),
                int_sock("Next Vertex Index", -1),
            ],
            vec![geo_sock("Curves")],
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
    ]
}

fn edge_paths_links() -> Vec<bevy_blender_nodes_ir::NodeLinkIr> {
    vec![
        link("Idx", "Index", "IsEnd", "A", 0),
        link("Idx", "Index", "IsStart", "A", 0),
        link("IsEnd", "Result", "Paths", "End Vertex", 0),
        link("IsStart", "Result", "PathSel", "Start Vertices", 0),
        link(
            "Paths",
            "Next Vertex Index",
            "PathSel",
            "Next Vertex Index",
            0,
        ),
        link("Grid", "Mesh", "StoreCost", "Geometry", 0),
        link("Paths", "Total Cost", "StoreCost", "Value", 0),
        link("StoreCost", "Geometry", "StoreEdgeSel", "Geometry", 0),
        link("PathSel", "Selection", "StoreEdgeSel", "Value", 0),
        link("StoreEdgeSel", "Geometry", "ToCurves", "Mesh", 0),
        link("IsStart", "Result", "ToCurves", "Start Vertices", 0),
        link(
            "Paths",
            "Next Vertex Index",
            "ToCurves",
            "Next Vertex Index",
            0,
        ),
        link("StoreEdgeSel", "Geometry", "Join", "Geometry", 0),
        link("ToCurves", "Curves", "Join", "Geometry", 1),
        link("Join", "Geometry", "Out", "Geometry", 0),
    ]
}

#[test]
fn shortest_edge_paths_selection_and_curves() {
    let mut project = ProjectIr::new("EdgePathsTest", "Main");
    project
        .geo_trees
        .insert("Main".into(), build_edge_paths_tree());
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let Ok(generated) = generate_bevy_plugin_crate(&bundle, "edge_paths_test", Path::new("../.."))
    else {
        panic!("codegen should succeed");
    };
    assert!(generated.lib_rs.contains("shortest_edge_paths("));
    assert!(generated.lib_rs.contains("edge_paths_to_selection("));
    assert!(generated.lib_rs.contains("edge_paths_to_curves("));

    let out = eval_full_geometry(&bundle, &std::collections::BTreeMap::new());
    let Some(AttrColumn::Float(costs)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "path_cost".into()))
    else {
        panic!("missing path_cost");
    };
    // 3x3 grid: vertex 0 to vertex 8 is Manhattan distance 4.
    assert!((costs[0] - 4.0).abs() < 1e-5, "costs={costs:?}");
    assert!((costs[8] - 0.0).abs() < 1e-5, "costs={costs:?}");
    let Some(AttrColumn::Bool(edges)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Edge, "path_edge".into()))
    else {
        panic!("missing path_edge");
    };
    assert_eq!(edges.iter().filter(|&&b| b).count(), 4);
    let Some(curves) = out.curves else {
        panic!("expected curve from edge path");
    };
    assert_eq!(curves.splines.len(), 1);
    assert_eq!(curves.splines[0].control_point_count, 5);
}

#[test]
fn cluster_by_connected_and_distance_match_blender() {
    let mut project = ProjectIr::new("ClusterTest", "Main");
    project.input_mesh = Some(bevy_blender_nodes_ir::MeshIr {
        positions: vec![
            [0.0, 0.0, 0.0],
            [0.5, 0.0, 0.0],
            [5.0, 0.0, 0.0],
            [5.2, 0.0, 0.0],
        ],
        edges: vec![[0, 1], [1, 2], [2, 3]],
        ..bevy_blender_nodes_ir::MeshIr::default()
    });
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
                "Conn",
                "GeometryNodeClusterByConnected",
                &[],
                vec![
                    bool_sock("Selection", true),
                    vec_sock("Position", [0.0; 3]),
                    float_sock("Distance", 0.6),
                ],
                vec![int_sock("Cluster ID", 0)],
            ),
            node(
                "Dist",
                "GeometryNodeClusterByDistance",
                &[],
                vec![
                    bool_sock("Selection", true),
                    int_sock("Group ID", 0),
                    vec_sock("Position", [0.0; 3]),
                    float_sock("Distance", 0.6),
                ],
                vec![int_sock("Cluster ID", 0)],
            ),
            node(
                "StoreConn",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("INT".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "cid_conn"),
                    int_sock("Value", 0),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "StoreDist",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("POINT".into())),
                    ("data_type", SocketValue::Str("INT".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "cid_dist"),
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
            link("In", "Geometry", "StoreConn", "Geometry", 0),
            link("Conn", "Cluster ID", "StoreConn", "Value", 0),
            link("StoreConn", "Geometry", "StoreDist", "Geometry", 0),
            link("Dist", "Cluster ID", "StoreDist", "Value", 0),
            link("StoreDist", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert("Main".into(), tree);
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let generated = generate_bevy_plugin_crate(&bundle, "cluster_test", Path::new("../.."))
        .expect("codegen should succeed");
    assert!(generated.lib_rs.contains("cluster_by_connected("));
    assert!(generated.lib_rs.contains("cluster_by_distance("));

    let out = eval_full_geometry(&bundle, &std::collections::BTreeMap::new());
    assert_eq!(
        out.points
            .attributes
            .get(&(AttrDomainIr::Point, "cid_conn".into())),
        Some(&AttrColumn::Int(vec![0, 0, 2, 2]))
    );
    assert_eq!(
        out.points
            .attributes
            .get(&(AttrDomainIr::Point, "cid_dist".into())),
        Some(&AttrColumn::Int(vec![0, 0, 2, 2]))
    );
}

#[test]
fn uv_unwrap_pack_and_tangent() {
    let mut project = ProjectIr::new("UvTest", "Main");
    let tree = GeoTreeIr {
        name: "UvTree".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Cube",
                "GeometryNodeMeshCube",
                &[],
                vec![vec_sock("Size", [2.0, 2.0, 2.0])],
                vec![geo_sock("Mesh")],
            ),
            node(
                "Idx",
                "GeometryNodeInputIndex",
                &[],
                vec![],
                vec![int_sock("Index", 0)],
            ),
            node(
                "Lt",
                "FunctionNodeCompare",
                &[
                    ("data_type", SocketValue::Str("INT".into())),
                    ("operation", SocketValue::Str("LESS_THAN".into())),
                ],
                vec![
                    int_sock("A", 0),
                    sock("B", "NodeSocketInt", Some(SocketValue::Int(4))),
                ],
                vec![bool_sock("Result", false)],
            ),
            node(
                "Unwrap",
                "GeometryNodeUVUnwrap",
                &[],
                vec![
                    bool_sock("Selection", true),
                    bool_sock("Seam", false),
                    float_sock("Margin", 0.05),
                    sock(
                        "Method",
                        "NodeSocketMenu",
                        Some(SocketValue::Str("CONFORMAL".into())),
                    ),
                ],
                vec![vec_sock("UV", [0.0; 3])],
            ),
            node(
                "Pack",
                "GeometryNodeUVPackIslands",
                &[],
                vec![
                    vec_sock("UV", [0.0; 3]),
                    bool_sock("Selection", true),
                    float_sock("Margin", 0.05),
                    bool_sock("Rotate", false),
                    sock(
                        "Method",
                        "NodeSocketMenu",
                        Some(SocketValue::Str("AABB".into())),
                    ),
                    vec_sock("Bottom Left", [0.1, 0.1, 0.0]),
                    vec_sock("Top Right", [0.9, 0.9, 0.0]),
                ],
                vec![vec_sock("UV", [0.0; 3])],
            ),
            node(
                "TangExact",
                "GeometryNodeUVTangent",
                &[],
                vec![
                    sock(
                        "Method",
                        "NodeSocketMenu",
                        Some(SocketValue::Str("EXACT".into())),
                    ),
                    vec_sock("UV", [0.0; 3]),
                ],
                vec![vec_sock("Tangent", [0.0; 3])],
            ),
            node(
                "TangFast",
                "GeometryNodeUVTangent",
                &[],
                vec![
                    sock(
                        "Method",
                        "NodeSocketMenu",
                        Some(SocketValue::Str("FAST".into())),
                    ),
                    vec_sock("UV", [0.0; 3]),
                ],
                vec![vec_sock("Tangent", [0.0; 3])],
            ),
            node(
                "StoreUv",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("CORNER".into())),
                    ("data_type", SocketValue::Str("FLOAT_VECTOR".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "uv_packed"),
                    vec_sock("Value", [0.0; 3]),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "StoreTan",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("CORNER".into())),
                    ("data_type", SocketValue::Str("FLOAT_VECTOR".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "tan_exact"),
                    vec_sock("Value", [0.0; 3]),
                ],
                vec![geo_sock("Geometry")],
            ),
            node(
                "StoreTanF",
                "GeometryNodeStoreNamedAttribute",
                &[
                    ("domain", SocketValue::Str("CORNER".into())),
                    ("data_type", SocketValue::Str("FLOAT_VECTOR".into())),
                ],
                vec![
                    geo_sock("Geometry"),
                    bool_sock("Selection", true),
                    str_sock("Name", "tan_fast"),
                    vec_sock("Value", [0.0; 3]),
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
            link("Idx", "Index", "Lt", "A", 0),
            link("Lt", "Result", "Unwrap", "Seam", 0),
            link("Unwrap", "UV", "Pack", "UV", 0),
            link("Pack", "UV", "TangExact", "UV", 0),
            link("Pack", "UV", "TangFast", "UV", 0),
            link("Cube", "Mesh", "StoreUv", "Geometry", 0),
            link("Pack", "UV", "StoreUv", "Value", 0),
            link("StoreUv", "Geometry", "StoreTan", "Geometry", 0),
            link("TangExact", "Tangent", "StoreTan", "Value", 0),
            link("StoreTan", "Geometry", "StoreTanF", "Geometry", 0),
            link("TangFast", "Tangent", "StoreTanF", "Value", 0),
            link("StoreTanF", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert("Main".into(), tree);
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors(), "{:?}", bundle.report);
    let generated = generate_bevy_plugin_crate(&bundle, "uv_test", Path::new("../.."))
        .expect("codegen should succeed");
    assert!(generated.lib_rs.contains("uv_unwrap("));
    assert!(generated.lib_rs.contains("uv_pack_islands("));
    assert!(generated.lib_rs.contains("uv_tangent("));

    let out = eval_full_geometry(&bundle, &std::collections::BTreeMap::new());
    let Some(AttrColumn::Vec3(uvs)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Corner, "uv_packed".into()))
    else {
        panic!("missing uv_packed attribute");
    };
    assert_eq!(uvs.len(), 24);
    assert!(uvs.iter().all(|v| {
        v.x >= 0.099 && v.x <= 0.901 && v.y >= 0.099 && v.y <= 0.901 && v.z.abs() < 1e-6
    }));
    let Some(AttrColumn::Vec3(t_exact)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Corner, "tan_exact".into()))
    else {
        panic!("missing tan_exact");
    };
    let Some(AttrColumn::Vec3(t_fast)) = out
        .points
        .attributes
        .get(&(AttrDomainIr::Corner, "tan_fast".into()))
    else {
        panic!("missing tan_fast");
    };
    assert!(t_exact.iter().all(|v| v.length() > 0.9));
    assert!(t_fast.iter().all(|v| v.length() > 0.9));
}
