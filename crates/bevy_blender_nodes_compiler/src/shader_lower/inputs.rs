//! Geometry, camera and object inputs.

use super::{
    LowerCtx, ScopeEnv, eval_socket_in,
    math::Math,
    nodes::{property, reject},
    shader_warning,
};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use bevy_math::Mat4;
use openpbr_core::expr::{
    CoordinateSpace, ExprGraph, ExprId, ExprNode, GeometryInput, ScalarBinaryOp, TransformKind,
    VecToScalarOp,
};

fn geometry_input(graph: &mut ExprGraph, input: GeometryInput) -> ExprId {
    graph.push(ExprNode::Geometry(input))
}

fn transform(
    graph: &mut ExprGraph,
    vector: ExprId,
    from: CoordinateSpace,
    to: CoordinateSpace,
    kind: TransformKind,
) -> ExprId {
    graph.push(ExprNode::SpaceTransform {
        vector,
        from,
        to,
        kind,
    })
}

/// The shading point in camera space.
fn camera_position(graph: &mut ExprGraph) -> ExprId {
    let position = geometry_input(graph, GeometryInput::WorldPosition);
    transform(
        graph,
        position,
        CoordinateSpace::World,
        CoordinateSpace::Camera,
        TransformKind::Point,
    )
}

/// World position of the origin of `space`.
fn origin(graph: &mut ExprGraph, space: CoordinateSpace) -> ExprId {
    let zero = graph.const_vec3([0.0; 3]);
    transform(
        graph,
        zero,
        space,
        CoordinateSpace::World,
        TransformKind::Point,
    )
}

/// Unit vector from the shading point toward the camera.
fn incoming(graph: &mut ExprGraph) -> ExprId {
    let camera = origin(graph, CoordinateSpace::Camera);
    let position = geometry_input(graph, GeometryInput::WorldPosition);
    let mut math = Math(graph);
    let toward = math.vsub(camera, position);
    math.normalize(toward)
}

/// Cycles' radial tangent around object axis `axis`.
fn radial_tangent(graph: &mut ExprGraph, axis: &str) -> ExprId {
    let position = geometry_input(graph, GeometryInput::ObjectPosition);
    let normal = geometry_input(graph, GeometryInput::WorldNormal);
    let mut math = Math(graph);
    let x = math.component(position, 0);
    let y = math.component(position, 1);
    let z = math.component(position, 2);
    let zero = math.k(0.0);
    let minus = math.k(-1.0);
    let data = match axis {
        "X" => {
            let negated = math.mul(z, minus);
            math.combine(zero, negated, y)
        }
        "Y" => {
            let negated = math.mul(z, minus);
            math.combine(negated, zero, x)
        }
        _ => {
            let negated = math.mul(y, minus);
            math.combine(negated, x, zero)
        }
    };
    let world = transform(
        math.0,
        data,
        CoordinateSpace::Object,
        CoordinateSpace::World,
        TransformKind::Normal,
    );
    let side = math.cross(world, normal);
    let side = math.normalize(side);
    let tangent = math.cross(normal, side);
    math.normalize(tangent)
}

/// Lowers one output of an input node, or `None` for other nodes.
pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> Option<ExprId> {
    Some(match node.bl_idname.as_str() {
        "ShaderNodeVectorTransform" => vector_transform(node, env, ctx, depth),
        "ShaderNodeCameraData" => camera_data(output, ctx.graph),
        "ShaderNodeObjectInfo" => object_info(node, output, env, ctx),
        "ShaderNodeLightPath" => light_path(node, output, env, ctx),
        "ShaderNodeTangent" => tangent(node, env, ctx),
        "ShaderNodeBevel" => bevel(node, env, ctx, depth),
        "ShaderNodeLightFalloff" => light_falloff(node, output, env, ctx, depth),
        "ShaderNodeRaycast" => reject(
            node,
            env,
            ctx,
            "Raycast needs scene ray queries, which Bevy materials cannot make",
        ),
        "ShaderNodeWireframe" => reject(
            node,
            env,
            ctx,
            "Wireframe needs triangle edge distances, which Bevy meshes do not carry",
        ),
        _ => return None,
    })
}

fn space(name: &str) -> CoordinateSpace {
    match name {
        "OBJECT" => CoordinateSpace::Object,
        "CAMERA" => CoordinateSpace::Camera,
        _ => CoordinateSpace::World,
    }
}

fn vector_transform(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let vector = eval_socket_in(node, "Vector", 0, env, ctx, depth);
    let kind = match property(node, "vector_type", "VECTOR") {
        "POINT" => TransformKind::Point,
        "NORMAL" => TransformKind::Normal,
        _ => TransformKind::Vector,
    };
    transform(
        ctx.graph,
        vector,
        space(property(node, "convert_from", "WORLD")),
        space(property(node, "convert_to", "OBJECT")),
        kind,
    )
}

