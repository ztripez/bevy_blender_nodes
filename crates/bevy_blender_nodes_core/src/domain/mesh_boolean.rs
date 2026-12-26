//! Mesh Boolean (`GeometryNodeMeshBoolean`) on the pure-Rust `manifold-rust` kernel.
//!
//! This follows Blender 5.2 `mesh_boolean_manifold.cc`. Every operand is triangulated with
//! the index of its original face as the Manifold face ID, the operands are combined, and the
//! triangles of each original face are merged back into polygons. Attributes are then mapped
//! from the joined input mesh, and corner attributes of new corners are interpolated.
//!
//! The `Manifold` solver uses the port of the Manifold library that Blender uses. `Exact` and
//! `Float` use the crate's exact-rational robust engine, which also accepts closed,
//! self-intersecting and non-manifold operands. Their topology can differ from Blender's mesh
//! arrangement and `BMesh` solvers, and open (hole) operands are rejected.

mod assemble;
mod transfer;

use super::materials::BooleanSlots;
use super::{GeoData, InstanceSource, PointTable};
use crate::volume::GeoBundle;
use bevy_math::{Mat4, Vec3};
use manifold_rust::{
    linalg::Vec3 as MVec3,
    manifold::Manifold,
    types::{BooleanEngine, Error as ManifoldError, MeshGL, OpType, WindingRule},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Set operation of `GeometryNodeMeshBoolean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshBooleanOperation {
    /// Keep the volume common to all operands (`INTERSECT`).
    Intersect,
    /// Combine all operands (`UNION`).
    Union,
    /// Subtract every `Mesh 2` operand from `Mesh 1` (`DIFFERENCE`).
    Difference,
}

/// Solver of `GeometryNodeMeshBoolean`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshBooleanSolver {
    /// `EXACT`, evaluated with the robust exact-rational engine.
    Exact,
    /// `FLOAT`, evaluated with the robust exact-rational engine.
    Float,
    /// `MANIFOLD`, the Manifold library port. Operands must be manifold.
    Manifold,
}

/// Options of [`mesh_boolean`].
#[derive(Debug, Clone, Copy)]
pub struct MeshBooleanParams<'a> {
    /// Set operation.
    pub operation: MeshBooleanOperation,
    /// Solver.
    pub solver: MeshBooleanSolver,
    /// `Self Intersection` (`Exact` only). The robust engine always resolves self-intersections.
    pub self_intersection: bool,
    /// `Hole Tolerant` (`Exact` only). Open operands are still rejected.
    pub hole_tolerant: bool,
    /// Edge attribute receiving the `Intersecting Edges` output (`Exact` and `Manifold`).
    pub intersecting_edges: Option<&'a str>,
}

/// Why [`try_mesh_boolean`] produced no mesh. Blender outputs an empty geometry in these cases.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MeshBooleanError {
    /// The listed operands (in operand order) are not manifold, or not closed.
    #[error("inputs {0:?} were not manifold")]
    NonManifold(Vec<usize>),
    /// The result exceeds the kernel's index range.
    #[error("Boolean result is too big for solver to handle")]
    ResultTooBig,
    /// Any other kernel failure.
    #[error("Unknown Boolean error")]
    Unknown,
}

/// Index ranges of each operand inside the joined input mesh (each list has `n + 1` entries).
#[derive(Debug, Clone, Default)]
pub(super) struct MeshOffsets {
    pub vert_start: Vec<usize>,
    pub face_start: Vec<usize>,
}

impl MeshOffsets {
    fn new(tables: &[PointTable]) -> Self {
        let mut offsets = Self {
            vert_start: vec![0],
            face_start: vec![0],
        };
        for table in tables {
            offsets
                .vert_start
                .push(offsets.vert_start[offsets.vert_start.len() - 1] + table.len());
            offsets
                .face_start
                .push(offsets.face_start[offsets.face_start.len() - 1] + table.face_count());
        }
        offsets
    }

    /// Operand owning joined face `face`.
    pub fn mesh_for_face(&self, face: usize) -> usize {
        self.face_start
            .partition_point(|&start| start <= face)
            .saturating_sub(1)
    }

    /// Joined vertex range of the operand owning joined face `face`.
    pub fn vertex_range_for_face(&self, face: usize) -> std::ops::Range<usize> {
        let mesh = self.mesh_for_face(face);
        self.vert_start[mesh]..self.vert_start.get(mesh + 1).copied().unwrap_or(0)
    }

    fn faces_num(&self) -> usize {
        self.face_start.last().copied().unwrap_or(0)
    }
}

/// `GeometryNodeMeshBoolean`. Errors produce an empty geometry, as in Blender.
///
/// `mesh_1` is only used by `Difference`. Each `mesh_2` geometry contributes its mesh and the
/// meshes of its inline instances (with their transforms) as separate operands. Only the mesh
/// component, and any bundle, is output.
#[must_use]
pub fn mesh_boolean(
    mesh_1: Option<&GeoData>,
    mesh_2: &[&GeoData],
    params: &MeshBooleanParams<'_>,
) -> GeoData {
    try_mesh_boolean(mesh_1, mesh_2, params).unwrap_or_else(|_| GeoData {
        bundle: joined_bundle(mesh_1, mesh_2, params.operation),
        ..GeoData::default()
    })
}

/// [`mesh_boolean`], reporting why no mesh could be computed.
///
/// # Errors
/// Returns [`MeshBooleanError`] when an operand is unusable for the solver or the kernel fails.
pub fn try_mesh_boolean(
    mesh_1: Option<&GeoData>,
    mesh_2: &[&GeoData],
    params: &MeshBooleanParams<'_>,
) -> Result<GeoData, MeshBooleanError> {
    let operands = collect_operands(mesh_1, mesh_2, params.operation);
    let bundle = joined_bundle(mesh_1, mesh_2, params.operation);
    if operands.is_empty() {
        return Ok(GeoData {
            bundle,
            ..GeoData::default()
        });
    }
    let has_first = params.operation == MeshBooleanOperation::Difference
        && mesh_1
            .and_then(GeoData::mesh_points)
            .is_some_and(|table| !table.is_empty());
    let slots = BooleanSlots::of(&operands, has_first);
    let offsets = MeshOffsets::new(&operands);
    let meshgls: Vec<MeshGL> = operands
        .iter()
        .enumerate()
        .map(|(i, table)| to_meshgl(table, i, offsets.face_start[i]))
        .collect();
    let mut result = run_kernel(&meshgls, &operands, &offsets, params)?;
    clean_meshgl(&mut result);
    let joined_inputs: Vec<GeoData> = operands
        .into_iter()
        .map(|points| GeoData {
            points,
            ..GeoData::default()
        })
        .collect();
    let mut joined = GeoData::join(&joined_inputs).points;
    if params.solver == MeshBooleanSolver::Float {
        // The other solvers keep the slot numbers of the joined mesh.
        joined.face_materials = slots.face_slots;
    }
    let mut points =
        transfer::meshgl_to_table(&result, &joined, &offsets, params.intersecting_edges);
    points.material_slots = slots.slots;
    Ok(GeoData {
        points,
        bundle,
        ..GeoData::default()
    })
}

fn joined_bundle(
    mesh_1: Option<&GeoData>,
    mesh_2: &[&GeoData],
    operation: MeshBooleanOperation,
) -> Option<Arc<GeoBundle>> {
    let first = mesh_1.filter(|_| operation == MeshBooleanOperation::Difference);
    let bundles: Vec<&GeoBundle> = first
        .into_iter()
        .chain(mesh_2.iter().copied())
        .filter_map(|geo| geo.bundle.as_deref())
        .collect();
    (!bundles.is_empty()).then(|| Arc::new(GeoBundle::join(&bundles)))
}

/// Operand meshes in Blender's order. Empty meshes count as absent.
fn collect_operands(
    mesh_1: Option<&GeoData>,
    mesh_2: &[&GeoData],
    operation: MeshBooleanOperation,
) -> Vec<PointTable> {
    let mut operands = Vec::new();
    let mut push = |table: Option<&PointTable>, transform: Mat4| {
        if let Some(table) = table.filter(|t| !t.is_empty()) {
            operands.push(operand_table(table, transform));
        }
    };
    if operation == MeshBooleanOperation::Difference {
        push(mesh_1.and_then(GeoData::mesh_points), Mat4::IDENTITY);
    }
    for geo in mesh_2 {
        push(geo.mesh_points(), Mat4::IDENTITY);
        for i in 0..geo.instances.len() {
            if let InstanceSource::InlineGeometry(inner) = &geo.instances[i].source {
                push(
                    inner.mesh_points(),
                    geo.instance_transform(i, &BTreeMap::new()),
                );
            }
        }
    }
    operands
}

fn operand_table(table: &PointTable, transform: Mat4) -> PointTable {
    let mut out = table.clone();
    out.is_point_cloud = false;
    if transform != Mat4::IDENTITY {
        for p in &mut out.positions {
            *p = transform.transform_point3(*p);
        }
    }
    out
}

/// Triangulates `table` as Blender's `corner_tris`, tagging triangles with joined face indices.
fn to_meshgl(table: &PointTable, mesh_index: usize, face_start: usize) -> MeshGL {
    let mut mgl = MeshGL {
        num_prop: 3,
        vert_properties: table
            .positions
            .iter()
            .flat_map(|p| [p.x, p.y, p.z])
            .collect(),
        ..MeshGL::default()
    };
    for face in 0..table.face_count() {
        let start = table.face_offsets[face] as usize;
        let end = table.face_offsets[face + 1] as usize;
        let verts = &table.face_corners[start..end];
        for tri in face_triangles(&table.positions, verts) {
            mgl.tri_verts.extend(tri.map(|k| verts[k]));
            mgl.face_id.push((face_start + face) as u32);
        }
    }
    mgl.run_index = vec![0, mgl.tri_verts.len() as u32];
    mgl.run_original_id = vec![mesh_index as u32];
    mgl
}

/// Corner triangles of one face: quads split on corners 0-2 unless that folds the quad.
fn face_triangles(positions: &[Vec3], verts: &[u32]) -> Vec<[usize; 3]> {
    match verts.len() {
        0..=2 => Vec::new(),
        3 => vec![[0, 1, 2]],
        4 => {
            let p = |i: usize| {
                positions
                    .get(verts[i] as usize)
                    .copied()
                    .unwrap_or_default()
            };
            let (a, b, c, d) = (p(0), p(1), p(2), p(3));
            let n1 = (b - a).cross(c - a);
            let n2 = (c - a).cross(d - a);
            // Blender's `is_quad_flip_v3_first_third_fast`.
            if n1.dot(n2) < 0.0 {
                vec![[0, 1, 3], [1, 2, 3]]
            } else {
                vec![[0, 1, 2], [0, 2, 3]]
            }
        }
        _ => super::mesh_ops::triangulate_ngon_indices(positions, verts, true),
    }
}

fn run_kernel(
    meshgls: &[MeshGL],
    operands: &[PointTable],
    offsets: &MeshOffsets,
    params: &MeshBooleanParams<'_>,
) -> Result<MeshGL, MeshBooleanError> {
    let op = match params.operation {
        MeshBooleanOperation::Intersect => OpType::Intersect,
        MeshBooleanOperation::Union => OpType::Add,
        MeshBooleanOperation::Difference => OpType::Subtract,
    };
    let manifold_solver = params.solver == MeshBooleanSolver::Manifold;
    let kernel = || {
        let resolve_self = !manifold_solver && params.self_intersection;
        let manifolds: Vec<Manifold> = meshgls
            .iter()
            .map(|m| {
                if manifold_solver {
                    Manifold::from_mesh_gl(m)
                } else {
                    let m = Manifold::from_mesh_gl_robust(m);
                    // Blender's Exact solver resolves an operand's own overlaps as a union.
                    if resolve_self
                        && m.status() == ManifoldError::NoError
                        && m.has_self_intersections()
                    {
                        m.rebuild_solid(WindingRule::Positive)
                    } else {
                        m
                    }
                }
            })
            .collect();
        if manifolds
            .iter()
            .any(|m| m.status() != ManifoldError::NoError)
        {
            return trim_or_input_error(&manifolds, operands, offsets, params, manifold_solver);
        }
        let engine = if manifold_solver {
            BooleanEngine::Exact
        } else {
            BooleanEngine::Auto
        };
        let result = Manifold::batch_boolean_with_engine(&manifolds, op, engine);
        let mgl = result.get_mesh_gl(-1);
        match result.status() {
            ManifoldError::NoError => Ok(mgl),
            ManifoldError::ResultTooLarge => Err(MeshBooleanError::ResultTooBig),
            _ => Err(MeshBooleanError::Unknown),
        }
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(kernel))
        .unwrap_or(Err(MeshBooleanError::Unknown))
}

/// Blender's special case of subtracting a single quad (plane) from a manifold, else the error.
fn trim_or_input_error(
    manifolds: &[Manifold],
    operands: &[PointTable],
    offsets: &MeshOffsets,
    params: &MeshBooleanParams<'_>,
    manifold_solver: bool,
) -> Result<MeshGL, MeshBooleanError> {
    let plane = (manifold_solver
        && manifolds.len() == 2
        && params.operation == MeshBooleanOperation::Difference
        && manifolds[0].status() == ManifoldError::NoError)
        .then(|| plane_of(&operands[1]))
        .flatten();
    if let Some((normal, offset)) = plane {
        let trimmed = manifolds[0].trim_by_plane(
            MVec3::new(
                f64::from(normal.x),
                f64::from(normal.y),
                f64::from(normal.z),
            ),
            f64::from(offset),
        );
        let mut mgl = trimmed.get_mesh_gl(-1);
        return match trimmed.status() {
            ManifoldError::NoError => {
                if !mgl.vert_properties.is_empty() && mgl.run_index.len() == 3 {
                    let plane_face = offsets.face_start[1] as u32;
                    let (start, end) = (mgl.run_index[1] / 3, mgl.run_index[2] / 3);
                    for id in &mut mgl.face_id[start as usize..end as usize] {
                        *id = plane_face;
                    }
                }
                Ok(mgl)
            }
            ManifoldError::ResultTooLarge => Err(MeshBooleanError::ResultTooBig),
            ManifoldError::NotManifold => Err(MeshBooleanError::NonManifold(Vec::new())),
            _ => Err(MeshBooleanError::Unknown),
        };
    }
    let bad: Vec<usize> = manifolds
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            matches!(
                m.status(),
                ManifoldError::NotManifold | ManifoldError::NotClosed
            )
        })
        .map(|(i, _)| i)
        .collect();
    if bad.is_empty() {
        Err(MeshBooleanError::Unknown)
    } else {
        Err(MeshBooleanError::NonManifold(bad))
    }
}

/// Blender's `is_plane`: one face of four vertices whose two triangles share a normal.
fn plane_of(table: &PointTable) -> Option<(Vec3, f32)> {
    if table.face_count() != 1 || table.len() != 4 || table.face_corners.len() != 4 {
        return None;
    }
    let p = |i: usize| table.positions[table.face_corners[i] as usize];
    let n1 = (p(1) - p(0)).cross(p(2) - p(0)).normalize_or_zero();
    let n2 = (p(2) - p(0)).cross(p(3) - p(0)).normalize_or_zero();
    let same = (0..3).all(|i| (n1[i] - n2[i]).abs() <= 1e-5 * n1[i].abs());
    same.then(|| (n1, n1.dot(p(0))))
}

/// Blender's `clean_meshgl`: drop triangles with out-of-range or repeated vertices.
fn clean_meshgl(mgl: &mut MeshGL) {
    let numvert = mgl.vert_properties.len() / 3;
    let bad = |t: &[u32]| {
        t.iter().any(|&v| v as usize >= numvert) || t[0] == t[1] || t[0] == t[2] || t[1] == t[2]
    };
    if !mgl.tri_verts.chunks_exact(3).any(bad) {
        return;
    }
    let (mut verts, mut ids) = (Vec::new(), Vec::new());
    for (t, tri) in mgl.tri_verts.chunks_exact(3).enumerate() {
        if !bad(tri) {
            verts.extend_from_slice(tri);
            ids.push(mgl.face_id.get(t).copied().unwrap_or(0));
        }
    }
    mgl.tri_verts = verts;
    mgl.face_id = ids;
}

impl MeshOffsets {
    /// Replaces face IDs the kernel invented (outside every operand) by a valid one.
    pub(super) fn clamp_face_id(&self, id: u32) -> usize {
        let id = id as usize;
        if id < self.faces_num() {
            id
        } else {
            self.faces_num().saturating_sub(1)
        }
    }
}
