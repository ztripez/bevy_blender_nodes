//! Specialize datablock sockets after group inputs have been bound at each call site.

use bevy_blender_nodes_ir::{
    InputSourceIr, ObjectModifierIr, ProjectIr, PrototypePivotIr, ValueType,
};

use super::{
    BTreeMap, BTreeSet, CompilerDiagnostic, DiagnosticSeverity, GeoInstr, GeoLowerCtx, GeoReg,
    GeoSsaProgram, GraphNodeIr, SwitchValueType, TreeScope, eval_geo_socket, node_prop_str,
    sockets,
};

pub(super) fn binding(prog: &mut GeoSsaProgram, name: &str) -> GeoReg {
    prog.push(GeoInstr::ConstCollection(
        (!name.is_empty()).then(|| name.to_owned()),
    ))
}

pub(super) fn object_binding(prog: &mut GeoSsaProgram, name: &str) -> GeoReg {
    prog.push(GeoInstr::ConstObject(
        (!name.is_empty()).then(|| name.to_owned()),
    ))
}

#[derive(Clone, Copy)]
enum Info {
    Collection { separate: Option<GeoReg> },
    Object { relative: bool },
}

pub(super) fn lower_info(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let (source, mode) = if node.bl_idname == "GeometryNodeObjectInfo" {
        let source = if let Some(socket) = sockets::input(node, "Object") {
            eval_geo_socket(node, socket, scope, ctx, depth + 1)
        } else {
            object_binding(ctx.prog, node_prop_str(node, "object_name", ""))
        };
        let relative = node_prop_str(node, "transform_space", "ORIGINAL") == "RELATIVE";
        (source, Info::Object { relative })
    } else {
        let source = if let Some(socket) = sockets::input(node, "Collection") {
            eval_geo_socket(node, socket, scope, ctx, depth + 1)
        } else {
            binding(ctx.prog, node_prop_str(node, "collection_name", ""))
        };
        let separate = sockets::input(node, "Separate Children")
            .map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
        (source, Info::Collection { separate })
    };
    match specialize(source, mode, ctx, &mut BTreeMap::new()) {
        Ok(reg) => reg,
        Err(message) => {
            ctx.diagnostics.push(CompilerDiagnostic {
                severity: DiagnosticSeverity::Error,
                tree: scope.tree.name.clone(),
                node: node.name.clone(),
                bl_idname: node.bl_idname.clone(),
                message,
            });
            ctx.prog.push(GeoInstr::JoinGeometry { inputs: vec![] })
        }
    }
}

/// Lowers the `Transform`, `Location`, `Rotation` or `Scale` output of Object Info.
///
/// Blender reads the target's world matrix (`ORIGINAL`) or its matrix relative to the
/// modifier object (`RELATIVE`) and splits it like Separate Transform. Both matrices are
/// exported constants, so the target must be a fixed object.
pub(super) fn lower_info_transform(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let source = if let Some(socket) = sockets::input(node, "Object") {
        eval_geo_socket(node, socket, scope, ctx, depth + 1)
    } else {
        object_binding(ctx.prog, node_prop_str(node, "object_name", ""))
    };
    let relative = node_prop_str(node, "transform_space", "ORIGINAL") == "RELATIVE";
    let matrix = match ctx.prog.instructions[source.0 as usize].clone() {
        GeoInstr::ConstObject(Some(name)) => {
            let table = if relative {
                &ctx.project.object_relative_transforms
            } else {
                &ctx.project.object_world_transforms
            };
            table.get(&name).copied().ok_or_else(|| {
                format!("Object Info `{output}` needs the exported transform of {name:?}; re-export the Blender asset with the current exporter")
            })
        }
        _ => Err(format!(
            "Object Info `{output}` requires a fixed object; a switched or unassigned object is unsupported"
        )),
    };
    let matrix = matrix.and_then(|m| {
        if m.iter().all(|v| v.is_finite()) {
            Ok(m)
        } else {
            Err("non-finite Object Info transform".to_string())
        }
    });
    let matrix = match matrix {
        Ok(m) => m,
        Err(message) => {
            ctx.diagnostics.push(CompilerDiagnostic {
                severity: DiagnosticSeverity::Error,
                tree: scope.tree.name.clone(),
                node: node.name.clone(),
                bl_idname: node.bl_idname.clone(),
                message,
            });
            [0.0; 16]
        }
    };
    let transform = ctx.prog.push(GeoInstr::ConstMat4(matrix));
    let output = match output {
        "Location" => super::SeparateTransformOut::Translation,
        "Rotation" => super::SeparateTransformOut::Rotation,
        "Scale" => super::SeparateTransformOut::Scale,
        _ => return transform,
    };
    ctx.prog
        .push(GeoInstr::SeparateTransform { transform, output })
}

