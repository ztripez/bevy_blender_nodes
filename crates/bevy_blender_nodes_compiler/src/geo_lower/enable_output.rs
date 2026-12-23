//! `NodeEnableOutput`: passes `Value` through when the single `Enable` value is true,
//! else outputs the type's default value (Blender also outputs the default for a field `Enable`).

use super::zones_vol::ZonesVolInstr;
use super::{
    GeoInstr, GeoLowerCtx, GeoReg, GeoSsaProgram, GraphNodeIr, TreeScope, eval_geo_socket,
    eval_geo_socket_in, node_error, node_prop_str, parse_switch_value_type, sockets,
};
use bevy_blender_nodes_ir::{NodeSocketIr, SocketValue};

/// `true` when `reg` depends only on constants and modifier parameters, never on a field input.
fn is_single_value(prog: &GeoSsaProgram, reg: GeoReg) -> bool {
    let mut stack = vec![reg];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(r) = stack.pop() {
        if !seen.insert(r.0) {
            continue;
        }
        let Some(instr) = prog.instructions.get(r.0 as usize) else {
            return false;
        };
        let operands = instr.operand_regs();
        if operands.is_empty() {
            let single = matches!(
                instr,
                GeoInstr::ConstFloat(_)
                    | GeoInstr::ConstInt(_)
                    | GeoInstr::ConstBool(_)
                    | GeoInstr::ConstVec3(_)
                    | GeoInstr::InputParam { .. }
                    | GeoInstr::VectorParam { .. }
                    | GeoInstr::ColorParam { .. }
                    | GeoInstr::MenuParam { .. }
                    | GeoInstr::MatrixParam { .. }
                    | GeoInstr::DrivenParam { .. }
            );
            if !single {
                return false;
            }
        }
        stack.extend(operands);
    }
    true
}

/// Literal default of an unlinked socket of `data_type`, or `None` when the type is unsupported.
fn default_socket(data_type: &str, value: &NodeSocketIr) -> Option<NodeSocketIr> {
    let default_value = match data_type {
        "FLOAT" => Some(SocketValue::Float(0.0)),
        "INT" => Some(SocketValue::Int(0)),
        "BOOLEAN" => Some(SocketValue::Bool(false)),
        "VECTOR" | "ROTATION" => Some(SocketValue::Vec3([0.0; 3])),
        "RGBA" => Some(SocketValue::Vec4([0.0; 4])),
        "STRING" => Some(SocketValue::Str(String::new())),
        // Unlinked geometry, object, collection and matrix sockets lower to their defaults.
        "GEOMETRY" | "OBJECT" | "COLLECTION" | "MATRIX" => None,
        _ => return None,
    };
    Some(NodeSocketIr {
        identifier: "__enable_output_default__".into(),
        default_value,
        ..value.clone()
    })
}

/// Lowers `NodeEnableOutput`.
pub(super) fn lower(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let data_type = node_prop_str(node, "data_type", "FLOAT");
    let value_sock = sockets::input(node, "Value").or_else(|| node.inputs.get(1))?;
    let Some(default) = default_socket(data_type, value_sock) else {
        node_error(
            format!("Enable Output with data type {data_type} is unsupported"),
            node,
            scope,
            ctx,
        );
        return None;
    };
    let cond = eval_geo_socket_in(node, "Enable", 0, scope, ctx, depth + 1);
    if !is_single_value(ctx.prog, cond) {
        node_error(
            "`Enable` must be a single value from constants or modifier inputs".into(),
            node,
            scope,
            ctx,
        );
        return None;
    }
    let if_true = eval_geo_socket(node, value_sock, scope, ctx, depth + 1);
    let if_false = eval_geo_socket(node, &default, scope, ctx, depth + 1);
    let instr = match data_type {
        "GEOMETRY" => GeoInstr::SwitchGeometry {
            cond,
            if_false,
            if_true,
        },
        "STRING" => GeoInstr::ZonesVol(Box::new(ZonesVolInstr::SwitchDyn {
            cond,
            if_false,
            if_true,
        })),
        other => GeoInstr::SwitchValue {
            ty: parse_switch_value_type(other),
            cond,
            if_false,
            if_true,
        },
    };
    Some(ctx.prog.push(instr))
}
