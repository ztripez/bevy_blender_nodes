//! Resource sockets and depth controls must survive the group and stage boundaries.

#![allow(clippy::float_cmp)]

use super::{link, mod_input, node, sock};
use anyhow::{Context, Result};
use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project, codegen::generate_plugin, default_param_map, eval_full_geometry,
    eval_regions,
};
use bevy_blender_nodes_core::InstanceSource;
use bevy_blender_nodes_ir::{
    ExecStage, GeoTreeIr, NodeSocketIr, ProjectIr, PrototypeCollectionIr, PrototypeEntryIr,
    PrototypePartIr, PrototypePivotIr, SocketValue, ValueType,
};
use serde_json::json;

fn geometry(id: &str) -> NodeSocketIr {
    sock(id, "NodeSocketGeometry", None)
}

fn collection(id: &str, name: Option<&str>) -> NodeSocketIr {
    sock(
        id,
        "NodeSocketCollection",
        name.map(|n| SocketValue::Str(n.into())),
    )
}

fn flag(id: &str, value: bool) -> NodeSocketIr {
    sock(id, "NodeSocketBool", Some(SocketValue::Bool(value)))
}

fn library() -> ProjectIr {
    let mut project = ProjectIr::new("Studio", "Layout");
    for (name, count) in [("First", 1), ("Second", 2), ("Empty", 0)] {
        let entries = (0..count)
            .map(|index| PrototypeEntryIr {
                index,
                name: format!("Piece {index}"),
                pivot: Some(PrototypePivotIr::Object),
                parts: vec![PrototypePartIr {
                    name: format!("Piece {index}"),
                    mesh_id: index,
                    material_index: 0,
                    local_translation: [1., 0., 0.],
                    local_rotation_euler: [0.; 3],
                    local_scale: [1.; 3],
                    transform_drivers: vec![],
                    shape_key_drivers: vec![],
                }],
            })
            .collect();
        project.collections.insert(
            name.into(),
            PrototypeCollectionIr {
                collection_name: name.into(),
                entries,
                binary_pack_file: None,
            },
        );
    }
    project
}

fn linked_project() -> ProjectIr {
    let mut project = library();
    let mut input = collection("Socket_8", None);
    input.name = "Library".into();
    let mut unused = collection("Socket_2", Some("Empty"));
    unused.name.clone_from(&input.name);
    let group = GeoTreeIr {
        name: "Bind".into(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![unused.clone(), input.clone()],
            ),
            node(
                "Redirect",
                "NodeReroute",
                &[],
                vec![collection("Input", None)],
                vec![collection("Output", None)],
            ),
            node(
                "Info",
                "GeometryNodeCollectionInfo",
                &[],
                vec![
                    collection("Collection", Some("Ignore stale default")),
                    flag("Separate Children", true),
                    flag("Reset Children", false),
                ],
                vec![geometry("Instances")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Socket_4")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Socket_8", "Redirect", "Input", 0),
            link("Redirect", "Output", "Info", "Collection", 0),
            link("Info", "Instances", "Out", "Socket_4", 0),
        ],
    };
    let mut tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "Join",
                "GeometryNodeJoinGeometry",
                &[],
                vec![geometry("Geometry")],
                vec![geometry("Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![link("Join", "Geometry", "Out", "Geometry", 0)],
    };
    for (sort, name, source) in [
        (0, "One", Some("First")),
        (1, "Blank", None),
        (2, "Two", Some("Second")),
    ] {
        let mut port = input.clone();
        port.default_value = source.map(|s| SocketValue::Str(s.into()));
        tree.nodes.push(node(
            name,
            "GeometryNodeGroup",
            &[("node_tree", SocketValue::Str(group.name.clone()))],
            vec![unused.clone(), port],
            vec![geometry("Socket_4")],
        ));
        tree.links
            .push(link(name, "Socket_4", "Join", "Geometry", sort));
    }
    project.geo_trees.insert(group.name.clone(), group);
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn shared_group_binds_each_call_by_identifier_and_ignores_stale_defaults() {
    let project = linked_project();
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let g = eval_full_geometry(&bundle, &default_param_map(&project));
    let mut result = g
        .instances
        .iter()
        .map(|instance| match &instance.source {
            InstanceSource::CollectionEntry {
                collection: Some(name),
                entry_index,
                ..
            } => (name.as_str(), *entry_index),
            other => panic!("unexpected source {other:?}"),
        })
        .collect::<Vec<_>>();
    result.sort_unstable();
    assert_eq!(result, [("First", 0), ("Second", 0), ("Second", 1)]);
}

#[test]
fn missing_references_and_unsupported_options_are_diagnostics() -> Result<()> {
    let mut project = linked_project();
    project.collections.remove("First");
    let report = analyze_project(&project).report;
    assert_eq!(report.diagnostics.len(), 1);
    let err = &report.diagnostics[0];
    assert_eq!((&*err.tree, &*err.node), ("Bind", "Info"));
    assert!(err.message.contains("First"));
    let mut project = linked_project();
    project
        .geo_trees
        .get_mut("Bind")
        .context("binding group")?
        .nodes[2]
        .inputs[2] = flag("Reset Children", true);
    let report = analyze_project(&project).report;
    assert!(report.has_errors());
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.message.contains("Reset Children"))
    );
    Ok(())
}