fn object_info(
    project: &ProjectIr,
    object_name: String,
    relative: bool,
) -> Result<GeoInstr, String> {
    if !project.referenced_curves.contains_key(&object_name)
        && !project.referenced_meshes.contains_key(&object_name)
    {
        if project.object_world_transforms.contains_key(&object_name) {
            // An exported target without geometry is an empty, whose geometry is empty.
            return Ok(GeoInstr::JoinGeometry { inputs: vec![] });
        }
        return Err(format!(
            "Object Info requires an exported mesh or curve for `{object_name}`"
        ));
    }
    if let Some(error) = project
        .referenced_curves
        .get(&object_name)
        .and_then(bevy_blender_nodes_core::curves::curve_attribute_error)
    {
        return Err(format!("Object Info target `{object_name}`: {error}"));
    }
    let relative_transform = if relative {
        let matrix = project.object_relative_transforms.get(&object_name).ok_or_else(|| {
            format!("RELATIVE Object Info requires the object-to-host transform of {object_name:?}. Re-export the Blender asset with the current exporter.")
        })?;
        if !matrix.iter().all(|v| v.is_finite()) {
            return Err(format!(
                "non-finite Object Info transform for {object_name:?}"
            ));
        }
        Some(*matrix)
    } else {
        None
    };
    Ok(GeoInstr::ObjectInfoGeometry {
        object_name,
        relative_transform,
    })
}

/// Object Info reads an object's evaluated geometry, so an object with a Geometry Nodes
/// modifier yields its modifier tree run on the exported object data (in the object's own
/// space) with the modifier's input values; `RELATIVE` then transforms the result.
fn modified_object(
    object_name: String,
    modifier: &ObjectModifierIr,
    relative: bool,
    ctx: &mut GeoLowerCtx<'_>,
) -> Result<GeoReg, String> {
    let project = ctx.project;
    let tree = project.geo_trees.get(&modifier.tree).ok_or_else(|| {
        format!(
            "the Geometry Nodes modifier of {object_name:?} uses tree {:?}, which was not exported",
            modifier.tree
        )
    })?;
    let matrix = match object_info(project, object_name.clone(), relative)? {
        GeoInstr::ObjectInfoGeometry {
            relative_transform, ..
        } => relative_transform,
        _ => None,
    };
    let raw = ctx.prog.push(object_info(project, object_name, false)?);
    let mut bindings = BTreeMap::new();
    for node in tree
        .nodes
        .iter()
        .filter(|n| n.bl_idname == "NodeGroupInput")
    {
        for socket in node
            .outputs
            .iter()
            .filter(|s| s.bl_idname == "NodeSocketGeometry")
        {
            bindings.insert(socket.identifier.clone(), raw);
        }
    }
    for input in &modifier.inputs {
        let InputSourceIr::ModifierSocket { identifier } = &input.source else {
            continue;
        };
        let reg = super::literal_to_reg(
            &input.default_value,
            socket_idname(input.value_type),
            ctx.prog,
        );
        bindings.insert(identifier.clone(), reg);
    }
    super::closures_bundles::enter_group(ctx);
    let out = super::lower_tree_output(tree, &bindings, None, ctx, 1);
    super::closures_bundles::exit_group(ctx);
    Ok(match matrix {
        Some(matrix) => {
            let transform = ctx.prog.push(GeoInstr::ConstMat4(matrix));
            ctx.prog.push(GeoInstr::TransformGeometryMatrix {
                mesh: out,
                transform,
            })
        }
        None => out,
    })
}

/// The socket type a modifier input of `value_type` has, for literal lowering.
fn socket_idname(value_type: ValueType) -> &'static str {
    match value_type {
        ValueType::Float => "NodeSocketFloat",
        ValueType::Int => "NodeSocketInt",
        ValueType::Bool => "NodeSocketBool",
        ValueType::Vec3 => "NodeSocketVector",
        ValueType::Color => "NodeSocketColor",
        ValueType::Rotation => "NodeSocketRotation",
        ValueType::Matrix => "NodeSocketMatrix",
        ValueType::Geometry => "NodeSocketGeometry",
        ValueType::Object => "NodeSocketObject",
        ValueType::Collection => "NodeSocketCollection",
        ValueType::Material => "NodeSocketMaterial",
        ValueType::Image => "NodeSocketImage",
        ValueType::String => "NodeSocketString",
        ValueType::Menu => "NodeSocketMenu",
    }
}

