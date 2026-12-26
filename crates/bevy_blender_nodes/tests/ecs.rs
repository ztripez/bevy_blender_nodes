//! How the plugin fits into an app: what a root needs, when its graph runs, and what becomes of
//! the entities a game attached something to.
#![allow(clippy::unwrap_used, clippy::float_cmp)]

use bevy::{
    MinimalPlugins,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::AsBindGroup,
};
use bevy_blender_nodes::{
    AssetInputs, CODEGEN_VERSION, CompiledNodeAsset, CompiledNodePlugin, ComputedNodeOutput,
    EvaluatedMeshSource, EvaluatedPartInstance, EvaluatedSceneOutput, ExtraVertexAttrSpec,
    GraphEvaluator, GraphRegion, ManagedProceduralChild, ProceduralAssetRebuilt,
    ProceduralInputGeometry, ProceduralInstance, ProceduralInstanceId, ProceduralInstanceKey,
    ProceduralOverride, ProceduralSet, RebuildMode, RebuildPending, RegionBundle, RegionRun,
    StaticAssetContext, add_region,
    core::{AttrValue, CoordSpace, GeoData, mesh_cube, mesh_line},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

/// The regions that ran, in order.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<&'static str>>>);

impl PartialEq for Log {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Log {
    fn push(&self, region: &'static str) {
        self.0.lock().unwrap().push(region);
    }

    fn take(&self) -> Vec<&'static str> {
        let mut ran = std::mem::take(&mut *self.0.lock().unwrap());
        ran.sort_unstable();
        ran
    }
}

/// A row of posts with a rail on top.
#[derive(Component, Reflect, Clone, PartialEq, Debug)]
#[reflect(no_auto_register)]
struct Row {
    /// The Blender `id` of each post, from left to right.
    ids: Vec<Option<i32>>,
    post: f32,
    rail: f32,
    /// Only the material of the rail reads this.
    gloss: f32,
    #[reflect(ignore)]
    log: Log,
}

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Log")
    }
}

impl Default for Row {
    fn default() -> Self {
        Self {
            ids: vec![Some(10), Some(11), Some(12)],
            post: 1.,
            rail: 1.,
            gloss: 0.,
            log: Log::default(),
        }
    }
}

#[derive(Component, Reflect, Clone, PartialEq, Default)]
#[reflect(no_auto_register)]
struct RowDynamic {
    lift: f32,
    tint: f32,
}

#[derive(Asset, AsBindGroup, Reflect, Clone, Debug, Default)]
#[reflect(no_auto_register)]
struct RowMaterial {
    #[uniform(100)]
    tint: f32,
    #[uniform(101)]
    gloss: f32,
}

impl MaterialExtension for RowMaterial {}

type Inputs = AssetInputs<Row>;

/// Depends on `post`.
#[derive(Component, Clone, Default)]
struct Posts(Arc<GeoData>);
/// Depends on `rail` and the input geometry.
#[derive(Component, Clone, Default)]
struct Rail(Arc<GeoData>);
/// Depends on both, and on `lift`.
#[derive(Component, Clone, Default)]
struct Joined(Arc<GeoData>);

impl GraphRegion for Posts {
    type Asset = Row;
    type Reads = ();
    const IS_DYNAMIC: bool = false;

    fn is_stale(old: &Inputs, new: &Inputs) -> bool {
        old.creation.post != new.creation.post
    }

    fn evaluate(inputs: &Inputs, (): (), _: &StaticAssetContext) -> Self {
        inputs.creation.log.push("posts");
        Self(Arc::new(mesh_cube(
            Vec3::splat(inputs.creation.post),
            2,
            2,
            2,
        )))
    }
}

impl GraphRegion for Rail {
    type Asset = Row;
    type Reads = ();
    const IS_DYNAMIC: bool = false;

    fn is_stale(old: &Inputs, new: &Inputs) -> bool {
        old.creation.rail != new.creation.rail || !old.geometry.shares_with(&new.geometry)
    }

