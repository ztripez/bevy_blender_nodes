//! One evaluation of an asset, and the choice of where it runs.

use crate::{
    input_geometry::ProceduralInputGeometry,
    mesh::triangulated_part_into_bevy_mesh,
    pack::{EvaluatedPartInstance, EvaluatedSceneOutput},
    runtime::CompiledNodeAsset,
};
use bevy::{
    mesh::Mesh,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use bevy_blender_nodes_core::GeoData;
use std::{sync::Arc, time::Instant};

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
    /// Evaluate inside `Update`. The new geometry is there in the same frame, and the frame takes
    /// as long as the evaluation.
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

/// The evaluation stages whose inputs changed since the last evaluation began.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stale {
    pub creation: bool,
    pub dynamic: bool,
}

impl Stale {
    pub const NOTHING: Self = Self {
        creation: false,
        dynamic: false,
    };
    pub const EVERYTHING: Self = Self {
        creation: true,
        dynamic: true,
    };

    pub const fn any(self) -> bool {
        self.creation || self.dynamic
    }
}

/// Everything one evaluation reads. It owns its inputs, so it can run on any thread.
pub(crate) struct Job<A: CompiledNodeAsset> {
    pub creation: A,
    pub dynamic: A::DynamicParams,
    pub input: ProceduralInputGeometry,
    /// The result of the creation stage for `creation` and `input`, when an earlier evaluation
    /// left it.
    pub cache: Option<Arc<A::CreationCache>>,
    /// Whether the app has a mesh store. Without one, only triangle counts are kept.
    pub build_meshes: bool,
}

/// What a [`Job`] produced, ready to be shown.
pub(crate) struct Evaluation<A: CompiledNodeAsset> {
    pub creation: A,
    pub cache: Arc<A::CreationCache>,
    /// Duration of the creation stage, or `None` if it did not run.
    pub creation_us: Option<u128>,
    pub dynamic_us: u128,
    /// Meshes and their triangle counts, indexed by
    /// [`EvaluatedMeshSource::ProceduralMesh`](crate::EvaluatedMeshSource::ProceduralMesh).
    pub meshes: Vec<(Option<Mesh>, usize)>,
    pub placed_parts: Vec<EvaluatedPartInstance>,
    pub output_geo: Arc<GeoData>,
}

impl<A: CompiledNodeAsset> Job<A> {
    pub fn run(self) -> Evaluation<A> {
        let ctx = A::static_context().with_input(&self.input);
        let (cache, creation_us) = self.cache.map_or_else(
            || {
                let start = Instant::now();
                let cache = Arc::new(self.creation.evaluate_creation(&ctx));
                (cache, Some(start.elapsed().as_micros()))
            },
            |cache| (cache, None),
        );
        let start = Instant::now();
        let EvaluatedSceneOutput {
            procedural_meshes,
            placed_parts,
            output_geo,
        } = self.creation.evaluate_dynamic(&cache, &self.dynamic, &ctx);
        let dynamic_us = start.elapsed().as_micros();
        let meshes = procedural_meshes
            .into_iter()
            .map(|part| {
                let triangles = part.indices.len() / 3;
                let mesh = self
                    .build_meshes
                    .then(|| triangulated_part_into_bevy_mesh(part, A::EXTRA_VERTEX_ATTRIBUTES));
                (mesh, triangles)
            })
            .collect();
        Evaluation {
            creation: self.creation,
            cache,
            creation_us,
            dynamic_us,
            meshes,
            placed_parts,
            output_geo,
        }
    }

    /// Starts the job on the task pool, or returns it when the app has none.
    pub fn spawn(self) -> Result<RunningJob<A>, Self> {
        let Some(pool) = AsyncComputeTaskPool::try_get() else {
            return Err(self);
        };
        Ok(RunningJob {
            evaluates_creation: self.cache.is_none(),
            task: pool.spawn(async move { self.run() }),
        })
    }
}

/// A [`Job`] on the task pool. Dropping it discards the result.
pub(crate) struct RunningJob<A: CompiledNodeAsset> {
    pub evaluates_creation: bool,
    task: Task<Evaluation<A>>,
}

impl<A: CompiledNodeAsset> RunningJob<A> {
    /// The result, once, when the job is done.
    pub fn poll(&mut self) -> Option<Evaluation<A>> {
        check_ready(&mut self.task)
    }
}