// A switch selects among exported datablocks. Keep its selector in the runtime graph
// and replace only the resource-valued branches. Memoize shared subgraphs per Info node.
fn specialize(
    source: GeoReg,
    mode: Info,
    ctx: &mut GeoLowerCtx<'_>,
    memo: &mut BTreeMap<GeoReg, GeoReg>,
) -> Result<GeoReg, String> {
    if let Some(&reg) = memo.get(&source) {
        return Ok(reg);
    }
    if let Some(result) = specialize_list_item(source, mode, ctx, memo) {
        return result;
    }
    let instr = match (mode, ctx.prog.instructions[source.0 as usize].clone()) {
        // An unset slot emits no instances. A *bound*, empty collection can still
        // produce one group instance when Separate Children is off.
        (Info::Collection { .. }, GeoInstr::ConstCollection(None))
        | (Info::Object { .. }, GeoInstr::ConstObject(None)) => {
            GeoInstr::JoinGeometry { inputs: vec![] }
        }
        (Info::Object { relative }, GeoInstr::ConstObject(Some(object_name))) => {
            if let Some(modifier) = ctx.project.referenced_modifiers.get(&object_name) {
                let reg = modified_object(object_name, modifier, relative, ctx)?;
                memo.insert(source, reg);
                return Ok(reg);
            }
            object_info(ctx.project, object_name, relative)?
        }
        (Info::Collection { separate }, GeoInstr::ConstCollection(Some(name))) => {
            if !ctx.project.collections.contains_key(&name) {
                return Err(format!("missing exported collection {name:?}"));
            }
            let info = |separate_children| GeoInstr::CollectionInfo {
                collection_name: name.clone(),
                separate_children,
            };
            match separate {
                None => info(false),
                Some(cond) => match ctx.prog.instructions[cond.0 as usize] {
                    GeoInstr::ConstBool(value) => info(value),
                    _ => GeoInstr::SwitchGeometry {
                        cond,
                        if_false: ctx.prog.push(info(false)),
                        if_true: ctx.prog.push(info(true)),
                    },
                },
            }
        }
        (
            _,
            GeoInstr::SwitchValue {
                ty: SwitchValueType::Collection | SwitchValueType::Object,
                cond,
                if_false,
                if_true,
            },
        ) => match ctx.prog.instructions[cond.0 as usize] {
            GeoInstr::ConstBool(value) => {
                let selected = if value { if_true } else { if_false };
                return specialize(selected, mode, ctx, memo);
            }
            _ => GeoInstr::SwitchGeometry {
                cond,
                if_false: specialize(if_false, mode, ctx, memo)?,
                if_true: specialize(if_true, mode, ctx, memo)?,
            },
        },
        (
            _,
            GeoInstr::IndexSwitchValue {
                ty: SwitchValueType::Collection | SwitchValueType::Object,
                index,
                branches,
            },
        ) => match ctx.prog.instructions[index.0 as usize] {
            GeoInstr::ConstInt(i) => {
                if let Some(&selected) = branches.get(i as usize) {
                    return specialize(selected, mode, ctx, memo);
                }
                GeoInstr::JoinGeometry { inputs: vec![] }
            }
            _ => GeoInstr::IndexSwitchGeometry {
                index,
                branches: branches
                    .into_iter()
                    .map(|r| specialize(r, mode, ctx, memo))
                    .collect::<Result<_, _>>()?,
            },
        },
        (Info::Collection { .. }, _) => {
            return Err("Collection Info requires an exported collection binding".into());
        }
        (Info::Object { .. }, _) => {
            return Err("Object Info requires an exported object binding".into());
        }
    };
    let result = ctx.prog.push(instr);
    memo.insert(source, result);
    Ok(result)
}

