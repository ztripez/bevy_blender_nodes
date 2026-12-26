//! The regions of a compiled node graph, and how they run.
//!
//! The compiler splits a graph into regions: groups of nodes that depend on the same inputs. Each
//! region is a component on the asset's root entity that holds the geometry other regions read
//! ([`GraphRegion`]), and [`evaluate_region`] is the system that evaluates it. A change of one
//! input runs only the regions that depend on it, and independent regions run in parallel.
//!
//! The same regions run outside of an app through [`GraphEvaluator`], which also evaluates assets
//! in [`RebuildMode::Background`](crate::RebuildMode::Background).

use crate::{
    input_geometry::ProceduralInputGeometry,
    pack::{EvaluatedSceneOutput, StaticAssetContext},
    runtime::CompiledNodeAsset,
};
use bevy::{
    ecs::{
        component::Mutable,
        query::{QueryItem, ReadOnlyQueryData},
        schedule::InternedSystemSet,
    },
    prelude::*,
};
use bevy_blender_nodes_core::GeoData;
use std::{
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    ops::DerefMut,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// Everything an evaluation of an asset reads, besides the data exported with the asset.
#[derive(Clone, Debug)]
pub struct AssetInputs<A: CompiledNodeAsset> {
    /// Values of the asset's own component.
    pub creation: A,
    /// Values of its [`CompiledNodeAsset::DynamicParams`] component.
    pub dynamic: A::DynamicParams,
    /// The geometry at the Group Input.
    pub geometry: ProceduralInputGeometry,
}

impl<A: CompiledNodeAsset> AssetInputs<A> {
    /// These values, with the mesh that the asset was exported with at the Group Input.
    pub fn new(creation: A, dynamic: A::DynamicParams) -> Self {
        Self {
            creation,
            dynamic,
            geometry: ProceduralInputGeometry::default(),
        }
    }

    /// Whether these inputs rebuild an asset that shows `shown`, rather than only pose it.
    fn rebuilds(&self, shown: &Self) -> bool {
        self.creation != shown.creation || !self.geometry.shares_with(&shown.geometry)
    }

    /// Whether an asset that shows `shown` looks different with these inputs, apart from its
    /// materials.
    pub(crate) fn changes_scene(&self, shown: &Self) -> bool {
        self.rebuilds(shown) || A::dynamic_geometry_changed(&shown.dynamic, &self.dynamic)
    }
}

/// A group of nodes that depend on the same inputs. The component holds the geometry of the group
/// that other regions or the finished asset read.
pub trait GraphRegion: Component<Mutability = Mutable> + Clone + Default {
    /// The asset whose graph this region belongs to.
    type Asset: CompiledNodeAsset;

    /// The regions whose geometry this region reads, as references to their components.
    type Reads: RegionReads;

    /// Whether the region depends on [`CompiledNodeAsset::DynamicParams`]. Decides which timing of
    /// [`ComputedNodeOutput`](crate::ComputedNodeOutput) counts it.
    const IS_DYNAMIC: bool;

    /// Whether an input that the region depends on, directly or through another region, differs.
    fn is_stale(old: &AssetInputs<Self::Asset>, new: &AssetInputs<Self::Asset>) -> bool;

    /// Evaluates the nodes of the region. `ctx` already holds the input geometry of `inputs`.
    fn evaluate(
        inputs: &AssetInputs<Self::Asset>,
        reads: QueryItem<'_, '_, Self::Reads>,
        ctx: &StaticAssetContext,
    ) -> Self;
}

/// The regions that a region reads: `()`, `&'static` references to region components, or tuples
/// of up to eight of these. Larger sets nest tuples.
pub trait RegionReads: ReadOnlyQueryData + 'static {
    /// Collects the systems that evaluate these regions.
    fn systems(systems: &mut Vec<InternedSystemSet>);
}

impl<R: GraphRegion> RegionReads for &'static R {
    fn systems(systems: &mut Vec<InternedSystemSet>) {
        systems.push(evaluate_region::<R>.into_system_set().intern());
    }
}

macro_rules! tuple_of_reads {
    ($($read:ident)*) => {
        impl<$($read: RegionReads),*> RegionReads for ($($read,)*) {
            fn systems(systems: &mut Vec<InternedSystemSet>) {
                let _ = &systems;
                $($read::systems(systems);)*
            }
        }
    };
}
tuple_of_reads!();
tuple_of_reads!(A);
tuple_of_reads!(A B);
tuple_of_reads!(A B C);
tuple_of_reads!(A B C D);
tuple_of_reads!(A B C D E);
tuple_of_reads!(A B C D E F);
tuple_of_reads!(A B C D E F G);
tuple_of_reads!(A B C D E F G H);

