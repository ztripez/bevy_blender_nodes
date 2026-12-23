//! Grid values may only connect to grid inputs.

use super::VolumeOpInstr;
use crate::geo_lower::zones_vol::ZonesVolInstr;
use crate::geo_lower::{CompilerDiagnostic, DiagnosticSeverity, GeoInstr, GeoReg, GeoSsaProgram};
use bevy_blender_nodes_core::volume::DynType;

fn report(tree: &str, message: &str, diagnostics: &mut Vec<CompilerDiagnostic>) {
    let diagnostic = CompilerDiagnostic {
        severity: DiagnosticSeverity::Error,
        tree: tree.to_string(),
        node: String::new(),
        bl_idname: String::new(),
        message: message.to_string(),
    };
    if !diagnostics.iter().any(|d| d.message == message) {
        diagnostics.push(diagnostic);
    }
}

/// Which registers hold a grid value: grid outputs, switches between them and the grid
/// items of zones.
fn grid_registers(prog: &GeoSsaProgram) -> Vec<bool> {
    let mut grids: Vec<bool> = Vec::with_capacity(prog.instructions.len());
    for (index, instr) in prog.instructions.iter().enumerate() {
        let is_grid = |r: &GeoReg| grids.get(r.0 as usize) == Some(&true);
        let yields = match instr {
            GeoInstr::VolumeOp(op) => op.yields_grid(),
            GeoInstr::SwitchGeometry {
                if_false, if_true, ..
            } => is_grid(if_false) && is_grid(if_true),
            GeoInstr::IndexSwitchGeometry { branches, .. } => {
                !branches.is_empty() && branches.iter().all(is_grid)
            }
            _ => prog.grid_regs.contains(&GeoReg(index as u32)),
        };
        grids.push(yields);
    }
    grids
}

/// Operands of a Repeat zone that carry its geometry items, grids among them.
fn zone_geometry_operands(instr: &GeoInstr) -> Vec<GeoReg> {
    let GeoInstr::ZonesVol(zone) = instr else {
        return Vec::new();
    };
    let ZonesVolInstr::RepeatZoneRun {
        items,
        init_regs,
        body_out_regs,
        ..
    } = &**zone
    else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.dyn_type == DynType::Geometry)
        .flat_map(|(i, _)| [init_regs.get(i), body_out_regs.get(i)])
        .flatten()
        .copied()
        .collect()
}

/// Whether volume data can reach `output` without being meshed.
fn reaches_volume(prog: &GeoSsaProgram, output: GeoReg) -> bool {
    let mut pending = vec![output];
    let mut visited = vec![false; prog.instructions.len()];
    while let Some(reg) = pending.pop() {
        let index = reg.0 as usize;
        let Some(instr) = prog.instructions.get(index) else {
            continue;
        };
        if std::mem::replace(&mut visited[index], true) {
            continue;
        }
        match instr {
            GeoInstr::VolumeOp(op) if op.yields_volume() => return true,
            GeoInstr::VolumeOp(VolumeOpInstr::RemoveNamedGrid { volume, .. }) => {
                pending.push(*volume);
            }
            GeoInstr::JoinGeometry { inputs } => pending.extend(inputs),
            GeoInstr::TransformGeometry { geo, .. } => pending.push(*geo),
            GeoInstr::SwitchGeometry {
                if_false, if_true, ..
            } => pending.extend([*if_false, *if_true]),
            _ => {}
        }
    }
    false
}

/// Reports grid values used as anything else, and other values used as grids.
pub(in crate::geo_lower) fn validate(
    prog: &GeoSsaProgram,
    tree: &str,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) {
    let grids = grid_registers(prog);
    let is_grid = |index: u32| grids.get(index as usize) == Some(&true);
    for (index, instr) in prog.instructions.iter().enumerate() {
        let accepted = match instr {
            GeoInstr::VolumeOp(op) => op.grid_operands(),
            GeoInstr::GridQuery(op) => op.grid_operands(),
            GeoInstr::SwitchGeometry {
                if_false, if_true, ..
            } if grids[index] => vec![*if_false, *if_true],
            GeoInstr::IndexSwitchGeometry { branches, .. } if grids[index] => branches.clone(),
            _ => zone_geometry_operands(instr),
        };
        let required = match instr {
            GeoInstr::VolumeOp(op) => op.grid_operands(),
            GeoInstr::GridQuery(op) => op.grid_operands(),
            _ => Vec::new(),
        };
        if required.iter().any(|r| !is_grid(r.0)) {
            report(
                tree,
                "unsupported value on a volume grid input: it is not produced by a supported grid node",
                diagnostics,
            );
        }
        if instr
            .operand_regs()
            .iter()
            .any(|r| is_grid(r.0) && !accepted.contains(r))
        {
            report(
                tree,
                "unsupported use of a volume grid: this operation does not accept grids",
                diagnostics,
            );
        }
    }
    if reaches_volume(prog, prog.final_output) {
        report(
            tree,
            "unsupported volume output: Bevy cannot render volume data, convert it with Volume to Mesh",
            diagnostics,
        );
    }
    if is_grid(prog.final_output.0) {
        report(
            tree,
            "unsupported: a volume grid is used as geometry",
            diagnostics,
        );
    }
}
