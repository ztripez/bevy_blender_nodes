//! A minimal game using the Picket Fence plugin that Blender's Save as Bevy 0.20 Plugin wrote.
//!
//! `ecs <reference.json>` spawns the fence in a headless app without a graphics device. It
//! compares the fence's meshes and material with Blender's evaluated mesh, then changes the
//! `posts` and `top_rail` modifier inputs on the running entity and compares again.
//!
//! `render <reference.json> <out.png>` does the same in a full renderer drawing offscreen into
//! an image on the GPU (no window or display), saves the frame and checks the fence covers it.
use anyhow::{Context, Result, bail, ensure};
use bevy::{
    app::SubApps,
    asset::RenderAssetUsages,
    camera::{ClearColorConfig, RenderTarget},
    image::Image,
    mesh::VertexAttributeValues,
    pbr::ExtendedMaterial,
    prelude::{
        App, AssetApp, AssetPlugin, Assets, Camera, Camera3d, Children, Color, DefaultPlugins,
        DetectChangesMut, DirectionalLight, Entity, ImagePlugin, Mesh, Mesh3d, MeshMaterial3d,
        MinimalPlugins, On, PluginGroup, Shader, StandardMaterial, Transform, TransformPlugin,
        Vec3, Visibility, WindowPlugin, World, default,
    },
    render::{
        RenderPlugin,
        render_resource::{PollType, TextureFormat},
        renderer::RenderDevice,
        view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    },
    window::ExitCondition,
};
use bevy_blender_nodes::core::AttrColumn;
use bevy_blender_nodes::ir::AttrDomainIr;
use bevy_blender_nodes::{ComputedNodeOutput, ManagedProceduralChild};
use fence_plugin::{
    FenceCreationParams as Fence, FenceDynamicParams, FenceMaterialExt, FencePlugin,
    static_asset_context,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

type Paint = ExtendedMaterial<StandardMaterial, FenceMaterialExt>;

/// The run-time input changes, named as in the Blender reference.
fn cases() -> Vec<(&'static str, Fence)> {
    let default = Fence::default();
    vec![
        ("default", default.clone()),
        (
            "more_posts",
            Fence {
                posts: 8,
                ..default.clone()
            },
        ),
        (
            "no_rail",
            Fence {
                top_rail: false,
                ..default.clone()
            },
        ),
        ("default", default),
    ]
}

#[derive(Debug)]
struct Measured {
    vertices: usize,
    points: usize,
    triangles: usize,
    materials: Vec<String>,
    paint: Option<[f32; 4]>,
}

/// The fence's visible child meshes and their materials, as the game sees them.
fn measure(world: &World, root: Entity) -> Result<Measured> {
    let output = world
        .get::<ComputedNodeOutput>(root)
        .context("no procedural output")?;
    let meshes = world.resource::<Assets<Mesh>>();
    let paints = world.resource::<Assets<Paint>>();
    let names = &static_asset_context().materials_meta;
    let (mut vertices, mut triangles) = (0, 0);
    let mut points = BTreeSet::new();
    let mut materials = BTreeSet::new();
    for &child in world
        .get::<Children>(root)
        .context("the fence has no children")?
        .iter()
    {
        let entity = world.entity(child);
        let Some(part) = entity.get::<ManagedProceduralChild>() else {
            continue;
        };
        if entity.get::<Visibility>() == Some(&Visibility::Hidden) {
            continue;
        }
        let mesh = meshes
            .get(&entity.get::<Mesh3d>().context("a part has no mesh")?.0)
            .context("missing mesh asset")?;
        let material = entity
            .get::<MeshMaterial3d<Paint>>()
            .context("a part has no paint")?;
        ensure!(paints.get(&material.0).is_some(), "missing material asset");
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            bail!("a part has no positions");
        };
        vertices += positions.len();
        triangles += mesh.indices().map_or(positions.len(), |i| i.len()) / 3;
        points.extend(
            positions
                .iter()
                .map(|p| p.map(|c| (c * 1e4).round() as i64)),
        );
        let slot = usize::try_from(part.material_index)?;
        materials.insert(
            names
                .get(slot)
                .context("unknown material slot")?
                .name
                .clone(),
        );
    }
    let paint = match output
        .output_geo
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "paint".to_string()))
    {
        Some(AttrColumn::Color(values)) => values.first().copied(),
        _ => None,
    };
    Ok(Measured {
        vertices,
        points: points.len(),
        triangles,
        materials: materials.into_iter().collect(),
        paint,
    })
}

