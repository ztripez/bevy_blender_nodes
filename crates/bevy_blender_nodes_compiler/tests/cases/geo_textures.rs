//! Procedural textures in Geometry Nodes. Expected values were evaluated by Blender `5.2.0`
//! (see `openpbr-core/tests/patterns.rs`); unlisted sockets take the node defaults.

use super::{link, node, sock};
use anyhow::{Context, Result};
use bevy_blender_nodes_compiler::{analyze_project, codegen::generate_plugin, eval_full_geometry};
use bevy_blender_nodes_core::{AttrColumn, GeoData};
use bevy_blender_nodes_ir::{
    AttrDomainIr as Domain, DiagnosticSeverity, GeoTreeIr, GraphNodeIr, MeshIr, NodeLinkIr,
    ProjectIr, SocketValue,
};
use bevy_math::Vec3;
use std::collections::BTreeMap;

const POINT: [f32; 3] = [0.1, 0.2, 0.3];

/// `(attribute, node, properties, output socket, expected value)`.
type Case = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    Option<[f32; 3]>,
);

const CASES: &[Case] = &[
    (
        "magic",
        "ShaderNodeTexMagic",
        &[],
        "Color",
        Some([0.887_124, 0.903_017, 1.0]),
    ),
    (
        "gabor",
        "ShaderNodeTexGabor",
        &[],
        "Phase",
        Some([0.224_545; 3]),
    ),
    (
        "white",
        "ShaderNodeTexWhiteNoise",
        &[],
        "Color",
        Some([0.374_318, 0.088_669, 0.189_994]),
    ),
    ("brick", "ShaderNodeTexBrick", &[], "Color", None),
    (
        "noise",
        "ShaderNodeTexNoise",
        &[("noise_dimensions", "4D")],
        "Color",
        None,
    ),
    (
        "voronoi",
        "ShaderNodeTexVoronoi",
        &[("feature", "SMOOTH_F1")],
        "Position",
        None,
    ),
    (
        "wave",
        "ShaderNodeTexWave",
        &[("wave_type", "RINGS")],
        "Fac",
        None,
    ),
];

fn texture(case: &Case) -> GraphNodeIr {
    let (name, bl_idname, properties, output, _) = case;
    let properties: Vec<(&str, SocketValue)> = properties
        .iter()
        .map(|&(key, value)| (key, SocketValue::Str(value.into())))
        .collect();
    let out_type = if matches!(*output, "Color" | "Position") {
        "NodeSocketColor"
    } else {
        "NodeSocketFloat"
    };
    node(
        name,
        bl_idname,
        &properties,
        vec![sock(
            "Vector",
            "NodeSocketVector",
            Some(SocketValue::Vec3([0.0; 3])),
        )],
        vec![sock(output, out_type, None)],
    )
}

fn store(case: &Case) -> GraphNodeIr {
    let (name, _, _, output, _) = case;
    let vector = matches!(*output, "Color" | "Position");
    let (data_type, value_type) = if vector {
        ("FLOAT_VECTOR", "NodeSocketVector")
    } else {
        ("FLOAT", "NodeSocketFloat")
    };
    node(
        &format!("store_{name}"),
        "GeometryNodeStoreNamedAttribute",
        &[
            ("data_type", SocketValue::Str(data_type.into())),
            ("domain", SocketValue::Str("POINT".into())),
        ],
        vec![
            sock("Geometry", "NodeSocketGeometry", None),
            sock(
                "Name",
                "NodeSocketString",
                Some(SocketValue::Str((*name).into())),
            ),
            sock("Value", value_type, None),
        ],
        vec![sock("Geometry", "NodeSocketGeometry", None)],
    )
}

