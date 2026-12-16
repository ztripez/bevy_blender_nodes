//! Render the generated Lingonberry crate under fixed lighting using the master's Whole shoot camera.
//! Build this file as a binary of a consumer with the generated crate named lingonberry_candidate.
use bevy::{
    app::PluginsState,
    camera::{Exposure, RenderTarget},
    core_pipeline::tonemapping::Tonemapping,
    prelude::*,
    render::{
        RenderPlugin,
        render_resource::{TextureFormat, TextureUsages},
        view::window::screenshot::{Screenshot, ScreenshotCaptured},
    },
};
use lingonberry_candidate::{
    LingonberryCreationParams, LingonberryDynamicParams, LingonberryPlugin,
};
use std::{path::PathBuf, sync::mpsc::channel, time::Duration};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let output = PathBuf::from(args.next().expect("supply a capture directory"));
    let mut creation = LingonberryCreationParams::default();
    if let Some(flag) = args.next() {
        assert_eq!(flag, "--seed");
        creation.seed = args
            .next()
            .expect("supply a seed")
            .to_string_lossy()
            .parse()
            .expect("expected an integer seed");
        assert!(args.next().is_none(), "unexpected arguments after --seed");
    }
    std::fs::create_dir_all(&output).unwrap();
    let mut app = App::new();
    app.insert_resource(ClearColor(Color::srgb(0.13, 0.14, 0.14)));
    app.add_plugins(DefaultPlugins.set(RenderPlugin {
        synchronous_pipeline_compilation: true,
        ..default()
    }));
    app.add_plugins(LingonberryPlugin::default());
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let mut image = Image::new_target_texture(900, 600, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let zup_to_yup = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    app.world_mut().spawn((
        Camera3d::default(),
        RenderTarget::Image(target.clone().into()),
        Exposure::BLENDER,
        Tonemapping::Linear,
        Msaa::Off,
        Projection::Perspective(PerspectiveProjection {
            fov: 2.0 * (24.0_f32 / (2.0 * 90.0)).atan(),
            near: 0.001,
            ..default()
        }),
        Transform::from_translation(zup_to_yup * Vec3::new(-0.101561, -0.493795, 0.278518))
            .with_rotation(zup_to_yup * Quat::from_xyzw(0.560662, -0.052647, -0.077257, 0.82275)),
    ));
    for (pos, lux) in [
        (Vec3::new(-0.26, 0.47, 0.083), 9500.0),
        (Vec3::new(0.2, 0.3, 0.25), 3000.0),
    ] {
        app.world_mut().spawn((
            DirectionalLight {
                illuminance: lux,
                ..default()
            },
            Transform::from_translation(pos).looking_at(Vec3::Y * 0.1, Vec3::Y),
        ));
    }
    let entity = app
        .world_mut()
        .spawn((creation, LingonberryDynamicParams::default()))
        .id();
    for (name, water, beads, ice, snow) in [
        ("dry", 0.0, 0.0, 0.0, 0.0),
        ("dew", 0.2, 0.75, 0.0, 0.0),
        ("rain", 1.0, 0.35, 0.0, 0.0),
        ("thaw", 0.58, 0.35, 0.43, 0.38),
    ] {
        {
            let mut params = app
                .world_mut()
                .get_mut::<LingonberryDynamicParams>(entity)
                .unwrap();
            params.export_sockets = false;
            params.water = water;
            params.beads = beads;
            params.ice = ice;
            params.snow = snow;
        }
        for _ in 0..12 {
            app.update();
        }
        let (sender, receiver) = channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(move |event: On<ScreenshotCaptured>| {
                sender.send(event.image.clone()).unwrap();
            });
        let mut captured = None;
        for _ in 0..180 {
            app.update();
            if let Ok(frame) = receiver.try_recv() {
                captured = Some(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        captured
            .expect("readback timed out")
            .try_into_dynamic()
            .unwrap()
            .save(output.join(format!("{name}.png")))
            .unwrap();
    }
}
