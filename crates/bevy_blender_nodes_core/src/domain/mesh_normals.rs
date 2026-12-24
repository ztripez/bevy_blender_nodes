//! Mesh normal and sharpness setters (`GeometryNodeSetMeshNormal`).

use super::{AttrColumn, GeoData};
use crate::domain::FieldCtx;
use crate::primitives::recompute_vertex_normals;
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

/// Sets per-edge and per-face sharpness (`GeometryNodeSetMeshNormal`, `SHARPNESS` mode).
#[must_use]
pub fn set_mesh_normal_sharpness(
    geo: GeoData,
    remove_custom: bool,
    edge_sharp: impl Fn(&FieldCtx<'_>, usize) -> bool,
    face_sharp: impl Fn(&FieldCtx<'_>, usize) -> bool,
) -> GeoData {
    geo.map_inline_geometry(|mut g| {
        if g.mesh_points().is_none() {
            return g;
        }
        let ne = g.points.edges.len();
        let nf = g.points.face_count();
        let g_fields = g.fields();
        let edge_vals: Vec<bool> = (0..ne).map(|e| edge_sharp(&g_fields, e)).collect();
        let g_fields = g.fields();
        let face_vals: Vec<bool> = (0..nf).map(|f| face_sharp(&g_fields, f)).collect();
        if remove_custom {
            remove_custom_normals(&mut g);
        }
        if edge_vals.iter().any(|&b| b) {
            g.points.attributes.insert(
                (AttrDomainIr::Edge, "sharp_edge".to_owned()),
                AttrColumn::Bool(edge_vals),
            );
        } else {
            g.points
                .attributes
                .remove(&(AttrDomainIr::Edge, "sharp_edge".to_owned()));
        }
        g.points
            .attributes
            .remove(&(AttrDomainIr::Face, "sharp_face".to_owned()));
        g.points.face_smooth = face_vals.into_iter().map(|s| !s).collect();
        recompute_vertex_normals(&mut g.points);
        g
    })
}

/// Stores free custom normals on `domain` (`GeometryNodeSetMeshNormal`, `FREE` mode).
#[must_use]
pub fn set_mesh_normal_free(
    geo: GeoData,
    domain: AttrDomainIr,
    custom_normal: impl Fn(&FieldCtx<'_>, AttrDomainIr, usize) -> Vec3,
) -> GeoData {
    geo.map_inline_geometry(|mut g| {
        if g.mesh_points().is_none() {
            return g;
        }
        let n = g.points.domain_len(domain);
        let g_fields = g.fields();
        let vals: Vec<Vec3> = (0..n)
            .map(|i| custom_normal(&g_fields, domain, i))
            .collect();
        remove_custom_normals(&mut g);
        g.points
            .attributes
            .insert((domain, "custom_normal".to_owned()), AttrColumn::Vec3(vals));
        g
    })
}

/// Stores corner-domain custom normals (`GeometryNodeSetMeshNormal`, `TANGENT_SPACE` mode).
#[must_use]
pub fn set_mesh_normal_tangent_space(
    geo: GeoData,
    custom_normal: impl Fn(&FieldCtx<'_>, AttrDomainIr, usize) -> Vec3,
) -> GeoData {
    geo.map_inline_geometry(|mut g| {
        if g.mesh_points().is_none() {
            return g;
        }
        let n = g.points.face_corners.len();
        let g_fields = g.fields();
        let vals: Vec<Vec3> = (0..n)
            .map(|i| custom_normal(&g_fields, AttrDomainIr::Corner, i).normalize_or_zero())
            .collect();
        remove_custom_normals(&mut g);
        g.points.attributes.insert(
            (AttrDomainIr::Corner, "custom_normal".to_owned()),
            AttrColumn::Vec3(vals),
        );
        g
    })
}

fn remove_custom_normals(geo: &mut GeoData) {
    for dom in [
        AttrDomainIr::Point,
        AttrDomainIr::Face,
        AttrDomainIr::Corner,
    ] {
        geo.points
            .attributes
            .remove(&(dom, "custom_normal".to_owned()));
    }
}
