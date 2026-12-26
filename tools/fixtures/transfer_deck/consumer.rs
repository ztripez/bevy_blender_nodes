//! Read actual child meshes and material uniforms from the generated ECS systems.
//! No adapter, shader compiler or graphics device is needed for either operation.
mod materials;
use anyhow::{Context, Result, ensure};
use bevy::{
    mesh::VertexAttributeValues,
    pbr::ExtendedMaterial,
    prelude::{
        App, AssetApp, AssetId, AssetPlugin, Assets, Children, DetectChangesMut, Entity,
        GlobalTransform, ImagePlugin, Mesh, Mesh3d, MeshMaterial3d, MinimalPlugins, Shader,
        StandardMaterial, Transform, TransformPlugin, Vec3, Visibility, World,
    },
};
use bevy_blender_nodes::{
    ComputedNodeOutput, ManagedProceduralChild, ProceduralInstance, ProceduralOverride,
};
use bevy_transferdeck_plugin::{
    TransferDeckCreationParams as Creation, TransferDeckDynamicParams as Weather,
    TransferDeckMaterialExt, TransferDeckPlugin, static_asset_context,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, io::BufWriter, path::Path, time::Instant};

#[derive(Clone, Debug, Deserialize)]
struct Case {
    name: String,
    roller_count: i32,
    pitch: f32,
    deck_width: f32,
    height: f32,
    rain: f32,
}

impl Case {
    fn creation(&self) -> Creation {
        Creation {
            roller_count: self.roller_count,
            pitch: self.pitch,
            deck_width: self.deck_width,
            height: self.height,
        }
    }

    fn set(&self, app: &mut App, root: Entity) -> Result<()> {
        let mut entity = app.world_mut().entity_mut(root);
        entity
            .get_mut::<Creation>()
            .context("missing geometry controls")?
            .set_if_neq(self.creation());
        entity
            .get_mut::<Weather>()
            .context("missing weather controls")?
            .set_if_neq(Weather { rain: self.rain });
        Ok(())
    }
}

type Finish = ExtendedMaterial<StandardMaterial, TransferDeckMaterialExt>;
type Bindings = BTreeMap<u32, (Entity, AssetId<Mesh>, AssetId<Finish>)>;

fn headless() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        bevy::mesh::MeshPlugin,
    ))
    .init_asset::<Shader>()
    .add_plugins(TransferDeckPlugin::default());
    app.finish();
    app.cleanup();
    app
}

#[derive(Serialize, PartialEq)]
struct Geometry {
    materials: Vec<String>,
    positions: Vec<[f32; 3]>,
    triangles: Vec<[usize; 4]>,
}