/// Specializes an item of a Collection Children list: an Index Switch over the list's names,
/// which gives no geometry for an index out of range like Get List Item's empty default.
fn specialize_list_item(
    source: GeoReg,
    mode: Info,
    ctx: &mut GeoLowerCtx<'_>,
    memo: &mut BTreeMap<GeoReg, GeoReg>,
) -> Option<Result<GeoReg, String>> {
    let (names, index) = super::zones_vol::string_ops::name_list_item(ctx.prog, source)?;
    let (ty, branches) = match mode {
        Info::Collection { .. } => (
            SwitchValueType::Collection,
            names.iter().map(|n| binding(ctx.prog, n)).collect(),
        ),
        Info::Object { .. } => (
            SwitchValueType::Object,
            names.iter().map(|n| object_binding(ctx.prog, n)).collect(),
        ),
    };
    let switch = ctx.prog.push(GeoInstr::IndexSwitchValue {
        ty,
        index,
        branches,
    });
    let result = specialize(switch, mode, ctx, memo);
    if let Ok(reg) = result {
        memo.insert(source, reg);
    }
    Some(result)
}

pub(super) struct SourceRead {
    reg: GeoReg,
    tree: String,
    node: String,
    bl_idname: String,
}

pub(super) fn record_read(
    reg: GeoReg,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) {
    ctx.collection_reads.push(SourceRead {
        reg,
        tree: scope.tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
    });
}