    fn evaluate(inputs: &Inputs, (): (), ctx: &StaticAssetContext) -> Self {
        inputs.creation.log.push("rail");
        let length = ctx.input_geo().points.positions.len().max(1) as f32;
        let size = Vec3::new(length, inputs.creation.rail, 1.);
        Self(Arc::new(mesh_cube(size, 2, 2, 2)))
    }
}

impl GraphRegion for Joined {
    type Asset = Row;
    type Reads = (&'static Posts, &'static Rail);
    const IS_DYNAMIC: bool = true;

    fn is_stale(old: &Inputs, new: &Inputs) -> bool {
        Posts::is_stale(old, new)
            || Rail::is_stale(old, new)
            || old.dynamic.lift != new.dynamic.lift
    }

    fn evaluate(inputs: &Inputs, (posts, rail): (&Posts, &Rail), _: &StaticAssetContext) -> Self {
        inputs.creation.log.push("joined");
        Self(Arc::new(GeoData::geometry_to_instances([
            Arc::clone(&posts.0),
            Arc::clone(&rail.0),
        ])))
    }
}

#[derive(Bundle, Clone, Default)]
struct RowRegions {
    posts: Posts,
    rail: Rail,
    joined: Joined,
}

impl RegionBundle for RowRegions {
    type Asset = Row;
    type Query = (&'static Posts, &'static Rail, &'static Joined);

    fn from_query((posts, rail, joined): (&Posts, &Rail, &Joined)) -> Self {
        Self {
            posts: posts.clone(),
            rail: rail.clone(),
            joined: joined.clone(),
        }
    }

    fn update(&mut self, run: &RegionRun<'_, Row>) {
        run.update(&mut self.posts, ());
        run.update(&mut self.rail, ());
        run.update(&mut self.joined, (&self.posts, &self.rail));
    }

    fn output(&self) -> &Arc<GeoData> {
        &self.joined.0
    }

    fn register(app: &mut App) {
        add_region::<Joined>(app);
        add_region::<Posts>(app);
        add_region::<Rail>(app);
    }
}

impl CompiledNodeAsset for Row {
    type DynamicParams = RowDynamic;
    type Regions = RowRegions;
    type MaterialExt = RowMaterial;

    const CODEGEN_VERSION: u32 = CODEGEN_VERSION;
    const ASSET_NAME: &'static str = "Row";
    const VERTEX_SHADER_HANDLE: Handle<Shader> =
        bevy::asset::uuid_handle!("d3f1c2a4-0000-4000-8000-000000000003");
    const FRAGMENT_SHADER_HANDLE: Handle<Shader> =
        bevy::asset::uuid_handle!("d3f1c2a4-0000-4000-8000-000000000004");
    const VERTEX_WESL: &'static str = "";
    const FRAGMENT_WESL: &'static str = "";
    const EXTRA_VERTEX_ATTRIBUTES: &'static [ExtraVertexAttrSpec] = &[];
    const MORPH_TARGET_NAMES: &'static [&'static str] = &[];

    fn static_context() -> Arc<StaticAssetContext> {
        static CONTEXT: OnceLock<Arc<StaticAssetContext>> = OnceLock::new();
        Arc::clone(CONTEXT.get_or_init(Arc::default))
    }

