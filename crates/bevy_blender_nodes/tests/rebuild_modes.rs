//! When and where the plugin evaluates an asset, and what the asset shows meanwhile.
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
    GraphRegion, InputHasInstances, ProceduralAssetRebuilt, ProceduralInputGeometry,
    ProceduralInstanceId, RebuildMode, RebuildPending, RegionBundle, RegionRun, StaticAssetContext,
    add_region,
    core::{CoordSpace, GeoData, mesh_cube, mesh_line},
    ir::{InvalidMesh, MeshIr},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(30);

/// Holds evaluations back while it is closed, and lists the ones that began.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<GateState>, Condvar)>);

#[derive(Default)]
struct GateState {
    closed: bool,
    began: Vec<String>,
}

impl PartialEq for Gate {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Gate {
    fn closed() -> Self {
        let gate = Self::default();
        gate.set_closed(true);
        gate
    }

    fn set_closed(&self, closed: bool) {
        self.0.0.lock().unwrap().closed = closed;
        self.0.1.notify_all();
    }

    fn pass(&self, evaluation: String) {
        let mut state = self.0.0.lock().unwrap();
        state.began.push(evaluation);
        self.0.1.notify_all();
        let wait = self.0.1.wait_timeout_while(state, PATIENCE, |s| s.closed);
        assert!(!wait.unwrap().1.timed_out(), "nobody opened the gate");
    }

    /// Waits until `count` evaluations have begun.
    fn wait_for(&self, count: usize) {
        let state = self.0.0.lock().unwrap();
        let wait = self
            .0
            .1
            .wait_timeout_while(state, PATIENCE, |s| s.began.len() < count);
        assert!(
            !wait.unwrap().1.timed_out(),
            "evaluation {count} never began"
        );
    }

    fn began(&self) -> Vec<String> {
        self.0.0.lock().unwrap().began.clone()
    }
}

/// A cube of `size`, or as wide as its input geometry, that floats at `height`.
#[derive(Component, Reflect, Clone, PartialEq, Default)]
#[reflect(no_auto_register)]
struct Block {
    size: f32,
    #[reflect(ignore)]
    gate: Gate,
}

#[derive(Component, Reflect, Clone, PartialEq, Default)]
#[reflect(no_auto_register)]
struct BlockDynamic {
    height: f32,
    tint: f32,
}

#[derive(Asset, AsBindGroup, Reflect, Clone, Debug, Default)]
#[reflect(no_auto_register)]
struct BlockMaterial {
    #[uniform(100)]
    tint: f32,
}

impl MaterialExtension for BlockMaterial {}

impl Block {
    /// The first vertex of the input geometry states a width. The exported asset has no input.
    fn width(&self, ctx: &StaticAssetContext) -> f32 {
        let input = ctx.input_geo();
        input.points.positions.first().map_or(self.size, |v| v.x)
    }
}

/// Input geometry that makes a [`Block`] `width` wide.
fn wide(width: f32) -> ProceduralInputGeometry {
    ProceduralInputGeometry::from_mesh_ir(&MeshIr {
        positions: vec![[width, 0., 0.]],
        ..MeshIr::default()
    })
    .unwrap()
}

type Materials = Assets<ExtendedMaterial<StandardMaterial, BlockMaterial>>;

/// The one region of a [`Block`].
#[derive(Component, Clone, Default)]
struct Cube(Arc<GeoData>);

impl GraphRegion for Cube {
    type Asset = Block;
    type Reads = ();
    const IS_DYNAMIC: bool = false;

    fn is_stale(old: &AssetInputs<Block>, new: &AssetInputs<Block>) -> bool {
        old.creation.size != new.creation.size || !old.geometry.shares_with(&new.geometry)
    }

    fn evaluate(inputs: &AssetInputs<Block>, (): (), ctx: &StaticAssetContext) -> Self {
        let size = inputs.creation.width(ctx);
        inputs.creation.gate.pass(format!("create {size}"));
        Self(Arc::new(mesh_cube(Vec3::splat(size), 2, 2, 2)))
    }
}

#[derive(Bundle, Clone, Default)]
struct BlockRegions(Cube);

impl RegionBundle for BlockRegions {
    type Asset = Block;
    type Query = &'static Cube;

