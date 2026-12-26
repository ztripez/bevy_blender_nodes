//! Blender 5.3 Resample Curve menu, control domains and endpoint rules.

use super::{link, node, sock};
use anyhow::Result;
use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
    eval_regions,
};
use bevy_blender_nodes_core::{AttrColumn, EvaluatedCurve};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, ProjectIr, SocketValue};
use bevy_math::Vec3;

fn project(mode: &str, select: bool, keep: bool, length: f32) -> ProjectIr {
    let curve = || sock("Curve", "NodeSocketGeometry", None);
    let mut project = ProjectIr::new("Resample", "Root");
    let tree = GeoTreeIr {
        name: "Root".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Line",
                "GeometryNodeCurvePrimitiveLine",
                &[],
                vec![
                    sock(
                        "Start",
                        "NodeSocketVector",
                        Some(SocketValue::Vec3([0.; 3])),
                    ),
                    sock(
                        "End",
                        "NodeSocketVector",
                        Some(SocketValue::Vec3([1., 0., 0.])),
                    ),
                ],
                vec![curve()],
            ),
            node(
                "Sample",
                "GeometryNodeResampleCurve",
                &[("keep_last_segment", SocketValue::Bool(keep))],
                vec![
                    curve(),
                    sock(
                        "Selection",
                        "NodeSocketBool",
                        Some(SocketValue::Bool(select)),
                    ),
                    sock(
                        "Mode",
                        "NodeSocketMenu",
                        Some(SocketValue::Str(mode.into())),
                    ),
                    sock("Count", "NodeSocketInt", Some(SocketValue::Int(7))),
                    sock(
                        "Length",
                        "NodeSocketFloatDistance",
                        Some(SocketValue::Float(length)),
                    ),
                ],
                vec![curve()],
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
            link("Line", "Curve", "Sample", "Curve", 0),
            link("Sample", "Curve", "Output", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn menu_and_short_segment_modes_match_across_stages() -> Result<()> {
    for (mode, select, keep, length, expected) in [
        ("Count", true, true, 0.25, 7),
        ("Length", true, true, 0.25, 5),
        ("Evaluated", true, true, 0.25, 2),
        ("Count", false, true, 0.25, 2),
        ("Length", true, true, 0.36, 3),
        ("Length", true, false, 2., 1),
        ("Length", true, true, 2., 2),
        ("Length", true, true, 0., 1),
    ] {
        let input = project(mode, select, keep, length);
        let bundle = analyze_project(&input);
        assert!(
            !bundle.report.has_errors(),
            "{:?}",
            bundle.report.diagnostics
        );
        let params = default_param_map(&input);
        let mut cache = RegionCache::default();
        eval_regions(&bundle, &mut cache, &params);
        for geo in [
            eval_full_geometry(&bundle, &params),
            eval_regions(&bundle, &mut cache, &params),
        ] {
            let curves = geo
                .curves
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
            assert_eq!(
                curves.control_point_count(),
                expected,
                "{mode} {select} {keep} {length}"
            );
            let positions = &curves.splines[0].polyline;
            assert_eq!(positions[0], Vec3::ZERO);
            if expected > 1 {
                assert_eq!(positions[expected - 1], Vec3::X);
            }
        }
        let files = generate_plugin(&bundle, "test_resample", None, None)?;
        assert!(files.lib_rs.contains(".map_splines("));
    }
    Ok(())
}

#[test]
fn evaluated_promotes_samples_to_controls_and_interpolates_point_attributes() {
    let mut curve = EvaluatedCurve::bezier_segment(4, Vec3::ZERO, Vec3::Y, Vec3::Z, Vec3::X);
    let sp = &mut curve.splines[0];
    let key = (AttrDomainIr::Point, "weight".to_string());
    sp.attributes
        .insert(key.clone(), AttrColumn::Float(vec![0., 1.]));
    let poly = sp.resample_evaluated();
    assert_eq!(poly.polyline, sp.polyline);
    assert_eq!(poly.control_point_count, 5);
    assert_eq!(
        poly.attributes[&key],
        AttrColumn::Float(vec![0., 0.25, 0.5, 0.75, 1.])
    );
    assert_eq!(poly.resample_count(1).polyline, vec![Vec3::ZERO]);
    assert_eq!(sp.control_point_count, 2);
}

#[test]
fn selection_and_count_use_each_splines_own_index() -> Result<()> {
    let mut input = project("Count", true, true, 0.25);
    let tree = input
        .geo_trees
        .get_mut("Root")
        .ok_or_else(|| anyhow::anyhow!("missing tree"))?;
    let geometry = || sock("Geometry", "NodeSocketGeometry", None);
    tree.nodes.push(node(
        "Copies",
        "GeometryNodeDuplicateElements",
        &[("domain", SocketValue::Str("SPLINE".into()))],
        vec![
            geometry(),
            sock("Amount", "NodeSocketInt", Some(SocketValue::Int(4))),
        ],
        vec![geometry()],
    ));
    tree.nodes.push(node(
        "Index",
        "GeometryNodeInputIndex",
        &[],
        vec![],
        vec![sock("Index", "NodeSocketInt", None)],
    ));
    tree.links[0] = link("Line", "Curve", "Copies", "Geometry", 0);
    tree.links.extend([
        link("Copies", "Geometry", "Sample", "Curve", 0),
        link("Index", "Index", "Sample", "Selection", 0),
        link("Index", "Index", "Sample", "Count", 0),
    ]);
    let bundle = analyze_project(&input);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let params = default_param_map(&input);
    let mut cache = RegionCache::default();
    eval_regions(&bundle, &mut cache, &params);
    for geo in [
        eval_full_geometry(&bundle, &params),
        eval_regions(&bundle, &mut cache, &params),
    ] {
        let curves = geo
            .curves
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing curves"))?;
        let counts = curves
            .splines
            .iter()
            .map(|sp| sp.control_point_count)
            .collect::<Vec<_>>();
        assert_eq!(counts, [2, 1, 2, 3]);
    }
    Ok(())
}
