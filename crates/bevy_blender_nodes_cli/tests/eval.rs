//! `eval` on an asset made of packed collection parts, through the command itself.

use anyhow::{Context, Result};
use bevy_blender_nodes_ir::{
    NodeLinkIr, ProjectIr,
    pack::{PackedMesh, PackedMorphTarget, save_mesh_pack},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// One triangle that a shape key opens and the timeline lifts by a tenth of a metre per frame.
fn bloom() -> Result<ProjectIr> {
    let mut project = ProjectIr::new("Bloom", "Layout");
    project.scene_frame = Some(20.);
    let socket = |name: &str, ty: &str, value: Value| json!({"identifier": name, "name": name, "bl_idname": ty, "default_value": value});
    let node = |name: &str, bl_idname: &str, inputs: Vec<Value>, outputs: Vec<Value>| {
        json!({"name": name, "label": "", "bl_idname": bl_idname, "properties": {},
               "inputs": inputs, "outputs": outputs})
    };
    let tree = json!({
        "name": "Layout",
        "interface_inputs": [],
        "nodes": [
            node(
                "Parts",
                "GeometryNodeCollectionInfo",
                vec![
                    socket("Collection", "NodeSocketCollection", json!("Parts")),
                    socket("Separate Children", "NodeSocketBool", json!(true)),
                    socket("Reset Children", "NodeSocketBool", json!(false)),
                ],
                vec![socket("Instances", "NodeSocketGeometry", Value::Null)],
            ),
            node(
                "Out",
                "NodeGroupOutput",
                vec![socket("Geometry", "NodeSocketGeometry", Value::Null)],
                vec![],
            ),
        ],
        "links": [{
            "from_node": "Parts", "from_socket": "Instances", "from_socket_name": "Instances",
            "to_node": "Out", "to_socket": "Geometry", "to_socket_name": "Geometry",
            "multi_input_sort_id": 0,
        }],
    });
    project
        .geo_trees
        .insert("Layout".into(), serde_json::from_value(tree)?);
    project.inputs.push(serde_json::from_value(json!({
        "name": "Open width", "rust_ident": "open_width", "panel": null, "value_type": "Float",
        "default_value": 0.0, "min_value": 0.0, "max_value": 1.0, "description": "",
        "hidden": false, "source": "CustomProperty",
    }))?);
    let parts = json!({
        "collection_name": "Parts",
        "binary_pack_file": "prototypes.pack",
        "entries": [{"index": 0, "name": "Petal", "pivot": "Object", "parts": [{
            "name": "Petal", "mesh_id": 0, "material_index": 0,
            "local_translation": [0.0, 0.0, 0.0],
            "transform_drivers": [
                {"channel": "Location", "axis": 2, "variables": {}, "expr": "frame / 10"},
            ],
            "shape_key_drivers": [
                {"shape_key_name": "Open", "variables": {"w": "Open width"}, "expr": "w"},
            ],
        }]}],
    });
    project
        .collections
        .insert("Parts".into(), serde_json::from_value(parts)?);
    Ok(project)
}

fn petal() -> PackedMesh {
    PackedMesh {
        mesh_id: 0,
        name: "Petal".into(),
        positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        normals: vec![[0., 0., 1.]; 3],
        uv0: vec![[0., 0.], [1., 0.], [0., 1.]],
        tangents: vec![[1., 0., 0., 1.]; 3],
        colors: None,
        custom_attributes: vec![],
        morph_targets: vec![PackedMorphTarget {
            name: "Open".into(),
            position_deltas: vec![[0.; 3], [2., 0., 0.], [0.; 3]],
        }],
        indices: vec![0, 1, 2],
    }
}

/// A fresh folder `name` holding the export.
fn export(name: &str, project: &ProjectIr) -> Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("bloom.bbn.json"), serde_json::to_vec(project)?)?;
    save_mesh_pack(&dir.join("prototypes.pack"), &[petal()])?;
    Ok(dir)
}