    fn from_query(cube: &Cube) -> Self {
        Self(cube.clone())
    }

    fn update(&mut self, run: &RegionRun<'_, Block>) {
        run.update(&mut self.0, ());
    }

    fn output(&self) -> &Arc<GeoData> {
        &self.0.0
    }

    fn register(app: &mut App) {
        add_region::<Cube>(app);
    }
}

impl CompiledNodeAsset for Block {
    type DynamicParams = BlockDynamic;
    type Regions = BlockRegions;
    type MaterialExt = BlockMaterial;

    const CODEGEN_VERSION: u32 = CODEGEN_VERSION;
    const ASSET_NAME: &'static str = "Block";
    const VERTEX_SHADER_HANDLE: Handle<Shader> =
        bevy::asset::uuid_handle!("d3f1c2a4-0000-4000-8000-000000000001");
    const FRAGMENT_SHADER_HANDLE: Handle<Shader> =
        bevy::asset::uuid_handle!("d3f1c2a4-0000-4000-8000-000000000002");
    const VERTEX_WESL: &'static str = "";
    const FRAGMENT_WESL: &'static str = "";
    const EXTRA_VERTEX_ATTRIBUTES: &'static [ExtraVertexAttrSpec] = &[];
    const MORPH_TARGET_NAMES: &'static [&'static str] = &[];

    fn static_context() -> Arc<StaticAssetContext> {
        static CONTEXT: OnceLock<Arc<StaticAssetContext>> = OnceLock::new();
        Arc::clone(CONTEXT.get_or_init(Arc::default))
    }

    fn assemble_scene(
        inputs: &AssetInputs<Self>,
        cube: Arc<GeoData>,
        ctx: &StaticAssetContext,
    ) -> EvaluatedSceneOutput {
        let AssetInputs {
            creation, dynamic, ..
        } = inputs;
        let size = cube.points.positions[0].x.abs() * 2.;
        assert_eq!(size, creation.width(ctx), "the steps read different inputs");
        creation
            .gate
            .pass(format!("place {size} at {}", dynamic.height));
        EvaluatedSceneOutput {
            procedural_meshes: cube.triangulate_by_material(CoordSpace::BevyYUp),
            placed_parts: vec![EvaluatedPartInstance {
                id: ProceduralInstanceId::first("cube".into(), None),
                name: "cube".into(),
                mesh_source: EvaluatedMeshSource::ProceduralMesh(0),
                material_index: 0,
                transform: Transform::from_xyz(0., dynamic.height, 0.),
                visibility: Visibility::Inherited,
                morph_weights: [0.; 4],
                instance_attributes: Arc::default(),
            }],
            output_geo: cube,
        }
    }

    fn dynamic_geometry_changed(previous: &BlockDynamic, current: &BlockDynamic) -> bool {
        previous.height != current.height
    }

    fn build_material_ext(
        &self,
        dynamic: &BlockDynamic,
        _: u32,
        _: [f32; 4],
        _: &BTreeMap<String, Handle<Image>>,
    ) -> BlockMaterial {
        BlockMaterial { tint: dynamic.tint }
    }
}

/// How often `ProceduralAssetRebuilt` was triggered.
#[derive(Resource, Default)]
struct Rebuilt(usize);

struct Stage {
    app: App,
    block: Entity,
    gate: Gate,
}

impl Stage {
    /// An app with one block of size 1, not updated yet.
    fn new(mode: RebuildMode, gate: Gate) -> Self {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Materials>()
            .init_resource::<Rebuilt>()
            .add_plugins(CompiledNodePlugin::<Block>::default())
            .add_observer(
                |_: On<ProceduralAssetRebuilt>, mut rebuilt: ResMut<Rebuilt>| {
                    rebuilt.0 += 1;
                },
            );
        let block = Block {
            size: 1.,
            gate: gate.clone(),
        };
        let block = app.world_mut().spawn((block, mode)).id();
        Self { app, block, gate }
    }

    /// A background block of size 1 that is on show, behind a gate that is closed again.
    fn shown() -> Self {
        let mut stage = Self::new(RebuildMode::Background, Gate::default());
        stage.finish();
        stage.gate.set_closed(true);
        stage
    }