    fn assemble_scene(
        inputs: &Inputs,
        output: Arc<GeoData>,
        _: &StaticAssetContext,
    ) -> EvaluatedSceneOutput {
        let Inputs {
            creation, dynamic, ..
        } = inputs;
        let mesh = |size: Vec3| {
            mesh_cube(size, 2, 2, 2)
                .triangulate_by_material(CoordSpace::BevyYUp)
                .remove(0)
        };
        let part = |name: &str, slot: u32, at: Vec3, id: Option<i32>| EvaluatedPartInstance {
            id: ProceduralInstanceId::first(name.into(), id),
            name: name.into(),
            mesh_source: EvaluatedMeshSource::ProceduralMesh(slot as usize),
            material_index: slot,
            transform: Transform::from_translation(at),
            visibility: Visibility::Inherited,
            morph_weights: [0.; 4],
            instance_attributes: Arc::new(
                id.map(|id| ("id".to_owned(), AttrValue::Int(id)))
                    .into_iter()
                    .collect(),
            ),
        };
        let mut placed_parts = vec![part("rail", 1, Vec3::Y * dynamic.lift, None)];
        for (i, &id) in creation.ids.iter().enumerate() {
            placed_parts.push(part("post", 0, Vec3::X * i as f32, id));
        }
        ProceduralInstanceId::number(&mut placed_parts);
        EvaluatedSceneOutput {
            procedural_meshes: vec![
                mesh(Vec3::splat(creation.post)),
                mesh(Vec3::splat(creation.rail)),
            ],
            placed_parts,
            output_geo: output,
        }
    }

    fn dynamic_geometry_changed(previous: &RowDynamic, current: &RowDynamic) -> bool {
        previous.lift != current.lift
    }

    fn material_changed(
        slot: u32,
        (old, old_dynamic): (&Self, &RowDynamic),
        (new, new_dynamic): (&Self, &RowDynamic),
    ) -> bool {
        match slot {
            0 => old_dynamic.tint != new_dynamic.tint,
            _ => old.gloss != new.gloss,
        }
    }

    fn build_material_ext(
        &self,
        dynamic: &RowDynamic,
        slot: u32,
        _: [f32; 4],
        _: &BTreeMap<String, Handle<Image>>,
    ) -> RowMaterial {
        match slot {
            0 => RowMaterial {
                tint: dynamic.tint,
                gloss: 0.,
            },
            _ => RowMaterial {
                tint: 0.,
                gloss: self.gloss,
            },
        }
    }
}

type Finish = ExtendedMaterial<StandardMaterial, RowMaterial>;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<Finish>()
        .add_plugins(CompiledNodePlugin::<Row>::default());
    app
}

fn shown(app: &mut App, row: Row, mode: RebuildMode) -> Entity {
    let root = app.world_mut().spawn((row, mode)).id();
    settle(app);
    root
}

/// Updates until no evaluation is left.
fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        app.update();
        let mut pending = app.world_mut().query::<&RebuildPending>();
        if pending.iter(app.world()).next().is_none() {
            return;
        }
        assert!(Instant::now() < deadline, "the rebuild never finished");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Every child of `root` by its identity.
fn parts(app: &App, root: Entity) -> BTreeMap<ProceduralInstanceId, Entity> {
    let world = app.world();
    let children = world.get::<Children>(root).unwrap();
    let parts: BTreeMap<_, _> = children
        .iter()
        .map(|child| {
            let part = world.get::<ProceduralInstance>(child).unwrap();
            (part.id.clone(), child)
        })
        .collect();
    assert_eq!(parts.len(), children.len(), "identities are unique");
    parts
}

fn authored(id: i32) -> ProceduralInstanceId {
    ProceduralInstanceId {
        key: ProceduralInstanceKey::Authored(id),
        ordinal: 0,
    }
}

fn named(name: &str, ordinal: usize) -> ProceduralInstanceId {
    ProceduralInstanceId {
        key: ProceduralInstanceKey::Part(name.into()),
        ordinal,
    }
}

#[derive(Component, Debug, PartialEq)]
struct Health(i32);

const MODES: [RebuildMode; 2] = [RebuildMode::Immediate, RebuildMode::Background];

#[test]
fn a_root_has_all_its_components_when_it_is_spawned() {
    let mut app = app();
    let pose = Transform::from_xyz(1., 2., 3.);
    let root = app.world_mut().spawn((Row::default(), pose)).id();
    let entity = app.world().entity(root);
    assert_eq!(
        entity.get::<Transform>(),
        Some(&pose),
        "a given value stays"
    );
    assert!(entity.contains::<Visibility>());
    assert!(entity.contains::<RowDynamic>());
    assert!(entity.contains::<ComputedNodeOutput>());
    assert!(entity.contains::<Joined>());
}

