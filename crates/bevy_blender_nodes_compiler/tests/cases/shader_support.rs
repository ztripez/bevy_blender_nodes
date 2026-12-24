//! Builders shared by the shader node tests.

use super::{link, node, sock};
use bevy_blender_nodes_compiler::codegen::{GeneratedCrateFiles, generate_plugin};
use bevy_blender_nodes_compiler::{
    analysis::CompiledAssetBundle, analyze_project, codegen::wesl_fragment::emit_fragment_wesl,
    codegen::wesl_vertex::emit_vertex_wesl, lower_blender_material,
    shader_lower::LoweredBlenderMaterial,
};
use bevy_blender_nodes_ir::{
    AlphaModeIr, DiagnosticSeverity, GeoTreeIr, GraphNodeIr, MaterialIr, NodeLinkIr, NodeSocketIr,
    ProjectIr, RawShaderTreeIr, SocketValue,
};
use bevy_math::Vec3;
use openpbr_core::{SurfaceSampleCtx, math::eval_input_vec3};
use std::collections::BTreeMap;

pub fn float(name: &str, value: f32) -> NodeSocketIr {
    sock(name, "NodeSocketFloat", Some(SocketValue::Float(value)))
}

pub fn color(name: &str, value: [f32; 3]) -> NodeSocketIr {
    sock(
        name,
        "NodeSocketColor",
        Some(SocketValue::Vec4([value[0], value[1], value[2], 1.0])),
    )
}

pub fn vector(name: &str, value: [f32; 3]) -> NodeSocketIr {
    sock(name, "NodeSocketVector", Some(SocketValue::Vec3(value)))
}

pub fn out(name: &str, bl_idname: &str) -> NodeSocketIr {
    sock(name, bl_idname, None)
}

pub fn shader_out() -> NodeSocketIr {
    out("BSDF", "NodeSocketShader")
}

pub fn text(value: &str) -> SocketValue {
    SocketValue::Str(value.into())
}

/// A single-material tree whose `Output` node takes the given links.
pub fn tree(mut nodes: Vec<GraphNodeIr>, links: Vec<NodeLinkIr>) -> RawShaderTreeIr {
    nodes.push(node(
        "Output",
        "ShaderNodeOutputMaterial",
        &[],
        vec![
            out("Surface", "NodeSocketShader"),
            out("Displacement", "NodeSocketVector"),
        ],
        vec![],
    ));
    RawShaderTreeIr {
        name: "Probe".into(),
        interface_inputs: vec![],
        interface_outputs: vec![],
        nodes,
        links,
        driven_inputs: BTreeMap::new(),
        drivers: vec![],
    }
}

pub fn material(tree: RawShaderTreeIr) -> MaterialIr {
    MaterialIr {
        name: "Probe".into(),
        double_sided: false,
        alpha_mode: AlphaModeIr::Opaque,
        displacement_method: None,
        textures: vec![],
        raw_blender_tree: Some(tree),
        openpbr: None,
        expressions: None,
    }
}

pub fn lower(nodes: Vec<GraphNodeIr>, links: Vec<NodeLinkIr>) -> LoweredBlenderMaterial {
    lower_blender_material(&material(tree(nodes, links)), &BTreeMap::new())
}

pub fn errors(lowered: &LoweredBlenderMaterial) -> Vec<String> {
    lowered
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| d.message.clone())
        .collect()
}