    fn resize(&mut self, size: f32) {
        self.app
            .world_mut()
            .get_mut::<Block>(self.block)
            .unwrap()
            .size = size;
    }

    fn set_input(&mut self, input: ProceduralInputGeometry) {
        self.app.world_mut().entity_mut(self.block).insert(input);
    }

    fn dynamic(&mut self) -> Mut<'_, BlockDynamic> {
        self.app.world_mut().get_mut(self.block).unwrap()
    }

    fn pending(&self) -> bool {
        self.app.world().get::<RebuildPending>(self.block).is_some()
    }

    /// Updates until no evaluation is left.
    fn finish(&mut self) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.app.update();
            if !self.pending() {
                break;
            }
            assert!(Instant::now() < deadline, "the rebuild never finished");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn output(&self) -> &ComputedNodeOutput {
        self.app.world().get(self.block).unwrap()
    }

    fn child(&self) -> Option<Entity> {
        let children = self.app.world().get::<Children>(self.block)?;
        assert_eq!(children.len(), 1, "a block is one part");
        Some(children[0])
    }

    /// Size of the mesh on the child entity.
    fn size(&self) -> Option<f32> {
        let world = self.app.world();
        let mesh = &world.get::<Mesh3d>(self.child()?)?.0;
        let mesh = world.resource::<Assets<Mesh>>().get(mesh)?;
        let positions = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
        Some(positions.iter().map(|p| p[0].abs() * 2.).fold(0., f32::max))
    }

    fn height(&self) -> f32 {
        let transform = self.app.world().get::<Transform>(self.child().unwrap());
        transform.unwrap().translation.y
    }

    fn tint(&self) -> f32 {
        let world = self.app.world();
        let material = world
            .get::<MeshMaterial3d<ExtendedMaterial<StandardMaterial, BlockMaterial>>>(
                self.child().unwrap(),
            )
            .unwrap();
        let materials = world.resource::<Materials>();
        materials.get(&material.0).unwrap().extension.tint
    }
}

#[test]
fn an_immediate_rebuild_is_there_after_one_update() {
    let mut stage = Stage::new(RebuildMode::Immediate, Gate::default());
    for size in [1., 2.] {
        stage.resize(size);
        stage.app.update();
        assert_eq!(stage.size(), Some(size));
        assert!(!stage.pending());
    }
    stage.dynamic().height = 3.;
    stage.app.update();
    assert_eq!(stage.height(), 3.);
    assert_eq!(
        stage.gate.began(),
        [
            "create 1",
            "place 1 at 0",
            "create 2",
            "place 2 at 0",
            "place 2 at 3"
        ]
    );
    assert_eq!(stage.output().generation_count, 2);
    assert_eq!(stage.app.world().resource::<Rebuilt>().0, 2);
}

#[test]
fn frames_go_on_during_a_background_rebuild() {
    let mut stage = Stage::new(RebuildMode::Background, Gate::closed());
    for _ in 0..3 {
        stage.app.update();
        assert!(stage.pending());
        assert_eq!(stage.child(), None);
    }
    stage.gate.set_closed(false);
    stage.finish();
    assert_eq!(stage.size(), Some(1.));

    stage.gate.set_closed(true);
    stage.resize(2.);
    for _ in 0..3 {
        stage.app.update();
        assert!(stage.pending());
        assert_eq!(stage.size(), Some(1.), "the old block stays on show");
    }
    stage.gate.set_closed(false);
    stage.finish();
    assert_eq!(stage.size(), Some(2.));
    assert_eq!(stage.output().generation_count, 2);
    assert_eq!(stage.app.world().resource::<Rebuilt>().0, 2);
}

#[test]
fn changes_during_a_background_rebuild_lead_to_one_more_with_the_latest_values() {
    let mut stage = Stage::shown();
    for size in [2., 3., 4., 5.] {
        stage.resize(size);
        stage.dynamic().height = size;
        stage.app.update();
        stage.gate.wait_for(3);
    }
    stage.gate.set_closed(false);
    stage.finish();
    assert_eq!((stage.size(), stage.height()), (Some(5.), 5.));
    assert_eq!(
        stage.gate.began()[2..],
        ["create 2", "place 2 at 2", "create 5", "place 5 at 5"]
    );
}

