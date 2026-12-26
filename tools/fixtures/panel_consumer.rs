//! A consumer of the generated crates, run against headless Blender reference data.
use bevy::prelude::*;
use bevy_blender_nodes::{CompiledNodeAsset, ComputedNodeOutput, LoadedAssetPack};
use panel::{PanelCreationParams, PanelPlugin};
use racks::{RacksCreationParams, RacksPlugin};
use serde::Deserialize;
use sites::{SitesCreationParams, SitesPlugin};
use tiles::{TilesCreationParams, TilesDynamicParams, TilesPlugin};

#[derive(Deserialize)]
struct Snapshot {
    columns: i32,
    positions: Vec<[f32; 3]>,
    faces: Vec<Vec<u32>>,
}

#[derive(Deserialize)]
struct TileSnapshot {
    lift: f32,
    parts: Vec<Tile>,
}

#[derive(Deserialize)]
struct Tile {
    name: String,
    points: [[f32; 3]; 4],
}

fn check_tiles(app: &mut App, tiles: Entity) {
    let snapshots: Vec<TileSnapshot> =
        serde_json::from_slice(include_bytes!("../tiles-reference.json")).unwrap();
    for snapshot in snapshots {
        app.world_mut()
            .get_mut::<TilesDynamicParams>(tiles)
            .unwrap()
            .lift = snapshot.lift;
        app.update();
        let result = app.world().get::<ComputedNodeOutput>(tiles).unwrap();
        assert_eq!(result.generation_count, 1);
        assert_eq!(result.active_triangles, 2 * snapshot.parts.len());
        assert_eq!(result.placed_parts.len(), snapshot.parts.len());
        let mut sizes: Vec<_> = result
            .placed_parts
            .iter()
            .filter_map(|p| p.instance_attributes.get("size").map(|v| v.as_f32()))
            .collect();
        sizes.sort_by(f32::total_cmp);
        assert_eq!(sizes, [0.25, 0.25, 1.25, 1.25]);
        // The same mesh occurs in both a group and a picked instance. Match
        // each placement exactly once, independent of dependency graph order.
        let mut expected = snapshot.parts;
        for part in &result.placed_parts {
            assert_eq!(part.morph_weights[0], snapshot.lift * 2.0);
            let points =
                [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z].map(|p| part.transform.transform_point(p));
            let index = expected
                .iter()
                .position(|tile| {
                    *tile.name == *part.name
                        && points
                            .iter()
                            .zip(tile.points)
                            .all(|(p, q)| p.distance(Vec3::from_array(q)) < 1e-5)
                })
                .unwrap_or_else(|| panic!("unexpected placement of {} at {points:?}", part.name));
            expected.swap_remove(index);
        }
    }
}

#[derive(Deserialize)]
struct RackSnapshot {
    depth: i32,
    full: bool,
    reorder: bool,
    children: RackGeometry,
    mesh: RackGeometry,
}

#[derive(Deserialize)]
struct RackGeometry {
    slots: Vec<i32>,
    positions: Vec<[f32; 3]>,
    faces: Vec<Vec<u32>>,
}

fn check_racks(app: &mut App) {
    let snapshots: Vec<RackSnapshot> =
        serde_json::from_slice(include_bytes!("../racks-reference.json")).unwrap();
    let root = app.world_mut().spawn_empty().id();
    let library = &RacksCreationParams::static_context().collections;
    for snapshot in snapshots {
        app.world_mut()
            .entity_mut(root)
            .insert(RacksCreationParams {
                levels: snapshot.depth,
                full: snapshot.full,
                reorder: snapshot.reorder,
            });
        app.update();
        let result = app.world().get::<ComputedNodeOutput>(root).unwrap();
        assert_eq!(result.active_triangles, 24);
        let children = &result.output_geo.instances;
        assert_eq!(children.len(), snapshot.children.positions.len());
        for (i, instance) in children.iter().enumerate() {
            assert_eq!(
                instance.attributes["slot"].as_i32(),
                snapshot.children.slots[i]
            );
            let expected = Vec3::from_array(snapshot.children.positions[i]);
            assert!(instance.origin_zup(library).distance(expected) < 1e-6);
        }
        let mesh = &result.output_geo.points;
        assert_eq!(mesh.len(), snapshot.mesh.positions.len());
        for (i, position) in mesh.positions.iter().enumerate() {
            assert_eq!(mesh.attr_i32("slot", i), snapshot.mesh.slots[i]);
            let expected = Vec3::from_array(snapshot.mesh.positions[i]);
            assert!(position.distance(expected) < 1e-6);
        }
        let faces: Vec<_> = mesh
            .face_offsets
            .windows(2)
            .map(|w| &mesh.face_corners[w[0] as usize..w[1] as usize])
            .collect();
        assert_eq!(faces, snapshot.mesh.faces);
    }
}