fn inspect(
    world: &World,
    root: Entity,
    rain: f32,
    generation: u64,
    mut geometry: Option<&mut Geometry>,
) -> Result<Bindings> {
    let result = world
        .get::<ComputedNodeOutput>(root)
        .ok_or_else(|| anyhow::anyhow!("no procedural output"))?;
    ensure!(
        result.generation_count == generation,
        "generation counter changed unexpectedly"
    );
    let finishes = world.resource::<Assets<Finish>>();
    let meshes = world.resource::<Assets<Mesh>>();
    let mut bindings = BTreeMap::new();
    let mut total = 0;
    for &child in world
        .get::<Children>(root)
        .ok_or_else(|| anyhow::anyhow!("empty conveyor"))?
        .iter()
    {
        let entity = world.entity(child);
        let Some(part) = entity.get::<ManagedProceduralChild>() else {
            continue;
        };
        if entity.get::<Visibility>() == Some(&Visibility::Hidden) {
            continue;
        }
        let mesh_handle = &entity
            .get::<Mesh3d>()
            .ok_or_else(|| anyhow::anyhow!("missing mesh"))?
            .0;
        let material_handle = &entity
            .get::<MeshMaterial3d<Finish>>()
            .ok_or_else(|| anyhow::anyhow!("missing surface"))?
            .0;
        let finish = finishes
            .get(material_handle)
            .ok_or_else(|| anyhow::anyhow!("missing surface asset"))?;
        let uniforms = &finish.extension.uniforms;
        ensure!(uniforms.params_0.x == rain, "incorrect rain uniform");
        let slot = part.material_index;
        ensure!(
            uniforms.material_info.x == slot as f32,
            "incorrect slot uniform"
        );
        ensure!(
            bindings
                .insert(slot, (child, mesh_handle.id(), material_handle.id()))
                .is_none(),
            "unexpected second mesh for slot {slot}"
        );
        let mesh = meshes
            .get(mesh_handle)
            .ok_or_else(|| anyhow::anyhow!("missing mesh asset"))?;
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            anyhow::bail!("missing positions")
        };
        ensure!(
            !mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT),
            "unexpected tangent stream on an unmapped finish"
        );
        let index_count = mesh
            .indices()
            .map_or(positions.len(), |indices| indices.len());
        ensure!(
            index_count > 0 && index_count == part.triangle_count * 3,
            "incorrect triangle count"
        );
        total += part.triangle_count;
        if let Some(record) = geometry.as_deref_mut() {
            let tf = entity
                .get::<GlobalTransform>()
                .ok_or_else(|| anyhow::anyhow!("no transform"))?;
            let start = record.positions.len();
            for point in positions {
                let v = tf.transform_point(Vec3::from_array(*point));
                ensure!(v.is_finite(), "non-finite vertex");
                // Invert the plugin's Blender Z-up to Bevy Y-up conversion.
                record.positions.push([v.x, -v.z, v.y]);
            }
            let indices = mesh.indices().map_or_else(
                || (0..positions.len()).collect::<Vec<_>>(),
                |data| data.iter().collect(),
            );
            for triangle in indices.as_chunks::<3>().0 {
                ensure!(
                    triangle.iter().all(|i| *i < positions.len()),
                    "bad mesh index"
                );
                record.triangles.push([
                    slot as usize,
                    start + triangle[0],
                    start + triangle[1],
                    start + triangle[2],
                ]);
            }
        }
    }
    ensure!(
        bindings.len() == 6 && bindings.len() == result.active_part_entities,
        "missing material group"
    );
    ensure!(
        total == result.active_triangles,
        "reported triangles differ from mesh"
    );
    Ok(bindings)
}

/// Exercise one conveyor while another uses a distinct rain value in the same world.
fn check(out: &Path) -> Result<()> {
    let mut app = headless();
    let root = app
        .world_mut()
        .spawn((Creation::default(), Weather::default()))
        .id();
    let peer = app
        .world_mut()
        .spawn((Creation::default(), Weather { rain: 0.375 }))
        .id();
    let mut generation = 0;
    let mut previous = None;
    let mut last_bindings = Bindings::new();
    let mut peer_bindings = None;
    let mut initial: Option<Vec<u8>> = None;
    let cases: Vec<Case> = serde_json::from_str(include_str!("cases.json"))?;
    ensure!(
        cases.len() == 13
            && cases
                .last()
                .is_some_and(|case| case.creation() == Creation::default()),
        "incomplete test sequence"
    );
    for case in cases {
        let changed = previous.as_ref() != Some(&case.creation());
        generation += u64::from(changed);
        if generation == 1 {
            ensure!(
                case.creation() == Creation::default(),
                "unexpected authored defaults"
            );
        }
        case.set(&mut app, root)?;
        app.update();
        let mut mesh = Geometry {
            materials: static_asset_context()
                .materials_meta
                .iter()
                .map(|m| m.name.clone())
                .collect(),
            positions: vec![],
            triangles: vec![],
        };
        let bindings = inspect(app.world(), root, case.rain, generation, Some(&mut mesh))?;
        let other = inspect(app.world(), peer, 0.375, 1, None)?;
        ensure!(
            bindings
                .iter()
                .all(|(slot, (_, _, mat))| other[slot].2 != *mat),
            "material shared across roots"
        );
        ensure!(
            peer_bindings.get_or_insert_with(|| other.clone()) == &other,
            "stationary conveyor changed"
        );
        if !changed {
            ensure!(
                last_bindings == bindings,
                "weather replaced child, mesh or material"
            );
        } else if !last_bindings.is_empty() {
            ensure!(
                last_bindings.iter().all(|(slot, (child, _, mat))| (
                    bindings[slot].0,
                    bindings[slot].2
                ) == (*child, *mat)),
                "resize replaced child or material"
            );
        }
        if case.creation() == Creation::default() {
            let bytes = serde_json::to_vec(&mesh)?;
            if let Some(first) = &initial {
                ensure!(*first == bytes, "geometry did not restore exactly");
            } else {
                initial = Some(bytes);
            }
        }
        let mut writer = BufWriter::new(File::create(out.join(format!("{}.json", case.name)))?);
        serde_json::to_writer(&mut writer, &mesh)?;
        std::io::Write::flush(&mut writer)?;
        println!(
            "{:12}  generation {generation}  rain {:.2}  {} triangles",
            case.name,
            case.rain,
            mesh.triangles.len()
        );
        previous = Some(case.creation());
        last_bindings = bindings;
    }
    let (child, _, _) = last_bindings.values().next().context("no parts")?;
    check_override(&mut app, root, *child)
}

