//! Gives every name in a driver expression a value, or reports it.
//!
//! Blender lets an expression read its driver variables and the built-in `frame`. A driver can
//! sit on an object, a shape key, a modifier input or a shader socket, and each of those is
//! evaluated somewhere else. They all look names up through the driver's variables, so binding
//! `frame` there covers them together.

use crate::geo_lower::scene_time::driver_frame_input;
use bevy_blender_nodes_ir::{
    CompilerDiagnostic, DiagnosticSeverity, DriverExprIr, InputSourceIr, ProjectIr,
};
use std::collections::{BTreeMap, BTreeSet};

const FRAME: &str = "frame";

/// One driver, and where an artist finds it.
struct Driver<'a> {
    tree: &'a str,
    node: String,
    bl_idname: &'a str,
    expr: &'a DriverExprIr,
    variables: &'a mut BTreeMap<String, String>,
}

/// Binds `frame` to the Scene Frame input, which is added when a driver is the first to need it.
/// Returns an error for each other name without a value: reading it as 0 would go unnoticed.
pub(crate) fn resolve(project: &mut ProjectIr) -> Vec<CompilerDiagnostic> {
    let clock = driver_frame_input(project);
    let inputs: BTreeSet<_> = project.inputs.iter().map(|i| i.name.clone()).collect();
    let mut reads_frame = false;
    let mut diagnostics: Vec<CompilerDiagnostic> = Vec::new();
    for_each_driver(project, |driver| {
        for name in driver.expr.names() {
            let message = match (driver.variables.get(&name), &clock) {
                (Some(input), _) if inputs.contains(input) => continue,
                (Some(input), _) => {
                    format!("driver variable `{name}` reads `{input}`, which is not an input")
                }
                (None, Some(clock)) if name == FRAME => {
                    reads_frame = true;
                    driver.variables.insert(name, clock.name.clone());
                    continue;
                }
                (None, None) if name == FRAME => {
                    "the driver reads `frame`, and this export does not state the frame it was \
                     saved at; export the asset again"
                        .into()
                }
                (None, _) => format!(
                    "the driver reads `{name}`, which is neither one of its variables nor `frame`"
                ),
            };
            let diagnostic = CompilerDiagnostic {
                severity: DiagnosticSeverity::Error,
                tree: driver.tree.into(),
                node: driver.node.clone(),
                bl_idname: driver.bl_idname.into(),
                message,
            };
            // An object with several materials has one part, and one copy of its drivers, for each.
            if !diagnostics.contains(&diagnostic) {
                diagnostics.push(diagnostic);
            }
        }
    });
    let declared = |p: &ProjectIr| {
        p.inputs
            .iter()
            .any(|i| i.source == InputSourceIr::SceneFrame)
    };
    if reads_frame && !declared(project) {
        project.inputs.extend(clock);
    }
    diagnostics
}

fn for_each_driver(project: &mut ProjectIr, mut visit: impl FnMut(Driver<'_>)) {
    for driver in &mut project.root_drivers {
        visit(Driver {
            tree: &project.asset_name,
            node: format!("{:?}[{}]", driver.channel, driver.axis),
            bl_idname: "Object",
            expr: &driver.expr,
            variables: &mut driver.variables,
        });
    }
    for driver in &mut project.modifier_drivers {
        visit(Driver {
            tree: &project.root_geo_tree,
            node: driver.socket_name.clone(),
            bl_idname: "NodesModifier",
            expr: &driver.expr,
            variables: &mut driver.variables,
        });
    }
    let entries = project
        .collections
        .values_mut()
        .flat_map(|c| &mut c.entries);
    for part in entries.flat_map(|e| &mut e.parts) {
        for driver in &mut part.transform_drivers {
            visit(Driver {
                tree: &part.name,
                node: format!("{:?}[{}]", driver.channel, driver.axis),
                bl_idname: "Object",
                expr: &driver.expr,
                variables: &mut driver.variables,
            });
        }
        for driver in &mut part.shape_key_drivers {
            visit(Driver {
                tree: &part.name,
                node: driver.shape_key_name.clone(),
                bl_idname: "ShapeKey",
                expr: &driver.expr,
                variables: &mut driver.variables,
            });
        }
    }
    let materials = project.materials.iter_mut();
    let trees = materials.filter_map(|m| m.raw_blender_tree.as_mut());
    for tree in trees.chain(project.shader_groups.values_mut()) {
        for driver in &mut tree.drivers {
            visit(Driver {
                tree: &tree.name,
                node: driver.node_name.clone(),
                bl_idname: "ShaderNodeTree",
                expr: &driver.expr,
                variables: &mut driver.variables,
            });
        }
    }
}