fn adjustable_project() -> ProjectIr {
    let mut project = library();
    project.inputs = vec![
        mod_input(
            "Parts",
            "parts",
            ValueType::Collection,
            SocketValue::Str("First".into()),
        ),
        mod_input(
            "Alternate",
            "alternate",
            ValueType::Bool,
            SocketValue::Bool(false),
        ),
        mod_input(
            "Separate",
            "separate",
            ValueType::Bool,
            SocketValue::Bool(false),
        ),
    ];
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: project.inputs.clone(),
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![
                    collection("Parts", None),
                    flag("Alternate", false),
                    flag("Separate", false),
                ],
            ),
            node(
                "Literal",
                "GeometryNodeInputCollection",
                &[("collection", SocketValue::Str("Second".into()))],
                vec![],
                vec![collection("Collection", None)],
            ),
            node(
                "Pick",
                "GeometryNodeSwitch",
                &[("input_type", SocketValue::Str("COLLECTION".into()))],
                vec![
                    flag("Switch", false),
                    collection("False", None),
                    collection("True", None),
                ],
                vec![collection("Output", None)],
            ),
            node(
                "Info",
                "GeometryNodeCollectionInfo",
                &[],
                vec![
                    collection("Collection", None),
                    flag("Separate Children", false),
                ],
                vec![geometry("Instances")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Alternate", "Pick", "Switch", 0),
            link("In", "Parts", "Pick", "False", 0),
            link("Literal", "Collection", "Pick", "True", 0),
            link("Pick", "Output", "Info", "Collection", 0),
            link("In", "Separate", "Info", "Separate Children", 0),
            link("Info", "Instances", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn collections_are_bound_at_export_but_selectors_remain_parameters() -> Result<()> {
    let mut project = adjustable_project();
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let mut params = default_param_map(&project);
    assert!(!params.contains_key("Parts"));
    assert_eq!(
        bundle.report.inputs[0].primary_stage,
        ExecStage::CompileTime
    );
    let files = generate_plugin(&bundle, "test_studio", None, None)?;
    assert!(!files.lib_rs.contains("pub parts:"));
    let mut cache = RegionCache::default();
    eval_regions(&bundle, &mut cache, &params);
    for (alternate, separate, expected) in [(0., 1., 1), (1., 1., 2), (1., 0., 1), (0., 1., 1)] {
        params.insert("Alternate".into(), alternate);
        params.insert("Separate".into(), separate);
        let full = eval_full_geometry(&bundle, &params);
        let split = eval_regions(&bundle, &mut cache, &params);
        assert_eq!(full.instances.len(), expected);
        assert_eq!(split.instances.len(), expected);
    }
    for (name, expected) in [("Empty", 1), ("", 0)] {
        project.inputs[0].default_value = SocketValue::Str(name.into());
        let bundle = analyze_project(&project);
        assert!(!bundle.report.has_errors());
        let g = eval_full_geometry(&bundle, &default_param_map(&project));
        assert_eq!(g.instances.len(), expected);
    }
    Ok(())
}

#[test]
fn collection_index_switch_returns_no_instances_outside_the_item_range() -> Result<()> {
    let mut project = adjustable_project();
    project.inputs[1] = mod_input("Choice", "choice", ValueType::Int, SocketValue::Int(0));
    let tree = project.geo_trees.get_mut("Layout").context("layout tree")?;
    tree.interface_inputs.clone_from(&project.inputs);
    tree.nodes[0].outputs[1] = sock("Choice", "NodeSocketInt", None);
    tree.nodes[2] = node(
        "Pick",
        "GeometryNodeIndexSwitch",
        &[("data_type", SocketValue::Str("COLLECTION".into()))],
        vec![
            sock("Index", "NodeSocketInt", None),
            collection("Item_2", Some("First")),
            collection("Item_7", Some("Second")),
        ],
        vec![collection("Output", None)],
    );
    tree.links.retain(|l| l.to_node != "Pick");
    tree.links.push(link("In", "Choice", "Pick", "Index", 0));
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let mut params = default_param_map(&project);
    params.insert("Separate".into(), 1.);
    for (index, count) in [(-1., 0), (0., 1), (1., 2), (2., 0)] {
        params.insert("Choice".into(), index);
        assert_eq!(eval_full_geometry(&bundle, &params).instances.len(), count);
    }
    let files = generate_plugin(&bundle, "test_index", None, None)?;
    syn::parse_file(&files.lib_rs)?;
    Ok(())
}

#[test]
fn collection_menu_uses_the_selected_item_identifier() -> Result<()> {
    let mut project = adjustable_project();
    let tree = project.geo_trees.get_mut("Layout").context("layout tree")?;
    tree.links.retain(|l| l.to_node != "Pick");
    let menu = &mut tree.nodes[2];
    *menu = node(
        "Pick",
        "GeometryNodeMenuSwitch",
        &[("data_type", SocketValue::Str("COLLECTION".into()))],
        vec![
            sock("Menu", "NodeSocketMenu", Some(SocketValue::Str("B".into()))),
            collection("Item_2", Some("First")),
            collection("Item_7", Some("Second")),
        ],
        vec![collection("Output", None)],
    );
    menu.dynamic_items = [("A", "Item_2"), ("B", "Item_7")]
        .into_iter()
        .map(|(name, id)| bevy_blender_nodes_ir::DynamicItemIr {
            name: name.into(),
            identifier: id.into(),
            data_type: "COLLECTION".into(),
        })
        .collect();
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let mut params = default_param_map(&project);
    params.insert("Separate".into(), 1.);
    assert_eq!(eval_full_geometry(&bundle, &params).instances.len(), 2);
    Ok(())
}

fn placed_project(pick: bool, depth: i32) -> Result<ProjectIr> {
    let mut project = library();
    project.input_mesh = Some(serde_json::from_value(json!({
        "name":"Sites", "positions":[[0,0,0],[10,0,0],[20,0,0]],
        "attributes": [{"name": "slot", "domain": "Point", "values": {"Int": [0,1,2]}}]
    }))?);
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: vec![],
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![geometry("Geometry")],
            ),
            node(
                "Info",
                "GeometryNodeCollectionInfo",
                &[],
                vec![
                    collection("Collection", Some("First")),
                    flag("Separate Children", true),
                ],
                vec![geometry("Instances")],
            ),
            node(
                "Place",
                "GeometryNodeInstanceOnPoints",
                &[],
                vec![
                    geometry("Points"),
                    geometry("Instance"),
                    flag("Pick Instance", pick),
                ],
                vec![geometry("Instances")],
            ),
            node(
                "Open",
                "GeometryNodeRealizeInstances",
                &[],
                vec![
                    geometry("Geometry"),
                    flag("Selection", true),
                    flag("Realize All", false),
                    sock("Depth", "NodeSocketInt", Some(SocketValue::Int(depth))),
                ],
                vec![geometry("Geometry")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("In", "Geometry", "Place", "Points", 0),
            link("Info", "Instances", "Place", "Instance", 0),
            link("Place", "Instances", "Open", "Geometry", 0),
            link("Open", "Geometry", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    Ok(project)
}

fn edit_packed(domain: &str, depth: i32) -> Result<ProjectIr> {
    let mut project = placed_project(true, depth)?;
    let tree = project.geo_trees.get_mut("Layout").context("layout")?;
    tree.nodes.push(node(
        "Copies",
        "GeometryNodeDuplicateElements",
        &[("domain", SocketValue::Str(domain.into()))],
        vec![
            geometry("Geometry"),
            flag("Selection", true),
            sock("Amount", "NodeSocketInt", Some(SocketValue::Int(2))),
        ],
        vec![geometry("Geometry")],
    ));
    tree.links.retain(|l| l.to_node != "Open");
    tree.links.extend([
        link("Place", "Instances", "Copies", "Geometry", 0),
        link("Copies", "Geometry", "Open", "Geometry", 0),
    ]);
    Ok(project)
}

#[test]
fn component_edits_traverse_references_without_spending_realization_depth() -> Result<()> {
    let mut project = edit_packed("POINT", 0)?;
    project.referenced_meshes.insert(
        "Piece 0".into(),
        serde_json::from_value(json!({"name":"Piece 0","positions":[[2,0,0],[4,0,0]]}))?,
    );
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let placements = eval_full_geometry(&bundle, &default_param_map(&project));
    assert_eq!(placements.instances.len(), 3);
    let realized = placements.realize_inline_instances();
    let x = realized
        .points
        .positions
        .iter()
        .map(|p| p.x as i32)
        .collect::<Vec<_>>();
    assert_eq!(x, [3, 3, 5, 5, 13, 13, 15, 15, 23, 23, 25, 25]);
    let slots = (0..12)
        .map(|i| realized.points.attr_i32("slot", i))
        .collect::<Vec<_>>();
    assert_eq!(slots, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2]);
    Ok(())
}

#[test]
fn missing_source_diagnostic_identifies_the_edit_that_opens_the_reference() -> Result<()> {
    let bundle = analyze_project(&edit_packed("POINT", 1)?);
    assert_eq!(bundle.report.diagnostics.len(), 1);
    let diagnostic = &bundle.report.diagnostics[0];
    assert_eq!(diagnostic.node, "Copies");
    assert_eq!(diagnostic.bl_idname, "GeometryNodeDuplicateElements");
    assert!(diagnostic.message.contains("Re-export"));

    // Duplicating the instance itself never needs its mesh.
    let project = edit_packed("INSTANCE", 0)?;
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let geometry = eval_full_geometry(&bundle, &default_param_map(&project));
    assert_eq!(geometry.instances.len(), 6);
    assert!(
        geometry
            .instances
            .iter()
            .all(|i| matches!(i.source, InstanceSource::CollectionEntry { .. }))
    );
    Ok(())
}

#[test]
fn older_packs_are_usable_up_to_the_first_object_boundary() -> Result<()> {
    for (pick, depth, needs_mesh) in [
        (false, -1, false),
        (false, 0, false),
        (false, 1, false),
        (false, 2, true),
        (true, 0, false),
        (true, 1, true),
    ] {
        let project = placed_project(pick, depth)?;
        let bundle = analyze_project(&project);
        assert_eq!(
            bundle.report.has_errors(),
            needs_mesh,
            "pick {pick}, depth {depth}"
        );
        if needs_mesh {
            assert_eq!(bundle.report.diagnostics.len(), 1);
            let d = &bundle.report.diagnostics[0];
            assert_eq!(d.node, "Open");
            assert!(d.message.contains("Re-export"));
        } else {
            let g = eval_full_geometry(&bundle, &default_param_map(&project));
            assert_eq!(g.instances.len(), 3);
            assert!(g.points.is_empty());
            assert_eq!(
                matches!(
                    g.instances[0].source,
                    InstanceSource::CollectionEntry { .. }
                ),
                pick || depth == 1
            );
        }
    }
    Ok(())
}

#[test]
fn fields_control_the_original_instance_domain_and_keep_site_attributes() -> Result<()> {
    let mut project = placed_project(false, 0)?;
    project.referenced_meshes.insert(
        "Piece 0".into(),
        serde_json::from_value(json!({
            "name":"Piece", "positions":[[0,0,0],[1,0,0],[0,1,0]],
            "face_offsets": [0,3], "face_corners": [0,1,2]
        }))?,
    );
    let tree = project.geo_trees.get_mut("Layout").context("layout tree")?;
    tree.nodes.push(node(
        "Index",
        "GeometryNodeInputIndex",
        &[],
        vec![],
        vec![sock("Index", "NodeSocketInt", None)],
    ));
    tree.links.push(link("Index", "Index", "Open", "Depth", 0));
    // A numeric modifier selects whether to override the per-instance depth.
    project.inputs.push(mod_input(
        "Full",
        "full",
        ValueType::Bool,
        SocketValue::Bool(false),
    ));
    tree.nodes[0].outputs.push(flag("Full", false));
    tree.links
        .push(link("In", "Full", "Open", "Realize All", 0));
    tree.links
        .push(link("Index", "Index", "Open", "Selection", 0));
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    assert_eq!(
        bundle.report.inputs[0].primary_stage,
        ExecStage::CpuCreation
    );
    for (full, expected) in [(0., 1), (1., 2), (0., 1)] {
        let mut params = default_param_map(&project);
        params.insert("Full".into(), full);
        let mut cache = RegionCache::default();
        eval_regions(&bundle, &mut cache, &params);
        let g = eval_regions(&bundle, &mut cache, &params);
        assert_eq!(g.instances.len(), 3 - expected);
        assert_eq!(g.points.face_count(), expected);
        assert_eq!(g.points.len(), expected * 3);
        assert_eq!(g.instances[0].attributes["slot"].as_i32(), 0);
        if expected == 1 {
            assert_eq!(g.instances[1].attributes["slot"].as_i32(), 1);
            assert!(matches!(
                g.instances[1].source,
                InstanceSource::CollectionEntry { .. }
            ));
        }
        let last = (expected - 1) * 3;
        assert_eq!(g.points.attr_i32("slot", last), 2);
        assert_eq!(g.points.positions[last].x, 21.);
    }
    Ok(())
}

#[test]
fn disabled_realization_cannot_force_a_missing_mesh() -> Result<()> {
    let mut project = placed_project(true, 5)?;
    project
        .geo_trees
        .get_mut("Layout")
        .context("layout tree")?
        .nodes[3]
        .inputs[1] = flag("Selection", false);
    let bundle = analyze_project(&project);
    assert!(!bundle.report.has_errors());
    let g = eval_full_geometry(&bundle, &default_param_map(&project));
    assert_eq!(g.instances.len(), 3);
    assert!(g.points.is_empty());
    Ok(())
}

/// Collection Info of item `Choice` of the children of `Shelf`, which holds `Second`, `First`
/// and `Empty` in that order.
fn children_project() -> ProjectIr {
    let mut project = library();
    let names = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
    project.collection_children.insert(
        "Shelf".into(),
        bevy_blender_nodes_ir::CollectionChildrenIr {
            collections: names(&["Second", "First", "Empty"]),
            objects: names(&["Lamp", "Box"]),
        },
    );
    project.inputs = vec![mod_input(
        "Choice",
        "choice",
        ValueType::Int,
        SocketValue::Int(0),
    )];
    let list = |id: &str| sock(id, "NodeSocketCollection", None);
    let tree = GeoTreeIr {
        name: project.root_geo_tree.clone(),
        interface_inputs: project.inputs.clone(),
        nodes: vec![
            node(
                "In",
                "NodeGroupInput",
                &[],
                vec![],
                vec![sock("Choice", "NodeSocketInt", None)],
            ),
            node(
                "Children",
                "GeometryNodeCollectionChildren",
                &[],
                vec![
                    collection("Collection", Some("Shelf")),
                    flag("Recursive", false),
                ],
                vec![
                    list("Collections"),
                    sock("Objects", "NodeSocketObject", None),
                ],
            ),
            node(
                "Item",
                "GeometryNodeListGetItem",
                &[("socket_type", SocketValue::Str("COLLECTION".into()))],
                vec![list("List"), sock("Index", "NodeSocketInt", None)],
                vec![collection("Value", None)],
            ),
            node(
                "Info",
                "GeometryNodeCollectionInfo",
                &[],
                vec![
                    collection("Collection", None),
                    flag("Separate Children", true),
                ],
                vec![geometry("Instances")],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                &[],
                vec![geometry("Geometry")],
                vec![],
            ),
        ],
        links: vec![
            link("Children", "Collections", "Item", "List", 0),
            link("In", "Choice", "Item", "Index", 0),
            link("Item", "Value", "Info", "Collection", 0),
            link("Info", "Instances", "Out", "Geometry", 0),
        ],
    };
    project.geo_trees.insert(tree.name.clone(), tree);
    project
}

#[test]
fn collection_children_items_feed_collection_info_in_name_order() -> Result<()> {
    let project = children_project();
    let bundle = analyze_project(&project);
    assert!(
        !bundle.report.has_errors(),
        "{:?}",
        bundle.report.diagnostics
    );
    let mut params = default_param_map(&project);
    // Sorted by name: Empty, First, Second.
    for (index, count) in [(-1., 0), (0., 0), (1., 1), (2., 2), (3., 0)] {
        params.insert("Choice".into(), index);
        assert_eq!(
            eval_full_geometry(&bundle, &params).instances.len(),
            count,
            "item {index}"
        );
    }
    let files = generate_plugin(&bundle, "test_children", None, None)?;
    syn::parse_file(&files.lib_rs)?;

    let mut unexported = children_project();
    unexported.collection_children.clear();
    let report = analyze_project(&unexported).report;
    assert!(
        report.diagnostics.iter().any(|d| d
            .message
            .contains("children of collection `Shelf` were not exported")),
        "{:?}",
        report.diagnostics
    );
    Ok(())
}
