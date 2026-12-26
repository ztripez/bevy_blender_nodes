// The expected values are exactly representable, so bit equality is intended.
#![allow(clippy::float_cmp)]
use super::*;
use crate::ProceduralInstanceId;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::Transform,
};

const AO: ExtraVertexAttrSpec = ExtraVertexAttrSpec {
    attribute: ExtraVertexAttrSpec::make_attribute("AO", 88, AttributeFormatIr::Float32x3),
    shader_location: 8,
    format: AttributeFormatIr::Float32x3,
    source: VertexAttrSource::CustomAttribute("_bbn_baked_ao"),
    convert_zup_vector: false,
};

fn plate() -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.5, 0., -0.5],
            [0.5, 0., -0.5],
            [-0.5, 0., 0.5],
            [0.5, 0., 0.5],
        ],
    );
    mesh.insert_attribute(AO.attribute, vec![[0.75, 0., 0.]; 4]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2, 1, 3, 2]));
    mesh
}

fn part(y: f32, scale: Vec3) -> EvaluatedPartInstance {
    EvaluatedPartInstance {
        id: ProceduralInstanceId::first("Panel".into(), None),
        name: "Panel".into(),
        mesh_source: EvaluatedMeshSource::PackedMesh(0),
        material_index: 0,
        transform: Transform::from_xyz(0., y, 0.).with_scale(scale),
        visibility: Visibility::Inherited,
        morph_weights: [0.; 4],
        instance_attributes: std::sync::Arc::default(),
    }
}

fn setup() -> anyhow::Result<OcclusionData> {
    assert!(OcclusionData::new(&[], &[AO])?.is_none());
    assert!(OcclusionData::new(&[None], &[AO])?.is_none());
    let query = Some(DirectionalOcclusion {
        direction: [0., 0., 1.],
        distance: 1.,
        samples: 64,
    });
    assert!(OcclusionData::new(&[query], &[]).is_err());
    let mut data = OcclusionData::new(&[query, None], &[AO])?
        .ok_or_else(|| anyhow::anyhow!("missing query"))?;
    let mut mesh = plate();
    data.prepare(0, &mut mesh);
    let Some(VertexAttributeValues::Float32x3(a)) = mesh.attribute(AO.attribute) else {
        anyhow::bail!("missing AO channel");
    };
    assert_eq!(a[0], [0.75, 0., 0.]);
    assert_eq!(a[3], [0.75, 1., 1.]);
    Ok(data)
}

#[test]
fn same_mesh_has_independent_visibility_and_world_distance() -> anyhow::Result<()> {
    let data = setup()?;
    let sample = |parts: &[EvaluatedPartInstance], root| data.tags(parts, root, std::iter::empty());
    let floor = part(0., Vec3::ONE);
    let roof = part(0.1, Vec3::new(-4., 1., 4.));
    let identity = Mat3A::IDENTITY;
    assert_eq!(sample(std::slice::from_ref(&floor), identity), [0]);
    let mut parts = [floor, roof.clone(), roof];
    let tags = sample(&parts, identity);
    assert!(tags[0].to_le_bytes().iter().all(|&b| b > 240));
    assert_eq!(tags[1..], [0, 0]);
    parts[2].visibility = Visibility::Hidden;
    assert_eq!(
        sample(&parts, identity),
        tags,
        "a second blocker cannot double-count a ray"
    );
    let scaled = Mat3A::from_diagonal(Vec3::new(1., 20., 1.));
    assert_eq!(sample(&parts, scaled), [0; 3]);
    let flipped = Mat3A::from_rotation_x(std::f32::consts::PI);
    assert_eq!(sample(&parts, flipped)[0], 0);
    parts[1].transform.scale = Vec3::ZERO;
    assert_eq!(sample(&parts, identity), [0; 3]);
    parts[1].transform = parts[2].transform;
    assert_eq!(sample(&parts, identity), tags);
    Ok(())
}

#[test]
fn probes_preserve_partial_coverage_and_procedural_blockers() -> anyhow::Result<()> {
    let data = setup()?;
    let mut cover = part(0.04, Vec3::new(1., 1., 4.));
    cover.transform.translation.x = 0.5;
    cover.material_index = 1; // local only, but it still blocks other parts
    let mut parts = [part(0., Vec3::ONE), cover];
    let tags = data.tags(&parts, Mat3A::IDENTITY, std::iter::empty());
    let [a, b, c, d] = tags[0].to_le_bytes();
    assert!(a < 20 && c < 20 && b > 235 && d > 235, "{a} {b} {c} {d}");
    assert_eq!(tags[1], 0);
    parts[1].mesh_source = EvaluatedMeshSource::ProceduralMesh(0);
    let mesh = plate();
    assert_eq!(
        tags,
        data.tags(&parts, Mat3A::IDENTITY, [Some(&mesh)].into_iter())
    );
    parts[0].material_index = 1;
    assert_eq!(
        data.tags(&parts, Mat3A::IDENTITY, [Some(&mesh)].into_iter()),
        [0, 0]
    );
    Ok(())
}

#[test]
fn bounds_do_not_hide_holes_or_drop_parallel_boundary_hits() {
    let left = [
        Vec3A::new(-1., 0., 0.),
        Vec3A::new(-2., 0., 2.),
        Vec3A::new(-2., 0., -2.),
    ];
    let tree = Hierarchy::new(vec![left, left.map(|v| -v)], triangle_bounds, 1);
    let blocked = |x| {
        let ray = Ray::new(Vec3A::new(x, -0.5, 0.), Vec3A::Y);
        tree.any_hit(&ray, |t| intersects(&ray, t))
    };
    assert!(!blocked(0.));
    assert!(blocked(-1.));
    assert!(blocked(2.));
    assert!(!blocked(3.));
}