/// Compares one case with Blender's evaluated mesh.
fn compare(name: &str, got: &Measured, reference: &Value) -> Result<()> {
    let want = &reference["cases"][name];
    let count = |key: &str| {
        want[key]
            .as_u64()
            .map(|v| v as usize)
            .context("bad reference")
    };
    println!(
        "{name:10} Blender {} points {} corners {} triangles | Bevy {} vertices, {} distinct positions, {} triangles, {:?}",
        count("points")?,
        count("corners")?,
        count("triangles")?,
        got.vertices,
        got.points,
        got.triangles,
        got.materials
    );
    ensure!(
        got.triangles == count("triangles")?,
        "{name}: triangle count differs"
    );
    ensure!(
        got.points == count("points")?,
        "{name}: distinct vertex positions differ"
    );
    ensure!(
        (count("points")?..=count("corners")?).contains(&got.vertices),
        "{name}: {} vertices is outside Blender's point to corner range",
        got.vertices
    );
    let materials: Vec<String> = serde_json::from_value(want["materials"].clone())?;
    ensure!(got.materials == materials, "{name}: materials differ");
    let paint: Vec<f32> = serde_json::from_value(want["paint"].clone())?;
    let got_paint = got.paint.context("no paint attribute")?;
    ensure!(
        got_paint
            .iter()
            .zip(&paint)
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "{name}: paint {got_paint:?} differs from {paint:?}"
    );
    Ok(())
}

fn ecs(reference: &Value) -> Result<()> {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        bevy::mesh::MeshPlugin,
    ))
    .init_asset::<Shader>()
    .add_plugins(FencePlugin::default());
    app.finish();
    app.cleanup();
    let root = app
        .world_mut()
        .spawn((Fence::default(), FenceDynamicParams::default()))
        .id();
    for (name, inputs) in cases() {
        app.world_mut()
            .entity_mut(root)
            .get_mut::<Fence>()
            .context("missing fence inputs")?
            .set_if_neq(inputs);
        app.update();
        compare(name, &measure(app.world(), root)?, reference)?;
    }
    Ok(())
}

/// A renderer without a window: the camera draws into an image and the loop is driven here.
struct Offscreen(SubApps);

impl Offscreen {
    fn new() -> Self {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .set(RenderPlugin {
                    synchronous_pipeline_compilation: true,
                    ..default()
                }),
        )
        .add_plugins(FencePlugin::default());
        app.finish();
        app.cleanup();
        Self(std::mem::take(app.sub_apps_mut()))
    }

    fn world(&mut self) -> &mut World {
        self.0.main.world_mut()
    }

    /// One frame, waiting until the GPU has finished it.
    fn update(&mut self) -> Result<()> {
        self.0.update();
        self.0
            .main
            .world()
            .resource::<RenderDevice>()
            .wgpu_device()
            .poll(PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| anyhow::anyhow!("GPU poll failed: {e}"))?;
        Ok(())
    }
}

fn render(reference: &Value, out: &Path) -> Result<()> {
    let (width, height) = (640, 360);
    let mut gpu = Offscreen::new();
    let mut target = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    target.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let image = gpu.world().resource_mut::<Assets<Image>>().add(target);
    gpu.world().spawn((
        Camera3d::default(),
        Camera {
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        RenderTarget::from(image.clone()),
        Transform::from_xyz(2.0, 1.4, 4.5).looking_at(Vec3::new(2.0, 0.5, 0.0), Vec3::Y),
    ));
    gpu.world().spawn((
        DirectionalLight {
            illuminance: 8000.0,
            ..default()
        },
        Transform::from_xyz(3.0, 6.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let root = gpu
        .world()
        .spawn((Fence::default(), FenceDynamicParams::default()))
        .id();
    for _ in 0..8 {
        gpu.update()?;
    }
    compare("default", &measure(gpu.world(), root)?, reference)?;
    let frame: Arc<Mutex<Option<Image>>> = Arc::default();
    let sink = Arc::clone(&frame);
    gpu.world()
        .spawn(Screenshot::image(image))
        .observe(save_to_disk(out.to_path_buf()))
        .observe(move |captured: On<ScreenshotCaptured>| {
            if let Ok(mut slot) = sink.lock() {
                *slot = Some(captured.image.clone());
            }
        });
    for _ in 0..4 {
        gpu.update()?;
    }
    let frame = frame
        .lock()
        .ok()
        .and_then(|f| f.clone())
        .context("no frame was read back")?;
    let data = frame.data.context("the frame has no pixels")?;
    let lit = data
        .chunks_exact(4)
        .filter(|p| p[0] > 8 || p[1] > 8 || p[2] > 8)
        .count();
    let total = (width * height) as usize;
    // An unbuilt shader draws magenta; the fence's wood tones are warm and not magenta.
    let magenta = data
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] > 200)
        .count();
    println!(
        "render     {lit} of {total} pixels show the fence, {magenta} magenta; saved {}",
        out.display()
    );
    ensure!(lit * 50 > total, "the fence covers under 2% of the frame");
    ensure!(
        magenta * 100 < lit,
        "the fence renders with the error shader"
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let reference: Value = serde_json::from_str(&std::fs::read_to_string(
        args.get(2).context("reference.json")?,
    )?)?;
    match args.get(1).map(String::as_str) {
        Some("ecs") => ecs(&reference),
        Some("render") => render(&reference, Path::new(args.get(3).context("output PNG")?)),
        _ => bail!("usage: fence-game ecs|render <reference.json> [out.png]"),
    }
}
