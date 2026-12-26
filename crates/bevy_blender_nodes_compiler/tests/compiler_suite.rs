//! End-to-end integration tests for `bevy_blender_nodes_compiler` covering:
//! 1. Blender 5.x bit-exact PCG32 `RandomValue` & geodesic rotation probes,
//! 2. Archetype 1: Hard-surface extruded prop + static UV bump normal baking + hoisted `GpuVertex` `SetPosition`,
//! 3. Archetype 2: `CurveBezierSegment -> Resample -> CurveToMesh` + modular inline `InstanceOnPoints` in regions,
//! 4. Archetype 3: Iterative `RepeatZone` + `DistributePointsOnFaces` (`POISSON`) + thin-film OpenPBR material,
//! 5. Strict diagnostic rejection on out-of-profile Geometry and Cycles Shader nodes.

use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project, default_param_map, eval_full_geometry, eval_regions,
    generate_bevy_plugin_crate, lower_blender_material,
};
use bevy_blender_nodes_core::{
    CoordSpace, align_rotation_to_vector_z_auto, quat_to_euler_xyz, random_value_float,
    vector_rotate_euler_xyz,
};
use bevy_blender_nodes_ir::{
    AlphaModeIr, AssetInputIr, DiagnosticSeverity, ExecStage, GeoTreeIr, GraphNodeIr,
    InputSourceIr, MaterialIr, NodeLinkIr, NodeSocketIr, ProjectIr, RawShaderTreeIr, SocketValue,
    ValueType,
};
use bevy_math::Vec3;
use std::{collections::BTreeMap, path::Path};

#[path = "cases/axes.rs"]
mod axes;
#[path = "cases/blend_modes.rs"]
mod blend_modes;
#[path = "cases/blender_parity.rs"]
mod blender_parity;
#[path = "cases/collections.rs"]
mod collections;
#[path = "cases/components.rs"]
mod components;
#[path = "cases/curve_edits.rs"]
mod curve_edits;
#[path = "cases/curve_fields.rs"]
mod curve_fields;
#[path = "cases/curve_nodes.rs"]
mod curve_nodes;
#[path = "cases/domain_size.rs"]
mod domain_size;
#[path = "cases/driver_names.rs"]
mod driver_names;
#[path = "cases/duplicate.rs"]
mod duplicate;
#[path = "cases/fields_attrs.rs"]
mod fields_attrs;
#[path = "cases/geo_textures.rs"]
mod geo_textures;
#[path = "cases/geometry_sources.rs"]
mod geometry_sources;
#[path = "cases/guides.rs"]
mod guides;
#[path = "cases/import_vdb.rs"]
mod import_vdb;
#[path = "cases/instance_nodes.rs"]
mod instance_nodes;
#[path = "cases/lists.rs"]
mod lists;
#[path = "cases/matrices_utils.rs"]
mod matrices_utils;
#[path = "cases/mesh_boolean.rs"]
mod mesh_boolean;
#[path = "cases/mesh_ops.rs"]
mod mesh_ops;
#[path = "cases/occlusion.rs"]
mod occlusion;
#[path = "cases/params.rs"]
mod params;
#[path = "cases/resample.rs"]
mod resample;
#[path = "cases/shader_bugs.rs"]
mod shader_bugs;
#[path = "cases/shader_nodes.rs"]
mod shader_nodes;
#[path = "cases/shader_support.rs"]
mod shader_support;
#[path = "cases/shader_textures.rs"]
mod shader_textures;
#[path = "cases/shader_zones.rs"]
mod shader_zones;
#[path = "cases/socket_identity.rs"]
mod socket_identity;
#[path = "cases/spatial_queries.rs"]
mod spatial_queries;
#[path = "cases/text.rs"]
mod text;
#[path = "cases/time_sort.rs"]
mod time_sort;
#[path = "cases/unsupported_inputs.rs"]
mod unsupported_inputs;

fn assert_valid_shader_syntax(bundle: &bevy_blender_nodes_compiler::analysis::CompiledAssetBundle) {
    use bevy_blender_nodes_compiler::codegen::{
        wesl_fragment::emit_fragment_wesl, wesl_vertex::emit_vertex_wesl,
    };
    for (stage, source) in [
        ("vertex", emit_vertex_wesl(bundle, "TestAsset")),
        ("fragment", emit_fragment_wesl(bundle, "TestAsset")),
    ] {
        source
            .parse::<wgsl_parse::syntax::TranslationUnit>()
            .unwrap_or_else(|err| panic!("{} {stage} shader: {err}", bundle.project.asset_name));
        for called in called_helpers(&source) {
            assert!(
                source.contains(&format!("fn {called}(")),
                "{} {stage} shader calls `{called}` without declaring it",
                bundle.project.asset_name
            );
        }
    }
}

