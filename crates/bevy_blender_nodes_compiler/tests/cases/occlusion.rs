//! A single AO output can feed both a surface input and true displacement.
use super::{
    assert_valid_shader_syntax, baked_ao_material, build_archetype_2_project, link, node, sock,
};
use bevy_blender_nodes_compiler::{analyze_project, generate_plugin, lower_blender_material};
use bevy_blender_nodes_ir::{DiagnosticSeverity, DirectionalOcclusion, MaterialIr, SocketValue};
use openpbr_core::{SurfaceSampleCtx, math::eval_input_f32};
use std::collections::BTreeMap;

fn plate(local: bool, space: &str) -> MaterialIr {
    let mut mat = baked_ao_material();
    let Some(tree) = &mut mat.raw_blender_tree else {
        panic!("expected a raw shader tree")
    };
    let scalar = |name, v| sock(name, "NodeSocketFloat", Some(SocketValue::Float(v)));
    let ao = &mut tree.nodes[0];
    ao.properties.extend([
        ("only_local".into(), SocketValue::Bool(local)),
        ("inside".into(), SocketValue::Bool(true)),
        ("samples".into(), SocketValue::Int(12)),
    ]);
    ao.inputs.push(sock("Normal", "NodeSocketVector", None));
    tree.nodes[2]
        .inputs
        .push(sock("Displacement", "NodeSocketVector", None));
    tree.nodes.extend([
        node(
            "Axis",
            "ShaderNodeCombineXYZ",
            &[],
            vec![scalar("X", 0.), scalar("Y", 2.), scalar("Z", 0.)],
            vec![sock("Vector", "NodeSocketVector", None)],
        ),
        node(
            "Relief",
            "ShaderNodeDisplacement",
            &[("space", SocketValue::Str(space.into()))],
            vec![
                scalar("Height", 0.),
                scalar("Midlevel", 0.25),
                scalar("Scale", 0.5),
            ],
            vec![sock("Displacement", "NodeSocketVector", None)],
        ),
    ]);
    tree.links.extend([
        link("Axis", "Vector", "AO", "Normal", 0),
        link("AO", "AO", "Relief", "Height", 0),
        link(
            "Relief",
            "Displacement",
            "Material Output",
            "Displacement",
            0,
        ),
    ]);
    mat
}

#[test]
fn shared_ao_uses_surface_visibility_but_full_exposure_for_displacement() -> anyhow::Result<()> {
    for local in [false, true] {
        let mut project = build_archetype_2_project();
        project.materials = vec![plate(local, if local { "WORLD" } else { "OBJECT" })];
        let bundle = analyze_project(&project);
        assert!(
            !bundle.report.has_errors(),
            "{:?}",
            bundle.report.diagnostics
        );
        let mat = &bundle.materials[0];
        let query = (!local).then_some(DirectionalOcclusion {
            direction: [0., -1., 0.],
            distance: 0.05,
            samples: 12,
        });
        assert_eq!(mat.directional_ao, query);
        for baked_ao in [0., 0.25, 1.] {
            let ctx = SurfaceSampleCtx {
                baked_ao,
                ..Default::default()
            };
            let eval = |port| eval_input_f32(port, &mat.expressions, &ctx);
            assert!((eval(&mat.surface.specular_roughness) - baked_ao).abs() < 1e-6);
            assert!((eval(&mat.surface.base_height) - 0.375).abs() < 1e-6);
        }
        let files = generate_plugin(&bundle, "test_plate", None, None)?;
        assert_eq!(files.lib_rs.contains("const DIRECTIONAL_OCCLUSION"), !local);
        assert_eq!(
            files.vertex_wesl.contains("mesh_functions::get_tag"),
            !local
        );
        assert_eq!(files.vertex_wesl.contains("local_n_yup * disp_m"), !local);
        assert_eq!(files.vertex_wesl.contains("world_n * disp_m"), local);
        assert_valid_shader_syntax(&bundle);
    }
    Ok(())
}

