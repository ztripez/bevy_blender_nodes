//! Scene Time shares one caller-controlled frame across nested geometry trees.
//! Seconds and Frame can then land in different stages without drifting apart.

use super::{
    BlenderMathOp, CompilerDiagnostic, DiagnosticSeverity, GeoInstr, GeoLowerCtx, GeoReg,
    GraphNodeIr, ProjectIr, SocketValue, TreeScope,
};
use bevy_blender_nodes_ir::{AssetInputIr, InputSourceIr, ValueType};

/// The frame read by the project's Scene Time nodes, if it has any.
/// Existing schema 2 records can predate the optional scene metadata.
pub(crate) fn frame_input(project: &ProjectIr) -> Option<AssetInputIr> {
    declared(project).or_else(|| {
        nodes(project)
            .any(|n| n.bl_idname == "GeometryNodeInputSceneTime")
            .then(|| new_input(project, saved_frame(project).unwrap_or(1.)))
    })
}

/// The frame read by drivers, the same input as for Scene Time nodes. `None` if the export does
/// not state the frame it was saved at.
pub(crate) fn driver_frame_input(project: &ProjectIr) -> Option<AssetInputIr> {
    declared(project).or_else(|| Some(new_input(project, saved_frame(project)?)))
}

fn declared(project: &ProjectIr) -> Option<AssetInputIr> {
    project
        .inputs
        .iter()
        .find(|p| p.source == InputSourceIr::SceneFrame)
        .cloned()
}

fn nodes(project: &ProjectIr) -> impl Iterator<Item = &GraphNodeIr> {
    project.geo_trees.values().flat_map(|t| &t.nodes).chain(
        project
            .materials
            .iter()
            .filter_map(|m| m.raw_blender_tree.as_ref())
            .chain(project.shader_groups.values())
            .flat_map(|t| &t.nodes),
    )
}

fn saved_frame(project: &ProjectIr) -> Option<f32> {
    let on_node = || nodes(project).find_map(|n| n.properties.get("scene_frame"));
    project
        .scene_frame
        .or_else(|| on_node().map(SocketValue::as_f32))
}

fn new_input(project: &ProjectIr, frame: f32) -> AssetInputIr {
    let mut name = "Scene Frame".to_owned();
    let mut rust_ident = "scene_frame".to_owned();
    let mut suffix = 2;
    while project
        .inputs
        .iter()
        .any(|i| i.name == name || i.rust_ident == rust_ident)
    {
        name = format!("Scene Frame {suffix}");
        rust_ident = format!("scene_frame_{suffix}");
        suffix += 1;
    }
    AssetInputIr {
        name,
        rust_ident,
        panel: None,
        value_type: ValueType::Float,
        default_value: SocketValue::Float(frame),
        min_value: None,
        max_value: None,
        description: "Blender timeline position in frames, including a fractional subframe.".into(),
        hidden: false,
        source: InputSourceIr::SceneFrame,
    }
}

pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let Some(input) = frame_input(ctx.project) else {
        return ctx.prog.push(GeoInstr::ConstFloat(1.));
    };
    let frame = ctx.prog.push(GeoInstr::InputParam {
        name: input.name,
        rust_ident: input.rust_ident,
        default_value: input.default_value.as_f32(),
        is_int: false,
        is_bool: false,
    });
    if output == "Frame" {
        return frame;
    }
    let rate = node
        .properties
        .get("scene_fps")
        .map_or(24., SocketValue::as_f32);
    if !rate.is_finite() || rate <= 0. {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: "Scene Time requires a positive scene frame rate".into(),
        });
        return frame;
    }
    let fps = ctx.prog.push(GeoInstr::ConstFloat(rate));
    ctx.prog.push(GeoInstr::Math {
        op: BlenderMathOp::Divide,
        a: frame,
        b: fps,
        c: frame,
        clamp: false,
    })
}