#[test]
fn only_regions_whose_inputs_changed_run() {
    for mode in MODES {
        let mut app = app();
        let root = shown(&mut app, Row::default(), mode);
        let log = app.world().get::<Row>(root).unwrap().log.clone();
        assert_eq!(log.take(), ["joined", "posts", "rail"]);

        let edit = |app: &mut App, edit: fn(&mut Row)| {
            edit(&mut app.world_mut().get_mut::<Row>(root).unwrap());
            settle(app);
        };
        edit(&mut app, |row| row.post = 2.);
        assert_eq!(log.take(), ["joined", "posts"]);
        edit(&mut app, |row| row.rail = 2.);
        assert_eq!(log.take(), ["joined", "rail"]);
        app.world_mut().get_mut::<RowDynamic>(root).unwrap().lift = 1.;
        settle(&mut app);
        assert_eq!(log.take(), ["joined"]);

        let line = mesh_line(4, Vec3::ZERO, Vec3::X);
        let input = ProceduralInputGeometry::from_geometry(line).unwrap();
        app.world_mut().entity_mut(root).insert(input);
        settle(&mut app);
        assert_eq!(log.take(), ["joined", "rail"], "a new input geometry");

        app.world_mut().get_mut::<RowDynamic>(root).unwrap().tint = 1.;
        app.world_mut().get_mut::<Row>(root).unwrap().set_changed();
        settle(&mut app);
        assert!(log.take().is_empty(), "nothing the geometry reads changed");
    }
}

#[test]
fn an_evaluator_keeps_regions_without_an_app() {
    let row = Row::default();
    let log = row.log.clone();
    let mut inputs = AssetInputs::new(row, RowDynamic::default());
    let mut evaluator = GraphEvaluator::<Row>::default();
    assert_eq!(evaluator.evaluate(inputs.clone()).placed_parts.len(), 4);
    assert_eq!(log.take(), ["joined", "posts", "rail"]);
    inputs.creation.rail = 3.;
    let mut copy = evaluator.clone();
    evaluator.evaluate(inputs.clone());
    assert_eq!(log.take(), ["joined", "rail"]);
    copy.evaluate(inputs);
    assert_eq!(log.take(), ["joined", "rail"], "a clone is independent");
}

#[test]
fn a_child_keeps_what_a_game_attached_to_it() {
    for mode in MODES {
        let mut app = app();
        let root = shown(&mut app, Row::default(), mode);
        let before = parts(&app, root);
        let middle = before[&authored(11)];
        app.world_mut()
            .entity_mut(middle)
            .insert(Health(7))
            .with_child(Name::new("lamp"));

        // A post on the left, one gone, and the others in another order.
        app.world_mut().get_mut::<Row>(root).unwrap().ids = vec![Some(9), Some(12), Some(11)];
        settle(&mut app);
        let after = parts(&app, root);
        assert_eq!(after.len(), 4);
        assert_eq!(after[&authored(11)], middle);
        assert_eq!(after[&authored(12)], before[&authored(12)]);
        assert_eq!(after[&named("rail", 0)], before[&named("rail", 0)]);
        let post = app.world().entity(middle);
        assert_eq!(post.get::<Health>(), Some(&Health(7)));
        assert_eq!(post.get::<Children>().unwrap().len(), 1);
        assert_eq!(post.get::<Transform>().unwrap().translation, Vec3::X * 2.);
        assert_eq!(post.get::<ManagedProceduralChild>().unwrap().part_slot, 3);
        assert!(app.world().get_entity(before[&authored(10)]).is_err());
    }
}