pub fn warnings(lowered: &LoweredBlenderMaterial) -> String {
    lowered
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .map(|d| d.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Feed `from_node.from_socket` into an Emission shader and lower the material.
pub fn emission(
    mut nodes: Vec<GraphNodeIr>,
    mut links: Vec<NodeLinkIr>,
    from: (&str, &str),
) -> LoweredBlenderMaterial {
    nodes.push(node(
        "Emit",
        "ShaderNodeEmission",
        &[],
        vec![color("Color", [0.0; 3]), float("Strength", 1.0)],
        vec![out("Emission", "NodeSocketShader")],
    ));
    links.push(link(from.0, from.1, "Emit", "Color", 0));
    links.push(link("Emit", "Emission", "Output", "Surface", 0));
    lower(nodes, links)
}

/// Evaluate the emission color of a material built by [`emission`], requiring no errors.
pub fn sample(lowered: &LoweredBlenderMaterial, ctx: &SurfaceSampleCtx) -> Vec3 {
    assert!(errors(lowered).is_empty(), "{:?}", lowered.diagnostics);
    eval_input_vec3(&lowered.surface.emission_color, &lowered.expressions, ctx)
}

#[track_caller]
pub fn close(actual: Vec3, expected: Vec3) {
    assert!(
        actual.distance(expected) < 2e-3,
        "got {actual:?}, expected {expected:?}"
    );
}

/// Analyze one material inside an otherwise empty project.
pub fn bundle(tree: RawShaderTreeIr) -> CompiledAssetBundle {
    bundle_material(material(tree))
}

/// Analyze `mat` inside an otherwise empty project.
pub fn bundle_material(mat: MaterialIr) -> CompiledAssetBundle {
    analyze_project(&material_project(mat))
}

/// A pass-through geometry tree with one material whose surface is `tree`.
pub fn project(tree: RawShaderTreeIr) -> ProjectIr {
    material_project(material(tree))
}

/// A pass-through geometry tree with the one material `mat`.
fn material_project(mat: MaterialIr) -> ProjectIr {
    let mut geo_link = link("Group Input", "Geometry", "Group Output", "Geometry", 0);
    geo_link.from_socket_name = "Geometry".into();
    let geo = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Group Input",
                "NodeGroupInput",
                &[],
                vec![],
                vec![out("Geometry", "NodeSocketGeometry")],
            ),
            node(
                "Group Output",
                "NodeGroupOutput",
                &[],
                vec![out("Geometry", "NodeSocketGeometry")],
                vec![],
            ),
        ],
        links: vec![geo_link],
    };
    ProjectIr {
        schema_version: bevy_blender_nodes_ir::BLENDER_NODES_IR_VERSION,
        asset_name: "Probe".into(),
        blender_version: Some("5.2.0".into()),
        scene_frame: None,
        root_geo_tree: "Root".into(),
        inputs: vec![],
        geo_trees: BTreeMap::from([("Root".into(), geo)]),
        shader_groups: BTreeMap::new(),
        materials: vec![mat],
        collections: BTreeMap::new(),
        geo_images: BTreeMap::new(),
        fonts: BTreeMap::new(),
        volume_files: BTreeMap::new(),
        collection_children: BTreeMap::new(),
        referenced_meshes: BTreeMap::new(),
        referenced_curves: BTreeMap::new(),
        referenced_modifiers: BTreeMap::new(),
        object_relative_transforms: BTreeMap::new(),
        object_world_transforms: BTreeMap::new(),
        input_mesh: None,
        root_drivers: vec![],
        modifier_drivers: vec![],
        variants: BTreeMap::new(),
        output_attributes: vec![],
    }
}

/// Generated `(vertex, fragment)` shaders for a material, after checking WESL syntax.
pub fn shaders(tree: RawShaderTreeIr) -> (String, String) {
    material_shaders(material(tree))
}

/// Generated `(vertex, fragment)` shaders for `mat`, after checking WESL syntax.
pub fn material_shaders(mat: MaterialIr) -> (String, String) {
    let bundle = bundle_material(mat);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    super::assert_valid_shader_syntax(&bundle);
    (
        emit_vertex_wesl(&bundle, "TestAsset"),
        emit_fragment_wesl(&bundle, "TestAsset"),
    )
}

/// The generated plugin crate for a single-material tree.
pub fn generated(surface: RawShaderTreeIr) -> GeneratedCrateFiles {
    match generate_plugin(&bundle(surface), "probe", None, None) {
        Ok(files) => files,
        Err(error) => panic!("code generation failed: {error}"),
    }
}