/// Names of the `openpbr_*` and `bbn_*` functions a generated shader calls. These come from the
/// generated code or its OpenPBR library, never from Bevy's imports, so each needs a declaration.
fn called_helpers(source: &str) -> std::collections::BTreeSet<&str> {
    let mut names = std::collections::BTreeSet::new();
    for prefix in ["openpbr_", "bbn_"] {
        for (at, _) in source.match_indices(prefix) {
            let rest = &source[at..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let before = source[..at].chars().next_back();
            let is_start = !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            if is_start && rest[end..].starts_with('(') && !source[..at].ends_with("fn ") {
                names.insert(&rest[..end]);
            }
        }
    }
    names
}

fn sock(name: &str, bl_idname: &str, default_value: Option<SocketValue>) -> NodeSocketIr {
    NodeSocketIr {
        identifier: name.to_string(),
        name: name.to_string(),
        bl_idname: bl_idname.to_string(),
        default_value,
    }
}

fn node(
    name: &str,
    bl_idname: &str,
    props: &[(&str, SocketValue)],
    inputs: Vec<NodeSocketIr>,
    outputs: Vec<NodeSocketIr>,
) -> GraphNodeIr {
    GraphNodeIr {
        name: name.to_string(),
        label: String::new(),
        bl_idname: bl_idname.to_string(),
        properties: props
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
        inputs,
        outputs,
        color_ramp: None,
        curve_map: None,
        dynamic_items: Vec::new(),
        paired_output_node: None,
    }
}

fn link(from_node: &str, from_sock: &str, to_node: &str, to_sock: &str, sort: u32) -> NodeLinkIr {
    NodeLinkIr {
        from_node: from_node.to_string(),
        from_socket: from_sock.to_string(),
        from_socket_name: from_sock.to_string(),
        to_node: to_node.to_string(),
        to_socket: to_sock.to_string(),
        to_socket_name: to_sock.to_string(),
        multi_input_sort_id: sort,
    }
}

fn mod_input(name: &str, rust_ident: &str, vt: ValueType, def: SocketValue) -> AssetInputIr {
    AssetInputIr {
        name: name.to_string(),
        rust_ident: rust_ident.to_string(),
        panel: None,
        value_type: vt,
        default_value: def,
        min_value: None,
        max_value: None,
        description: String::new(),
        hidden: false,
        source: InputSourceIr::ModifierSocket {
            identifier: name.to_string(),
        },
    }
}

#[test]
fn blender_5_random_value_float_is_bit_exact() {
    let expected = [
        (1, 0.953_006_86_f32),
        (2, 0.428_932_43_f32),
        (101, 0.391_426_27_f32),
        (201, 0.250_869_04_f32),
        (602, 0.488_754_63_f32),
    ];
    for (elem_id, exp) in expected {
        let got = random_value_float(0.0, 1.0, elem_id, 94);
        assert!(
            (got - exp).abs() < 1e-7,
            "id {elem_id}: got {got:.9} vs Blender {exp:.9}"
        );
    }
}

#[test]
fn blender_5_align_rotation_and_euler_rotate_match_probe() {
    let p0 = Vec3::new(-0.002, 0.001, 0.013);
    let eul0 = quat_to_euler_xyz(align_rotation_to_vector_z_auto(p0));
    let exp_eul0 = Vec3::new(-0.076_771_9, -0.152_206_64, 0.005_856_761_7);
    assert!(eul0.distance(exp_eul0) < 1e-6, "got {eul0:?}");

    let rot0 = vector_rotate_euler_xyz(p0, Vec3::new(0.1, 0.314, -0.28));
    let exp_rot0 = Vec3::new(0.001_957_416, -0.000_877_965_5, 0.013_015_288);
    assert!(rot0.distance(exp_rot0) < 1e-7, "got {rot0:?}");

    let eul_neg_z = quat_to_euler_xyz(align_rotation_to_vector_z_auto(Vec3::NEG_Z));
    assert!((eul_neg_z.y.abs() - std::f32::consts::PI).abs() < 1e-5);
}

fn build_archetype_1_geo_tree(inputs: &[AssetInputIr]) -> GeoTreeIr {
    let mut nodes = build_archetype_1_mesh_nodes();
    nodes.extend([
        node(
            "NormalIn",
            "GeometryNodeInputNormal",
            &[],
            Vec::new(),
            vec![sock("Normal", "NodeSocketVector", None)],
        ),
        node(
            "ScaleOffset",
            "ShaderNodeVectorMath",
            &[("operation", SocketValue::Str("SCALE".to_string()))],
            vec![
                sock(
                    "Vector",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0, 0.0, 1.0])),
                ),
                sock(
                    "Vector_001",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
                sock(
                    "Vector_002",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0; 3])),
                ),
                sock("Scale", "NodeSocketFloat", Some(SocketValue::Float(0.04))),
            ],
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
        node(
            "TailDisplace",
            "GeometryNodeSetPosition",
            &[],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock("Position", "NodeSocketVector", None),
                sock("Offset", "NodeSocketVector", None),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "Group Output",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            Vec::new(),
        ),
    ]);
    GeoTreeIr {
        name: "CrateTree".to_string(),
        interface_inputs: inputs.to_vec(),
        nodes,
        links: vec![
            link("Cube", "Mesh", "Subdiv", "Mesh", 0),
            link("Group Input", "SubdivLevel", "Subdiv", "Level", 0),
            link("Subdiv", "Mesh", "Extrude", "Mesh", 0),
            link("Group Input", "ExtrudeDepth", "Extrude", "Offset Scale", 0),
            link("Extrude", "Mesh", "InsetTop", "Geometry", 0),
            link("Extrude", "Top", "InsetTop", "Selection", 0),
            link("InsetTop", "Geometry", "SideMat", "Geometry", 0),
            link("Extrude", "Side", "SideMat", "Selection", 0),
            link("SideMat", "Geometry", "TailDisplace", "Geometry", 0),
            link("NormalIn", "Normal", "ScaleOffset", "Vector", 0),
            link("Group Input", "WaveAmp", "ScaleOffset", "Scale", 0),
            link("ScaleOffset", "Vector", "TailDisplace", "Offset", 0),
            link("TailDisplace", "Geometry", "Group Output", "Geometry", 0),
        ],
    }
}