fn eval(dir: &Path, arguments: &[&str]) -> Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_bevy-blender-nodes"))
        .current_dir(dir)
        .args(["eval", "bloom.bbn.json", "--out", "out.json"])
        .args(arguments)
        .output()
        .context("running the command")
}

fn positions(dir: &Path, arguments: &[&str]) -> Result<Value> {
    let output = eval(dir, arguments)?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&fs::read(dir.join("out.json"))?)?;
    assert_eq!(result["instance_count"], 1);
    Ok(result["mesh"]["positions"].clone())
}

fn failure(dir: &Path, arguments: &[&str]) -> Result<String> {
    let output = eval(dir, arguments)?;
    assert!(!output.status.success(), "{arguments:?} should fail");
    assert!(!dir.join("out.json").exists(), "a failure writes no result");
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn packed_parts_are_realized_in_their_driven_pose() -> Result<()> {
    let dir = export("packed", &bloom()?)?;
    assert_eq!(
        positions(&dir, &["--realize-instances"])?,
        json!([[0.0, 0.0, 2.0], [1.0, 0.0, 2.0], [0.0, 1.0, 2.0]])
    );
    // Without the flag the instances are counted and stay instances.
    assert_eq!(positions(&dir, &[])?, Value::Null);
    Ok(())
}

#[test]
fn settings_replace_exported_values() -> Result<()> {
    let dir = export("settings", &bloom()?)?;
    let arguments = [
        "--realize-instances",
        "--set",
        "Open width=0.5",
        "--set",
        "Scene Frame=40",
    ];
    assert_eq!(
        positions(&dir, &arguments)?,
        json!([[0.0, 0.0, 4.0], [2.0, 0.0, 4.0], [0.0, 1.0, 4.0]])
    );
    Ok(())
}

#[test]
fn unusable_requests_fail_without_a_result() -> Result<()> {
    let dir = export("unusable", &bloom()?)?;
    let unknown = failure(&dir, &["--set", "Width=1"])?;
    assert!(unknown.contains("`Open width`, `Scene Frame`"), "{unknown}");

    fs::remove_file(dir.join("prototypes.pack"))?;
    let missing = failure(&dir, &["--realize-instances"])?;
    assert!(
        missing.contains("--no-pack") && missing.contains("`Petal`"),
        "{missing}"
    );

    fs::write(dir.join("prototypes.pack"), b"BBNDPK02 broken")?;
    let broken = failure(&dir, &["--realize-instances"])?;
    assert!(broken.contains("reading mesh pack"), "{broken}");
    Ok(())
}

#[test]
fn a_misspelled_driver_name_stops_the_evaluation() -> Result<()> {
    let mut project = bloom()?;
    let parts = project.collections.get_mut("Parts").context("parts")?;
    let driver = &mut parts.entries[0].parts[0].shape_key_drivers[0];
    driver.variables.clear();
    let dir = export("misspelled", &project)?;
    let message = failure(&dir, &[])?;
    assert!(
        message.contains("Petal::Open (ShapeKey): the driver reads `w`"),
        "{message}"
    );
    Ok(())
}

/// An asset that is only the mesh it was exported with, one vertex.
fn plain() -> Result<ProjectIr> {
    let mut project = ProjectIr::new("Plain", "Layout");
    let geometry = json!({"identifier": "Geometry", "name": "Geometry",
                          "bl_idname": "NodeSocketGeometry", "default_value": null});
    let tree = json!({
        "name": "Layout",
        "interface_inputs": [],
        "nodes": [
            {"name": "In", "label": "", "bl_idname": "NodeGroupInput", "properties": {},
             "inputs": [], "outputs": [geometry]},
            {"name": "Out", "label": "", "bl_idname": "NodeGroupOutput", "properties": {},
             "inputs": [geometry], "outputs": []},
        ],
        "links": [{
            "from_node": "In", "from_socket": "Geometry", "from_socket_name": "Geometry",
            "to_node": "Out", "to_socket": "Geometry", "to_socket_name": "Geometry",
            "multi_input_sort_id": 0,
        }],
    });
    project
        .geo_trees
        .insert("Layout".into(), serde_json::from_value(tree)?);
    project.input_mesh = Some(serde_json::from_value(
        json!({"name": "Exported", "positions": [[1.0, 2.0, 3.0]]}),
    )?);
    Ok(project)
}

#[test]
fn another_input_mesh_replaces_the_exported_one() -> Result<()> {
    let dir = export("input-mesh", &plain()?)?;
    let result = |arguments: &[&str]| -> Result<Value> {
        let output = eval(&dir, arguments)?;
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        anyhow::ensure!(output.status.success(), "{message}");
        Ok(serde_json::from_slice(&fs::read(dir.join("out.json"))?)?)
    };
    assert_eq!(result(&[])?["mesh"]["positions"], json!([[1.0, 2.0, 3.0]]));

    let lot = json!({
        "name": "Lot",
        "positions": [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [2.0, 4.0, 1.0]],
        "edges": [[0, 1], [1, 2], [2, 0]],
        "face_offsets": [0, 3],
        "face_corners": [0, 1, 2],
        "attributes": [
            {"name": "frontage", "domain": "Edge", "values": {"Bool": [true, false, false]}},
        ],
    });
    fs::write(dir.join("lot.json"), lot.to_string())?;
    let arguments = ["--input-mesh", "lot.json", "--check-regions"];
    let mesh = &result(&arguments)?["mesh"];
    assert_eq!(mesh["positions"], lot["positions"]);
    assert_eq!(
        mesh["attributes"],
        json!([{"domain": "EDGE", "name": "frontage", "data_type": "BOOLEAN",
                "values": [true, false, false]}])
    );
    Ok(())
}

#[test]
fn a_broken_input_mesh_fails_without_a_result() -> Result<()> {
    let dir = export("broken-input-mesh", &plain()?)?;
    let missing = failure(&dir, &["--input-mesh", "lot.json"])?;
    assert!(missing.contains("reading input mesh lot.json"), "{missing}");
    fs::write(
        dir.join("lot.json"),
        r#"{"name": "Lot", "positions": [[0, 0, 0]], "edges": [[0, 1]]}"#,
    )?;
    let broken = failure(&dir, &["--input-mesh", "lot.json"])?;
    assert!(
        broken.contains("lot.json") && broken.contains("edge 0 joins [0, 1]"),
        "{broken}"
    );
    Ok(())
}

/// Set Material Index in an export from before the material slots of each object were in it.
#[test]
fn an_older_export_is_read_unless_it_counts_material_slots() -> Result<()> {
    let mut project = plain()?;
    project.schema_version = 3;
    let dir = export("older-export", &project)?;
    let output = eval(&dir, &[])?;
    assert!(output.status.success(), "{output:?}");
    fs::remove_file(dir.join("out.json"))?;

    let tree = project.geo_trees.get_mut("Layout").context("tree")?;
    let geometry = tree.nodes[0].outputs.clone();
    tree.nodes.push(serde_json::from_value(json!({
        "name": "Paint", "label": "", "bl_idname": "GeometryNodeSetMaterialIndex",
        "properties": {}, "inputs": geometry, "outputs": geometry,
    }))?);
    let link = tree.links[0].clone();
    tree.links[0].to_node = "Paint".into();
    tree.links.push(NodeLinkIr {
        from_node: "Paint".into(),
        ..link
    });
    fs::write(dir.join("bloom.bbn.json"), serde_json::to_vec(&project)?)?;
    let message = failure(&dir, &[])?;
    assert!(
        message.contains("Paint") && message.contains("Export the asset again"),
        "{message}"
    );

    project.schema_version = 4;
    fs::write(dir.join("bloom.bbn.json"), serde_json::to_vec(&project)?)?;
    let output = eval(&dir, &[])?;
    assert!(output.status.success(), "{output:?}");
    fs::remove_file(dir.join("out.json"))?;

    for unreadable in [2, 5] {
        project.schema_version = unreadable;
        fs::write(dir.join("bloom.bbn.json"), serde_json::to_vec(&project)?)?;
        failure(&dir, &[])?;
    }
    Ok(())
}
