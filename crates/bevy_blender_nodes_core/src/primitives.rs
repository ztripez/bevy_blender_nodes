//! Procedural polygon mesh primitives (`Cube`, `Grid`, `Cylinder`, `Cone`, `UVSphere`,
//! `IcoSphere`, `Circle`, `Line`), face extrusion, subdivision, element scaling, merging,
//! material assignment, and triangulation into Bevy Y-up coordinate space.

use crate::{
    blender_dir_to_bevy, blender_pos_to_bevy,
    domain::{AttrColumn, GeoData, PointTable},
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Output coordinate convention when triangulating procedural geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CoordSpace {
    /// Bevy and glTF right-handed Y-up space `(x, z, -y)`.
    #[default]
    BevyYUp,
    /// Blender authoring right-handed Z-up space `(x, y, z)`.
    AuthoringZUp,
}

/// Fill topology for `GeometryNodeMeshCircle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CircleFillType {
    /// Perimeter edge ring only (`NONE`).
    #[default]
    None,
    /// Single N-gon face (`NGON`).
    Ngon,
    /// Triangles radiating from a central vertex (`TRIANGLE_FAN`).
    TriangleFan,
}

impl CircleFillType {
    /// Parses a Blender `GeometryNodeMeshCircle.fill_type` string.
    pub fn from_blender_str(s: &str) -> Self {
        match s {
            "NGON" => Self::Ngon,
            "TRIANGLE_FAN" => Self::TriangleFan,
            _ => Self::None,
        }
    }
}

/// Triangulated mesh sub-part of one material, ready for direct upload to Bevy `Mesh`.
#[derive(Debug, Clone)]
pub struct TriangulatedMeshPart {
    /// Index into the project's materials, taken from the slot of the faces. `0` stands for none.
    pub material_index: u16,
    /// Vertex positions in the requested [`CoordSpace`].
    pub positions: Vec<[f32; 3]>,
    /// Unit vertex normals in the requested [`CoordSpace`].
    pub normals: Vec<[f32; 3]>,
    /// Primary UV0 coordinates (top-down V when [`CoordSpace::BevyYUp`]).
    pub uvs: Vec<[f32; 2]>,
    /// Orthogonal vertex tangents `[tx, ty, tz, sign]`, or empty when the material
    /// explicitly opts out via [`GeoData::triangulate_with_tangent_mask`].
    pub tangents: Vec<[f32; 4]>,
    /// Named custom vertex attributes interpolated onto triangulated corners (`Float32x3`).
    pub custom_vec3_attrs: BTreeMap<String, Vec<[f32; 3]>>,
    /// Triangle index buffer.
    pub indices: Vec<u32>,
}

/// Preserve authored edges and append missing polygon boundaries in traversal order.
pub(crate) fn complete_edges(pt: &mut PointTable) {
    let mut seen: std::collections::BTreeSet<_> = pt
        .edges
        .iter()
        .map(|&[a, b]| (a.min(b), a.max(b)))
        .collect();
    for span in pt.face_offsets.windows(2) {
        let face = &pt.face_corners[span[0] as usize..span[1] as usize];
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            if a != b && seen.insert((a.min(b), a.max(b))) {
                pt.edges.push([a, b]);
            }
        }
    }
}

