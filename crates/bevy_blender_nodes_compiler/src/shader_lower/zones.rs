//! Repeat zones, closures and bundles inside shader trees, resolved at compile time.
//!
//! Repeat zones are unrolled and closures inlined: each evaluation binds the zone input
//! node's outputs in [`ScopeEnv::zone_values`] and lowers the body with a fresh memo.

use super::{LowerCtx, ScopeEnv, bsdf, eval_socket, find_node, lower_surface, shader_error};
use bevy_blender_nodes_ir::{GraphNodeIr, NodeLinkIr, NodeSocketIr};
use openpbr_core::{
    OpenPbrSurface,
    expr::{ExprId, ExprNode},
};

/// Longest repeat zone that is unrolled.
const MAX_ITERATIONS: f32 = 64.0;
/// Deepest chain of nested zones and closures.
const MAX_DEPTH: usize = 96;

/// A value flowing through a zone: a shader closure or anything numeric.
#[derive(Clone)]
pub(super) enum ZoneValue {
    Value(ExprId),
    Surface(Box<OpenPbrSurface>),
}

/// Whether [`evaluate`] handles outputs of this node.
pub(super) fn is_zone_output(bl_idname: &str) -> bool {
    matches!(
        bl_idname,
        "GeometryNodeRepeatOutput" | "NodeEvaluateClosure" | "NodeSeparateBundle"
    )
}

fn items(sockets: &[NodeSocketIr]) -> impl Iterator<Item = &NodeSocketIr> {
    sockets.iter().filter(|s| {
        !matches!(
            s.identifier.as_str(),
            "__extend__" | "Iterations" | "Closure"
        )
    })
}

fn paired_input<'a>(
    env: &ScopeEnv<'a>,
    bl_idname: &str,
    output: &GraphNodeIr,
) -> Option<&'a GraphNodeIr> {
    env.tree.nodes.iter().find(|n| {
        n.bl_idname == bl_idname && n.paired_output_node.as_deref() == Some(output.name.as_str())
    })
}

/// Lowers whatever feeds `socket` of `node`.
fn input_value(
    node: &GraphNodeIr,
    socket: &NodeSocketIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ZoneValue {
    if socket.bl_idname != "NodeSocketShader" {
        return ZoneValue::Value(eval_socket(node, socket, env, ctx, depth + 1));
    }
    let linked = env
        .tree
        .links
        .iter()
        .any(|l| l.to_node == node.name && l.to_socket == socket.identifier);
    let mut surface = bsdf::black_closure_surface(&node.name);
    if linked {
        surface = OpenPbrSurface::new(node.name.clone());
        lower_surface(node, &socket.identifier, env, ctx, &mut surface, depth + 1);
    }
    ZoneValue::Surface(Box::new(surface))
}

fn fail(
    node: &GraphNodeIr,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    message: &str,
) -> ZoneValue {
    shader_error(ctx, env.tree, node, message);
    ZoneValue::Value(ctx.graph.const_f32(0.0))
}

/// Evaluates output `output` of a repeat, closure or bundle node.
pub(super) fn evaluate(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ZoneValue {
    if depth > MAX_DEPTH {
        return fail(node, env, ctx, "recursive or excessively nested zone");
    }
    match node.bl_idname.as_str() {
        "GeometryNodeRepeatOutput" => repeat(node, output, env, ctx, depth),
        "NodeEvaluateClosure" => closure(node, output, env, ctx, depth),
        _ => bundle_item(node, output, env, ctx, depth),
    }
}

fn repeat(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ZoneValue {
    let Some(input) = paired_input(env, "GeometryNodeRepeatInput", node) else {
        return fail(node, env, ctx, "Repeat zone has no paired input node");
    };
    let Some(count_socket) = input.inputs.iter().find(|s| s.identifier == "Iterations") else {
        return fail(node, env, ctx, "Repeat zone has no Iterations input");
    };
    let count = eval_socket(input, count_socket, env, ctx, depth + 1);
    let count = match ctx.graph.get(count) {
        Some(&ExprNode::ConstFloat(count)) if count <= MAX_ITERATIONS => count.max(0.0) as u32,
        _ => {
            return fail(
                node,
                env,
                ctx,
                "Repeat Iterations in a shader must be a constant no larger than 64",
            );
        }
    };
    let mut state: Vec<(String, ZoneValue)> = items(&input.inputs)
        .map(|socket| {
            let value = input_value(input, socket, env, ctx, depth);
            (socket.identifier.clone(), value)
        })
        .collect();
    for iteration in 0..count {
        let index = ZoneValue::Value(ctx.graph.const_f32(iteration as f32));
        let mut bindings = vec![("Iteration".to_owned(), index)];
        bindings.extend(state);
        state = with_bindings(input, bindings, env, |env| {
            items(&node.inputs)
                .map(|socket| {
                    let value = input_value(node, socket, env, ctx, depth);
                    (socket.identifier.clone(), value)
                })
                .collect()
        });
    }
    // Remember every numeric item so sibling outputs do not unroll the zone again.
    for (identifier, value) in &state {
        if let ZoneValue::Value(id) = value {
            env.memo
                .insert((node.name.clone(), identifier.clone()), *id);
        }
    }
    match state
        .into_iter()
        .find(|(identifier, _)| identifier == output)
    {
        Some((_, value)) => value,
        None => fail(node, env, ctx, "Repeat zone output has no matching item"),
    }
}

/// Runs `body` with `source`'s outputs bound and with no memoized values from outside.
fn with_bindings<T>(
    source: &GraphNodeIr,
    bindings: Vec<(String, ZoneValue)>,
    env: &mut ScopeEnv<'_>,
    body: impl FnOnce(&mut ScopeEnv<'_>) -> T,
) -> T {
    let memo = std::mem::take(&mut env.memo);
    let outer = env.zone_values.clone();
    env.zone_values.extend(
        bindings
            .into_iter()
            .map(|(socket, value)| ((source.name.clone(), socket), value)),
    );
    let result = body(env);
    env.zone_values = outer;
    env.memo = memo;
    result
}

/// The links into `socket` of the node named `node`, in multi-input order.
fn links_into<'a>(env: &ScopeEnv<'a>, node: &str, socket: &str) -> Vec<&'a NodeLinkIr> {
    let tree = env.tree;
    let mut links: Vec<_> = tree
        .links
        .iter()
        .filter(|l| l.to_node == node && l.to_socket == socket)
        .collect();
    links.sort_by_key(|l| l.multi_input_sort_id);
    links
}

/// Follows `link` back through reroutes and bundles to the node that makes the value.
fn source_of<'a>(
    env: &ScopeEnv<'a>,
    mut link: &'a NodeLinkIr,
) -> Option<(&'a GraphNodeIr, &'a str)> {
    for _ in 0..MAX_DEPTH {
        let source = find_node(env.tree, &link.from_node)?;
        link = match source.bl_idname.as_str() {
            "NodeReroute" => *links_into(env, &source.name, "Input").first()?,
            "NodeSeparateBundle" => {
                let (combine, item) = bundle_source(env, source, &link.from_socket)?;
                *links_into(env, &combine.name, &item.identifier).first()?
            }
            _ => return Some((source, link.from_socket.as_str())),
        };
    }
    None
}

/// The `Combine Bundle` input matching output `output` of a `Separate Bundle`.
fn bundle_source<'a>(
    env: &ScopeEnv<'a>,
    separate: &GraphNodeIr,
    output: &str,
) -> Option<(&'a GraphNodeIr, &'a NodeSocketIr)> {
    let name = &separate
        .outputs
        .iter()
        .find(|s| s.identifier == output)?
        .name;
    find_item(env, &separate.name, name, 0).ok().flatten()
}