fn build_archetype_1_mesh_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "Group Input",
            "NodeGroupInput",
            &[],
            Vec::new(),
            vec![
                sock("SubdivLevel", "NodeSocketInt", None),
                sock("ExtrudeDepth", "NodeSocketFloat", None),
                sock("WaveAmp", "NodeSocketFloat", None),
            ],
        ),
        node(
            "Cube",
            "GeometryNodeMeshCube",
            &[],
            vec![
                sock(
                    "Size",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([1.2, 1.0, 0.8])),
                ),
                sock("Vertices X", "NodeSocketInt", Some(SocketValue::Int(2))),
                sock("Vertices Y", "NodeSocketInt", Some(SocketValue::Int(2))),
                sock("Vertices Z", "NodeSocketInt", Some(SocketValue::Int(2))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "Subdiv",
            "GeometryNodeSubdivideMesh",
            &[],
            vec![
                sock("Mesh", "NodeSocketGeometry", None),
                sock("Level", "NodeSocketInt", Some(SocketValue::Int(1))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "Extrude",
            "GeometryNodeExtrudeMesh",
            &[],
            vec![
                sock("Mesh", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock(
                    "Offset",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0, 0.0, 1.0])),
                ),
                sock(
                    "Offset Scale",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(0.18)),
                ),
            ],
            vec![
                sock("Mesh", "NodeSocketGeometry", None),
                sock("Top", "NodeSocketBool", None),
                sock("Side", "NodeSocketBool", None),
            ],
        ),
        node(
            "InsetTop",
            "GeometryNodeScaleElements",
            &[],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock("Scale", "NodeSocketFloat", Some(SocketValue::Float(0.82))),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "SideMat",
            "GeometryNodeSetMaterial",
            &[],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock(
                    "Material",
                    "NodeSocketMaterial",
                    Some(SocketValue::Str("HazardTrim".into())),
                ),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
    ]
}

fn build_archetype_1_shader_tree() -> RawShaderTreeIr {
    let mut driven = BTreeMap::new();
    driven.insert(
        "Principled BSDF.Roughness".to_string(),
        "WearAmount".to_string(),
    );
    RawShaderTreeIr {
        name: "SteelHull".to_string(),
        interface_inputs: Vec::new(),
        interface_outputs: Vec::new(),
        nodes: vec![
            node(
                "TexCoord",
                "ShaderNodeTexCoord",
                &[],
                Vec::new(),
                vec![sock("UV", "NodeSocketVector", None)],
            ),
            node(
                "StaticNoise",
                "ShaderNodeTexNoise",
                &[],
                vec![
                    sock("Vector", "NodeSocketVector", None),
                    sock("W", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                    sock("Scale", "NodeSocketFloat", Some(SocketValue::Float(12.0))),
                    sock("Detail", "NodeSocketFloat", Some(SocketValue::Float(3.0))),
                    sock(
                        "Roughness",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(0.5)),
                    ),
                    sock(
                        "Lacunarity",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(2.0)),
                    ),
                ],
                vec![sock("Fac", "NodeSocketFloat", None)],
            ),
            node(
                "Bump",
                "ShaderNodeBump",
                &[],
                vec![
                    sock("Strength", "NodeSocketFloat", Some(SocketValue::Float(0.6))),
                    sock(
                        "Distance",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(0.05)),
                    ),
                    sock("Height", "NodeSocketFloat", Some(SocketValue::Float(0.0))),
                ],
                vec![sock("Normal", "NodeSocketVector", None)],
            ),
            node(
                "Principled BSDF",
                "ShaderNodeBsdfPrincipled",
                &[],
                vec![
                    sock(
                        "Base Color",
                        "NodeSocketColor",
                        Some(SocketValue::Vec3([0.22, 0.25, 0.28])),
                    ),
                    sock(
                        "Metallic",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(0.85)),
                    ),
                    sock(
                        "Roughness",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(0.35)),
                    ),
                    sock("Normal", "NodeSocketVector", None),
                ],
                vec![sock("BSDF", "NodeSocketShader", None)],
            ),
            node(
                "Material Output",
                "ShaderNodeOutputMaterial",
                &[],
                vec![sock("Surface", "NodeSocketShader", None)],
                Vec::new(),
            ),
        ],
        links: vec![
            link("TexCoord", "UV", "StaticNoise", "Vector", 0),
            link("StaticNoise", "Fac", "Bump", "Height", 0),
            link("Bump", "Normal", "Principled BSDF", "Normal", 0),
            link("Principled BSDF", "BSDF", "Material Output", "Surface", 0),
        ],
        driven_inputs: driven,
        drivers: Vec::new(),
    }
}

fn armored_crate_fixture() -> ProjectIr {
    let mut project = ProjectIr::new("ArmoredCrate", "CrateTree");
    project.inputs = vec![
        mod_input(
            "SubdivLevel",
            "subdiv_level",
            ValueType::Int,
            SocketValue::Int(1),
        ),
        mod_input(
            "ExtrudeDepth",
            "extrude_depth",
            ValueType::Float,
            SocketValue::Float(0.18),
        ),
        mod_input(
            "WaveAmp",
            "wave_amp",
            ValueType::Float,
            SocketValue::Float(0.04),
        ),
        AssetInputIr {
            name: "WearAmount".to_string(),
            rust_ident: "wear_amount".to_string(),
            panel: None,
            value_type: ValueType::Float,
            default_value: SocketValue::Float(0.35),
            min_value: Some(0.0),
            max_value: Some(1.0),
            description: String::new(),
            hidden: false,
            source: InputSourceIr::CustomProperty,
        },
    ];
    let tree = build_archetype_1_geo_tree(&project.inputs);
    project.geo_trees.insert("CrateTree".to_string(), tree);
    project.materials.push(MaterialIr {
        name: "SteelHull".to_string(),
        double_sided: false,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: Vec::new(),
        raw_blender_tree: Some(build_archetype_1_shader_tree()),
        openpbr: None,
        expressions: None,
    });
    project.materials.push(MaterialIr {
        name: "HazardTrim".to_string(),
        double_sided: false,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: Vec::new(),
        raw_blender_tree: None,
        openpbr: None,
        expressions: None,
    });

    project
}