fn camera_data(output: &str, graph: &mut ExprGraph) -> ExprId {
    let position = camera_position(graph);
    let mut math = Math(graph);
    match output {
        "View Z Depth" => math.component(position, 2),
        "View Distance" => math.length(position),
        _ => math.normalize(position),
    }
}

fn object_info(
    node: &GraphNodeIr,
    output: &str,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    match output {
        "Location" => origin(ctx.graph, CoordinateSpace::Object),
        "Random" => {
            shader_warning(
                ctx,
                env.tree,
                node,
                "Object Info Random is hashed from the object's position, so it differs from \
                 Blender and changes when the object moves",
            );
            geometry_input(ctx.graph, GeometryInput::ObjectRandom)
        }
        _ => reject(
            node,
            env,
            ctx,
            &format!("Object Info `{output}` is not exported"),
        ),
    }
}

/// Bevy shades camera rays only, so every other ray type is constant.
fn light_path(
    node: &GraphNodeIr,
    output: &str,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    match output {
        "Is Camera Ray" => ctx.graph.const_f32(1.0),
        "Ray Length" => {
            let position = camera_position(ctx.graph);
            Math(ctx.graph).length(position)
        }
        _ => {
            shader_warning(
                ctx,
                env.tree,
                node,
                format!("Bevy shades camera rays only, so Light Path `{output}` is always 0"),
            );
            ctx.graph.const_f32(0.0)
        }
    }
}

fn tangent(node: &GraphNodeIr, env: &ScopeEnv<'_>, ctx: &mut LowerCtx<'_>) -> ExprId {
    if property(node, "direction_type", "RADIAL") == "RADIAL" {
        return radial_tangent(ctx.graph, property(node, "axis", "Z"));
    }
    if !property(node, "uv_map", "").is_empty() {
        shader_warning(
            ctx,
            env.tree,
            node,
            "Tangent uses the primary UV map; named UV maps are not exported",
        );
    }
    geometry_input(ctx.graph, GeometryInput::WorldTangent)
}

fn is_linked(node: &GraphNodeIr, name: &str, env: &ScopeEnv<'_>) -> bool {
    crate::sockets::input(node, name).is_some_and(|socket| {
        env.tree
            .links
            .iter()
            .any(|l| l.to_node == node.name && l.to_socket == socket.identifier)
    })
}

/// EEVEE does not round corners: Bevel returns its `Normal` input, or the shading normal.
fn bevel(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    shader_warning(
        ctx,
        env.tree,
        node,
        "Bevel does not round corners: like EEVEE it returns its Normal input",
    );
    if is_linked(node, "Normal", env) {
        eval_socket_in(node, "Normal", 1, env, ctx, depth + 1)
    } else {
        geometry_input(ctx.graph, GeometryInput::WorldNormal)
    }
}

/// Cycles' `svm_node_light_falloff`, with the camera distance as the ray length.
fn light_falloff(
    node: &GraphNodeIr,
    output: &str,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
    depth: usize,
) -> ExprId {
    let strength = eval_socket_in(node, "Strength", 0, env, ctx, depth + 1);
    let smooth = eval_socket_in(node, "Smooth", 1, env, ctx, depth + 1);
    let position = camera_position(ctx.graph);
    let mut math = Math(ctx.graph);
    let length = math.length(position);
    let squared = math.mul(length, length);
    let strength = match output {
        "Linear" => math.mul(strength, length),
        "Constant" => math.mul(strength, squared),
        _ => strength,
    };
    let zero = math.k(0.0);
    let smooth = math.bin(ScalarBinaryOp::Maximum, smooth, zero);
    let denominator = math.add(smooth, squared);
    let factor = math.div(squared, denominator);
    math.mul(strength, factor)
}

/// The Z-up world offset of `ShaderNodeVectorDisplacement`.
pub(super) fn vector_displacement(
    node: &GraphNodeIr,
    env: &mut ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    let vector = eval_socket_in(node, "Vector", 0, env, ctx, 0);
    let midlevel = eval_socket_in(node, "Midlevel", 1, env, ctx, 0);
    let scale = eval_socket_in(node, "Scale", 2, env, ctx, 0);
    let middle = ctx.graph.push(ExprNode::SplatVec3(midlevel));
    let mut math = Math(ctx.graph);
    let centered = math.vsub(vector, middle);
    let offset = math.scale(centered, scale);
    match property(node, "space", "TANGENT") {
        "WORLD" => offset,
        "OBJECT" => object_to_world(math.0, offset),
        _ => {
            let offset = tangent_to_object(math.0, offset);
            object_to_world(math.0, offset)
        }
    }
}

fn object_to_world(graph: &mut ExprGraph, vector: ExprId) -> ExprId {
    transform(
        graph,
        vector,
        CoordinateSpace::Object,
        CoordinateSpace::World,
        TransformKind::Vector,
    )
}