/// All regions of an asset, as one bundle of components.
pub trait RegionBundle: Bundle + Clone + Default {
    /// The asset whose graph these regions form.
    type Asset: CompiledNodeAsset<Regions = Self>;

    /// References to the components of all regions.
    type Query: ReadOnlyQueryData + 'static;

    /// Copies the components of an entity. The copy shares their geometry.
    fn from_query(regions: QueryItem<'_, '_, Self::Query>) -> Self;

    /// Calls [`RegionRun::update`] for every region, each after the regions it reads.
    fn update(&mut self, run: &RegionRun<'_, Self::Asset>);

    /// The geometry that leaves the graph.
    fn output(&self) -> &Arc<GeoData>;

    /// Calls [`add_region`] for every region, in any order.
    fn register(app: &mut App);
}

/// One evaluation of an asset: what it shows, what it should show, and the time spent so far.
pub struct RegionRun<'a, A: CompiledNodeAsset> {
    shown: Option<&'a AssetInputs<A>>,
    inputs: &'a AssetInputs<A>,
    ctx: StaticAssetContext,
    timers: &'a StageTimers,
}

impl<'a, A: CompiledNodeAsset> RegionRun<'a, A> {
    fn new(
        shown: Option<&'a AssetInputs<A>>,
        inputs: &'a AssetInputs<A>,
        ctx: &StaticAssetContext,
        timers: &'a StageTimers,
    ) -> Self {
        Self {
            shown,
            inputs,
            ctx: ctx.with_input(&inputs.geometry),
            timers,
        }
    }

    /// Evaluates `region` if one of its inputs changed, and leaves it untouched otherwise.
    pub fn update<R: GraphRegion<Asset = A>>(
        &self,
        mut region: impl DerefMut<Target = R>,
        reads: QueryItem<'_, '_, R::Reads>,
    ) {
        if self
            .shown
            .is_none_or(|shown| R::is_stale(shown, self.inputs))
        {
            let start = Instant::now();
            // Frees the old geometry first, so that the new one can take its place in memory.
            *region = R::default();
            *region = R::evaluate(self.inputs, reads, &self.ctx);
            self.timers.add(R::IS_DYNAMIC, start.elapsed());
        }
    }

    /// Turns the graph's final geometry into parts, once all regions are up to date.
    fn finish(&self, output: &Arc<GeoData>) -> Evaluated {
        let start = Instant::now();
        let scene = A::assemble_scene(self.inputs, Arc::clone(output), &self.ctx);
        self.timers.add(true, start.elapsed());
        let [creation_us, dynamic_us] = self.timers.take();
        let rebuilt = self.shown.is_none_or(|shown| self.inputs.rebuilds(shown));
        Evaluated {
            scene,
            creation_us: rebuilt.then_some(creation_us),
            dynamic_us,
        }
    }
}

/// A finished evaluation.
pub(crate) struct Evaluated {
    pub scene: EvaluatedSceneOutput,
    /// Time spent on creation regions, or `None` if the asset was only posed.
    pub creation_us: Option<u128>,
    pub dynamic_us: u128,
}

/// Processor time in nanoseconds, summed over regions that may run at the same time.
#[derive(Default)]
struct StageTimers {
    creation: AtomicU64,
    dynamic: AtomicU64,
}

impl StageTimers {
    fn add(&self, is_dynamic: bool, elapsed: Duration) {
        let timer = if is_dynamic {
            &self.dynamic
        } else {
            &self.creation
        };
        let nanoseconds = elapsed.as_nanos().try_into().unwrap_or(u64::MAX);
        timer.fetch_add(nanoseconds, Relaxed);
    }

    /// Microseconds of the creation and the dynamic regions since the last call.
    fn take(&self) -> [u128; 2] {
        [&self.creation, &self.dynamic].map(|t| u128::from(t.swap(0, Relaxed) / 1000))
    }
}

/// Evaluates an asset without an [`App`] or a [`World`], on any thread.
///
/// It keeps the geometry of every region, so evaluating again runs only the regions whose inputs
/// changed. Clones share that geometry. For a single evaluation, use
/// [`CompiledNodeAsset::evaluate`].
#[derive(Clone)]
pub struct GraphEvaluator<A: CompiledNodeAsset> {
    regions: A::Regions,
    shown: Option<AssetInputs<A>>,
}

impl<A: CompiledNodeAsset> Default for GraphEvaluator<A> {
    fn default() -> Self {
        Self {
            regions: A::Regions::default(),
            shown: None,
        }
    }
}

