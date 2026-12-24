//! Unit tests of the Mesh Bevel port.

use super::{BevelAffect, BevelInput, BevelOutputNames, bevel_table};
use crate::domain::AttributeMap;
use crate::domain::{AttrColumn, PointTable};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;

/// Blender's default cube (2 m), with edges in first-use order of the faces.
fn cube() -> PointTable {
    let positions = [
        (1., 1., 1.),
        (1., 1., -1.),
        (1., -1., 1.),
        (1., -1., -1.),
        (-1., 1., 1.),
        (-1., 1., -1.),
        (-1., -1., 1.),
        (-1., -1., -1.),
    ]
    .map(|(x, y, z)| Vec3::new(x, y, z))
    .to_vec();
    let faces: [[u32; 4]; 6] = [
        [0, 4, 6, 2],
        [3, 2, 6, 7],
        [7, 6, 4, 5],
        [5, 1, 3, 7],
        [1, 0, 2, 3],
        [5, 4, 0, 1],
    ];
    let mut edges: Vec<[u32; 2]> = Vec::new();
    for f in &faces {
        for k in 0..4 {
            let (a, b) = (f[k], f[(k + 1) % 4]);
            if !edges
                .iter()
                .any(|e| (e[0] == a && e[1] == b) || (e[0] == b && e[1] == a))
            {
                edges.push([a, b]);
            }
        }
    }
    PointTable {
        normals: vec![Vec3::Z; 8],
        positions,
        edges,
        face_offsets: (0..=6).map(|f| f * 4).collect(),
        face_corners: faces.iter().flatten().copied().collect(),
        face_materials: vec![0; 6],
        face_smooth: vec![false; 6],
        ..PointTable::default()
    }
}

fn input(
    affect: BevelAffect,
    selection: Vec<bool>,
    offset: f32,
    n: usize,
    corners: usize,
) -> BevelInput {
    let edge_offsets = if affect == BevelAffect::Edges { n } else { 0 };
    BevelInput {
        affect,
        segments: 1,
        shape: 0.5,
        custom_profile: Vec::new(),
        selection,
        offsets: [
            vec![offset; n],
            vec![offset; edge_offsets],
            vec![offset; edge_offsets],
            vec![offset; edge_offsets],
        ],
        miter: vec![false; corners],
        spread: vec![0.1; corners],
        material_index: None,
        uv_seam: None,
        sharp_edge: None,
    }
}

fn counts(pt: &PointTable) -> [usize; 3] {
    [pt.positions.len(), pt.edges.len(), pt.face_count()]
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).abs().max_element() < 1e-6
}

#[test]
fn vertex_bevel_cube_corner() {
    let pt = cube();
    let mut sel = vec![false; 8];
    sel[0] = true;
    let names = BevelOutputNames {
        vertex_face: Some("vf".into()),
        ..BevelOutputNames::default()
    };
    let out = bevel_table(&pt, &input(BevelAffect::Vertices, sel, 0.5, 8, 24), &names)
        .unwrap_or_default();
    assert_eq!(counts(&out), [10, 15, 7]);
    // Survivors 1..=7 keep their order, then the three slid copies of vertex 0.
    assert!(close(out.positions[0], Vec3::new(1., 1., -1.)));
    let new: Vec<Vec3> = out.positions[7..].to_vec();
    assert!(new.iter().any(|&p| close(p, Vec3::new(1., 1., 0.5))));
    assert!(new.iter().any(|&p| close(p, Vec3::new(0.5, 1., 1.))));
    assert!(new.iter().any(|&p| close(p, Vec3::new(1., 0.5, 1.))));
    // Faces that touched vertex 0 are rebuilt after the corner triangle.
    assert_eq!(
        out.face_offsets[1..]
            .windows(2)
            .filter(|w| w[1] - w[0] == 3)
            .count(),
        1
    );
    let Some(AttrColumn::Bool(vf)) = out.attributes.column(AttrDomainIr::Face, "vf") else {
        panic!("missing Vertex Face output");
    };
    assert_eq!(vf.iter().filter(|&&b| b).count(), 1);
    assert!(vf[3], "the corner triangle is the first new face");
}

#[test]
fn edge_bevel_cube_edge() {
    let pt = cube();
    // Edge 0 is [0, 4].
    let mut sel = vec![false; pt.edges.len()];
    sel[0] = true;
    let n = pt.edges.len();
    let out = bevel_table(
        &pt,
        &input(BevelAffect::Edges, sel, 0.25, n, 24),
        &BevelOutputNames::default(),
    )
    .unwrap_or_default();
    assert_eq!(counts(&out), [10, 15, 7]);
    // The four offset vertices lie a quarter in from the beveled edge on both faces.
    let new = &out.positions[6..];
    for p in [
        Vec3::new(1., 0.75, 1.),
        Vec3::new(1., 1., 0.75),
        Vec3::new(-1., 0.75, 1.),
        Vec3::new(-1., 1., 0.75),
    ] {
        assert!(new.iter().any(|&q| close(q, p)), "missing {p}");
    }
}

#[test]
fn zero_offset_is_unchanged() {
    let pt = cube();
    let sel = vec![true; 8];
    assert!(
        bevel_table(
            &pt,
            &input(BevelAffect::Vertices, sel, 0.0, 8, 24),
            &BevelOutputNames::default()
        )
        .is_none()
    );
}
