//! A generated plugin keeps the geometry of regions whose inputs did not change. Whatever changes,
//! the result must be the one that a first evaluation with the same inputs gives.

use bevy::{MinimalPlugins, prelude::*, reflect::ReflectMut};
use bevy_blender_nodes::{
    AssetInputs, CompiledNodeAsset, ComputedNodeOutput, GraphEvaluator, ProceduralInputGeometry,
    ProceduralInstance, RebuildMode, RebuildPending,
};
use bevy_math::{Mat4, Vec3, Vec4};
use codegen_behaviour::{
    PluginVisitor,
    cases::{self, input_geometry::polygon},
    visit,
};
use std::{
    fmt::Debug,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    thread,
};

/// Gives the field at `index` another value. Returns whether there is such a field.
fn change_field(params: &mut dyn PartialReflect, index: usize) -> bool {
    let ReflectMut::Struct(params) = params.reflect_mut() else {
        panic!("parameters are structs")
    };
    let Some(field) = params.field_at_mut(index) else {
        return false;
    };
    if let Some(value) = field.try_downcast_mut::<f32>() {
        *value = *value * 0.5 + 0.375;
    } else if let Some(value) = field.try_downcast_mut::<i32>() {
        *value += 1;
    } else if let Some(value) = field.try_downcast_mut::<bool>() {
        *value = !*value;
    } else if let Some(value) = field.try_downcast_mut::<Vec3>() {
        *value += Vec3::new(0.25, 0.5, 0.125);
    } else if let Some(value) = field.try_downcast_mut::<Vec4>() {
        *value = *value * 0.5 + 0.125;
    } else if let Some(value) = field.try_downcast_mut::<Mat4>() {
        *value *= Mat4::from_translation(Vec3::X);
    } else {
        panic!("add a change for {}", field.reflect_type_path());
    }
    true
}

/// The default inputs of an asset, and variants that each change one of them.
fn variants<A: CompiledNodeAsset>() -> (AssetInputs<A>, Vec<AssetInputs<A>>) {
    let default = AssetInputs::new(A::default(), A::DynamicParams::default());
    let mut variants = Vec::new();
    for creation in [true, false] {
        for index in 0.. {
            let mut inputs = default.clone();
            let params: &mut dyn PartialReflect = if creation {
                &mut inputs.creation
            } else {
                &mut inputs.dynamic
            };
            if !change_field(params, index) {
                break;
            }
            variants.push(inputs);
        }
    }
    let lot = polygon(&[[0., 0., 0.], [6., 0., 0.], [7., 4., 0.], [3., 6., 1.]]);
    let mut inputs = default.clone();
    inputs.geometry = ProceduralInputGeometry::from_mesh_ir(&lot)
        .unwrap_or_else(|error| panic!("the lot is a valid mesh: {error}"));
    variants.push(inputs);
    (default, variants)
}

/// Runs `check` on every fixture, several at a time, and adds up what it returns.
fn on_every_fixture<V: PluginVisitor<Output = usize>>(
    check: impl Fn(&'static str) -> V + Sync,
) -> usize {
    let names: Vec<&'static str> = cases::all()
        .into_iter()
        .map(|case| &*case.project.asset_name.leak())
        // Its lists take minutes on the replaced geometry. `behaviour.rs` skips it as well.
        .filter(|&name| name != "shared_operand_chain")
        .collect();
    let (next, total) = (AtomicUsize::new(0), AtomicUsize::new(0));
    thread::scope(|scope| {
        for _ in 0..thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8)
        {
            scope.spawn(|| {
                while let Some(&name) = names.get(next.fetch_add(1, Relaxed)) {
                    let checked = visit(name, check(name));
                    total.fetch_add(
                        checked.unwrap_or_else(|| panic!("no plugin {name}")),
                        Relaxed,
                    );
                }
            });
        }
    });
    total.into_inner()
}

fn assert_same(name: &str, what: &str, found: &impl Debug, expected: &impl Debug) {
    assert!(
        format!("{found:?}") == format!("{expected:?}"),
        "{name}: {what} differs from a first evaluation"
    );
}

struct Reevaluate(&'static str);

impl PluginVisitor for Reevaluate {
    type Output = usize;

    fn visit<A: CompiledNodeAsset>(self, _: impl Plugin) -> usize {
        let (default, variants) = variants::<A>();
        let mut kept = GraphEvaluator::<A>::default();
        let first = kept.evaluate(default.clone());
        for (index, inputs) in variants.iter().enumerate() {
            let expected = GraphEvaluator::default().evaluate(inputs.clone());
            let found = kept.evaluate(inputs.clone());
            assert_same(self.0, &format!("change {index}"), &found, &expected);
            // Also from one change straight to the next, and all the way back.
            if index % 2 == 0 {
                let back = kept.evaluate(default.clone());
                assert_same(self.0, &format!("undoing change {index}"), &back, &first);
            }
        }
        variants.len()
    }
}

#[test]
fn an_evaluator_never_keeps_outdated_geometry() {
    let checked = on_every_fixture(Reevaluate);
    assert!(checked > 90, "only {checked} changes");
}

struct InAnApp(&'static str);

impl PluginVisitor for InAnApp {
    type Output = usize;

    fn visit<A: CompiledNodeAsset>(self, plugin: impl Plugin) -> usize {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, plugin));
        let modes = [RebuildMode::Immediate, RebuildMode::Background];
        let roots = modes.map(|mode| app.world_mut().spawn((A::default(), mode)).id());
        let (default, variants) = variants::<A>();
        for inputs in [&default].into_iter().chain(&variants) {
            for root in roots {
                app.world_mut().entity_mut(root).insert((
                    inputs.creation.clone(),
                    inputs.dynamic.clone(),
                    inputs.geometry.clone(),
                ));
            }
            loop {
                app.update();
                let mut pending = app.world_mut().query::<&RebuildPending>();
                if pending.iter(app.world()).next().is_none() {
                    break;
                }
                thread::yield_now();
            }
            let expected = GraphEvaluator::default().evaluate(inputs.clone());
            for root in roots {
                let Some(output) = app.world().get::<ComputedNodeOutput>(root) else {
                    panic!("{}: no output", self.0)
                };
                assert_same(
                    self.0,
                    "the output",
                    &output.output_geo,
                    &expected.output_geo,
                );
                assert_same(
                    self.0,
                    "the parts",
                    &output.placed_parts,
                    &expected.placed_parts,
                );
                let mut ids: Vec<_> = app
                    .world()
                    .get::<Children>(root)
                    .into_iter()
                    .flat_map(RelationshipTarget::iter)
                    .filter_map(|child| {
                        Some(app.world().get::<ProceduralInstance>(child)?.id.clone())
                    })
                    .collect();
                let mut parts: Vec<_> =
                    expected.placed_parts.iter().map(|p| p.id.clone()).collect();
                ids.sort();
                parts.sort();
                assert_eq!(ids, parts, "{}: one child for each part", self.0);
            }
        }
        variants.len()
    }
}

#[test]
fn an_app_shows_what_an_evaluator_returns() {
    let checked = on_every_fixture(InAnApp);
    assert!(checked > 90, "only {checked} changes");
}
