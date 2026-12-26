//! Compare complete native instance transforms and driven shape key weights against Blender.

use anyhow::{Context, Result, ensure};
use bevy::{
    app::App,
    mesh::MeshTag,
    prelude::{Children, Entity, Mesh3d, Transform, Visibility},
};
use bevy_blender_nodes::{CompiledNodeAsset, ComputedNodeOutput, EvaluatedPartInstance};
use bevy_math::{Quat, Vec3};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(crate) struct Pose {
    bend: f32,
    wilt: f32,
    triangles: usize,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    name: String,
    origin: [f32; 3],
    local_points: [[f32; 3]; 8],
    world_points: [[f32; 3]; 8],
    morphs: BTreeMap<String, f32>,
}

pub(crate) fn check<A: CompiledNodeAsset>(
    app: &mut App,
    poses: &[Pose],
    configure: impl Fn(&mut A::DynamicParams, f32, f32),
) -> Result<()> {
    ensure!(
        poses.len() >= 2
            && (poses[0].wilt - poses[1].wilt).abs() > 1e-5
            && (poses[0].bend - poses[1].bend).abs() > 1e-5,
        "expected separate rest and driven poses from Blender"
    );
    let root = app.world_mut().spawn(A::default()).id();
    for pose in poses {
        let mut dynamic = A::DynamicParams::default();
        configure(&mut dynamic, pose.bend, pose.wilt);
        app.world_mut().entity_mut(root).insert(dynamic);
        app.update();
        let scene = app
            .world()
            .get::<ComputedNodeOutput>(root)
            .context("missing visible scene")?;
        ensure!(scene.generation_count == 1, "pose update rebuilt geometry");
        ensure!(
            scene.active_triangles == pose.triangles && pose.triangles > 0,
            "native pose has {} active triangles, Blender has {}",
            scene.active_triangles,
            pose.triangles
        );
        compare_pose::<A>(pose, scene)?;
    }
    if A::DIRECTIONAL_OCCLUSION.iter().any(Option::is_some) {
        check_visibility(app, root)?;
    }
    Ok(())
}

// Exercise the actual PostUpdate system, including transform propagation and
// restoration. The same managed children and mesh handles must survive the turn.
fn check_visibility(app: &mut App, root: Entity) -> Result<()> {
    let snapshot = |app: &App| -> Result<Vec<_>> {
        let world = app.world();
        let children = world.get::<Children>(root).context("no placed meshes")?;
        Ok(children
            .iter()
            .filter_map(|&id| {
                let mesh = world.get::<Mesh3d>(id)?;
                let tag = world.get::<MeshTag>(id).map_or(0, |t| t.value);
                Some((id, mesh.0.id(), tag))
            })
            .collect())
    };
    let before = snapshot(app)?;
    ensure!(
        before.iter().any(|entry| entry.2 != 0),
        "no sibling occlusion"
    );
    for (transform, changed) in [
        (Transform::from_xyz(100., -50., 80.), false),
        (Transform::from_rotation(Quat::from_rotation_x(1.)), true),
        (Transform::IDENTITY, false),
    ] {
        app.world_mut().entity_mut(root).insert(transform);
        app.update();
        let after = snapshot(app)?;
        ensure!(
            before.len() == after.len()
                && before
                    .iter()
                    .zip(&after)
                    .all(|(a, b)| (a.0, a.1) == (b.0, b.1)),
            "root transform replaced a child or mesh"
        );
        ensure!(
            (before != after) == changed,
            "unexpected occlusion after root transform"
        );
    }
    println!(
        "Translation preserved visibility, rotation changed it and identity restored every tag"
    );
    Ok(())
}

fn compare_pose<A: CompiledNodeAsset>(pose: &Pose, scene: &ComputedNodeOutput) -> Result<()> {
    let mut unmatched: Vec<_> = scene
        .placed_parts
        .iter()
        .filter(|p| p.visibility != Visibility::Hidden)
        .collect();
    ensure!(
        unmatched.len() == pose.parts.len() && !unmatched.is_empty(),
        "native has {} visible parts, Blender has {}",
        unmatched.len(),
        pose.parts.len()
    );
    let mut worst = 0.0_f32;
    let mut worst_name = "";
    let mut checked_weights = 0;
    for expected in &pose.parts {
        let origin = Vec3::from_array(expected.origin);
        let distance = |p: &EvaluatedPartInstance| p.transform.translation.distance_squared(origin);
        let index = unmatched
            .iter()
            .enumerate()
            .filter(|(_, part)| *part.name == *expected.name)
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
            .map(|(i, _)| i)
            .with_context(|| format!("no remaining native instance of {}", expected.name))?;
        let actual = unmatched.swap_remove(index);
        for (&local, &world) in expected.local_points.iter().zip(&expected.world_points) {
            let error = actual
                .transform
                .transform_point(Vec3::from_array(local))
                .distance(Vec3::from_array(world));
            ensure!(error.is_finite(), "non-finite transform on {}", actual.name);
            if error > worst {
                worst = error;
                worst_name = &expected.name;
            }
        }
        for (name, value) in &expected.morphs {
            let i = A::MORPH_TARGET_NAMES
                .iter()
                .position(|v| v == name)
                .with_context(|| format!("missing generated shape key {name}"))?;
            ensure!(
                (actual.morph_weights[i] - value).abs() <= 1e-5,
                "{} {name} weight {} differs from Blender {value}",
                actual.name,
                actual.morph_weights[i]
            );
            checked_weights += 1;
        }
    }
    println!(
        "Bend {}, Wilt {}: {} visible parts, {} triangles, {checked_weights} shape weights, max world-space bounds error {worst:.9} m ({worst_name})",
        pose.bend,
        pose.wilt,
        pose.parts.len(),
        scene.active_triangles
    );
    ensure!(checked_weights > 0, "expected driven shape keys");
    ensure!(
        worst <= 1e-5,
        "world-space transform error exceeds 10 micrometres"
    );
    Ok(())
}
