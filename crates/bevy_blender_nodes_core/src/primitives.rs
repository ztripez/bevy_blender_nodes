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
use std::{
    collections::BTreeMap,
    f32::consts::{PI, TAU},
};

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

/// Triangulated mesh sub-part grouped by `material_index`, ready for direct upload to Bevy `Mesh`.
#[derive(Debug, Clone)]
pub struct TriangulatedMeshPart {
    /// Material slot index (`0`-based).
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

fn finish_mesh_geo(mut pt: PointTable) -> GeoData {
    complete_edges(&mut pt);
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

fn push_quad_grid(pt: &mut PointTable, origin: Vec3, u_axis: Vec3, v_axis: Vec3, nu: u32, nv: u32) {
    let base = pt.positions.len() as u32;
    let stride = nu + 1;
    for j in 0..=nv {
        let tv = (j as f32) / (nv as f32);
        for i in 0..=nu {
            let tu = (i as f32) / (nu as f32);
            pt.positions.push(origin + u_axis * tu + v_axis * tv);
        }
    }
    if pt.face_offsets.is_empty() {
        pt.face_offsets.push(0);
    }
    for j in 0..nv {
        for i in 0..nu {
            let a = base + j * stride + i;
            let b = a + 1;
            let c = b + stride;
            let d = a + stride;
            pt.face_corners.extend_from_slice(&[a, b, c, d]);
            pt.face_offsets.push(pt.face_corners.len() as u32);
            pt.face_materials.push(0);
            pt.face_smooth.push(false);
            let u0 = (i as f32) / (nu as f32);
            let u1 = ((i + 1) as f32) / (nu as f32);
            let v0 = (j as f32) / (nv as f32);
            let v1 = ((j + 1) as f32) / (nv as f32);
            pt.corner_uvs
                .extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        }
    }
}

/// Builds a subdivided box (`GeometryNodeMeshCube`) centered at the origin.
pub fn mesh_cube(size: Vec3, vx: u32, vy: u32, vz: u32) -> GeoData {
    let (sx, sy, sz) = (vx.max(2) - 1, vy.max(2) - 1, vz.max(2) - 1);
    let h = size * 0.5;
    let mut pt = PointTable::default();
    push_quad_grid(
        &mut pt,
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::X * size.x,
        Vec3::Y * size.y,
        sx,
        sy,
    );
    push_quad_grid(
        &mut pt,
        Vec3::new(-h.x, h.y, -h.z),
        Vec3::X * size.x,
        -Vec3::Y * size.y,
        sx,
        sy,
    );
    push_quad_grid(
        &mut pt,
        Vec3::new(h.x, h.y, -h.z),
        -Vec3::X * size.x,
        Vec3::Z * size.z,
        sx,
        sz,
    );
    push_quad_grid(
        &mut pt,
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::X * size.x,
        Vec3::Z * size.z,
        sx,
        sz,
    );
    push_quad_grid(
        &mut pt,
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::Y * size.y,
        Vec3::Z * size.z,
        sy,
        sz,
    );
    push_quad_grid(
        &mut pt,
        Vec3::new(-h.x, h.y, -h.z),
        -Vec3::Y * size.y,
        Vec3::Z * size.z,
        sy,
        sz,
    );
    let tol = (size.min_element().abs() * 1e-5).max(1e-6);
    // Weld the six grids before collecting shared edges.
    let cube = merge_by_distance(
        GeoData {
            points: pt,
            ..GeoData::default()
        },
        tol,
    );
    finish_mesh_geo(cube.points)
}

/// Builds a subdivided planar XY grid (`GeometryNodeMeshGrid`) with `+Z` normal.
pub fn mesh_grid(size_x: f32, size_y: f32, vertices_x: u32, vertices_y: u32) -> GeoData {
    let nx = vertices_x.max(1);
    let ny = vertices_y.max(1);
    let mut pt = PointTable::default();
    let fraction = |index: u32, count: u32| {
        if count == 1 {
            0.5
        } else {
            index as f32 / (count - 1) as f32
        }
    };
    pt.face_offsets.push(0);
    // Blender numbers points along Y first. Index fields and seeded variation
    // are observable even when two grids have the same silhouette.
    for x in 0..nx {
        for y in 0..ny {
            let u = fraction(x, nx);
            let v = fraction(y, ny);
            pt.positions
                .push(Vec3::new(size_x * (u - 0.5), size_y * (v - 0.5), 0.0));
            let a = x * ny + y;
            if y + 1 < ny {
                pt.edges.push([a, a + 1]);
            }
            if x + 1 < nx && y + 1 < ny {
                pt.face_corners.extend([a, a + ny, a + ny + 1, a + 1]);
                pt.face_offsets.push(pt.face_corners.len() as u32);
                let u1 = fraction(x + 1, nx);
                let v1 = fraction(y + 1, ny);
                pt.corner_uvs.extend([[u, v], [u1, v], [u1, v1], [u, v1]]);
            }
        }
    }
    for y in 0..ny {
        for x in 0..nx - 1 {
            let a = x * ny + y;
            pt.edges.push([a, a + ny]);
        }
    }
    finish_mesh_geo(pt)
}

/// Builds a cylinder along `+Z` (`GeometryNodeMeshCylinder`).
pub fn mesh_cylinder(vertices: u32, side_segments: u32, radius: f32, depth: f32) -> GeoData {
    mesh_cone(vertices, side_segments, radius, radius, depth)
}

/// Builds a tapered cone or frustum along `+Z` (`GeometryNodeMeshCone`).
pub fn mesh_cone(
    vertices: u32,
    side_segments: u32,
    radius_top: f32,
    radius_bottom: f32,
    depth: f32,
) -> GeoData {
    let sides = vertices.max(3);
    let rings = side_segments.max(1);
    let mut pt = PointTable {
        face_offsets: vec![0],
        ..PointTable::default()
    };

    for r in 0..=rings {
        let tz = (r as f32) / (rings as f32);
        let z = (tz - 0.5) * depth;
        let rad = radius_bottom + (radius_top - radius_bottom) * tz;
        for s in 0..sides {
            let a = TAU * (s as f32) / (sides as f32);
            pt.positions
                .push(Vec3::new(rad * a.cos(), rad * a.sin(), z));
        }
    }
    for r in 0..rings {
        for s in 0..sides {
            let sn = (s + 1) % sides;
            let (a, b, c, d) = (
                r * sides + s,
                r * sides + sn,
                (r + 1) * sides + sn,
                (r + 1) * sides + s,
            );
            pt.face_corners.extend_from_slice(&[a, b, c, d]);
            pt.face_offsets.push(pt.face_corners.len() as u32);
            let (u0, u1) = (
                (s as f32) / (sides as f32),
                ((s + 1) as f32) / (sides as f32),
            );
            let (v0, v1) = (
                (r as f32) / (rings as f32),
                ((r + 1) as f32) / (rings as f32),
            );
            pt.corner_uvs
                .extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        }
    }
    if radius_top > 1e-7 {
        let top_start = rings * sides;
        for s in 0..sides {
            let a = TAU * (s as f32) / (sides as f32);
            pt.face_corners.push(top_start + s);
            pt.corner_uvs
                .push([0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]);
        }
        pt.face_offsets.push(pt.face_corners.len() as u32);
    }
    if radius_bottom > 1e-7 {
        for s in (0..sides).rev() {
            let a = TAU * (s as f32) / (sides as f32);
            pt.face_corners.push(s);
            pt.corner_uvs
                .push([0.5 + 0.5 * a.cos(), 0.5 - 0.5 * a.sin()]);
        }
        pt.face_offsets.push(pt.face_corners.len() as u32);
    }
    finish_mesh_geo(pt)
}

/// Builds a UV sphere (`GeometryNodeMeshUVSphere`).
pub fn mesh_uv_sphere(segments: u32, rings: u32, radius: f32) -> GeoData {
    let segs = segments.max(3);
    let rngs = rings.max(2);
    let mut pt = PointTable {
        face_offsets: vec![0],
        ..PointTable::default()
    };
    for r in 0..=rngs {
        let phi = PI * (r as f32) / (rngs as f32);
        let (z, rr) = (radius * phi.cos(), radius * phi.sin());
        for s in 0..segs {
            let theta = TAU * (s as f32) / (segs as f32);
            pt.positions
                .push(Vec3::new(rr * theta.cos(), rr * theta.sin(), z));
        }
    }
    for r in 0..rngs {
        for s in 0..segs {
            let sn = (s + 1) % segs;
            let (a, b, c, d) = (
                r * segs + s,
                r * segs + sn,
                (r + 1) * segs + sn,
                (r + 1) * segs + s,
            );
            pt.face_corners.extend_from_slice(&[a, d, c, b]);
            pt.face_offsets.push(pt.face_corners.len() as u32);
            let (u0, u1) = ((s as f32) / (segs as f32), ((s + 1) as f32) / (segs as f32));
            let (v0, v1) = ((r as f32) / (rngs as f32), ((r + 1) as f32) / (rngs as f32));
            pt.corner_uvs
                .extend_from_slice(&[[u0, v0], [u0, v1], [u1, v1], [u1, v0]]);
        }
    }
    finish_mesh_geo(pt)
}

/// Builds a subdivided icosahedral sphere (`GeometryNodeMeshIcoSphere`).
pub fn mesh_ico_sphere(radius: f32, subdivisions: u32) -> GeoData {
    let t = f32::midpoint(1.0, 5.0_f32.sqrt());
    let base_verts = [
        Vec3::new(-1.0, t, 0.0),
        Vec3::new(1.0, t, 0.0),
        Vec3::new(-1.0, -t, 0.0),
        Vec3::new(1.0, -t, 0.0),
        Vec3::new(0.0, -1.0, t),
        Vec3::new(0.0, 1.0, t),
        Vec3::new(0.0, -1.0, -t),
        Vec3::new(0.0, 1.0, -t),
        Vec3::new(t, 0.0, -1.0),
        Vec3::new(t, 0.0, 1.0),
        Vec3::new(-t, 0.0, -1.0),
        Vec3::new(-t, 0.0, 1.0),
    ];
    let mut verts: Vec<Vec3> = base_verts
        .into_iter()
        .map(|v| v.normalize() * radius)
        .collect();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..subdivisions.min(5) {
        let mut mid_cache: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        let mut next_tris = Vec::with_capacity(tris.len() * 4);
        let mut midpoint = |a: u32, b: u32| -> u32 {
            let key = if a < b { (a, b) } else { (b, a) };
            *mid_cache.entry(key).or_insert_with(|| {
                let m = (verts[a as usize] + verts[b as usize]).normalize() * radius;
                verts.push(m);
                (verts.len() - 1) as u32
            })
        };
        for [a, b, c] in tris {
            let (ab, bc, ca) = (midpoint(a, b), midpoint(b, c), midpoint(c, a));
            next_tris.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        tris = next_tris;
    }
    let mut pt = PointTable {
        positions: verts,
        face_offsets: vec![0],
        ..PointTable::default()
    };
    for [a, b, c] in tris {
        pt.face_corners.extend_from_slice(&[a, b, c]);
        pt.face_offsets.push(pt.face_corners.len() as u32);
        for vi in [a, b, c] {
            let n = pt.positions[vi as usize].normalize_or_zero();
            let u = n.y.atan2(n.x) / TAU + 0.5;
            let v = n.z.clamp(-1.0, 1.0).acos() / PI;
            pt.corner_uvs.push([u, 1.0 - v]);
        }
    }
    finish_mesh_geo(pt)
}

/// Builds a planar XY circle mesh (`GeometryNodeMeshCircle`).
pub fn mesh_circle(vertices: u32, radius: f32, fill: CircleFillType) -> GeoData {
    let n = vertices.max(3);
    let mut pt = PointTable::default();
    for i in 0..n {
        let a = TAU * (i as f32) / (n as f32);
        pt.positions
            .push(Vec3::new(radius * a.cos(), radius * a.sin(), 0.0));
        pt.edges.push([i, (i + 1) % n]);
    }
    match fill {
        CircleFillType::None => {}
        CircleFillType::Ngon => {
            pt.face_offsets.push(0);
            for i in 0..n {
                let a = TAU * (i as f32) / (n as f32);
                pt.face_corners.push(i);
                pt.corner_uvs
                    .push([0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]);
            }
            pt.face_offsets.push(pt.face_corners.len() as u32);
        }
        CircleFillType::TriangleFan => {
            let center = pt.positions.len() as u32;
            pt.positions.push(Vec3::ZERO);
            pt.face_offsets.push(0);
            for i in 0..n {
                let j = (i + 1) % n;
                let ai = TAU * (i as f32) / (n as f32);
                let aj = TAU * (j as f32) / (n as f32);
                pt.face_corners.extend_from_slice(&[center, i, j]);
                pt.face_offsets.push(pt.face_corners.len() as u32);
                pt.corner_uvs.extend_from_slice(&[
                    [0.5, 0.5],
                    [0.5 + 0.5 * ai.cos(), 0.5 + 0.5 * ai.sin()],
                    [0.5 + 0.5 * aj.cos(), 0.5 + 0.5 * aj.sin()],
                ]);
            }
        }
    }
    finish_mesh_geo(pt)
}

/// Builds a 1D edge-chain mesh line (`GeometryNodeMeshLine`).
pub fn mesh_line(count: u32, start: Vec3, step_offset: Vec3) -> GeoData {
    let n = count.max(1);
    let mut pt = PointTable::default();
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
    fn push_face(
        &mut self,
        pt: &PointTable,
        corners: &[u32],
        s: usize,
        base_new: u32,
        f: usize,
    ) {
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

/// Scales selected polygon faces around their centroids (`GeometryNodeScaleElements`).
#[must_use]
pub fn scale_elements_faces<FSel, FScale>(
    mut geo: GeoData,
    select_face: FSel,
    scale_fn: FScale,
) -> GeoData
where
    FSel: Fn(usize) -> bool,
    FScale: Fn(usize) -> f32,
{
    let pt = &mut geo.points;
    let fc = pt.face_count();
    let mut delta_accum = vec![Vec3::ZERO; pt.positions.len()];
    let mut delta_hits = vec![0u32; pt.positions.len()];
    for f in 0..fc {
        if !select_face(f) {
            continue;
        }
        let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
        let corners = &pt.face_corners[s..e];
        if corners.is_empty() {
            continue;
        }
        let center: Vec3 = corners
            .iter()
            .map(|&vi| pt.positions[vi as usize])
            .sum::<Vec3>()
            / (corners.len() as f32);
        let sc = scale_fn(f);
        for &vi in corners {
            let p = pt.positions[vi as usize];
            delta_accum[vi as usize] += center + (p - center) * sc - p;
            delta_hits[vi as usize] += 1;
        }
    }
    for (i, p) in pt.positions.iter_mut().enumerate() {
        if delta_hits[i] > 0 {
            *p += delta_accum[i] / (delta_hits[i] as f32);
        }
    }
    recompute_vertex_normals(pt);
    geo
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
    for f in 0..pt.face_count() {
        if select_face(f) {
            let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
            pt.face_corners[s..e].reverse();
            if pt.corner_uvs.len() >= e {
                pt.corner_uvs[s..e].reverse();
            }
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
    recompute_vertex_normals(&mut geo.points);
    geo
}

/// Sets per-face material slot index (`GeometryNodeSetMaterialIndex` / `GeometryNodeSetMaterial`).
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
    let mut n = Vec3::ZERO;
    for k in 0..corners.len() {
        let p0 = positions[corners[k] as usize];
        let p1 = positions[corners[(k + 1) % corners.len()] as usize];
        n.x += (p0.y - p1.y) * (p0.z + p1.z);
        n.y += (p0.z - p1.z) * (p0.x + p1.x);
        n.z += (p0.x - p1.x) * (p0.y + p1.y);
    }
    n.normalize_or_zero()
}

/// Recomputes area-weighted vertex normals across all faces in `pt`.
pub fn recompute_vertex_normals(pt: &mut PointTable) {
    let mut accum = vec![Vec3::ZERO; pt.positions.len()];
    for f in 0..pt.face_count() {
        let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
        let corners = &pt.face_corners[s..e];
        let fnrm = polygon_normal(&pt.positions, corners);
        for &c in corners {
            accum[c as usize] += fnrm;
        }
    }
    pt.normals = accum
        .into_iter()
        .map(|n| {
            if n.length_squared() > 1e-16 {
                n.normalize()
            } else {
                Vec3::Z
            }
        })
        .collect();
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
    /// Fan-triangulates all polygon faces partitioned by `material_index`, transforming positions,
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
        let pt = &self.points;
        let fc = pt.face_count();
        if fc == 0 {
            return Vec::new();
        }
        let mut by_mat: BTreeMap<u16, TriangulatedMeshPart> = BTreeMap::new();
        let map_pos = |v: Vec3| match coord_space {
            CoordSpace::BevyYUp => blender_pos_to_bevy(v),
            CoordSpace::AuthoringZUp => v,
        };
        let map_dir = |v: Vec3| match coord_space {
            CoordSpace::BevyYUp => blender_dir_to_bevy(v),
            CoordSpace::AuthoringZUp => v,
        };
        let attrs = corner_sources(pt);

        for f in 0..fc {
            let (s, e) = (pt.face_offsets[f] as usize, pt.face_offsets[f + 1] as usize);
            let corners = &pt.face_corners[s..e];
            if corners.len() < 3 {
                continue;
            }
            let mat = pt.face_materials.get(f).copied().unwrap_or(0);
            let smooth = pt.face_smooth.get(f).copied().unwrap_or(false);
            let flat_n = (!smooth)
                .then(|| map_dir(polygon_normal(&pt.positions, corners)).normalize_or_zero());
            let part = by_mat.entry(mat).or_insert_with(|| TriangulatedMeshPart {
                material_index: mat,
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                tangents: Vec::new(),
                custom_vec3_attrs: attrs
                    .keys()
                    .map(|name| ((*name).to_owned(), Vec::new()))
                    .collect(),
                indices: Vec::new(),
            });
            let base = part.positions.len() as u32;
            for (k, &vi) in corners.iter().enumerate() {
                part.positions
                    .push(map_pos(pt.positions[vi as usize]).to_array());
                let nrm = flat_n.unwrap_or_else(|| {
                    map_dir(pt.normals.get(vi as usize).copied().unwrap_or(Vec3::Z))
                        .normalize_or_zero()
                });
                part.normals.push(nrm.to_array());
                let raw_uv = pt.corner_uvs.get(s + k).copied().unwrap_or([0.0, 0.0]);
                let uv = match coord_space {
                    CoordSpace::BevyYUp => [raw_uv[0], 1.0 - raw_uv[1]],
                    CoordSpace::AuthoringZUp => raw_uv,
                };
                part.uvs.push(uv);
            }
            // Both maps are built from the same sorted keys. Resolve columns once per mesh
            // and append an entire face at a time without allocating names per corner.
            for (dest, source) in part.custom_vec3_attrs.values_mut().zip(attrs.values()) {
                match source {
                    Some((AttrDomainIr::Corner, col)) => {
                        dest.extend((s..e).map(|i| col.get(i).as_vec3().to_array()));
                    }
                    Some((AttrDomainIr::Point, col)) => dest.extend(
                        corners
                            .iter()
                            .map(|&vi| col.get(vi as usize).as_vec3().to_array()),
                    ),
                    _ => dest.resize(dest.len() + corners.len(), [0.; 3]),
                }
            }
            for k in 1..(corners.len() as u32 - 1) {
                part.indices
                    .extend_from_slice(&[base, base + k, base + k + 1]);
            }
        }
        by_mat
            .into_values()
            .map(|mut part| {
                if tangent_mask
                    .get(usize::from(part.material_index))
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