/// A game places a part itself, keeps it in place through a resize, and then gives it back.
fn check_override(app: &mut App, root: Entity, child: Entity) -> Result<()> {
    let placed = |app: &App| {
        let part = app.world().entity(child);
        part.get::<Transform>()
            .copied()
            .zip(part.get::<Visibility>().copied())
    };
    let own = (Transform::from_xyz(3.0, 4.0, 5.0), Visibility::Hidden);
    app.world_mut()
        .entity_mut(child)
        .insert(ProceduralOverride {
            transform: Some(own.0),
            visibility: Some(own.1),
        });
    app.world_mut()
        .get_mut::<Creation>(root)
        .context("missing geometry controls")?
        .roller_count = 24;
    app.update();
    ensure!(
        placed(app) == Some(own),
        "a resize moved a part that the game had placed"
    );
    app.world_mut()
        .entity_mut(child)
        .remove::<ProceduralOverride>();
    app.update();
    let part = app
        .world()
        .get::<ProceduralInstance>(child)
        .context("missing generated pose")?;
    ensure!(
        placed(app) == Some((part.transform, part.visibility)),
        "the part did not return to its generated pose"
    );
    println!("A part placed by the game stayed in place through a resize");
    Ok(())
}

fn distribution(samples: &mut [f64]) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    (
        samples[samples.len() / 2],
        samples[(samples.len() * 95).div_ceil(100) - 1],
    )
}

/// Report total wall time of headless app.update() with inputs already set.
fn profile() -> Result<()> {
    ensure!(!cfg!(debug_assertions), "use --release for profiling");
    println!("roots,mode,samples,median_us,p95_us,creation_median_us,assembly_median_us");
    for count in [1, 8, 32] {
        let mut app = headless();
        let roots: Vec<_> = (0..count)
            .map(|_| {
                app.world_mut()
                    .spawn((Creation::default(), Weather::default()))
                    .id()
            })
            .collect();
        app.update();
        for mode in ["idle", "rain", "resize"] {
            if mode == "resize" && count > 8 {
                continue;
            }
            let n = if mode == "resize" { 100 } else { 500 };
            let mut timings = Vec::new();
            let mut creation = Vec::new();
            let mut assembly = Vec::new();
            for i in 0..n + 20 {
                for &root in &roots {
                    match mode {
                        "rain" => {
                            app.world_mut()
                                .get_mut::<Weather>(root)
                                .context("no weather")?
                                .rain = if i % 2 == 0 { 0.5 } else { 1.0 }
                        }
                        "resize" => {
                            app.world_mut()
                                .get_mut::<Creation>(root)
                                .context("no geometry")?
                                .roller_count = if i % 2 == 0 { 31 } else { 32 }
                        }
                        _ => (),
                    }
                }
                let now = Instant::now();
                app.update();
                if i >= 20 {
                    timings.push(now.elapsed().as_secs_f64() * 1e6);
                    // These counters retain the last build on idle and weather-only frames.
                    if mode == "resize" {
                        let output = app
                            .world()
                            .get::<ComputedNodeOutput>(roots[0])
                            .context("no output")?;
                        creation.push(output.creation_eval_us as f64);
                        assembly.push(output.dynamic_eval_us as f64);
                    }
                }
            }
            let generation = if mode == "resize" { 121 } else { 1 };
            let rain = if mode == "idle" { 0.0 } else { 1.0 };
            for &root in &roots {
                inspect(app.world(), root, rain, generation, None)?;
            }
            let (median, p95) = distribution(&mut timings);
            let stages = if mode == "resize" {
                format!(
                    "{},{}",
                    distribution(&mut creation).0,
                    distribution(&mut assembly).0
                )
            } else {
                ",".to_owned()
            };
            println!("{count},{mode},{n},{median:.3},{p95:.3},{stages}");
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("profile") {
        return profile();
    }
    let out = Path::new("../measured");
    std::fs::create_dir(out)?;
    check(out)?;
    materials::check(
        Path::new("../export/deck.bbn.json"),
        Path::new("../reference/cycles.json"),
        &out.join("materials.json"),
    )
}
