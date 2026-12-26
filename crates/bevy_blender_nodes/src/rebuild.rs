//! When an asset is evaluated, and the choice of where that runs.

use crate::{
    graph::{AssetInputs, Evaluated, GraphEvaluator, GraphState, RegionBundle},
    input_geometry::ProceduralInputGeometry,
    present::{PendingScene, ReadyScene},
    runtime::CompiledNodeAsset,
};
use bevy::{
    mesh::Mesh,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

/// Where [`CompiledNodePlugin`](crate::CompiledNodePlugin) evaluates an asset when its inputs
/// change. Belongs on the asset's root entity and may change at any time.
///
/// To choose a mode for every asset of a type, make it a required component after adding the
/// plugin: `app.register_required_components_with::<MyCreationParams, _>(|| RebuildMode::Background)`.
///
/// To evaluate without the ECS, call [`CompiledNodeAsset::evaluate`].
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[reflect(Component, Default, no_auto_register)]
pub enum RebuildMode {
    /// Evaluate inside `Update`, on all threads. The new geometry is there in the same frame, and
    /// the frame takes as long as the evaluation.
    #[default]
    Immediate,
    /// Evaluate on Bevy's [`AsyncComputeTaskPool`] and show the result in a later frame. The asset
    /// keeps its current geometry until then and carries [`RebuildPending`].
    ///
    /// Each asset runs one evaluation at a time. Inputs that change meanwhile start the next one,
    /// with the latest values, when the running one is done. An asset whose inputs change every
    /// frame therefore keeps updating, only less often.
    ///
    /// Needs Bevy's `multi_threaded` feature, which is on by default. Without it Bevy runs tasks on
    /// the thread that starts them, so the frame waits as with [`Self::Immediate`]. An app without
    /// task pools evaluates immediately.
    Background,
}

/// Marks an asset whose geometry does not show its latest inputs yet, because a
/// [`RebuildMode::Background`] evaluation is running. The plugin adds and removes it.
#[derive(Component, Reflect, Clone, Copy, Debug, Default)]
#[reflect(Component, Default, no_auto_register)]
pub struct RebuildPending;

/// The background evaluation of an asset.
#[derive(Component)]
pub(crate) struct BackgroundRebuild<A: CompiledNodeAsset> {
    task: Option<Task<(GraphEvaluator<A>, ReadyScene)>>,
    /// Whether a parameter changed since the task began.
    outdated: bool,
}

impl<A: CompiledNodeAsset> Default for BackgroundRebuild<A> {
    fn default() -> Self {
        Self {
            task: None,
            outdated: false,
        }
    }
}

type Root<A> = (
    Entity,
    Ref<'static, A>,
    Ref<'static, <A as CompiledNodeAsset>::DynamicParams>,
    Option<&'static ProceduralInputGeometry>,
    Option<&'static RebuildMode>,
    Has<RebuildPending>,
    <<A as CompiledNodeAsset>::Regions as RegionBundle>::Query,
    &'static mut GraphState<A>,
    &'static mut BackgroundRebuild<A>,
    &'static mut PendingScene<A>,
);

/// Finds the assets whose inputs changed. Hands the immediate ones to the region systems, starts
/// a task for the others, and collects the tasks that are done.
#[allow(clippy::needless_pass_by_value)]
pub(crate) fn start_evaluations<A: CompiledNodeAsset>(
    mut commands: Commands,
    mut roots: Query<Root<A>>,
    meshes: Option<Res<Assets<Mesh>>>,
) {
    let exported = ProceduralInputGeometry::default();
    let build_meshes = meshes.is_some();
    for (
        entity,
        creation,
        dynamic,
        geometry,
        mode,
        pending,
        regions,
        mut state,
        mut background,
        mut ready,
    ) in &mut roots
    {
        let geometry = geometry.unwrap_or(&exported);
        let mode = mode.copied().unwrap_or_default();
        let mut outdated = creation.is_changed() || dynamic.is_changed();
        let mut finished = None;
        if let Some(task) = &mut background.task {
            if mode == RebuildMode::Immediate {
                // Nobody waits for the task any more, so its work is done again in this frame.
                background.task = None;
                outdated = true;
            } else if let Some((evaluator, scene)) = check_ready(task) {
                background.task = None;
                outdated |= background.outdated;
                let (regions, shown) = evaluator.into_parts();
                commands.entity(entity).try_insert(regions.clone());
                finished = Some(regions);
                state.shown = shown;
                ready.0 = Some(scene);
            } else {
                background.outdated |= outdated;
                continue;
            }
        }

        let current = state.shown.as_ref();
        if outdated || current.is_none_or(|shown| !shown.geometry.shares_with(geometry)) {
            let inputs = AssetInputs {
                creation: A::clone(&creation),
                dynamic: A::DynamicParams::clone(&dynamic),
                geometry: geometry.clone(),
            };
            let pool = AsyncComputeTaskPool::try_get();
            if current.is_some_and(|shown| !inputs.changes_scene(shown)) {
                state.shown = Some(inputs);
            } else if let (RebuildMode::Background, Some(pool)) = (mode, pool) {
                let regions = finished.unwrap_or_else(|| A::Regions::from_query(regions));
                let mut evaluator = GraphEvaluator::new(regions, state.shown.clone());
                background.outdated = false;
                background.task = Some(pool.spawn(async move {
                    let evaluated = evaluator.run(inputs);
                    let scene = ReadyScene::new::<A>(evaluated, build_meshes);
                    (evaluator, scene)
                }));
            } else {
                state.next = Some(inputs);
            }
        }

        match (pending, background.task.is_some()) {
            (false, true) => {
                commands.entity(entity).try_insert(RebuildPending);
            }
            (true, false) => {
                commands.entity(entity).try_remove::<RebuildPending>();
            }
            _ => {}
        }
    }
}

/// Finishes the evaluations that the region systems of this frame worked on.
#[allow(clippy::type_complexity, clippy::needless_pass_by_value)]
pub(crate) fn finish_evaluations<A: CompiledNodeAsset>(
    mut roots: Query<
        (
            <A::Regions as RegionBundle>::Query,
            &mut GraphState<A>,
            &mut PendingScene<A>,
        ),
        Changed<GraphState<A>>,
    >,
    meshes: Option<Res<Assets<Mesh>>>,
) {
    let ctx = A::static_context();
    let build_meshes = meshes.is_some();
    roots
        .par_iter_mut()
        .for_each(|(regions, mut state, mut ready)| {
            if state.next.is_some()
                && let Some(evaluated) = state.finish(&ctx, &A::Regions::from_query(regions))
            {
                ready.0 = Some(ReadyScene::new::<A>(evaluated, build_meshes));
            }
        });
}

impl ReadyScene {
    /// Builds the meshes of `evaluated`, unless the app has no store for them.
    fn new<A: CompiledNodeAsset>(evaluated: Evaluated, build_meshes: bool) -> Self {
        let Evaluated {
            scene,
            creation_us,
            dynamic_us,
        } = evaluated;
        let meshes = scene
            .procedural_meshes
            .into_iter()
            .map(|part| {
                let triangles = part.indices.len() / 3;
                let mesh = build_meshes.then(|| {
                    crate::mesh::triangulated_part_into_bevy_mesh(part, A::EXTRA_VERTEX_ATTRIBUTES)
                });
                (mesh, triangles)
            })
            .collect();
        Self {
            meshes,
            placed_parts: scene.placed_parts,
            output_geo: scene.output_geo,
            creation_us,
            dynamic_us,
        }
    }
}