/// Cycles reads a tangent-space vector as `(tangent, normal, bitangent)`.
fn tangent_to_object(graph: &mut ExprGraph, vector: ExprId) -> ExprId {
    let normal = geometry_input(graph, GeometryInput::WorldNormal);
    let normal = transform(
        graph,
        normal,
        CoordinateSpace::World,
        CoordinateSpace::Object,
        TransformKind::Normal,
    );
    let tangent = geometry_input(graph, GeometryInput::WorldTangent);
    let tangent = transform(
        graph,
        tangent,
        CoordinateSpace::World,
        CoordinateSpace::Object,
        TransformKind::Vector,
    );
    let mut math = Math(graph);
    let tangent = math.normalize(tangent);
    let bitangent = math.cross(normal, tangent);
    let bitangent = math.normalize(bitangent);
    let x = math.component(vector, 0);
    let y = math.component(vector, 1);
    let z = math.component(vector, 2);
    let along_tangent = math.scale(tangent, x);
    let along_normal = math.scale(normal, y);
    let along_bitangent = math.scale(bitangent, z);
    let sum = math.vadd(along_tangent, along_normal);
    math.vadd(sum, along_bitangent)
}

/// `ShaderNodeNewGeometry`.
pub(super) fn geometry(
    node: &GraphNodeIr,
    output: &str,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    match output {
        "Position" => geometry_input(ctx.graph, GeometryInput::WorldPosition),
        "Normal" | "True Normal" => geometry_input(ctx.graph, GeometryInput::WorldNormal),
        "Tangent" => radial_tangent(ctx.graph, "Z"),
        "Incoming" => incoming(ctx.graph),
        "Backfacing" => geometry_input(ctx.graph, GeometryInput::Backfacing),
        _ => reject(
            node,
            env,
            ctx,
            &format!("Geometry `{output}` is not available in a Bevy surface shader"),
        ),
    }
}

/// `ShaderNodeTexCoord`.
pub(super) fn texture_coordinate(
    node: &GraphNodeIr,
    output: &str,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    let instancer = node
        .properties
        .get("from_instancer")
        .is_some_and(SocketValue::as_bool);
    if instancer && matches!(output, "Generated" | "UV") {
        return ctx.graph.const_vec3([0.0; 3]);
    }
    match output {
        "Generated" => ctx.graph.push(ExprNode::GeneratedPosition),
        "Normal" => geometry_input(ctx.graph, GeometryInput::WorldNormal),
        "UV" => geometry_input(ctx.graph, GeometryInput::Uv0),
        "Reflection" => ctx.graph.push(ExprNode::TexCoordReflection),
        "Camera" => camera_position(ctx.graph),
        "Window" => {
            shader_warning(
                ctx,
                env.tree,
                node,
                "Window coordinates are not supported and read as zero",
            );
            ctx.graph.push(ExprNode::TexCoordWindow)
        }
        _ => match reference_object(node) {
            Some(name) => reference_object_position(node, &name, env, ctx),
            None => geometry_input(ctx.graph, GeometryInput::ObjectPosition),
        },
    }
}

/// The object a Texture Coordinate node's `Object` output is relative to, if one is set.
fn reference_object(node: &GraphNodeIr) -> Option<String> {
    match node.properties.get("object") {
        Some(SocketValue::Str(name)) if !name.is_empty() => Some(name.clone()),
        _ => None,
    }
}

/// Cycles' `NODE_TEXCO_OBJECT_WITH_TRANSFORM`: the world position in the space of the
/// referenced object, `inverse(object_to_world) * P`. The exporter stores the object's world
/// matrix, column-major, in the node's `object_matrix_world` property.
fn reference_object_position(
    node: &GraphNodeIr,
    name: &str,
    env: &ScopeEnv<'_>,
    ctx: &mut LowerCtx<'_>,
) -> ExprId {
    let Some(SocketValue::Mat4(columns)) = node.properties.get("object_matrix_world") else {
        return reject(
            node,
            env,
            ctx,
            &format!(
                "Texture Coordinate `Object` needs the exported transform of {name:?}; re-export the Blender asset with the current exporter"
            ),
        );
    };
    let matrix = Mat4::from_cols_array(columns);
    let inverse = matrix.inverse();
    if matrix.determinant().abs() <= f32::EPSILON || !inverse.is_finite() {
        return reject(
            node,
            env,
            ctx,
            &format!("Texture Coordinate reference object {name:?} has a singular transform"),
        );
    }
    let position = geometry_input(ctx.graph, GeometryInput::WorldPosition);
    let rows = inverse.transpose();
    let mut axes = [ExprId(0); 3];
    for (axis, slot) in axes.iter_mut().enumerate() {
        let row = rows.col(axis);
        let weights = ctx.graph.const_vec3([row.x, row.y, row.z]);
        let dot = ctx.graph.push(ExprNode::VecToScalar {
            op: VecToScalarOp::Dot,
            lhs: weights,
            rhs: position,
        });
        let offset = ctx.graph.const_f32(row.w);
        *slot = ctx.graph.binary(ScalarBinaryOp::Add, dot, offset, false);
    }
    let [x, y, z] = axes;
    ctx.graph.push(ExprNode::CombineVec3 { x, y, z })
}