#[test]
fn parts_without_an_id_are_told_apart_by_name() {
    let mut app = app();
    let row = Row {
        ids: vec![None, None, Some(5), Some(5)],
        ..Row::default()
    };
    let root = shown(&mut app, row, RebuildMode::Immediate);
    let before = parts(&app, root);
    let twin = ProceduralInstanceId {
        ordinal: 1,
        ..authored(5)
    };
    for id in [
        named("rail", 0),
        named("post", 0),
        named("post", 1),
        authored(5),
        twin.clone(),
    ] {
        assert!(before.contains_key(&id), "{id:?}");
    }
    app.world_mut().get_mut::<Row>(root).unwrap().ids = vec![None, Some(5), Some(5)];
    app.update();
    let after = parts(&app, root);
    assert_eq!(after.len(), 4);
    assert_eq!(after[&twin], before[&twin]);
    assert_eq!(after[&named("post", 0)], before[&named("post", 0)]);
}

#[test]
fn an_override_wins_until_it_is_removed() {
    let mut app = app();
    let root = shown(&mut app, Row::default(), RebuildMode::Immediate);
    let post = parts(&app, root)[&authored(12)];
    let pose = Transform::from_xyz(5., 6., 7.);
    app.world_mut().entity_mut(post).insert(ProceduralOverride {
        transform: Some(pose),
        visibility: Some(Visibility::Hidden),
    });
    app.update();
    let look = |app: &App| {
        let post = app.world().entity(post);
        (
            *post.get::<Transform>().unwrap(),
            *post.get::<Visibility>().unwrap(),
        )
    };
    assert_eq!(look(&app), (pose, Visibility::Hidden));

    app.world_mut().get_mut::<Row>(root).unwrap().ids = vec![Some(12)];
    app.update();
    assert_eq!(look(&app), (pose, Visibility::Hidden), "after a rebuild");
    let part = app.world().get::<ProceduralInstance>(post).unwrap();
    assert_eq!(part.transform.translation, Vec3::ZERO, "the generated pose");
    let output = app.world().get::<ComputedNodeOutput>(root).unwrap();
    assert_eq!(output.active_part_entities, 2, "counts the generated parts");

    app.world_mut().entity_mut(post).insert(ProceduralOverride {
        transform: None,
        visibility: Some(Visibility::Visible),
    });
    app.update();
    assert_eq!(look(&app), (Transform::IDENTITY, Visibility::Visible));
    app.world_mut()
        .entity_mut(post)
        .remove::<ProceduralOverride>();
    app.update();
    assert_eq!(look(&app), (Transform::IDENTITY, Visibility::Inherited));
}

#[test]
fn a_child_that_a_game_took_away_is_replaced_and_left_alone() {
    let mut app = app();
    let root = shown(&mut app, Row::default(), RebuildMode::Immediate);
    let before = parts(&app, root);
    let (taken, gone) = (before[&authored(10)], before[&authored(11)]);
    app.world_mut().entity_mut(taken).remove::<ChildOf>();
    app.world_mut().despawn(gone);
    app.world_mut().get_mut::<Row>(root).unwrap().ids = vec![Some(11), Some(10)];
    app.update();
    let after = parts(&app, root);
    assert_eq!(after.len(), 3);
    assert_ne!(after[&authored(10)], taken);
    let taken = app.world().get::<Transform>(taken).unwrap();
    assert_eq!(taken.translation, Vec3::ZERO, "keeps its last pose");
}

#[test]
fn only_changed_meshes_are_uploaded() {
    for mode in MODES {
        let mut app = app();
        let root = shown(&mut app, Row::default(), mode);
        let meshes = |app: &App| {
            let parts = parts(app, root);
            [named("rail", 0), authored(10)].map(|id| {
                let mesh = app.world().get::<Mesh3d>(parts[&id]).unwrap();
                mesh.0.clone()
            })
        };
        let [rail, post] = meshes(&app);
        app.world_mut().get_mut::<Row>(root).unwrap().post = 2.;
        settle(&mut app);
        let [same_rail, new_post] = meshes(&app);
        assert_eq!(same_rail, rail);
        assert_ne!(new_post, post);
        let count = app.world().resource::<Assets<Mesh>>().iter().count();
        app.world_mut().get_mut::<RowDynamic>(root).unwrap().lift = 2.;
        settle(&mut app);
        assert_eq!(meshes(&app), [rail, new_post]);
        let assets = app.world().resource::<Assets<Mesh>>();
        assert_eq!(assets.iter().count(), count);
    }
}