impl<A: CompiledNodeAsset> GraphEvaluator<A> {
    /// Continues from `regions`, which hold the geometry of `shown`.
    pub(crate) const fn new(regions: A::Regions, shown: Option<AssetInputs<A>>) -> Self {
        Self { regions, shown }
    }

    /// The parts of the asset for `inputs`. The result depends on nothing else but the exported
    /// asset. [`triangulated_part_into_bevy_mesh`](crate::triangulated_part_into_bevy_mesh) turns
    /// each procedural mesh into a Bevy [`Mesh`].
    pub fn evaluate(&mut self, inputs: AssetInputs<A>) -> EvaluatedSceneOutput {
        self.run(inputs).scene
    }

    pub(crate) fn run(&mut self, inputs: AssetInputs<A>) -> Evaluated {
        let timers = StageTimers::default();
        let ctx = A::static_context();
        let run = RegionRun::new(self.shown.as_ref(), &inputs, &ctx, &timers);
        self.regions.update(&run);
        let evaluated = run.finish(self.regions.output());
        self.shown = Some(inputs);
        evaluated
    }

    /// The regions and the inputs they were evaluated for.
    pub(crate) fn into_parts(self) -> (A::Regions, Option<AssetInputs<A>>) {
        (self.regions, self.shown)
    }
}

/// The inputs that an asset's regions were evaluated for, and those to evaluate in this frame.
/// The plugin maintains it.
#[derive(Component)]
pub struct GraphState<A: CompiledNodeAsset> {
    pub(crate) shown: Option<AssetInputs<A>>,
    pub(crate) next: Option<AssetInputs<A>>,
    timers: StageTimers,
}

impl<A: CompiledNodeAsset> Default for GraphState<A> {
    fn default() -> Self {
        Self {
            shown: None,
            next: None,
            timers: StageTimers::default(),
        }
    }
}

impl<A: CompiledNodeAsset> GraphState<A> {
    /// The evaluation of this frame, if the asset needs one.
    fn run(&self, ctx: &StaticAssetContext) -> Option<RegionRun<'_, A>> {
        let inputs = self.next.as_ref()?;
        Some(RegionRun::new(
            self.shown.as_ref(),
            inputs,
            ctx,
            &self.timers,
        ))
    }

    /// Finishes the evaluation of this frame, if there is one, from up-to-date regions.
    pub(crate) fn finish(
        &mut self,
        ctx: &StaticAssetContext,
        regions: &A::Regions,
    ) -> Option<Evaluated> {
        let evaluated = self.run(ctx)?.finish(regions.output());
        self.shown = self.next.take();
        Some(evaluated)
    }
}

/// The systems that evaluate the regions of `A`. Skipped in frames in which none needs to run.
#[derive(SystemSet)]
pub struct RegionSystems<A: CompiledNodeAsset>(PhantomData<fn() -> A>);

impl<A: CompiledNodeAsset> Default for RegionSystems<A> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<A: CompiledNodeAsset> Clone for RegionSystems<A> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<A: CompiledNodeAsset> fmt::Debug for RegionSystems<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RegionSystems<{}>", A::ASSET_NAME)
    }
}

impl<A: CompiledNodeAsset> PartialEq for RegionSystems<A> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<A: CompiledNodeAsset> Eq for RegionSystems<A> {}

impl<A: CompiledNodeAsset> Hash for RegionSystems<A> {
    fn hash<H: Hasher>(&self, _: &mut H) {}
}

#[allow(clippy::type_complexity)]
pub(crate) fn any_evaluation<A: CompiledNodeAsset>(
    states: Query<&GraphState<A>, Changed<GraphState<A>>>,
) -> bool {
    states.iter().any(|state| state.next.is_some())
}

/// Gives every asset the region `R`, and adds the system that evaluates it to [`Update`], after the
/// systems of the regions that it reads.
pub fn add_region<R: GraphRegion>(app: &mut App) {
    let mut reads = Vec::new();
    R::Reads::systems(&mut reads);
    let mut system = evaluate_region::<R>.in_set(RegionSystems::<R::Asset>::default());
    for read in reads {
        system = system.after(read);
    }
    app.register_required_components::<R::Asset, R>()
        .add_systems(Update, system);
}

/// Evaluates region `R` of every asset whose inputs changed, several assets at a time.
#[allow(clippy::type_complexity)]
pub fn evaluate_region<R: GraphRegion>(
    mut assets: Query<(&GraphState<R::Asset>, &mut R, R::Reads), Changed<GraphState<R::Asset>>>,
) {
    let ctx = R::Asset::static_context();
    assets.par_iter_mut().for_each(|(state, region, reads)| {
        if let Some(run) = state.run(&ctx) {
            run.update(region, reads);
        }
    });
}
