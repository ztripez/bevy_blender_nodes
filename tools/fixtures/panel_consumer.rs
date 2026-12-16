//! A consumer of the generated crates, run against headless Blender reference data.
use bevy::prelude::*;
use bevy_blender_nodes::{CompiledNodeAsset, ComputedNodeOutput, LoadedAssetPack};
use panel::{PanelCreationParams, PanelPlugin};
use serde::Deserialize;
use tiles::{TilesCreationParams, TilesDynamicParams, TilesPlugin};

#[derive(Deserialize)]
struct Snapshot {
    columns: i32,
    positions: Vec<[f32; 3]>,
    faces: Vec<Vec<u32>>,
}

fn main() {
    let snapshots: Vec<Snapshot> =
        serde_json::from_slice(include_bytes!("../grid-reference.json")).unwrap();
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .add_plugins((PanelPlugin::default(), TilesPlugin::default()));
    let panel = app.world_mut().spawn(PanelCreationParams::default()).id();
    let tiles = app.world_mut().spawn(TilesCreationParams::default()).id();
    for (step, snapshot) in snapshots.iter().enumerate() {
        if step > 0 {
            app.world_mut()
                .get_mut::<PanelCreationParams>(panel)
                .unwrap()
                .columns = snapshot.columns;
        }
        app.update();
        let result = app.world().get::<ComputedNodeOutput>(panel).unwrap();
        assert_eq!(result.generation_count, (step + 1) as u64);
        let mesh = &result.output_geo.points;
        assert_eq!(mesh.positions.len(), snapshot.positions.len());
        for (v, expected) in mesh.positions.iter().zip(&snapshot.positions) {
            assert!(v.distance(Vec3::from_array(*expected)) < 1e-6);
        }
        let faces: Vec<_> = mesh
            .face_offsets
            .windows(2)
            .map(|w| &mesh.face_corners[w[0] as usize..w[1] as usize])
            .collect();
        assert_eq!(faces, snapshot.faces);
        assert_eq!(result.active_triangles, 2 * snapshot.faces.len());
        assert_eq!(result.placed_parts.len(), 1);
    }

    let context = PanelCreationParams::static_context();
    let enamel = &context.materials_meta[0];
    assert_eq!(enamel.name, "Enamel");
    assert_eq!(enamel.base_color_factor, [0.6, 0.05, 0.03, 1.0]);
    assert!((enamel.roughness_factor - 0.7).abs() < 1e-6);

    let pack = app
        .world()
        .resource::<LoadedAssetPack<TilesCreationParams>>();
    assert_eq!(pack.unique_packed_triangles, 2);
    assert!(pack.base_materials[0].base_color_texture.is_some());
    let result = app.world().get::<ComputedNodeOutput>(tiles).unwrap();
    assert_eq!(result.active_triangles, 2);
    assert_eq!(result.placed_parts[0].morph_weights[0], 0.5);
    app.world_mut()
        .get_mut::<TilesDynamicParams>(tiles)
        .unwrap()
        .lift = 0.375;
    app.update();
    let result = app.world().get::<ComputedNodeOutput>(tiles).unwrap();
    assert_eq!(result.generation_count, 1);
    assert_eq!(result.placed_parts[0].morph_weights[0], 0.75);
    println!(
        "Blender grid topology and material matched for 3 → 5 → 3 columns; embedded textured tile and driven shape key passed."
    );
}