#[test]
fn archetype_1_hard_surface_crate_hoists_vertex_offset_and_bakes_static_uv_normal() {
    let project = armored_crate_fixture();
    let bundle = analyze_project(&project);
    assert_valid_shader_syntax(&bundle);
    assert!(
        !bundle.report.has_errors(),
        "diagnostics: {:?}",
        bundle.report.diagnostics
    );
    assert!(bundle.report.hoisted_gpu_vertex_set_position);
    assert_eq!(bundle.report.compile_time_baked_textures, 1);

    let stage_of = |name: &str| {
        bundle
            .report
            .inputs
            .iter()
            .find(|c| c.input.name == name)
            .map(|c| c.primary_stage)
    };
    assert_eq!(stage_of("SubdivLevel"), Some(ExecStage::CpuCreation));
    assert_eq!(stage_of("ExtrudeDepth"), Some(ExecStage::CpuCreation));
    assert_eq!(stage_of("WaveAmp"), Some(ExecStage::GpuVertex));
    assert_eq!(stage_of("WearAmount"), Some(ExecStage::GpuFragment));

    let generated = generate_bevy_plugin_crate(
        &bundle,
        "bevy_armored_crate_plugin",
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap_or(Path::new(".")),
    );
    assert!(generated.is_ok(), "codegen failed: {:?}", generated.err());
    if let Ok(files) = generated {
        assert_eq!(files.baked_png_files.len(), 1);
        assert!(bundle.materials[0].tex_bindings.std_normal_map.is_some());
        assert!(bundle.materials[0].requires_tangents());
        assert!(!bundle.materials[1].requires_tangents());
        assert!(files.lib_rs.contains("&[true, false]"));
        assert!(
            files
                .static_asset_json
                .contains(r#""clearcoat_factor":0.0"#)
        );
        assert!(!files.fragment_wesl.contains("= openpbr_bump_world_normal("));
        assert!(!files.fragment_wesl.contains("pbr_input.N ="));
        assert!(files.vertex_wesl.contains("hoisted_yup"));
        assert!(files.fragment_wesl.contains("apply_compiled_material_0"));
        assert!(
            files
                .lib_rs
                .contains("pub struct ArmoredCrateCreationParams")
        );
        assert!(
            files
                .lib_rs
                .contains("pub struct ArmoredCrateDynamicParams")
        );
    }

    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    let slices = geo.triangulate_by_material(CoordSpace::BevyYUp);
    assert_eq!(slices.len(), 2, "expected 2 material slices (top & side)");
}

fn build_archetype_2_curve_nodes() -> Vec<GraphNodeIr> {
    vec![
        node(
            "Group Input",
            "NodeGroupInput",
            &[],
            Vec::new(),
            vec![
                sock("ClampCount", "NodeSocketInt", None),
                sock("ClampScale", "NodeSocketFloat", None),
            ],
        ),
        node(
            "Path",
            "GeometryNodeCurvePrimitiveBezierSegment",
            &[],
            vec![
                sock("Resolution", "NodeSocketInt", Some(SocketValue::Int(16))),
                sock(
                    "Start",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0, 0.0, 0.0])),
                ),
                sock(
                    "Start Handle",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0, 0.5, 0.4])),
                ),
                sock(
                    "End Handle",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.8, 0.5, 0.8])),
                ),
                sock(
                    "End",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([1.2, 0.0, 1.0])),
                ),
            ],
            vec![sock("Curve", "NodeSocketGeometry", None)],
        ),
        node(
            "Profile",
            "GeometryNodeCurvePrimitiveCircle",
            &[],
            vec![
                sock("Resolution", "NodeSocketInt", Some(SocketValue::Int(8))),
                sock("Radius", "NodeSocketFloat", Some(SocketValue::Float(0.05))),
            ],
            vec![sock("Curve", "NodeSocketGeometry", None)],
        ),
        node(
            "Sweep",
            "GeometryNodeCurveToMesh",
            &[],
            vec![
                sock("Curve", "NodeSocketGeometry", None),
                sock("Profile Curve", "NodeSocketGeometry", None),
                sock("Scale", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                sock("Fill Caps", "NodeSocketBool", Some(SocketValue::Bool(true))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "CarrierPts",
            "GeometryNodeCurveToPoints",
            &[("mode", SocketValue::Str("COUNT".to_string()))],
            vec![
                sock("Curve", "NodeSocketGeometry", None),
                sock("Count", "NodeSocketInt", Some(SocketValue::Int(6))),
                sock("Length", "NodeSocketFloat", Some(SocketValue::Float(0.2))),
            ],
            vec![
                sock("Points", "NodeSocketGeometry", None),
                sock("Rotation", "NodeSocketRotation", None),
            ],
        ),
    ]
}

fn build_archetype_2_project() -> ProjectIr {
    let mut project = ProjectIr::new("CableArray", "CableTree");
    project.inputs = vec![
        mod_input(
            "ClampCount",
            "clamp_count",
            ValueType::Int,
            SocketValue::Int(6),
        ),
        mod_input(
            "ClampScale",
            "clamp_scale",
            ValueType::Float,
            SocketValue::Float(1.25),
        ),
    ];
    let mut nodes = build_archetype_2_curve_nodes();
    nodes.extend([
        node(
            "ClampRing",
            "GeometryNodeMeshCylinder",
            &[],
            vec![
                sock("Vertices", "NodeSocketInt", Some(SocketValue::Int(10))),
                sock("Side Segments", "NodeSocketInt", Some(SocketValue::Int(1))),
                sock("Fill Segments", "NodeSocketInt", Some(SocketValue::Int(1))),
                sock("Radius", "NodeSocketFloat", Some(SocketValue::Float(0.08))),
                sock("Depth", "NodeSocketFloat", Some(SocketValue::Float(0.04))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "ScaleVec",
            "ShaderNodeCombineXYZ",
            &[],
            vec![
                sock("X", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                sock("Y", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
                sock("Z", "NodeSocketFloat", Some(SocketValue::Float(1.0))),
            ],
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
        node(
            "PlaceClamps",
            "GeometryNodeInstanceOnPoints",
            &[],
            vec![
                sock("Points", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock("Instance", "NodeSocketGeometry", None),
                sock(
                    "Pick Instance",
                    "NodeSocketBool",
                    Some(SocketValue::Bool(false)),
                ),
                sock("Instance Index", "NodeSocketInt", Some(SocketValue::Int(0))),
                sock("Rotation", "NodeSocketRotation", None),
                sock("Scale", "NodeSocketVector", None),
            ],
            vec![sock("Instances", "NodeSocketGeometry", None)],
        ),
        node(
            "JoinAll",
            "GeometryNodeJoinGeometry",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "Group Output",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            Vec::new(),
        ),
    ]);
    let tree = GeoTreeIr {
        name: "CableTree".to_string(),
        interface_inputs: project.inputs.clone(),
        nodes,
        links: vec![
            link("Path", "Curve", "Sweep", "Curve", 0),
            link("Profile", "Curve", "Sweep", "Profile Curve", 0),
            link("Path", "Curve", "CarrierPts", "Curve", 0),
            link("Group Input", "ClampCount", "CarrierPts", "Count", 0),
            link("Group Input", "ClampScale", "ScaleVec", "X", 0),
            link("Group Input", "ClampScale", "ScaleVec", "Y", 0),
            link("Group Input", "ClampScale", "ScaleVec", "Z", 0),
            link("CarrierPts", "Points", "PlaceClamps", "Points", 0),
            link("ClampRing", "Mesh", "PlaceClamps", "Instance", 0),
            link("CarrierPts", "Rotation", "PlaceClamps", "Rotation", 0),
            link("ScaleVec", "Vector", "PlaceClamps", "Scale", 0),
            link("Sweep", "Mesh", "JoinAll", "Geometry", 0),
            link("PlaceClamps", "Instances", "JoinAll", "Geometry", 1),
            link("JoinAll", "Geometry", "Group Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert("CableTree".to_string(), tree);
    project
}

#[test]
fn archetype_2_curve_to_mesh_and_modular_array_keep_regions() {
    let project = build_archetype_2_project();
    let bundle = analyze_project(&project);
    assert_valid_shader_syntax(&bundle);
    assert!(!bundle.report.has_errors());

    let mut params = default_param_map(&project);
    let mut boundary = RegionCache::default();
    eval_regions(&bundle, &mut boundary, &params);
    assert!(
        bundle
            .regions
            .iter()
            .map(|r| r.outputs.len())
            .sum::<usize>()
            > 2,
        "the regions keep the swept cable mesh, the carrier points and the clamp cylinder"
    );

    params.insert("ClampScale".to_string(), 1.75);
    let dyn_geo = eval_regions(&bundle, &mut boundary, &params);
    let full_geo = eval_full_geometry(&bundle, &params);
    assert_eq!(dyn_geo.instances.len(), 6);
    assert_eq!(dyn_geo.points.len(), full_geo.points.len());
    assert!((dyn_geo.instances[0].scale_zup - Vec3::splat(1.75)).length() < 1e-6);
}

fn build_archetype_3_repeat_nodes() -> Vec<GraphNodeIr> {
    let mut repeat_in = node(
        "RepeatIn",
        "GeometryNodeRepeatInput",
        &[],
        vec![
            sock("Iterations", "NodeSocketInt", Some(SocketValue::Int(3))),
            sock("Geometry", "NodeSocketGeometry", None),
        ],
        vec![
            sock("Iteration", "NodeSocketInt", None),
            sock("Geometry", "NodeSocketGeometry", None),
        ],
    );
    repeat_in.paired_output_node = Some("RepeatOut".to_string());
    vec![
        node(
            "Group Input",
            "NodeGroupInput",
            &[],
            Vec::new(),
            vec![
                sock("Passes", "NodeSocketInt", None),
                sock("Seed", "NodeSocketInt", None),
            ],
        ),
        node(
            "BaseGrid",
            "GeometryNodeMeshGrid",
            &[],
            vec![
                sock("Size X", "NodeSocketFloat", Some(SocketValue::Float(2.0))),
                sock("Size Y", "NodeSocketFloat", Some(SocketValue::Float(2.0))),
                sock("Vertices X", "NodeSocketInt", Some(SocketValue::Int(4))),
                sock("Vertices Y", "NodeSocketInt", Some(SocketValue::Int(4))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        repeat_in,
        node(
            "StepLift",
            "GeometryNodeSetPosition",
            &[],
            vec![
                sock("Geometry", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock("Position", "NodeSocketVector", None),
                sock(
                    "Offset",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([0.0, 0.0, 0.1])),
                ),
            ],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
        node(
            "RepeatOut",
            "GeometryNodeRepeatOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
        ),
    ]
}

fn build_archetype_3_geo_tree(inputs: &[AssetInputIr]) -> GeoTreeIr {
    let mut nodes = build_archetype_3_repeat_nodes();
    nodes.extend([
        node(
            "Scatter",
            "GeometryNodeDistributePointsOnFaces",
            &[("distribute_method", SocketValue::Str("POISSON".to_string()))],
            vec![
                sock("Mesh", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock(
                    "Distance Min",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(0.35)),
                ),
                sock(
                    "Density Max",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(20.0)),
                ),
                sock("Density", "NodeSocketFloat", Some(SocketValue::Float(20.0))),
                sock(
                    "Density Factor",
                    "NodeSocketFloat",
                    Some(SocketValue::Float(1.0)),
                ),
                sock("Seed", "NodeSocketInt", Some(SocketValue::Int(19))),
            ],
            vec![
                sock("Points", "NodeSocketGeometry", None),
                sock("Rotation", "NodeSocketRotation", None),
            ],
        ),
        node(
            "Shard",
            "GeometryNodeMeshIcoSphere",
            &[],
            vec![
                sock("Radius", "NodeSocketFloat", Some(SocketValue::Float(0.12))),
                sock("Subdivisions", "NodeSocketInt", Some(SocketValue::Int(1))),
            ],
            vec![sock("Mesh", "NodeSocketGeometry", None)],
        ),
        node(
            "PlaceShards",
            "GeometryNodeInstanceOnPoints",
            &[],
            vec![
                sock("Points", "NodeSocketGeometry", None),
                sock("Selection", "NodeSocketBool", Some(SocketValue::Bool(true))),
                sock("Instance", "NodeSocketGeometry", None),
                sock(
                    "Pick Instance",
                    "NodeSocketBool",
                    Some(SocketValue::Bool(false)),
                ),
                sock("Instance Index", "NodeSocketInt", Some(SocketValue::Int(0))),
                sock("Rotation", "NodeSocketRotation", None),
                sock(
                    "Scale",
                    "NodeSocketVector",
                    Some(SocketValue::Vec3([1.0, 1.0, 2.2])),
                ),
            ],
            vec![sock("Instances", "NodeSocketGeometry", None)],
        ),
        node(
            "Group Output",
            "NodeGroupOutput",
            &[],
            vec![sock("Geometry", "NodeSocketGeometry", None)],
            Vec::new(),
        ),
    ]);
    GeoTreeIr {
        name: "ClusterTree".to_string(),
        interface_inputs: inputs.to_vec(),
        nodes,
        links: vec![
            link("Group Input", "Passes", "RepeatIn", "Iterations", 0),
            link("BaseGrid", "Mesh", "RepeatIn", "Geometry", 0),
            link("RepeatIn", "Geometry", "StepLift", "Geometry", 0),
            link("StepLift", "Geometry", "RepeatOut", "Geometry", 0),
            link("RepeatOut", "Geometry", "Scatter", "Mesh", 0),
            link("Group Input", "Seed", "Scatter", "Seed", 0),
            link("Scatter", "Points", "PlaceShards", "Points", 0),
            link("Scatter", "Rotation", "PlaceShards", "Rotation", 0),
            link("Shard", "Mesh", "PlaceShards", "Instance", 0),
            link("PlaceShards", "Instances", "Group Output", "Geometry", 0),
        ],
    }
}

fn build_archetype_3_material() -> MaterialIr {
    let mut driven = BTreeMap::new();
    driven.insert(
        "Principled BSDF.Thin Film Thickness".to_string(),
        "FilmNm".to_string(),
    );
    MaterialIr {
        name: "IridescentQuartz".to_string(),
        double_sided: false,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: Vec::new(),
        raw_blender_tree: Some(RawShaderTreeIr {
            name: "IridescentQuartz".to_string(),
            interface_inputs: Vec::new(),
            interface_outputs: Vec::new(),
            nodes: vec![
                node(
                    "Principled BSDF",
                    "ShaderNodeBsdfPrincipled",
                    &[],
                    vec![
                        sock(
                            "Base Color",
                            "NodeSocketColor",
                            Some(SocketValue::Vec3([0.7, 0.85, 0.95])),
                        ),
                        sock(
                            "Roughness",
                            "NodeSocketFloat",
                            Some(SocketValue::Float(0.08)),
                        ),
                        sock(
                            "Thin Film Thickness",
                            "NodeSocketFloat",
                            Some(SocketValue::Float(420.0)),
                        ),
                        sock(
                            "Thin Film IOR",
                            "NodeSocketFloat",
                            Some(SocketValue::Float(1.38)),
                        ),
                    ],
                    vec![sock("BSDF", "NodeSocketShader", None)],
                ),
                node(
                    "Material Output",
                    "ShaderNodeOutputMaterial",
                    &[],
                    vec![sock("Surface", "NodeSocketShader", None)],
                    Vec::new(),
                ),
            ],
            links: vec![link(
                "Principled BSDF",
                "BSDF",
                "Material Output",
                "Surface",
                0,
            )],
            driven_inputs: driven,
            drivers: Vec::new(),
        }),
        openpbr: None,
        expressions: None,
    }
}

#[test]
fn archetype_3_repeat_zone_poisson_scatter_and_thin_film_openpbr() {
    let mut project = ProjectIr::new("CrystalCluster", "ClusterTree");
    project.inputs = vec![
        mod_input("Passes", "passes", ValueType::Int, SocketValue::Int(3)),
        mod_input("Seed", "seed", ValueType::Int, SocketValue::Int(19)),
        AssetInputIr {
            name: "FilmNm".to_string(),
            rust_ident: "film_nm".to_string(),
            panel: None,
            value_type: ValueType::Float,
            default_value: SocketValue::Float(420.0),
            min_value: Some(0.0),
            max_value: Some(1200.0),
            description: String::new(),
            hidden: false,
            source: InputSourceIr::CustomProperty,
        },
    ];
    let tree = build_archetype_3_geo_tree(&project.inputs);
    project.geo_trees.insert("ClusterTree".to_string(), tree);
    project.materials.push(build_archetype_3_material());

    let bundle = analyze_project(&project);
    assert_valid_shader_syntax(&bundle);
    assert!(!bundle.report.has_errors());
    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    assert!(!geo.instances.is_empty());
    assert!(
        (geo.instances[0].position_zup.z - 0.30).abs() < 1e-5,
        "expected Z=0.30 after 3 RepeatZone passes, got {}",
        geo.instances[0].position_zup.z
    );

    let generated = generate_bevy_plugin_crate(
        &bundle,
        "bevy_crystal_cluster_plugin",
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap_or(Path::new(".")),
    );
    assert!(generated.is_ok());
    if let Ok(files) = generated {
        assert!(files.lib_rs.contains("for step in 0..iters"));
        assert!(files.fragment_wesl.contains("openpbr_thin_film"));
    }
}

#[test]
fn invalid_exposed_parameter_types_and_field_collisions_are_reported() {
    let mut project = build_archetype_2_project();
    project.inputs.extend([
        mod_input(
            "Placement",
            "placement",
            ValueType::Image,
            SocketValue::Str("Albedo".into()),
        ),
        mod_input("Count A", "count", ValueType::Int, SocketValue::Int(3)),
        mod_input("Count B", "count", ValueType::Int, SocketValue::Int(4)),
    ]);
    let report = analyze_project(&project).report;
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.node == "Placement" && d.message.contains("Image"))
    );
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.node == "Count B" && d.message.contains("duplicate Rust field"))
    );
}

fn baked_ao_material() -> MaterialIr {
    MaterialIr {
        name: "StaticMachinedMat".to_string(),
        double_sided: true,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: Vec::new(),
        raw_blender_tree: Some(RawShaderTreeIr {
            name: "StaticMachinedMat".to_string(),
            interface_inputs: Vec::new(),
            interface_outputs: Vec::new(),
            nodes: vec![
                node(
                    "AO",
                    "ShaderNodeAmbientOcclusion",
                    &[("bbn_baked_ao", SocketValue::Bool(true))],
                    vec![
                        sock(
                            "Color",
                            "NodeSocketColor",
                            Some(SocketValue::Vec4([1.0; 4])),
                        ),
                        sock(
                            "Distance",
                            "NodeSocketFloat",
                            Some(SocketValue::Float(0.05)),
                        ),
                    ],
                    vec![sock("AO", "NodeSocketFloat", None)],
                ),
                node(
                    "Principled BSDF",
                    "ShaderNodeBsdfPrincipled",
                    &[],
                    vec![sock(
                        "Roughness",
                        "NodeSocketFloat",
                        Some(SocketValue::Float(0.5)),
                    )],
                    vec![sock("BSDF", "NodeSocketShader", None)],
                ),
                node(
                    "Material Output",
                    "ShaderNodeOutputMaterial",
                    &[],
                    vec![sock("Surface", "NodeSocketShader", None)],
                    Vec::new(),
                ),
            ],
            links: vec![
                link("AO", "AO", "Principled BSDF", "Roughness", 0),
                link("Principled BSDF", "BSDF", "Material Output", "Surface", 0),
            ],
            driven_inputs: BTreeMap::new(),
            drivers: Vec::new(),
        }),
        openpbr: None,
        expressions: None,
    }
}

#[test]
fn ambient_occlusion_requires_a_static_bake() {
    let static_ao_mat = baked_ao_material();
    let lowered_static = lower_blender_material(&static_ao_mat, &BTreeMap::new());
    assert!(
        lowered_static
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::StaticBakeInfo)
    );
    assert!(
        !lowered_static
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    );

    // Dynamic AO -> Error
    let mut dyn_ao_mat = static_ao_mat.clone();
    if let Some(tree) = &mut dyn_ao_mat.raw_blender_tree {
        tree.driven_inputs
            .insert("AO.Distance".to_string(), "DynamicRadius".to_string());
    }
    let lowered_dyn = lower_blender_material(&dyn_ao_mat, &BTreeMap::new());
    assert!(
        lowered_dyn
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    );
}

#[test]
fn unsupported_volume_geometry_prevents_codegen() {
    let mut bad_proj = ProjectIr::new("BadVolume", "VolTree");
    bad_proj.geo_trees.insert(
        "VolTree".to_string(),
        GeoTreeIr {
            name: "VolTree".to_string(),
            interface_inputs: Vec::new(),
            nodes: vec![
                node(
                    "Vol",
                    "GeometryNodeVolumeCube",
                    &[],
                    Vec::new(),
                    vec![sock("Volume", "NodeSocketGeometry", None)],
                ),
                node(
                    "Group Output",
                    "NodeGroupOutput",
                    &[],
                    vec![sock("Geometry", "NodeSocketGeometry", None)],
                    Vec::new(),
                ),
            ],
            links: vec![link("Vol", "Volume", "Group Output", "Geometry", 0)],
        },
    );
    let bad_bundle = analyze_project(&bad_proj);
    assert!(bad_bundle.report.has_errors());
    assert!(generate_bevy_plugin_crate(&bad_bundle, "bad_vol_plugin", Path::new(".")).is_err());
}

#[test]
fn active_principled_uses_authored_constants_and_rejects_unsupported_bindings() {
    let output = |name, active| {
        node(
            name,
            "ShaderNodeOutputMaterial",
            &[("is_active_output", SocketValue::Bool(active))],
            vec![sock("Surface", "NodeSocketShader", None)],
            vec![],
        )
    };
    let bsdf = node(
        "Surface",
        "ShaderNodeBsdfPrincipled",
        &[],
        vec![
            sock(
                "Coat IOR",
                "NodeSocketFloat",
                Some(SocketValue::Float(1.82)),
            ),
            sock("Thin Wall", "NodeSocketBool", Some(SocketValue::Bool(true))),
            sock(
                "Normal",
                "NodeSocketVector",
                Some(SocketValue::Vec3([0.0; 3])),
            ),
            sock(
                "Diffuse Roughness",
                "NodeSocketFloat",
                Some(SocketValue::Float(0.0)),
            ),
        ],
        vec![sock("BSDF", "NodeSocketShader", None)],
    );
    let attribute = node(
        "Lookup",
        "ShaderNodeAttribute",
        &[("attribute_type", SocketValue::Str("INSTANCER".into()))],
        vec![],
        vec![sock("Fac", "NodeSocketFloat", None)],
    );
    let tree = RawShaderTreeIr {
        name: "Coated glass".into(),
        interface_inputs: vec![],
        interface_outputs: vec![],
        nodes: vec![
            output("Unused", false),
            bsdf,
            output("Active", true),
            attribute,
        ],
        links: vec![link("Surface", "BSDF", "Active", "Surface", 0)],
        driven_inputs: BTreeMap::new(),
        drivers: vec![],
    };
    let material = |tree| MaterialIr {
        name: "Coated glass".into(),
        double_sided: true,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: vec![],
        raw_blender_tree: Some(tree),
        openpbr: None,
        expressions: None,
    };
    let lowered = lower_blender_material(&material(tree.clone()), &BTreeMap::new());
    assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
    assert_eq!(lowered.surface.coat_ior.as_constant(), Some(1.82));
    assert_eq!(
        lowered.surface.geometry_thin_walled.as_constant(),
        Some(true)
    );
    assert_eq!(
        lowered.surface.geometry_normal.as_constant(),
        Some([0.0, 0.0, 1.0])
    );

    for (socket, diagnostic) in [
        ("Coat IOR", "INSTANCER"),
        ("Diffuse Roughness", "Diffuse Roughness"),
    ] {
        let mut bad = tree.clone();
        bad.links.push(link("Lookup", "Fac", "Surface", socket, 0));
        let lowered = lower_blender_material(&material(bad), &BTreeMap::new());
        assert!(
            lowered
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Error && d.message.contains(diagnostic))
        );
    }
}

#[test]
fn unsupported_geometry_modes_and_linked_options_prevent_codegen() {
    let op = |id, out| {
        node(
            "Operation",
            id,
            &[],
            vec![],
            vec![sock(out, "NodeSocketGeometry", None)],
        )
    };
    let mut cases = Vec::new();
    let mut relative = op("GeometryNodeObjectInfo", "Geometry");
    relative.properties.insert(
        "transform_space".into(),
        SocketValue::Str("RELATIVE".into()),
    );
    cases.push((relative, None, "RELATIVE"));
    let mut rotate = op("GeometryNodeRotateInstances", "Instances");
    rotate
        .inputs
        .push(sock("Local Space", "NodeSocketBool", None));
    cases.push((rotate, Some("Local Space"), "linked `Local Space`"));
    let mut scale = op("GeometryNodeScaleInstances", "Instances");
    scale
        .inputs
        .push(sock("Local Space", "NodeSocketBool", None));
    cases.push((scale, Some("Local Space"), "linked `Local Space`"));

    for (operation, linked_socket, diagnostic) in cases {
        let mut project = ProjectIr::new("GeometryModes", "Main");
        let out = &operation.outputs[0].identifier;
        let mut links = vec![link("Operation", out, "Output", "Geometry", 0)];
        if let Some(socket) = linked_socket {
            links.push(link("Operation", out, "Operation", socket, 0));
        }
        let tree = GeoTreeIr {
            name: "Main".into(),
            interface_inputs: Vec::new(),
            links,
            nodes: vec![
                operation,
                node(
                    "Output",
                    "NodeGroupOutput",
                    &[],
                    vec![sock("Geometry", "NodeSocketGeometry", None)],
                    Vec::new(),
                ),
            ],
        };
        project.geo_trees.insert(tree.name.clone(), tree);
        let bundle = analyze_project(&project);
        assert!(
            bundle.report.diagnostics.iter().any(|d| d.tree == "Main"
                && d.node == "Operation"
                && d.message.contains(diagnostic)),
            "{diagnostic}: {:?}",
            bundle.report.diagnostics
        );
        assert!(generate_bevy_plugin_crate(&bundle, "modes", Path::new(".")).is_err());
    }
}

#[test]
fn tangent_requirements_cover_coat_anisotropy_and_nested_normal_maps() {
    use openpbr_core::{Input, NormalSpace, expr::ExprNode};
    let mut project = armored_crate_fixture();
    project.materials.remove(0);
    let mut bundle = analyze_project(&project);
    let material = &mut bundle.materials[0];
    assert!(!material.requires_tangents());
    material.surface.specular_roughness_anisotropy = Input::Constant(0.5);
    assert!(material.requires_tangents());
    material.surface.specular_roughness_anisotropy = Input::Constant(0.);
    material.surface.geometry_coat_normal = Input::Constant([0., 1., 0.]);
    assert!(material.requires_tangents());
    material.surface.geometry_coat_normal_space = NormalSpace::BlenderWorld;
    assert!(!material.requires_tangents());
    let color = material.expressions.const_vec3([0.75, 0.5, 1.]);
    let strength = material.expressions.const_f32(0.75);
    let mapped = material
        .expressions
        .push(ExprNode::TangentNormalMap { color, strength });
    material.surface.geometry_normal_space = NormalSpace::BlenderWorld;
    material.surface.geometry_normal = Input::Expression(mapped);
    assert!(material.requires_tangents());
}
