//! Axes to Rotation orientation, degenerate directions and field composition.

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::{
    analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
};
use bevy_blender_nodes_core::{AlignAxis, axes_to_rotation};
use bevy_blender_nodes_ir::{GeoTreeIr, ProjectIr, SocketValue};
use bevy_math::{Quat, Vec3};

#[test]
fn axis_order_and_degenerate_directions() {
    use AlignAxis::{X, Y, Z};
    for primary in [X, Y, Z] {
        for secondary in [X, Y, Z] {
            let q = axes_to_rotation(primary, secondary, Vec3::Y * 2., Vec3::Y + Vec3::Z);
            if primary == secondary {
                assert_eq!(q, Quat::IDENTITY);
            } else {
                assert!((q * primary.unit_vec()).abs_diff_eq(Vec3::Y, 1e-6));
                assert!((q * secondary.unit_vec()).abs_diff_eq(Vec3::Z, 1e-6));
            }
        }
    }
    assert_eq!(
        axes_to_rotation(Z, X, Vec3::ZERO, Vec3::ZERO),
        Quat::IDENTITY
    );
    for (p, s, expected_p, expected_s) in [
        (Vec3::Z, Vec3::Z, Vec3::Z, Vec3::Y),
        (Vec3::Z, Vec3::ZERO, Vec3::Z, Vec3::NEG_X),
        (Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X),
    ] {
        let q = axes_to_rotation(Z, X, p, s);
        assert!((q * Vec3::Z).abs_diff_eq(expected_p, 1e-6));
        assert!((q * Vec3::X).abs_diff_eq(expected_s, 1e-6));
    }
}

#[test]
fn axes_rotate_vector_through_quaternion_socket() -> Result<()> {
    let mut project = ProjectIr::new("Axes", "Root");
    let vec = |name, v: Vec3| {
        sock(
            name,
            "NodeSocketVector",
            Some(SocketValue::Vec3(v.to_array())),
        )
    };
    let rotation = || sock("Rotation", "NodeSocketRotation", None);
    let tree = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Axes",
                "FunctionNodeAxesToRotation",
                &[
                    ("primary_axis", SocketValue::Str("X".into())),
                    ("secondary_axis", SocketValue::Str("Y".into())),
                ],
                vec![
                    vec("Primary Axis", Vec3::Y),
                    vec("Secondary Axis", Vec3::NEG_X),
                ],
                vec![rotation()],
            ),
            node(
                "Turn",
                "FunctionNodeRotateVector",
                &[],
                vec![vec("Vector", Vec3::X), rotation()],
                vec![vec("Vector", Vec3::ZERO)],
            ),
            node(
                "Line",
                "GeometryNodeCurvePrimitiveLine",
                &[],
                vec![vec("Start", Vec3::ZERO), vec("End", Vec3::X)],
                vec![sock("Curve", "NodeSocketGeometry", None)],
            ),
            node(
                "Output",
                "NodeGroupOutput",
                &[],
                vec![sock("Geometry", "NodeSocketGeometry", None)],
                vec![],
            ),
        ],
        links: vec![
            link("Axes", "Rotation", "Turn", "Rotation", 0),
            link("Turn", "Vector", "Line", "End", 0),
            link("Line", "Curve", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let geo = eval_full_geometry(&bundle, &default_param_map(&project));
    let curves = geo
        .curves
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
    assert!(curves.splines[0].polyline[1].abs_diff_eq(Vec3::Y, 1e-6));
    let files = generate_plugin(&bundle, "test_axes", None, None)?;
    let emitted = files.lib_rs.split_whitespace().collect::<String>();
    assert!(emitted.contains("axes_to_rotation(AlignAxis::X,AlignAxis::Y,"));
    Ok(())
}
