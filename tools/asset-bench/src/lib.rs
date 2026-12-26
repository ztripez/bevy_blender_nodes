//! CPU-only acceptance checks for the Lingonberry reference asset's generated Bevy plugin.

mod pose;

use anyhow::{Context, Result, ensure};
use bevy::{
    app::{App, Plugin},
    prelude::{Assets, Entity, Image, Mesh},
};
use bevy_blender_nodes::{
    CompiledNodeAsset, ComputedNodeOutput, LoadedAssetPack,
    core::{AttrColumn, PointTable},
    ir::AttrDomainIr,
};
use bevy_math::{DQuat, DVec3, EulerRot};
use serde::Deserialize;
use std::{fs, path::Path, time::Instant};

#[derive(Debug, Deserialize, PartialEq)]
struct Socket {
    joint: i32,
    template: i32,
    cohort: i32,
    wood: i32,
    anchor_zup: [f32; 3],
    frame_euler_zup: [f32; 3],
    stretch_zup: [f32; 3],
    travel_zup: [f32; 3],
    birth: f32,
    full: f32,
}

#[derive(Deserialize)]
struct Reference {
    seed: i32,
    leaf_count: usize,
    socket_count: usize,
    sockets: Vec<Socket>,
}

#[derive(Deserialize)]
struct Oracle {
    seeds: Vec<Reference>,
    poses: Vec<pose::Pose>,
    template_bounds: Vec<[f32; 3]>,
}

/// Runs the registered plugin through the artist's 47, 703, 47 seed sequence on one ECS entity.
/// The first callback sets the generated Seed and Export sockets inputs. The second drives Bend
/// and Wilt on a visible entity, which keeps the geometry that no pose sample changes.
///
/// # Errors
///
/// Reports malformed references, missing attributes or an explicit socket, instance or morph mismatch.
pub fn check_ecs<A: CompiledNodeAsset>(
    plugin: impl Plugin,
    path: &Path,
    configure: impl Fn(&mut A, &mut A::DynamicParams, i32),
    pose_params: impl Fn(&mut A::DynamicParams, f32, f32),
) -> Result<()> {
    let oracle: Oracle = serde_json::from_slice(&fs::read(path)?)?;
    let reference = oracle.seeds;
    ensure!(reference.len() == 3, "expected three Blender snapshots");
    let mut app = App::new();
    app.add_plugins(bevy::transform::TransformPlugin)
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>();
    let start = Instant::now();
    app.add_plugins(plugin);
    let elapsed = start.elapsed();
    let pack = app
        .world()
        .get_resource::<LoadedAssetPack<A>>()
        .context("missing embedded asset pack")?;
    println!(
        "Plugin initialization: {elapsed:?}, {} packed meshes, {} unique packed triangles, {} bytes of mesh and image data read",
        pack.meshes_by_id.len(),
        pack.unique_packed_triangles,
        pack.pack_bytes
    );
    let root = app.world_mut().spawn_empty().id();
    let mut snapshots = Vec::new();
    let mut measurements = Vec::new();
    for (record, (seed, leaves)) in reference.iter().zip([(47, 29), (703, 33), (47, 29)]) {
        ensure!(
            record.seed == seed && record.leaf_count == leaves,
            "unexpected reference seed or count"
        );
        ensure!(
            record.sockets.len() == record.socket_count,
            "inconsistent reference socket count"
        );
        let (mut creation, mut dynamic) = (A::default(), A::DynamicParams::default());
        configure(&mut creation, &mut dynamic, seed);
        app.world_mut().entity_mut(root).insert((creation, dynamic));
        app.update();
        let (sockets, errors) = compare_output(&app, root, record, &oracle.template_bounds)?;
        snapshots.push(sockets);
        measurements.push(errors);
    }
    ensure!(
        snapshots[0] == snapshots[2],
        "seed 47 failed exact round trip"
    );
    println!("Seed 47 restored every socket exactly");
    pose::check::<A>(&mut app, &oracle.poses, pose_params)?;
    for (record, errors) in reference.iter().zip(measurements) {
        errors
            .check()
            .with_context(|| format!("seed {} exceeded Blender tolerances", record.seed))?;
    }
    Ok(())
}