#[test]
fn only_materials_that_read_a_changed_input_are_written() {
    #[derive(Resource, Default)]
    struct Modified(Vec<AssetId<Finish>>);
    let mut app = app();
    app.init_resource::<Modified>().add_systems(
        Last,
        |mut events: MessageReader<AssetEvent<Finish>>, mut seen: ResMut<Modified>| {
            seen.0 = events
                .read()
                .filter_map(|event| match event {
                    AssetEvent::Modified { id } => Some(*id),
                    _ => None,
                })
                .collect();
        },
    );
    let root = shown(&mut app, Row::default(), RebuildMode::Immediate);
    let parts = parts(&app, root);
    let [post, rail] = [authored(10), named("rail", 0)].map(|id| {
        let material = app.world().get::<MeshMaterial3d<Finish>>(parts[&id]);
        material.unwrap().0.clone()
    });
    app.update();

    app.world_mut().get_mut::<RowDynamic>(root).unwrap().tint = 0.5;
    app.update();
    assert_eq!(app.world().resource::<Modified>().0, [post.id()]);
    app.world_mut().get_mut::<Row>(root).unwrap().gloss = 0.25;
    app.update();
    assert_eq!(app.world().resource::<Modified>().0, [rail.id()]);
    app.world_mut().get_mut::<RowDynamic>(root).unwrap().lift = 0.5;
    app.update();
    assert!(app.world().resource::<Modified>().0.is_empty());

    let materials = app.world().resource::<Assets<Finish>>();
    assert_eq!(materials.get(&post).unwrap().extension.tint, 0.5);
    assert_eq!(materials.get(&rail).unwrap().extension.gloss, 0.25);
}

#[test]
fn systems_can_write_before_and_read_after_the_evaluation() {
    #[derive(Resource, Default)]
    struct Seen(Vec<f32>);
    let mut app = app();
    app.init_resource::<Seen>()
        .add_systems(
            Update,
            (|mut rows: Query<&mut RowDynamic>| rows.iter_mut().for_each(|mut r| r.lift += 1.))
                .in_set(ProceduralSet::Inputs),
        )
        .add_systems(
            Update,
            (|parts: Query<(&ProceduralInstance, &Transform)>, mut seen: ResMut<Seen>| {
                let rail = parts.iter().find(|(part, _)| &*part.name == "rail");
                seen.0.push(rail.unwrap().1.translation.y);
            })
            .after(ProceduralSet::Reconcile),
        );
    app.world_mut().spawn(Row::default());
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<Seen>().0, [1., 2., 3.]);
}

#[test]
fn a_rebuild_event_finds_the_new_children() {
    #[derive(Resource, Default)]
    struct Posts(Vec<usize>);
    let mut app = app();
    app.init_resource::<Posts>().add_observer(
        |rebuilt: On<ProceduralAssetRebuilt>,
         roots: Query<(&Children, &ComputedNodeOutput)>,
         mut posts: ResMut<Posts>| {
            let (children, output) = roots.get(rebuilt.entity).unwrap();
            assert_eq!(output.placed_parts.len(), rebuilt.part_count);
            posts.0.push(children.len());
        },
    );
    let root = shown(&mut app, Row::default(), RebuildMode::Immediate);
    app.world_mut()
        .get_mut::<Row>(root)
        .unwrap()
        .ids
        .push(Some(1));
    app.update();
    app.world_mut().get_mut::<RowDynamic>(root).unwrap().lift = 1.;
    app.update();
    assert_eq!(app.world().resource::<Posts>().0, [4, 5]);
}