#[test]
fn a_dynamic_change_reuses_the_creation_result_and_the_children() {
    let mut stage = Stage::shown();
    let child = stage.child();
    stage.dynamic().height = 4.;
    stage.app.update();
    assert_eq!(stage.height(), 0.);
    stage.gate.set_closed(false);
    stage.finish();
    assert_eq!(stage.height(), 4.);
    assert_eq!(stage.child(), child);
    assert_eq!(stage.gate.began()[2..], ["place 1 at 4"]);
    assert_eq!(stage.output().generation_count, 1);
}

#[test]
fn materials_follow_dynamic_inputs_without_waiting() {
    let mut stage = Stage::shown();
    stage.dynamic().tint = 0.5;
    stage.app.update();
    assert_eq!(stage.tint(), 0.5);
    assert!(!stage.pending(), "a tint needs no evaluation");

    stage.resize(2.);
    stage.app.update();
    stage.dynamic().tint = 0.75;
    stage.app.update();
    assert_eq!((stage.size(), stage.tint()), (Some(1.), 0.75));
    stage.gate.set_closed(false);
    stage.finish();
    assert_eq!((stage.size(), stage.tint()), (Some(2.), 0.75));
}

#[test]
fn switching_to_immediate_does_not_wait_for_the_task() {
    let mut stage = Stage::shown();
    stage.resize(2.);
    stage.app.update();
    stage.gate.wait_for(3);
    // The task holds the closed gate, so the block gets a new, open one.
    let task_gate = std::mem::take(&mut stage.gate);
    let mut block = stage.app.world_mut().get_mut::<Block>(stage.block).unwrap();
    block.bypass_change_detection().gate = Gate::default();
    let world = stage.app.world_mut();
    world.entity_mut(stage.block).insert(RebuildMode::Immediate);
    stage.app.update();
    assert_eq!(stage.size(), Some(2.));
    assert!(!stage.pending());

    task_gate.set_closed(false);
    stage.app.update();
    assert_eq!(
        stage.output().generation_count,
        2,
        "the task's result is dropped"
    );
}

#[test]
fn an_asset_can_despawn_during_its_rebuild() {
    let mut stage = Stage::shown();
    let other = Block {
        size: 7.,
        gate: Gate::default(),
    };
    stage.resize(2.);
    stage.app.update();
    stage.gate.wait_for(3);
    stage.app.world_mut().despawn(stage.block);
    stage.gate.set_closed(false);
    let world = stage.app.world_mut();
    stage.block = world.spawn((other, RebuildMode::Background)).id();
    stage.finish();
    assert_eq!(stage.size(), Some(7.));
}

#[test]
fn a_required_component_sets_the_mode_of_every_asset_of_a_type() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, CompiledNodePlugin::<Block>::default()))
        .register_required_components_with::<Block, _>(|| RebuildMode::Background);
    let block = app.world_mut().spawn(Block::default()).id();
    assert_eq!(
        app.world().get::<RebuildMode>(block),
        Some(&RebuildMode::Background)
    );
}

#[test]
fn evaluate_needs_no_app() {
    let scene = Block {
        size: 2.,
        gate: Gate::default(),
    }
    .evaluate(&BlockDynamic {
        height: 1.,
        tint: 0.,
    });
    assert_eq!(scene.placed_parts[0].transform.translation.y, 1.);
    assert_eq!(scene.output_geo.points.positions.len(), 8);
}

#[test]
fn inserting_changing_and_removing_the_input_geometry_rebuild_the_asset() {
    for mode in [RebuildMode::Immediate, RebuildMode::Background] {
        let mut stage = Stage::new(mode, Gate::default());
        stage.finish();
        assert_eq!(stage.size(), Some(1.), "the exported asset");

        stage.set_input(wide(3.));
        stage.finish();
        assert_eq!(stage.size(), Some(3.));

        let world = stage.app.world_mut();
        *world.get_mut(stage.block).unwrap() = wide(4.);
        stage.finish();
        assert_eq!(stage.size(), Some(4.));

        stage.set_input(ProceduralInputGeometry::default());
        stage.finish();
        assert_eq!(stage.size(), Some(1.), "reset to the exported asset");

        stage.set_input(wide(5.));
        stage.finish();
        let world = stage.app.world_mut();
        world
            .entity_mut(stage.block)
            .remove::<ProceduralInputGeometry>();
        stage.finish();
        assert_eq!(stage.size(), Some(1.), "removed");

        stage.finish();
        assert_eq!(stage.output().generation_count, 6, "nothing else changed");
        assert_eq!(stage.app.world().resource::<Rebuilt>().0, 6);
    }
}