fn compare_output(
    app: &App,
    root: Entity,
    record: &Reference,
    bounds: &[[f32; 3]],
) -> Result<(Vec<Socket>, Errors)> {
    let output = app
        .world()
        .get::<ComputedNodeOutput>(root)
        .context("root has no computed output")?;
    let points = &output.output_geo.points;
    ensure!(
        points.len() == record.socket_count,
        "seed {} produced {} sockets, expected {}",
        record.seed,
        points.len(),
        record.socket_count
    );
    check_attributes(points)?;
    let sockets: Vec<_> = (0..points.len())
        .map(|i| Socket {
            joint: points.attr_i32("joint", i),
            template: points.attr_i32("template", i),
            cohort: points.attr_i32("cohort", i),
            wood: points.attr_i32("wood", i),
            anchor_zup: points.positions[i].to_array(),
            frame_euler_zup: points.attr_vec3("frame", i).to_array(),
            stretch_zup: points.attr_vec3("stretch", i).to_array(),
            travel_zup: points.attr_vec3("travel", i).to_array(),
            birth: points.attr_f32("birth", i),
            full: points.attr_f32("full", i),
        })
        .collect();
    let leaves = sockets
        .iter()
        .filter(|s| (4..14).contains(&s.template))
        .count();
    ensure!(
        leaves == record.leaf_count,
        "seed {} produced {leaves} leaves, expected {}",
        record.seed,
        record.leaf_count
    );
    let mut errors = Errors::default();
    for (i, (actual, expected)) in sockets.iter().zip(&record.sockets).enumerate() {
        errors
            .measure(actual, expected, bounds)
            .with_context(|| format!("seed {} at socket {i}", record.seed))?;
    }
    println!(
        "Seed {}: {leaves} leaves, {} socket identities matched; creation {} µs, dynamic {} µs",
        record.seed,
        points.len(),
        output.creation_eval_us,
        output.dynamic_eval_us
    );
    println!("Maximum errors: {errors:?}");
    Ok((sockets, errors))
}

fn check_attributes(points: &PointTable) -> Result<()> {
    for name in [
        "joint", "template", "cohort", "wood", "frame", "stretch", "travel", "birth", "full",
    ] {
        let col = points
            .attributes
            .get(&(AttrDomainIr::Point, name.to_owned()))
            .with_context(|| format!("missing POINT attribute {name}"))?;
        let type_ok = match name {
            "joint" | "template" | "cohort" | "wood" => matches!(col, AttrColumn::Int(_)),
            "birth" | "full" => matches!(col, AttrColumn::Float(_)),
            _ => matches!(col, AttrColumn::Vec3(_)),
        };
        ensure!(
            type_ok && col.len() == points.len(),
            "invalid column {name}"
        );
    }
    Ok(())
}

#[derive(Default, Debug)]
struct Errors {
    anchor_m: f64,
    stretch: f64,
    stretch_displacement_m: f64,
    stretch_relative: f64,
    travel_m: f64,
    frame_radians: f64,
    growth: f64,
}

impl Errors {
    fn measure(&mut self, actual: &Socket, expected: &Socket, bounds: &[[f32; 3]]) -> Result<()> {
        ensure!(
            (actual.joint, actual.template, actual.cohort, actual.wood)
                == (
                    expected.joint,
                    expected.template,
                    expected.cohort,
                    expected.wood
                ),
            "socket identity differs: actual {actual:?}, expected {expected:?}"
        );
        let distance = |a: [f32; 3], b: [f32; 3]| {
            DVec3::from_array(a.map(f64::from)).distance(DVec3::from_array(b.map(f64::from)))
        };
        let rotate = |euler: [f32; 3]| {
            let [x, y, z] = euler.map(f64::from);
            DQuat::from_euler(EulerRot::ZYX, z, y, x)
        };
        let extent = bounds
            .get(usize::try_from(expected.template)?)
            .context("missing Blender template bounds")?;
        let extent = DVec3::from_array(extent.map(f64::from));
        ensure!(
            extent.is_finite() && extent.max_element() > 0.0,
            "invalid template bounds"
        );
        let scale = DVec3::from_array(expected.stretch_zup.map(f64::from));
        let scale_diff = DVec3::from_array(actual.stretch_zup.map(f64::from)) - scale;
        for (maximum, sample) in [
            (
                &mut self.stretch_displacement_m,
                (scale_diff * extent).length(),
            ),
            (
                &mut self.stretch_relative,
                (scale_diff.abs() / scale.abs().max(DVec3::ONE)).max_element(),
            ),
            (
                &mut self.anchor_m,
                distance(actual.anchor_zup, expected.anchor_zup),
            ),
            (
                &mut self.stretch,
                distance(actual.stretch_zup, expected.stretch_zup),
            ),
            (
                &mut self.travel_m,
                distance(actual.travel_zup, expected.travel_zup),
            ),
            (
                &mut self.frame_radians,
                rotate(actual.frame_euler_zup).angle_between(rotate(expected.frame_euler_zup)),
            ),
        ] {
            ensure!(sample.is_finite(), "non-finite socket transform");
            *maximum = maximum.max(sample);
        }
        for d in [actual.birth - expected.birth, actual.full - expected.full] {
            ensure!(d.is_finite(), "non-finite socket growth");
            self.growth = self.growth.max(f64::from(d.abs()));
        }
        Ok(())
    }

    fn check(&self) -> Result<()> {
        ensure!(
            self.anchor_m <= 1e-5 && self.travel_m <= 1e-5,
            "position mismatch: {self:?}"
        );
        ensure!(
            self.stretch_displacement_m <= 1e-5 && self.stretch_relative <= 1e-5,
            "stretch mismatch: {self:?}"
        );
        ensure!(self.frame_radians <= 1e-3, "orientation mismatch: {self:?}");
        ensure!(self.growth <= 1e-5, "growth mismatch: {self:?}");
        Ok(())
    }
}
