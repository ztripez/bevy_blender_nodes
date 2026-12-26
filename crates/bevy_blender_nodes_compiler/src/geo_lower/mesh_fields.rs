//! Mesh input sockets have distinct domains and result types.
use super::{
    AttrStorageType as T, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, TreeScope, eval_geo_socket_in,
};
use bevy_blender_nodes_core::domain::MeshField as M;

pub(super) fn lower(
    node: &GraphNodeIr,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let (field, ty) = match (node.bl_idname.as_str(), output) {
        ("GeometryNodeInputMaterialIndex", _) => (M::MaterialIndex, T::Int),
        ("GeometryNodeMaterialSelection", _) => {
            // Validated in `options::validate`; an unknown material selects nothing.
            let name = super::fields_attrs::datablock_name(scope.tree, node, "Material")
                .unwrap_or_default();
            let material = ctx
                .project
                .materials
                .iter()
                .position(|m| m.name == name)
                .map_or(-1, |i| i as i32);
            (M::MaterialSelection(material), T::Bool)
        }
        ("GeometryNodeInputShadeSmooth", _) => (M::FaceSmooth, T::Bool),
        ("GeometryNodeInputEdgeSmooth", _) => (M::EdgeSmooth, T::Bool),
        ("GeometryNodeInputMeshFaceArea", _) => (M::FaceArea, T::Float),
        ("GeometryNodeInputMeshFaceIsPlanar", _) => (M::Planar, T::Bool),
        ("GeometryNodeInputMeshVertexNeighbors", "Vertex Count") => (M::VertexEdges, T::Int),
        ("GeometryNodeInputMeshVertexNeighbors", "Face Count") => (M::VertexFaces, T::Int),
        ("GeometryNodeInputMeshEdgeNeighbors", "Face Count") => (M::EdgeFaces, T::Int),
        ("GeometryNodeInputMeshEdgeVertices", "Vertex Index 1" | "Vertex Index 2") => {
            (M::EdgeVertex(output.ends_with('2')), T::Int)
        }
        ("GeometryNodeInputMeshEdgeVertices", "Position 1" | "Position 2") => {
            (M::EdgePosition(output.ends_with('2')), T::Vec3)
        }
        ("GeometryNodeInputMeshEdgeAngle", "Signed Angle" | "Unsigned Angle") => {
            (M::EdgeAngle(output == "Signed Angle"), T::Float)
        }
        ("GeometryNodeInputMeshFaceNeighbors", "Vertex Count") => (M::FaceSize, T::Int),
        ("GeometryNodeInputMeshFaceNeighbors", "Face Count") => (M::FaceNeighbors, T::Int),
        _ => return None,
    };
    let threshold = (field == M::Planar)
        .then(|| eval_geo_socket_in(node, "Threshold", 0, scope, ctx, depth + 1));
    Some(ctx.prog.push(GeoInstr::MeshInput {
        field,
        ty,
        threshold,
    }))
}
