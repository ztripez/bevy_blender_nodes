//! Exports of older add-ons that are read, and what is missing from them.

use bevy_blender_nodes_ir::{CompilerDiagnostic, DiagnosticSeverity, GraphNodeIr, ProjectIr};

/// The first schema with the material slots of each object.
const MATERIAL_SLOTS_SCHEMA: u32 = 4;

/// Reports what cannot be right in an export without material slots: slot numbers are an error,
/// and curve objects may look different.
pub(crate) fn diagnose(project: &ProjectIr) -> Vec<CompilerDiagnostic> {
    if project.schema_version >= MATERIAL_SLOTS_SCHEMA {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (name, tree) in &project.geo_trees {
        for node in tree.nodes.iter().filter(|node| reads_slot_numbers(node)) {
            found.push(CompilerDiagnostic {
                severity: DiagnosticSeverity::Error,
                tree: name.clone(),
                node: node.name.clone(),
                bl_idname: node.bl_idname.clone(),
                message: "this export does not hold the material slots of its objects, which \
                          the material index counts. Export the asset again with the current \
                          add-on"
                    .to_owned(),
            });
        }
    }
    if !project.referenced_curves.is_empty() {
        let names: Vec<&str> = project
            .referenced_curves
            .keys()
            .map(String::as_str)
            .collect();
        found.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Warning,
            tree: project.root_geo_tree.clone(),
            node: names.join(", "),
            bl_idname: "GeometryNodeObjectInfo".to_owned(),
            message: "this export does not hold the materials of its curve objects, nor whether \
                      their twist is Z-Up or Tangent. Export the asset again with the current \
                      add-on"
                .to_owned(),
        });
    }
    found
}

/// Whether `node` works with the slot numbers of faces, by itself or as the named attribute.
fn reads_slot_numbers(node: &GraphNodeIr) -> bool {
    matches!(
        node.bl_idname.as_str(),
        "GeometryNodeInputMaterialIndex" | "GeometryNodeSetMaterialIndex"
    ) || node.inputs.iter().any(|socket| {
        let value = socket.default_value.as_ref();
        value.and_then(|value| value.as_str()) == Some("material_index")
    })
}