/// One point whose textures all read [`POINT`], stored under their names.
fn project() -> ProjectIr {
    let geometry = || sock("Geometry", "NodeSocketGeometry", None);
    let mut nodes = vec![
        node("In", "NodeGroupInput", &[], vec![], vec![geometry()]),
        node(
            "Coord",
            "ShaderNodeCombineXYZ",
            &[],
            ["X", "Y", "Z"]
                .iter()
                .zip(POINT)
                .map(|(axis, value)| sock(axis, "NodeSocketFloat", Some(SocketValue::Float(value))))
                .collect(),
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
    ];
    let mut links: Vec<NodeLinkIr> = Vec::new();
    let mut previous = "In".to_string();
    for case in CASES {
        let (name, _, _, output, _) = case;
        let store_name = format!("store_{name}");
        nodes.push(texture(case));
        nodes.push(store(case));
        links.push(link("Coord", "Vector", name, "Vector", 0));
        links.push(link(name, output, &store_name, "Value", 0));
        links.push(link(&previous, "Geometry", &store_name, "Geometry", 0));
        previous = store_name;
    }
    nodes.push(node(
        "Out",
        "NodeGroupOutput",
        &[],
        vec![geometry()],
        vec![],
    ));
    links.push(link(&previous, "Geometry", "Out", "Geometry", 0));

    let mut project = ProjectIr::new("GeoTextures", "Main");
    project.input_mesh = Some(MeshIr {
        positions: vec![[0.0; 3]],
        face_offsets: vec![0],
        ..MeshIr::default()
    });
    let tree = GeoTreeIr {
        name: "Main".into(),
        interface_inputs: vec![],
        nodes,
        links,
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

fn first(geometry: &GeoData, name: &str) -> Option<Vec3> {
    match geometry
        .points
        .attributes
        .get(&(Domain::Point, name.into()))?
    {
        AttrColumn::Vec3(values) => values.first().copied(),
        AttrColumn::Float(values) => values.first().map(|&v| Vec3::splat(v)),
        _ => None,
    }
}

#[test]
fn every_texture_mode_evaluates_and_generates() -> Result<()> {
    let bundle = analyze_project(&project());
    let errors: Vec<_> = bundle
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let files = generate_plugin(&bundle, "geo_textures", None, None)?;
    syn::parse_file(&files.lib_rs)?;
    assert!(files.lib_rs.contains("textures::TextureKernel::Magic"));

    let geometry = eval_full_geometry(&bundle, &BTreeMap::new());
    for (name, _, _, _, expected) in CASES {
        let got = first(&geometry, name);
        assert!(got.is_some_and(Vec3::is_finite), "{name}: {got:?}");
        if let (Some(got), Some(expected)) = (got, expected) {
            assert!(
                got.distance(Vec3::from_array(*expected)) < 2e-3,
                "{name}: got {got}, Blender {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn noise_displacement_stays_on_the_gpu_vertex_stage() -> Result<()> {
    let mut project = super::armored_crate_fixture();
    let tree = project
        .geo_trees
        .get_mut("CrateTree")
        .context("crate fixture has its tree")?;
    tree.nodes.push(node(
        "Noise",
        "ShaderNodeTexNoise",
        &[("noise_type", SocketValue::Str("HETERO_TERRAIN".into()))],
        vec![sock("Scale", "NodeSocketFloat", None)],
        vec![sock("Fac", "NodeSocketFloat", None)],
    ));
    let amplitude = tree
        .links
        .iter_mut()
        .find(|link| link.from_socket == "WaveAmp")
        .context("crate fixture links WaveAmp")?;
    let target = (amplitude.to_node.clone(), amplitude.to_socket.clone());
    amplitude.from_node = "Noise".into();
    amplitude.from_socket = "Fac".into();
    amplitude.from_socket_name = "Fac".into();
    assert_ne!(target.0, "Noise");
    tree.links
        .push(link("Group Input", "WaveAmp", "Noise", "Scale", 0));

    let bundle = analyze_project(&project);
    assert!(bundle.report.hoisted_gpu_vertex_set_position);
    let files = generate_plugin(&bundle, "noisy_crate", None, None)?;
    assert!(files.vertex_wesl.contains("= openpbr_blender_noise("));
    Ok(())
}
