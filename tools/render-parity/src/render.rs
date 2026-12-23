//! Headless Bevy render of one generated plugin's material on the parity scene.

use crate::scene::{MeshData, Scene};
use anyhow::anyhow;
use bevy::{
    app::PluginsState,
    camera::{Exposure, RenderTarget},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    light::GlobalAmbientLight,
    pbr::ExtendedMaterial,
    prelude::*,
    render::{
        RenderPlugin,
        render_resource::{TextureFormat, TextureUsages},
        view::window::screenshot::{Screenshot, ScreenshotCaptured},
    },
};
use bevy_blender_nodes::{
    CompiledNodeAsset, CompiledNodePlugin, LoadedAssetPack, ir::PackedMesh,
    packed_mesh_to_bevy_mesh,
};
use std::{path::Path, sync::mpsc::channel, time::Duration};

/// Frames to run before the capture, so every pipeline is ready.
const WARMUP_FRAMES: usize = 8;
/// Frames to wait for the GPU readback.
const READBACK_FRAMES: usize = 600;

/// Blender Z-up to Bevy Y-up.
fn bevy_axes(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[2], -v[1])
}

fn bevy_mesh(data: &MeshData, extra: &[bevy_blender_nodes::ExtraVertexAttrSpec]) -> Mesh {
    let packed = PackedMesh {
        mesh_id: 0,
        name: data.name.clone(),
        positions: data.positions.clone(),
        normals: data.normals.clone(),
        uv0: data.uv0.clone(),
        tangents: Vec::new(),
        colors: None,
        custom_attributes: Vec::new(),
        morph_targets: Vec::new(),
        indices: data.indices.clone(),
    };
    let mut mesh = packed_mesh_to_bevy_mesh(&packed, extra);
    // MikkTSpace tangents, like Blender's for the UV map; normal maps need them.
    if let Err(err) = mesh.generate_tangents() {
        warn!("no tangents for {}: {err}", data.name);
    }
    mesh
}

/// Renders material `material` of plugin asset `A` on `scene` and writes an RGBA8 PNG to `out`.
///
/// The camera has unit exposure, no tonemapping, no dithering and no MSAA, and renders into an
/// sRGB target like Blender's Standard view transform. The sun casts no shadow and there is
/// no ambient or environment light, so the image holds direct lighting only.
///
/// # Errors
///
/// Returns an error when the asset pack has no such material or the readback fails.
pub fn render<A: CompiledNodeAsset + Default>(
    scene: &Scene,
    material: usize,
    out: &Path,
) -> anyhow::Result<()> {
    let mut app = App::new();
    app.insert_resource(ClearColor(Color::NONE))
        .insert_resource(GlobalAmbientLight {
            color: Color::BLACK,
            brightness: 0.0,
            affects_lightmapped_meshes: true,
        })
        .add_plugins(DefaultPlugins.set(RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..default()
        }))
        .add_plugins(CompiledNodePlugin::<A>::default());
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();

    let [width, height] = scene.resolution;
    let mut image = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    spawn_scene::<A>(&mut app, scene, material, &target)?;

    for _ in 0..WARMUP_FRAMES {
        app.update();
    }
    let (sender, receiver) = channel();
    app.world_mut().spawn(Screenshot::image(target)).observe(
        move |event: On<ScreenshotCaptured>| {
            let _ = sender.send(event.image.clone());
        },
    );
    for _ in 0..READBACK_FRAMES {
        app.update();
        if let Ok(frame) = receiver.try_recv() {
            return save_png(&frame, out);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    anyhow::bail!("the GPU readback did not arrive")
}

fn spawn_scene<A: CompiledNodeAsset + Default>(
    app: &mut App,
    scene: &Scene,
    material: usize,
    target: &Handle<Image>,
) -> anyhow::Result<()> {
    let world = app.world_mut();
    let (base, extra) = {
        let pack = world.resource::<LoadedAssetPack<A>>();
        let base = pack
            .base_materials
            .get(material)
            .ok_or_else(|| anyhow!("{} has no material {material}", A::ASSET_NAME))?
            .clone();
        (
            base,
            pack.extra_textures
                .get(material)
                .cloned()
                .unwrap_or_default(),
        )
    };
    let index = u32::try_from(material)?;
    let extension =
        A::default().build_material_ext(&A::DynamicParams::default(), index, [0.0; 4], &extra);
    let handle = world
        .resource_mut::<Assets<ExtendedMaterial<StandardMaterial, A::MaterialExt>>>()
        .add(ExtendedMaterial { base, extension });
    for data in scene.meshes() {
        let mesh = bevy_mesh(&data, A::EXTRA_VERTEX_ATTRIBUTES);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        world.spawn((Mesh3d(mesh), MeshMaterial3d(handle.clone())));
    }

    let cam = &scene.camera;
    world.spawn((
        Camera3d::default(),
        RenderTarget::Image(target.clone().into()),
        // Unit exposure: `1 / (1.2 * 2^ev100)` is 1, so lux are Blender's W/m².
        Exposure {
            ev100: -(1.2_f32).log2(),
        },
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Projection::Perspective(PerspectiveProjection {
            fov: cam.fov_y_degrees.to_radians(),
            near: cam.clip_start,
            far: cam.clip_end,
            aspect_ratio: scene.resolution[0] as f32 / scene.resolution[1] as f32,
            ..default()
        }),
        Transform::from_translation(bevy_axes(cam.location))
            .looking_at(bevy_axes(cam.target), Vec3::Y),
    ));
    let to_light = bevy_axes(scene.sun.direction_to_light).normalize();
    world.spawn((
        DirectionalLight {
            color: Color::WHITE,
            illuminance: scene.sun.strength,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(-to_light, Vec3::Y),
    ));
    Ok(())
}

fn save_png(frame: &Image, out: &Path) -> anyhow::Result<()> {
    let size = frame.texture_descriptor.size;
    let data = frame
        .data
        .clone()
        .ok_or_else(|| anyhow!("the captured image has no pixel data"))?;
    let image = image::RgbaImage::from_raw(size.width, size.height, data)
        .ok_or_else(|| anyhow!("the captured image has an unexpected size"))?;
    image
        .save(out)
        .map_err(|err| anyhow!("writing {}: {err}", out.display()))
}