/// The first item called `name` in the bundles linked to `consumer`'s `Bundle` input.
///
/// `Err` means a bundle could not be traced, so no answer can be trusted.
fn find_item<'a>(
    env: &ScopeEnv<'a>,
    consumer: &str,
    name: &str,
    depth: usize,
) -> Result<Option<(&'a GraphNodeIr, &'a NodeSocketIr)>, ()> {
    if depth > MAX_DEPTH {
        return Err(());
    }
    for link in links_into(env, consumer, "Bundle") {
        let (bundle, _) = source_of(env, link).ok_or(())?;
        let found = match bundle.bl_idname.as_str() {
            "NodeCombineBundle" => items(&bundle.inputs)
                .find(|s| s.name == name)
                .map(|item| (bundle, item)),
            "NodeJoinBundle" => find_item(env, &bundle.name, name, depth + 1)?,
            _ => return Err(()),
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

fn bundle_item(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ZoneValue {
    match bundle_source(env, node, output) {
        Some((combine, item)) => input_value(combine, item, env, ctx, depth),
        None => fail(
            node,
            env,
            ctx,
            "shader bundles must come from a Combine Bundle in the same node tree",
        ),
    }
}

fn closure(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ZoneValue {
    let Some((body, _)) = links_into(env, &node.name, "Closure")
        .first()
        .and_then(|link| source_of(env, link))
        .filter(|(source, _)| source.bl_idname == "NodeClosureOutput")
    else {
        return fail(
            node,
            env,
            ctx,
            "shader closures must be defined in the same node tree",
        );
    };
    let result_socket = node
        .outputs
        .iter()
        .find(|s| s.identifier == output)
        .and_then(|wanted| items(&body.inputs).find(|s| s.name == wanted.name));
    let Some(result_socket) = result_socket else {
        return fail(node, env, ctx, "closure has no output with this name");
    };
    let arguments: Vec<(&str, ZoneValue)> = items(&node.inputs)
        .map(|socket| {
            let value = input_value(node, socket, env, ctx, depth);
            (socket.name.as_str(), value)
        })
        .collect();
    let Some(input) = paired_input(env, "NodeClosureInput", body) else {
        return input_value(body, result_socket, env, ctx, depth);
    };
    let mut bindings = Vec::new();
    for parameter in items(&input.outputs) {
        let argument = arguments.iter().find(|(name, _)| *name == parameter.name);
        let value = match argument {
            Some((_, value)) => value.clone(),
            None => fail(node, env, ctx, "closure input has no argument"),
        };
        bindings.push((parameter.identifier.clone(), value));
    }
    with_bindings(input, bindings, env, |env| {
        input_value(body, result_socket, env, ctx, depth)
    })
}