pub(crate) fn finish_mesh_geo(mut pt: PointTable) -> GeoData {
    complete_edges(&mut pt);
    pt.ensure_default_slot();
    let fc = pt.face_count();
    if pt.face_materials.len() != fc {
        pt.face_materials.resize(fc, 0);
    }
    if pt.face_smooth.len() != fc {
        pt.face_smooth.resize(fc, false);
    }
    recompute_vertex_normals(&mut pt);
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

/// Builds a subdivided box (`GeometryNodeMeshCube`) centered at the origin.
pub fn mesh_cube(size: Vec3, vx: u32, vy: u32, vz: u32) -> GeoData {
    crate::domain::mesh_ops::mesh_cube_with_attrs(size, vx, vy, vz, None)
}

/// Builds a subdivided planar XY grid (`GeometryNodeMeshGrid`) with `+Z` normal.
pub fn mesh_grid(size_x: f32, size_y: f32, vertices_x: u32, vertices_y: u32) -> GeoData {
    crate::domain::mesh_ops::mesh_grid_with_attrs(size_x, size_y, vertices_x, vertices_y, None)
}

/// Builds a cylinder along `+Z` (`GeometryNodeMeshCylinder`).
pub fn mesh_cylinder(vertices: u32, side_segments: u32, radius: f32, depth: f32) -> GeoData {
    crate::domain::mesh_ops::mesh_cone_with_attrs(
        vertices,
        side_segments,
        1,
        radius,
        radius,
        depth,
        CircleFillType::Ngon,
        false,
        &crate::domain::mesh_ops::ConeAttrNames::default(),
    )
}

/// Builds a tapered cone or frustum along `+Z` (`GeometryNodeMeshCone`).
pub fn mesh_cone(
    vertices: u32,
    side_segments: u32,
    radius_top: f32,
    radius_bottom: f32,
    depth: f32,
) -> GeoData {
    crate::domain::mesh_ops::mesh_cone_with_attrs(
        vertices,
        side_segments,
        1,
        radius_top,
        radius_bottom,
        depth,
        CircleFillType::Ngon,
        true,
        &crate::domain::mesh_ops::ConeAttrNames::default(),
    )
}

/// Builds a UV sphere (`GeometryNodeMeshUVSphere`).
pub fn mesh_uv_sphere(segments: u32, rings: u32, radius: f32) -> GeoData {
    crate::domain::mesh_ops::mesh_uv_sphere_with_attrs(segments, rings, radius, None)
}

/// Builds a subdivided icosahedral sphere (`GeometryNodeMeshIcoSphere`).
pub fn mesh_ico_sphere(radius: f32, subdivisions: u32) -> GeoData {
    crate::domain::mesh_ops::mesh_ico_sphere_with_attrs(radius, subdivisions.max(1), None)
}

/// Builds a planar XY circle mesh (`GeometryNodeMeshCircle`).
pub fn mesh_circle(vertices: u32, radius: f32, fill: CircleFillType) -> GeoData {
    crate::domain::mesh_ops::mesh_circle_exact(vertices, radius, fill)
}

/// Builds a 1D edge-chain mesh line (`GeometryNodeMeshLine`).
pub fn mesh_line(count: u32, start: Vec3, step_offset: Vec3) -> GeoData {
    let n = count.max(1);
    let mut pt = PointTable::default();
    pt.ensure_default_slot();
    for i in 0..n {
        pt.positions.push(start + step_offset * (i as f32));
        pt.normals.push(Vec3::Z);
        if i + 1 < n {
            pt.edges.push([i, i + 1]);
        }
    }
    GeoData {
        points: pt,
        ..GeoData::default()
    }
}

/// Extrudes selected polygon faces individually (`GeometryNodeExtrudeMesh`), returning
/// `(extruded_geo, top_face_mask, side_face_mask)`.
pub fn extrude_faces<FSel>(
    geo: GeoData,
    select_face: FSel,
    offset_scale: f32,
) -> (GeoData, Vec<bool>, Vec<bool>)
where
    FSel: Fn(usize, Vec3) -> bool,
{
    extrude_faces_with_offset(geo, select_face, |_, normal| normal * offset_scale)
}

/// Extrudes each selected face by its evaluated displacement vector.
pub fn extrude_faces_with_offset(
    mut geo: GeoData,
    select_face: impl Fn(usize, Vec3) -> bool,
    offset: impl Fn(usize, Vec3) -> Vec3,
) -> (GeoData, Vec<bool>, Vec<bool>) {
    let pt = &mut geo.points;
    let orig_fc = pt.face_count();
    if orig_fc == 0 {
        return (geo, Vec::new(), Vec::new());
    }
    let orig_vc = pt.positions.len();
    let mut vert_src: Vec<usize> = (0..orig_vc).collect();
    let mut face_src = Vec::new();
    let mut corner_src = Vec::new();
    let mut new_offsets = vec![0u32];
    let mut new_corners = Vec::new();
    let mut new_uvs = Vec::new();
    let mut new_mats = Vec::new();
    let mut new_smooth = Vec::new();
    let mut top_mask = Vec::new();
    let mut side_mask = Vec::new();
    let mut sides = ExtrudeSideBuf::default();

    for f in 0..orig_fc {
        let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
        let corners = pt.face_corners[s..e].to_vec();
        if corners.len() < 3 {
            continue;
        }
        let n = polygon_normal(&pt.positions, &corners);
        let mat = pt.face_materials.get(f).copied().unwrap_or(0);
        let sm = pt.face_smooth.get(f).copied().unwrap_or(false);
        if !select_face(f, n) {
            new_corners.extend_from_slice(&corners);
            new_offsets.push(new_corners.len() as u32);
            for k in 0..corners.len() {
                new_uvs.push(pt.corner_uvs.get(s + k).copied().unwrap_or([0.0, 0.0]));
                corner_src.push(s + k);
            }
            new_mats.push(mat);
            new_smooth.push(sm);
            top_mask.push(false);
            side_mask.push(false);
            face_src.push(f);
            continue;
        }
        let base_new = pt.positions.len() as u32;
        let displacement = offset(f, n);
        for &c in &corners {
            pt.positions.push(pt.positions[c as usize] + displacement);
            vert_src.push(c as usize);
        }
        for k in 0..corners.len() {
            new_corners.push(base_new + k as u32);
            new_uvs.push(pt.corner_uvs.get(s + k).copied().unwrap_or([0.0, 0.0]));
            corner_src.push(s + k);
        }
        new_offsets.push(new_corners.len() as u32);
        new_mats.push(mat);
        new_smooth.push(sm);
        top_mask.push(true);
        side_mask.push(false);
        face_src.push(f);
        sides.push_face(pt, &corners, s, base_new, f);
    }
    sides.append_into(
        &mut new_corners,
        &mut new_offsets,
        &mut new_uvs,
        &mut corner_src,
        &mut new_mats,
        &mut new_smooth,
        &mut top_mask,
        &mut side_mask,
        &mut face_src,
    );

    let old_edge_count = pt.edges.len();
    pt.face_offsets = new_offsets;
    pt.face_corners = new_corners;
    pt.corner_uvs = new_uvs;
    pt.face_materials = new_mats;
    pt.face_smooth = new_smooth;
    complete_edges(pt);
    propagate_extrude_attributes(pt, &vert_src, &face_src, &corner_src, old_edge_count);
    recompute_vertex_normals(pt);
    let geo = geo
        .store_attribute_on(
            AttrDomainIr::Face,
            "_extrude_top",
            AttrColumn::Bool(top_mask.clone()),
        )
        .store_attribute_on(
            AttrDomainIr::Face,
            "_extrude_side",
            AttrColumn::Bool(side_mask.clone()),
        );
    (geo, top_mask, side_mask)
}

fn propagate_extrude_attributes(
    pt: &mut PointTable,
    vert_src: &[usize],
    face_src: &[usize],
    corner_src: &[usize],
    old_edge_count: usize,
) {
    let new_edge_count = pt.edges.len();
    for ((dom, _), col) in &mut pt.attributes {
        match dom {
            AttrDomainIr::Point => *col = col.gather(vert_src),
            AttrDomainIr::Face => *col = col.gather(face_src),
            AttrDomainIr::Corner => *col = col.gather(corner_src),
            AttrDomainIr::Edge => {
                if new_edge_count > old_edge_count {
                    let zeros = col.zeros_like(new_edge_count - old_edge_count);
                    col.extend_from(&zeros, new_edge_count - old_edge_count);
                } else {
                    let keep_idx: Vec<usize> = (0..new_edge_count).collect();
                    *col = col.gather(&keep_idx);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct ExtrudeSideBuf {
    offsets_rel: Vec<u32>,
    corners: Vec<u32>,
    uvs: Vec<[f32; 2]>,
    corner_src: Vec<usize>,
    mats: Vec<u16>,
    smooth: Vec<bool>,
    face_src: Vec<usize>,
}

impl ExtrudeSideBuf {
    fn push_face(&mut self, pt: &PointTable, corners: &[u32], s: usize, base_new: u32, f: usize) {
        let mat = pt.face_materials.get(f).copied().unwrap_or(0);
        let sm = pt.face_smooth.get(f).copied().unwrap_or(false);
        for k in 0..corners.len() {
            let kn = (k + 1) % corners.len();
            let uv_k = pt.corner_uvs.get(s + k).copied().unwrap_or([0.0, 0.0]);
            let uv_kn = pt.corner_uvs.get(s + kn).copied().unwrap_or([0.0, 0.0]);
            self.corners.extend_from_slice(&[
                corners[k],
                corners[kn],
                base_new + kn as u32,
                base_new + k as u32,
            ]);
            self.offsets_rel.push(4u32);
            self.uvs.extend_from_slice(&[uv_k, uv_kn, uv_kn, uv_k]);
            self.corner_src
                .extend_from_slice(&[s + k, s + kn, s + kn, s + k]);
            self.mats.push(mat);
            self.smooth.push(sm);
            self.face_src.push(f);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn append_into(
        self,
        new_corners: &mut Vec<u32>,
        new_offsets: &mut Vec<u32>,
        new_uvs: &mut Vec<[f32; 2]>,
        corner_src: &mut Vec<usize>,
        new_mats: &mut Vec<u16>,
        new_smooth: &mut Vec<bool>,
        top_mask: &mut Vec<bool>,
        side_mask: &mut Vec<bool>,
        face_src: &mut Vec<usize>,
    ) {
        new_corners.extend_from_slice(&self.corners);
        for len in &self.offsets_rel {
            let prev = new_offsets.last().copied().unwrap_or(0);
            new_offsets.push(prev + len);
        }
        new_uvs.extend_from_slice(&self.uvs);
        corner_src.extend_from_slice(&self.corner_src);
        new_mats.extend_from_slice(&self.mats);
        new_smooth.extend_from_slice(&self.smooth);
        top_mask.resize(top_mask.len() + self.offsets_rel.len(), false);
        side_mask.resize(side_mask.len() + self.offsets_rel.len(), true);
        face_src.extend_from_slice(&self.face_src);
    }
}

/// Scales selected faces uniformly about their island centers (`GeometryNodeScaleElements`).
#[must_use]
pub fn scale_elements_faces<FSel, FScale>(
    geo: GeoData,
    select_face: FSel,
    scale_fn: FScale,
) -> GeoData
where
    FSel: Fn(usize) -> bool,
    FScale: Fn(usize) -> f32,
{
    crate::scale_elements::scale_elements(
        geo,
        crate::scale_elements::ScaleElementsDomain::Face,
        select_face,
        scale_fn,
        |_| None,
        |_| None,
    )
}

/// Uniformly quad-subdivides every polygon face `level` times (`GeometryNodeSubdivideMesh`).
#[must_use]
pub fn subdivide_mesh(mut geo: GeoData, level: u32) -> GeoData {
    for _ in 0..level.min(6) {
        let pt = &mut geo.points;
        let fc = pt.face_count();
        if fc == 0 {
            break;
        }
        let mut edge_mid: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        let mut next_offsets = vec![0u32];
        let mut next_corners = Vec::new();
        let mut next_uvs = Vec::new();
        let mut next_mats = Vec::new();
        let mut next_smooth = Vec::new();

        for f in 0..fc {
            let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
            let corners = pt.face_corners[s..e].to_vec();
            if corners.len() < 3 {
                continue;
            }
            let uvs: Vec<[f32; 2]> = (0..corners.len())
                .map(|k| pt.corner_uvs.get(s + k).copied().unwrap_or([0.0, 0.0]))
                .collect();
            let center_p: Vec3 = corners
                .iter()
                .map(|&vi| pt.positions[vi as usize])
                .sum::<Vec3>()
                / (corners.len() as f32);
            let center_uv = [
                uvs.iter().map(|u| u[0]).sum::<f32>() / (uvs.len() as f32),
                uvs.iter().map(|u| u[1]).sum::<f32>() / (uvs.len() as f32),
            ];
            let center_vi = pt.positions.len() as u32;
            pt.positions.push(center_p);

            let mids: Vec<(u32, [f32; 2])> = (0..corners.len())
                .map(|k| {
                    let (a, b) = (corners[k], corners[(k + 1) % corners.len()]);
                    let key = if a < b { (a, b) } else { (b, a) };
                    let mvi = *edge_mid.entry(key).or_insert_with(|| {
                        let mp = (pt.positions[a as usize] + pt.positions[b as usize]) * 0.5;
                        pt.positions.push(mp);
                        (pt.positions.len() - 1) as u32
                    });
                    let muv = [
                        f32::midpoint(uvs[k][0], uvs[(k + 1) % uvs.len()][0]),
                        f32::midpoint(uvs[k][1], uvs[(k + 1) % uvs.len()][1]),
                    ];
                    (mvi, muv)
                })
                .collect();

            let mat = pt.face_materials.get(f).copied().unwrap_or(0);
            let sm = pt.face_smooth.get(f).copied().unwrap_or(false);
            for k in 0..corners.len() {
                let prev = (k + corners.len() - 1) % corners.len();
                next_corners.extend_from_slice(&[corners[k], mids[k].0, center_vi, mids[prev].0]);
                next_uvs.extend_from_slice(&[uvs[k], mids[k].1, center_uv, mids[prev].1]);
                next_offsets.push(next_corners.len() as u32);
                next_mats.push(mat);
                next_smooth.push(sm);
            }
        }
        pt.face_offsets = next_offsets;
        pt.face_corners = next_corners;
        pt.corner_uvs = next_uvs;
        pt.face_materials = next_mats;
        pt.face_smooth = next_smooth;
        recompute_vertex_normals(pt);
    }
    geo
}

/// Reverses winding order on selected faces (`GeometryNodeFlipFaces`).
#[must_use]
pub fn flip_faces<FSel>(mut geo: GeoData, select_face: FSel) -> GeoData
where
    FSel: Fn(usize) -> bool,
{
    let pt = &mut geo.points;
    // Blender `mesh_flip_faces`: each selected face keeps its first corner and reverses the
    // rest, and every corner attribute follows its corner.
    let mut src: Vec<usize> = (0..pt.face_corners.len()).collect();
    for f in 0..pt.face_count() {
        if select_face(f) {
            let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
            src[(s + 1).min(e)..e].reverse();
        }
    }
    pt.face_corners = src.iter().map(|&c| pt.face_corners[c]).collect();
    if pt.corner_uvs.len() == src.len() {
        pt.corner_uvs = src.iter().map(|&c| pt.corner_uvs[c]).collect();
    }
    for ((dom, _), col) in &mut pt.attributes {
        if *dom == AttrDomainIr::Corner && col.len() == src.len() {
            *col = crate::domain::mesh_topology::gather_column(col, &src);
        }
    }
    recompute_vertex_normals(pt);
    geo
}

/// Welds vertices within `distance` meters (`GeometryNodeMergeByDistance`).
#[must_use]
pub fn merge_by_distance(mut geo: GeoData, distance: f32) -> GeoData {
    let cell = distance.max(1e-7);
    let pt = &mut geo.points;
    let mut grid: BTreeMap<(i64, i64, i64), u32> = BTreeMap::new();
    let mut new_pos = Vec::new();
    let mut keep_orig = vec![false; pt.positions.len()];
    let mut remap = Vec::with_capacity(pt.positions.len());

    for (orig_i, &p) in pt.positions.iter().enumerate() {
        let key = (
            (p.x / cell).round() as i64,
            (p.y / cell).round() as i64,
            (p.z / cell).round() as i64,
        );
        let idx = *grid.entry(key).or_insert_with(|| {
            new_pos.push(p);
            keep_orig[orig_i] = true;
            (new_pos.len() - 1) as u32
        });
        remap.push(idx);
    }
    pt.positions = new_pos;
    for ((dom, _), col) in &mut pt.attributes {
        if *dom == AttrDomainIr::Point {
            *col = col.filter_keep(&keep_orig);
        }
    }
    for c in &mut pt.face_corners {
        *c = remap[*c as usize];
    }
    for e in &mut pt.edges {
        e[0] = remap[e[0] as usize];
        e[1] = remap[e[1] as usize];
    }
    recompute_vertex_normals(pt);
    geo
}

/// Sets per-face smooth shading (`GeometryNodeSetShadeSmooth`).
#[must_use]
pub fn set_shade_smooth<FSel, FSmooth>(
    mut geo: GeoData,
    select_face: FSel,
    smooth_fn: FSmooth,
) -> GeoData
where
    FSel: Fn(usize) -> bool,
    FSmooth: Fn(usize) -> bool,
{
    let fc = geo.points.face_count();
    geo.points.face_smooth.resize(fc, false);
    for (f, dst) in geo.points.face_smooth.iter_mut().enumerate().take(fc) {
        if select_face(f) {
            *dst = smooth_fn(f);
        }
    }
    let sharp = (AttrDomainIr::Face, "sharp_face".to_owned());
    if let Some(stored) = geo.points.attributes.get_mut(&sharp) {
        *stored = AttrColumn::Bool(geo.points.face_smooth.iter().map(|&s| !s).collect());
    }
    recompute_vertex_normals(&mut geo.points);
    geo
}

/// Sets the slot number of faces (`GeometryNodeSetMaterialIndex`).
#[must_use]
pub fn set_material_index<FSel, FMat>(mut geo: GeoData, select_face: FSel, mat_fn: FMat) -> GeoData
where
    FSel: Fn(usize) -> bool,
    FMat: Fn(usize) -> u16,
{
    let fc = geo.points.face_count();
    geo.points.face_materials.resize(fc, 0);
    for (f, dst) in geo.points.face_materials.iter_mut().enumerate().take(fc) {
        if select_face(f) {
            *dst = mat_fn(f);
        }
    }
    geo
}

/// Computes Newell polygon normal for `corners` into `positions`.
pub fn polygon_normal(positions: &[Vec3], corners: &[u32]) -> Vec3 {
    let Some((&first, rest)) = corners.split_first() else {
        return Vec3::ZERO;
    };
    let mut n = Vec3::ZERO;
    let mut p0 = positions[first as usize];
    for &corner in rest.iter().chain([&first]) {
        let p1 = positions[corner as usize];
        n.x += (p0.y - p1.y) * (p0.z + p1.z);
        n.y += (p0.z - p1.z) * (p0.x + p1.x);
        n.z += (p0.x - p1.x) * (p0.y + p1.y);
        p0 = p1;
    }
    n.normalize_or_zero()
}

/// Recomputes area-weighted vertex normals across all faces in `pt`.
pub fn recompute_vertex_normals(pt: &mut PointTable) {
    let mut normals = std::mem::take(&mut pt.normals);
    normals.clear();
    append_vertex_normals(
        &pt.positions,
        &pt.face_offsets,
        &pt.face_corners,
        &mut normals,
    );
    pt.normals = normals;
}

/// Appends the area-weighted vertex normals of the mesh with these positions and faces.
pub(crate) fn append_vertex_normals(
    positions: &[Vec3],
    face_offsets: &[u32],
    face_corners: &[u32],
    normals: &mut Vec<Vec3>,
) {
    let start = normals.len();
    normals.resize(start + positions.len(), Vec3::ZERO);
    let normals = &mut normals[start..];
    for span in face_offsets.windows(2) {
        let corners = &face_corners[span[0] as usize..span[1] as usize];
        let face_normal = polygon_normal(positions, corners);
        for &c in corners {
            normals[c as usize] += face_normal;
        }
    }
    for n in normals {
        *n = if n.length_squared() > 1e-16 {
            n.normalize()
        } else {
            Vec3::Z
        };
    }
}

fn ortho_tangent(n: Vec3) -> [f32; 4] {
    let ref_v = if n.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
    let t = ref_v.cross(n).normalize_or_zero();
    [t.x, t.y, t.z, 1.0]
}

struct UvTriangles<'a> {
    part: &'a mut TriangulatedMeshPart,
    triangles: Vec<[u32; 3]>,
    coord_space: CoordSpace,
}

impl bevy_mikktspace::Geometry for UvTriangles<'_> {
    fn num_faces(&self) -> usize {
        self.triangles.len()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, face: usize, vertex: usize) -> [f32; 3] {
        self.part.positions[self.triangles[face][vertex] as usize]
    }
    fn normal(&self, face: usize, vertex: usize) -> [f32; 3] {
        self.part.normals[self.triangles[face][vertex] as usize]
    }
    fn tex_coord(&self, face: usize, vertex: usize) -> [f32; 2] {
        let [u, v] = self.part.uvs[self.triangles[face][vertex] as usize];
        // Normal maps are authored in Blender's UV frame, including on mirrored islands.
        match self.coord_space {
            CoordSpace::AuthoringZUp => [u, v],
            CoordSpace::BevyYUp => [u, 1.0 - v],
        }
    }
    fn set_tangent(
        &mut self,
        tangent: Option<bevy_mikktspace::TangentSpace>,
        face: usize,
        vertex: usize,
    ) {
        if let Some(tangent) = tangent {
            self.part.tangents[self.triangles[face][vertex] as usize] = tangent.tangent_encoded();
        }
    }
}

fn generate_uv_tangents(part: &mut TriangulatedMeshPart, coord_space: CoordSpace) {
    let triangles: Vec<_> = part
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .copied()
        .filter(|tri| {
            let [a, b, c] = tri.map(|i| Vec2::from_array(part.uvs[i as usize]));
            (b - a).perp_dot(c - a).abs() > f32::MIN_POSITIVE
        })
        .collect();
    if !triangles.is_empty() {
        // Any unmapped or degenerate corner retains its orthogonal fallback.
        let _ = bevy_mikktspace::generate_tangents(&mut UvTriangles {
            part,
            triangles,
            coord_space,
        });
    }
}

// Match PointTable::attr_on_domain(Corner): exact corner values override point data,
// and names from unsupported source domains retain the original zero-filled stream.
fn corner_sources(pt: &PointTable) -> BTreeMap<&str, Option<(AttrDomainIr, &AttrColumn)>> {
    let mut sources = BTreeMap::new();
    for ((domain, name), column) in &pt.attributes {
        if matches!(name.as_str(), "_extrude_top" | "_extrude_side") {
            continue;
        }
        let source = sources.entry(name.as_str()).or_insert(None);
        if *domain == AttrDomainIr::Corner || (*domain == AttrDomainIr::Point && source.is_none()) {
            *source = Some((*domain, column));
        }
    }
    sources
}

impl GeoData {
    /// Fan-triangulates all polygon faces partitioned by material, transforming positions,
    /// smooth/flat normals, tangents, UVs, and named attributes into `coord_space`.
    pub fn triangulate_by_material(&self, coord_space: CoordSpace) -> Vec<TriangulatedMeshPart> {
        self.triangulate_with_tangent_mask(coord_space, &[])
    }

    /// As [`Self::triangulate_by_material`], with optional per-material tangent generation.
    ///
    /// A `false` entry at a material index omits the tangent stream for that part. Missing
    /// entries retain MikkTSpace generation, including the fallback for degenerate UVs.
    /// Use this when the shader's vertex requirements are known before mesh construction.
    pub fn triangulate_with_tangent_mask(
        &self,
        coord_space: CoordSpace,
        tangent_mask: &[bool],
    ) -> Vec<TriangulatedMeshPart> {
        let mut by_material: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
        for (f, span) in self.points.face_offsets.windows(2).enumerate() {
            if span[1] - span[0] >= 3 {
                let material = self.points.face_material(f);
                by_material.entry(material).or_default().push(f);
            }
        }
        let attributes = corner_sources(&self.points);
        by_material
            .into_iter()
            .map(|(material, faces)| {
                let mut part =
                    triangulate_faces(&self.points, material, &faces, &attributes, coord_space);
                if tangent_mask
                    .get(usize::from(material))
                    .copied()
                    .unwrap_or(true)
                {
                    part.tangents = part
                        .normals
                        .iter()
                        .map(|&n| ortho_tangent(n.into()))
                        .collect();
                    generate_uv_tangents(&mut part, coord_space);
                }
                part
            })
            .collect()
    }
}

/// Copies the corners of `faces`, one stream at a time, and fans each face into triangles.
fn triangulate_faces(
    pt: &PointTable,
    material_index: u16,
    faces: &[usize],
    attributes: &BTreeMap<&str, Option<(AttrDomainIr, &AttrColumn)>>,
    coord_space: CoordSpace,
) -> TriangulatedMeshPart {
    let map_pos = |v: Vec3| match coord_space {
        CoordSpace::BevyYUp => blender_pos_to_bevy(v),
        CoordSpace::AuthoringZUp => v,
    };
    let map_dir = |v: Vec3| match coord_space {
        CoordSpace::BevyYUp => blender_dir_to_bevy(v),
        CoordSpace::AuthoringZUp => v,
    };
    let span = |f: usize| pt.face_offsets[f] as usize..pt.face_offsets[f + 1] as usize;
    let mut corners: Vec<usize> = Vec::with_capacity(faces.iter().map(|&f| span(f).len()).sum());
    corners.extend(faces.iter().flat_map(|&f| span(f)));
    let count = corners.len();
    let points = || corners.iter().map(|&c| pt.face_corners[c] as usize);

    let mut normals = Vec::with_capacity(count);
    let mut indices = Vec::with_capacity(3 * (count - 2 * faces.len()));
    for &f in faces {
        let face = &pt.face_corners[span(f)];
        let base = normals.len() as u32;
        if pt.face_smooth.get(f).copied().unwrap_or(false) {
            normals.extend(face.iter().map(|&point| {
                let normal = pt.normals.get(point as usize).copied().unwrap_or(Vec3::Z);
                map_dir(normal).normalize_or_zero().to_array()
            }));
        } else {
            let normal = map_dir(polygon_normal(&pt.positions, face)).normalize_or_zero();
            normals.resize(normals.len() + face.len(), normal.to_array());
        }
        for k in 1..(face.len() as u32 - 1) {
            indices.extend_from_slice(&[base, base + k, base + k + 1]);
        }
    }
    TriangulatedMeshPart {
        material_index,
        positions: points()
            .map(|point| map_pos(pt.positions[point]).to_array())
            .collect(),
        normals,
        uvs: corners
            .iter()
            .map(|&c| {
                let [u, v] = pt.corner_uvs.get(c).copied().unwrap_or([0.0, 0.0]);
                match coord_space {
                    CoordSpace::BevyYUp => [u, 1.0 - v],
                    CoordSpace::AuthoringZUp => [u, v],
                }
            })
            .collect(),
        tangents: Vec::new(),
        custom_vec3_attrs: attributes
            .iter()
            .map(|(name, source)| {
                let mut values = Vec::with_capacity(count);
                match source {
                    Some((AttrDomainIr::Corner, column)) => {
                        column.extend_vec3s(corners.iter().copied(), &mut values);
                    }
                    Some((AttrDomainIr::Point, column)) => {
                        column.extend_vec3s(points(), &mut values);
                    }
                    _ => values.resize(count, [0.; 3]),
                }
                ((*name).to_owned(), values)
            })
            .collect(),
        indices,
    }
}

#[cfg(test)]
mod flip_tests {
    use super::*;
    use crate::domain::AttributeMap;

    /// Blender 5.2 `mesh_flip_faces`: a flipped face keeps its first corner and reverses the
    /// rest, and corner attributes and UVs move with their corners; unselected faces are kept.
    #[test]
    fn flip_keeps_the_first_corner_and_moves_corner_data() {
        let mut pt = PointTable {
            positions: vec![
                Vec3::ZERO,
                Vec3::X,
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::Y,
                Vec3::new(2.0, 0.0, 0.0),
            ],
            normals: vec![Vec3::Z; 5],
            edges: vec![[0, 1], [1, 2], [2, 3], [3, 0], [1, 4], [4, 2]],
            face_offsets: vec![0, 4, 7],
            face_corners: vec![0, 1, 2, 3, 1, 4, 2],
            corner_uvs: (0..7).map(|c| [c as f32, 0.0]).collect(),
            face_materials: vec![0; 2],
            face_smooth: vec![false; 2],
            ..PointTable::default()
        };
        pt.attributes.insert(
            (AttrDomainIr::Corner, "c".to_string()),
            AttrColumn::Int((10..17).collect()),
        );
        let geo = GeoData {
            points: pt,
            ..GeoData::default()
        };
        let out = flip_faces(geo, |f| f == 0).points;
        assert_eq!(out.face_corners, [0, 3, 2, 1, 1, 4, 2]);
        let us: Vec<f32> = out.corner_uvs.iter().map(|uv| uv[0]).collect();
        assert_eq!(us, [0.0, 3.0, 2.0, 1.0, 4.0, 5.0, 6.0]);
        assert!(matches!(
            out.attributes.column(AttrDomainIr::Corner, "c"),
            Some(AttrColumn::Int(v)) if v == &[10, 13, 12, 11, 14, 15, 16]
        ));
    }
}