#[test]
fn displacement_only_ao_preserves_color_without_requesting_surface_rays() {
    let mut mat = plate(false, "OBJECT");
    let Some(tree) = &mut mat.raw_blender_tree else {
        panic!("expected a raw shader tree")
    };
    let ao = &mut tree.nodes[0];
    ao.properties.remove("bbn_baked_ao");
    ao.inputs[0].default_value = Some(SocketValue::Vec4([0.75; 4]));
    ao.outputs.push(sock("Color", "NodeSocketColor", None));
    tree.links.retain(|l| l.from_node != "AO");
    tree.links.push(link("AO", "Color", "Relief", "Height", 0));
    let lowered = lower_blender_material(&mat, &BTreeMap::new());
    assert!(lowered.directional_ao.is_none());
    assert!(
        !lowered
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error),
        "{:?}",
        lowered.diagnostics
    );
    let sample = SurfaceSampleCtx {
        baked_ao: 0.0,
        ..Default::default()
    };
    let height = eval_input_f32(&lowered.surface.base_height, &lowered.expressions, &sample);
    assert!((height - 0.25).abs() < 1e-6);
}

#[test]
fn unavailable_or_varying_normals_never_turn_into_a_fixed_direction() {
    let mut mat = plate(false, "OBJECT");
    let Some(tree) = &mut mat.raw_blender_tree else {
        panic!("expected a raw shader tree")
    };
    tree.driven_inputs.insert("Axis.Y".into(), "Lever".into());
    let lowered = lower_blender_material(&mat, &BTreeMap::new());
    assert!(
        lowered
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error
                && d.message.contains("constant normal"))
    );
    let Some(tree) = &mut mat.raw_blender_tree else {
        unreachable!()
    };
    tree.links.retain(|l| l.to_socket != "Normal");
    let lowered = lower_blender_material(&mat, &BTreeMap::new());
    assert!(lowered.directional_ao.is_none());
    assert!(
        !lowered
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    );
}

#[test]
fn mixed_local_and_assembled_queries_cannot_share_one_bake() {
    let mut mat = plate(false, "WORLD");
    let Some(tree) = &mut mat.raw_blender_tree else {
        panic!("expected a raw shader tree")
    };
    let mut second = tree.nodes[0].clone();
    second.name = "Local AO".into();
    second
        .properties
        .insert("only_local".into(), SocketValue::Bool(true));
    tree.nodes.push(second);
    tree.nodes[1]
        .inputs
        .push(sock("Metallic", "NodeSocketFloat", None));
    tree.links
        .push(link("Axis", "Vector", "Local AO", "Normal", 0));
    tree.links
        .push(link("Local AO", "AO", "Principled BSDF", "Metallic", 0));
    let lowered = lower_blender_material(&mat, &BTreeMap::new());
    assert!(lowered.diagnostics.iter().any(
        |d| d.severity == DiagnosticSeverity::Error && d.message.contains("share one AO bake")
    ));
}

#[test]
fn occlusion_left_out_of_the_export_is_a_warning_and_renders_unoccluded() {
    let mut mat = plate(false, "OBJECT");
    let Some(tree) = &mut mat.raw_blender_tree else {
        panic!("expected a raw shader tree")
    };
    let ao = &mut tree.nodes[0];
    ao.properties.remove("bbn_baked_ao");
    ao.properties
        .insert("bbn_omitted_ao".into(), SocketValue::Bool(true));
    let mut project = build_archetype_2_project();
    project.materials = vec![mat];
    let bundle = analyze_project(&project);
    let of_node: Vec<_> = bundle
        .report
        .diagnostics
        .iter()
        .filter(|d| d.bl_idname == "ShaderNodeAmbientOcclusion")
        .collect();
    assert!(!of_node.is_empty() && !bundle.report.has_errors());
    assert!(of_node.iter().all(|d| {
        d.severity == DiagnosticSeverity::Warning && d.message.contains("without ambient occlusion")
    }));
    assert!(!bundle.gpu_layout.needs_baked_ao_attribute);
    assert!(bundle.materials[0].directional_ao.is_none());
}
