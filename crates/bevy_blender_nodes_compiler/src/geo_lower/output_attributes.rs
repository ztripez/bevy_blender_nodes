//! Modifier output attributes (`store_output_attributes` in Blender's
//! `nodes/intern/geometry_nodes_execute.cc`).
//!
//! A root group output socket carrying a field is stored on the modifier's result under the
//! name set in the modifier's "Output Attributes" panel, on the interface socket's
//! `attribute_domain`. Blender evaluates every output field before it stores any of them, so a
//! field that reads an attribute another output overwrites still sees the old values. With
//! more than one output, each field is therefore staged in an anonymous attribute first.

use super::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, lower_tree_sockets, unsupported_root_output,
};
use bevy_blender_nodes_ir::{AttrDomainIr, GeoTreeIr, OutputAttributeIr};
use std::collections::BTreeMap;

/// Blender's `allow_procedural_attribute_access`: names a modifier output may not write.
fn procedural_access_allowed(name: &str) -> bool {
    const RESERVED: [&str; 6] = [".corner", ".edge", ".select", ".sculpt", ".hide", ".uv"];
    !RESERVED.iter().any(|p| name.starts_with(p)) && name != ".reference_index"
}

/// Storage type for an interface socket type that supports attributes
/// (`socket_type_supports_attributes`), or `None` when it does not.
fn storage_type(socket_type: &str) -> Option<AttrStorageType> {
    Some(match socket_type {
        "NodeSocketFloat" => AttrStorageType::Float,
        "NodeSocketInt" => AttrStorageType::Int,
        "NodeSocketBool" => AttrStorageType::Bool,
        "NodeSocketVector" | "NodeSocketColor" => AttrStorageType::Vec3,
        "NodeSocketRotation" => AttrStorageType::Quat,
        "NodeSocketMatrix" => AttrStorageType::Mat4,
        _ => return None,
    })
}

/// Lowers the root tree's geometry output and stores each modifier output attribute on it.
pub(super) fn lower_root_with_output_attributes(
    root_tree: &GeoTreeIr,
    bindings: &BTreeMap<String, GeoReg>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    let outputs: Vec<(&OutputAttributeIr, AttrStorageType)> = ctx
        .project
        .output_attributes
        .iter()
        .filter(|o| !o.attribute_name.is_empty() && procedural_access_allowed(&o.attribute_name))
        .filter_map(|o| match storage_type(&o.socket_type) {
            Some(ty) => Some((o, ty)),
            None => {
                unsupported_root_output(
                    root_tree,
                    &format!(
                        "modifier output attribute `{}` from a {} socket is unsupported",
                        o.attribute_name, o.socket_type
                    ),
                    ctx,
                );
                None
            }
        })
        .collect();
    let requested: Vec<Option<&str>> = std::iter::once(None)
        .chain(outputs.iter().map(|(o, _)| Some(o.identifier.as_str())))
        .collect();
    let regs = lower_tree_sockets(root_tree, bindings, &requested, ctx, 0);
    let Some((&geometry, fields)) = regs.split_first() else {
        return ctx.prog.push(GeoInstr::InputGeometry);
    };
    if outputs.len() == 1 {
        let (output, ty) = outputs[0];
        return store(
            ctx,
            geometry,
            output.domain,
            &output.attribute_name,
            fields[0],
            ty,
        );
    }
    let mut geo = geometry;
    let mut staged = Vec::with_capacity(outputs.len());
    for (i, ((output, ty), &field)) in outputs.iter().zip(fields).enumerate() {
        let anon = format!("\0modifier_output_{i}");
        geo = store(ctx, geo, output.domain, &anon, field, *ty);
        staged.push(anon);
    }
    for ((output, ty), anon) in outputs.iter().zip(staged) {
        let value = ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: anon,
            domain: Some(output.domain),
            ty: *ty,
        });
        geo = store(ctx, geo, output.domain, &output.attribute_name, value, *ty);
    }
    geo
}

fn store(
    ctx: &mut GeoLowerCtx<'_>,
    geo: GeoReg,
    domain: AttrDomainIr,
    name: &str,
    value: GeoReg,
    ty: AttrStorageType,
) -> GeoReg {
    ctx.prog.push(GeoInstr::StoreNamedAttribute {
        geo,
        domain,
        selection: None,
        name: name.to_string(),
        value,
        ty,
    })
}