#[test]
fn a_dynamic_change_keeps_the_input_geometry_and_its_creation_result() {
    let mut stage = Stage::new(RebuildMode::Immediate, Gate::default());
    stage.set_input(wide(3.));
    stage.app.update();
    stage.dynamic().height = 2.;
    stage.app.update();
    assert_eq!((stage.size(), stage.height()), (Some(3.), 2.));
    assert_eq!(
        stage.gate.began(),
        ["create 3", "place 3 at 0", "place 3 at 2"]
    );
}

#[test]
fn assets_of_one_type_keep_their_own_input_geometry() {
    let mut stage = Stage::new(RebuildMode::Immediate, Gate::default());
    let mut blocks = vec![(stage.block, 1.)];
    for (mode, width) in [(RebuildMode::Immediate, 3.), (RebuildMode::Background, 4.)] {
        let block = Block {
            size: 1.,
            gate: Gate::default(),
        };
        let world = stage.app.world_mut();
        blocks.push((world.spawn((block, mode, wide(width))).id(), width));
    }
    let sizes = |stage: &mut Stage| -> Vec<_> {
        let size = |&(block, _): &(Entity, f32)| {
            stage.block = block;
            stage.finish();
            stage.size()
        };
        blocks.iter().map(size).collect()
    };
    assert_eq!(sizes(&mut stage), [Some(1.), Some(3.), Some(4.)]);
    stage.block = blocks[1].0;
    stage.set_input(wide(6.));
    assert_eq!(sizes(&mut stage), [Some(1.), Some(6.), Some(4.)]);
}

#[test]
fn an_input_geometry_set_during_a_background_rebuild_comes_next() {
    let mut stage = Stage::shown();
    for width in [2., 3., 4.] {
        stage.set_input(wide(width));
        stage.app.update();
        stage.gate.wait_for(3);
        assert_eq!(stage.size(), Some(1.), "the old block stays on show");
    }
    stage.gate.set_closed(false);
    stage.finish();
    assert_eq!(stage.size(), Some(4.));
    assert_eq!(
        stage.gate.began()[2..],
        ["create 2", "place 2 at 0", "create 4", "place 4 at 0"]
    );
}

#[test]
fn evaluate_with_input_needs_no_app() {
    let block = Block {
        size: 2.,
        gate: Gate::default(),
    };
    let width = |input: &ProceduralInputGeometry| {
        let scene = block.evaluate_with_input(&BlockDynamic::default(), input);
        scene.output_geo.points.positions[0].x.abs() * 2.
    };
    assert_eq!(width(&wide(3.)), 3.);
    assert_eq!(width(&ProceduralInputGeometry::default()), 2.);
}

#[test]
fn unusable_input_geometry_is_refused() {
    let mesh = MeshIr {
        positions: vec![[0.; 3]],
        edges: vec![[0, 1]],
        ..MeshIr::default()
    };
    assert_eq!(
        ProceduralInputGeometry::from_mesh_ir(&mesh).unwrap_err(),
        InvalidMesh::Edge {
            edge: 0,
            vertices: [0, 1],
            count: 1
        }
    );

    let line = mesh_line(2, Vec3::ZERO, Vec3::X);
    let input = ProceduralInputGeometry::from_geometry(line.clone()).unwrap();
    assert_eq!(input.geometry().unwrap().points.positions.len(), 2);
    let instances = GeoData::geometry_to_instances([Arc::new(line)]);
    assert_eq!(
        ProceduralInputGeometry::from_geometry(instances).unwrap_err(),
        InputHasInstances(1)
    );
}