#[derive(Deserialize)]
struct SiteSnapshot {
    frame: f32,
    positions: Vec<[f32; 3]>,
    local_index: Vec<i32>,
    site: Vec<i32>,
    member: Vec<i32>,
    mesh: Vec<i32>,
    pointcloud: Vec<i32>,
    elapsed: Vec<f32>,
}

fn check_sites(app: &mut App) {
    let snapshots: Vec<SiteSnapshot> =
        serde_json::from_slice(include_bytes!("../sites-reference.json")).unwrap();
    let root = app.world_mut().spawn_empty().id();
    for snapshot in snapshots {
        app.world_mut()
            .entity_mut(root)
            .insert(SitesCreationParams {
                scene_frame: snapshot.frame,
            });
        app.update();
        let result = app.world().get::<ComputedNodeOutput>(root).unwrap();
        let sites = &result.output_geo.points;
        assert!(!sites.is_point_cloud);
        assert!(result.output_geo.cloud_points().is_none());
        assert_eq!(sites.len(), snapshot.positions.len());
        assert!(sites.edges.is_empty());
        for (i, &position) in sites.positions.iter().enumerate() {
            assert_eq!(position, Vec3::from_array(snapshot.positions[i]));
            assert_eq!(sites.attr_i32("local_index", i), snapshot.local_index[i]);
            assert_eq!(sites.attr_i32("site", i), snapshot.site[i]);
            assert_eq!(sites.attr_i32("member", i), snapshot.member[i]);
            assert_eq!(sites.attr_i32("mesh", i), snapshot.mesh[i]);
            assert_eq!(sites.attr_i32("pointcloud", i), snapshot.pointcloud[i]);
            assert!((sites.attr_f32("elapsed", i) - snapshot.elapsed[i]).abs() < 1e-6);
        }
    }
}

fn main() {
    let snapshots: Vec<Snapshot> =
        serde_json::from_slice(include_bytes!("../grid-reference.json")).unwrap();
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .add_plugins((
            PanelPlugin::default(),
            TilesPlugin::default(),
            RacksPlugin::default(),
            SitesPlugin::default(),
        ));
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
    // Slot 0 is "no material": the panel object has no material slot.
    assert_eq!(context.materials_meta[0].name, "");
    let enamel = &context.materials_meta[1];
    assert_eq!(enamel.name, "Enamel");
    assert_eq!(enamel.base_color_factor, [0.6, 0.05, 0.03, 1.0]);
    assert!((enamel.roughness_factor - 0.7).abs() < 1e-6);

    let pack = app
        .world()
        .resource::<LoadedAssetPack<TilesCreationParams>>();
    assert_eq!(pack.unique_packed_triangles, 2);
    assert!(pack.base_materials[1].base_color_texture.is_some());
    check_tiles(&mut app, tiles);
    check_racks(&mut app);
    check_sites(&mut app);
    println!(
        "Blender matched 3 → 5 → 3 columns, tile poses, embedded texture, driven shape keys, rack sorting before selective realization at depths 0–3 and All, and 21 → 33 → 21 sorted sites from mixed geometry."
    );
}