/// Non-instance domain edits visit references in their own local frames.
/// Leave ordinary mesh streams and edits on the instance list alone.
pub(super) fn editable_input(
    geo: GeoReg,
    domain: super::AttrDomainIr,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> GeoReg {
    if domain == super::AttrDomainIr::Instance
        || ctx.project.collections.is_empty()
        || !may_reference_collection(ctx.prog, geo)
    {
        return geo;
    }
    let result = ctx.prog.push(GeoInstr::EditableGeometry { geo });
    record_read(result, node, scope, ctx);
    result
}

// Traverse geometry edges only. A Repeat Zone's back edge is resolved after
// lowering, so the complete check is deferred until the graph is available.
fn may_reference_collection(prog: &GeoSsaProgram, geo: GeoReg) -> bool {
    let mut pending = vec![geo];
    let mut seen = BTreeSet::new();
    while let Some(reg) = pending.pop() {
        if !seen.insert(reg) {
            continue;
        }
        match &prog.instructions[reg.0 as usize] {
            GeoInstr::CollectionInfo { .. } | GeoInstr::RepeatLoopGeo { .. } => return true,
            GeoInstr::ZonesVol(zv) if super::zones_vol::may_reference_collection(zv, prog) => {
                return true;
            }
            GeoInstr::EditableGeometry { .. }
            | GeoInstr::PointsToVertices { .. }
            | GeoInstr::RealizeInstances {
                selection: None,
                realize_all: None,
                depth: None,
                ..
            } => {}
            GeoInstr::SeparateComponents { component, .. }
                if *component != super::GeometryComponent::Instances => {}
            GeoInstr::InstanceOnPoints { instance, .. } => pending.extend(*instance),
            other => pending.extend(
                other
                    .operand_regs()
                    .into_iter()
                    .filter(|r| prog.instructions[r.0 as usize].produces_geometry()),
            ),
        }
    }
    false
}

/// Check only sources that reachable operations can open. Reading a field
/// from another geometry (e.g. Domain Size) carries no instances itself.
pub(super) fn validate_sources(ctx: &mut GeoLowerCtx<'_>) {
    if ctx.collection_reads.is_empty() || ctx.project.collections.is_empty() {
        return;
    }
    let reachable = ctx.prog.reachable_from(ctx.prog.final_output);
    for read in &ctx.collection_reads {
        if reachable.contains(&read.reg)
            && let Err(message) = check_sources(ctx.project, ctx.prog, read.reg)
        {
            ctx.diagnostics.push(CompilerDiagnostic {
                severity: DiagnosticSeverity::Error,
                tree: read.tree.clone(),
                node: read.node.clone(),
                bl_idname: read.bl_idname.clone(),
                message,
            });
        }
    }
}

fn check_sources(project: &ProjectIr, prog: &GeoSsaProgram, root: GeoReg) -> Result<(), String> {
    let mut pending = vec![(root, 0_usize)];
    let mut seen = BTreeMap::new();
    let instr = |r: GeoReg| &prog.instructions[r.0 as usize];
    while let Some((reg, levels)) = pending.pop() {
        if seen.get(&reg).is_some_and(|&prev| prev >= levels) {
            continue;
        }
        seen.insert(reg, levels);
        match instr(reg) {
            GeoInstr::EditableGeometry { geo } => {
                if reg == root {
                    pending.push((*geo, usize::MAX));
                }
            }
            // These outputs cannot carry a packed mesh into a later realization.
            GeoInstr::SeparateComponents { component, .. }
                if *component != super::GeometryComponent::Instances => {}
            GeoInstr::PointsToVertices { .. } => {}
            GeoInstr::RealizeInstances {
                geo,
                depth,
                realize_all,
                ..
            } => {
                // A field may select any depth, including all levels. Consecutive
                // realizations consume the sum of their possible depths.
                let count = match (realize_all, depth.map(instr)) {
                    (None, Some(GeoInstr::ConstInt(n))) => (*n).max(0) as usize,
                    _ => usize::MAX,
                };
                pending.push((*geo, levels.saturating_add(count)));
            }
            GeoInstr::GeometryToInstance { inputs } => {
                if levels > 1 {
                    pending.extend(inputs.iter().map(|&reg| (reg, levels - 1)));
                }
            }
            GeoInstr::InstanceOnPoints {
                instance,
                pick_instance,
                ..
            } => {
                // Picking uses the selected reference directly. Otherwise one
                // level is spent unwrapping the entire prototype geometry.
                let remaining = levels.saturating_sub(usize::from(!pick_instance));
                if remaining > 0
                    && let Some(source) = instance
                {
                    pending.push((*source, remaining));
                }
            }
            GeoInstr::CollectionInfo {
                collection_name,
                separate_children,
            } => {
                let remaining = levels.saturating_sub(usize::from(!separate_children));
                check_collection(project, collection_name, remaining, &mut BTreeSet::new())?;
            }
            GeoInstr::RepeatLoopGeo { slot } => {
                // The next iteration can unwrap the previous iteration's result.
                if let Some(GeoInstr::RepeatZone {
                    init_geo,
                    body_out_geo,
                    ..
                }) = prog
                    .instructions
                    .iter()
                    .find(|i| matches!(i, GeoInstr::RepeatZone { slot: s, .. } if s == slot))
                {
                    pending.extend([(*init_geo, usize::MAX), (*body_out_geo, usize::MAX)]);
                }
            }
            GeoInstr::ZonesVol(zv) => match zv.as_ref() {
                super::zones_vol::ZonesVolInstr::ZoneInputGeo { .. } => {}
                super::zones_vol::ZonesVolInstr::ZoneExtractGeo { zone_run, .. } => {
                    pending.push((*zone_run, usize::MAX));
                }
                _ => pending.extend(
                    zv.operand_regs()
                        .into_iter()
                        .filter(|&r| instr(r).produces_geometry())
                        .map(|r| (r, levels)),
                ),
            },
            other => pending.extend(
                other
                    .operand_regs()
                    .into_iter()
                    .filter(|&r| instr(r).produces_geometry())
                    .map(|r| (r, levels)),
            ),
        }
    }
    Ok(())
}

fn check_collection(
    project: &ProjectIr,
    name: &str,
    levels: usize,
    active: &mut BTreeSet<String>,
) -> Result<(), String> {
    let missing = |source: &str| {
        format!(
            "Missing source geometry for {source:?} in collection {name:?}. Re-export the Blender asset with the current exporter."
        )
    };
    let collection = project.collections.get(name).ok_or_else(|| missing(name))?;
    if levels == 0 {
        return Ok(());
    }
    if !active.insert(name.to_owned()) {
        return Err(format!("cyclic collection reference at {name:?}"));
    }
    for entry in &collection.entries {
        match entry.pivot {
            Some(PrototypePivotIr::Collection(_)) => {
                check_collection(project, &entry.name, levels - 1, active)?;
            }
            Some(PrototypePivotIr::Object) => {
                if entry.parts.is_empty() || !project.referenced_meshes.contains_key(&entry.name) {
                    return Err(missing(&entry.name));
                }
                if entry.parts.iter().any(|part| {
                    !part.transform_drivers.is_empty() || !part.shape_key_drivers.is_empty()
                }) {
                    return Err(format!(
                        "This operation needs the mesh of driven object {:?} in {name:?}. Keep driven meshes instanced and apply geometry edits before instancing.",
                        entry.name
                    ));
                }
            }
            None => return Err(missing(&entry.name)),
        }
    }
    active.remove(name);
    Ok(())
}
