---
name: geo-bevy-ecs
description: Change how bevy_blender_nodes evaluates and shows generated assets in Bevy. Covers graph regions, staleness, the plugin's schedule, background rebuilds, mesh and material updates, and the identity of child entities. Use when editing the runtime crate or the generated plugin template, when a parameter change shows old geometry, or when a rebuild loses or swaps a part. Not for the behaviour of single nodes or for shaders.
---

# The ECS side of a generated asset

`docs/ARCHITECTURE.md`, section "Runtime contract", describes the design. This file lists what is easy to break.

## Where things are

| Concern | File |
| --- | --- |
| Which nodes form a region | `crates/bevy_blender_nodes_compiler/src/regions.rs` |
| Generated component, kernel and comparison of a region | `crates/bevy_blender_nodes_compiler/src/codegen/regions.rs` |
| Systems, ordering, staleness, evaluation without an app | `crates/bevy_blender_nodes/src/graph.rs` |
| When to evaluate, immediate or background | `crates/bevy_blender_nodes/src/rebuild.rs` |
| Mesh uploads, materials, occlusion | `crates/bevy_blender_nodes/src/present.rs` |
| Child entities, identity, overrides | `crates/bevy_blender_nodes/src/instances.rs` |

Generate only what differs from graph to graph. A system, a comparison loop or a timer belongs in the runtime.

## Rules

- **The inputs of a region include those of every region it reads.** `is_stale` compares them directly and never asks whether another region ran. That keeps immediate, background and standalone evaluation equal.
- **`GraphState::shown` changes only after all regions of the frame ran.** Every region compares against it.
- **A node that reads something new needs an input.** Add it to `GeoInstr::params()` or `RegionInput`. Without it the plugin compiles and shows old geometry.
- **Only geometry crosses regions.** A field used by two regions is emitted in both. Registers inside a zone stay with the zone.
- **The order comes from `GraphRegion::Reads`.** Do not add ordering by hand. Bevy's tuples have a limited length, so `tuple` nests them.
- **Do not take mutable access to `Assets` while evaluating or comparing.** One `ResMut` there ends the parallelism over assets.
- **Use `bypass_change_detection` or `set_if_neq` for bookkeeping.** Changed components start later systems, and changed children cost the game work.
- **Identity is assigned in the scene assembly**, not in the ECS, so that `evaluate` returns it too. Match children by `ProceduralInstanceId`, never by `part_slot`.
- **A child belongs to the game as well.** Only despawn children that are still under the root and whose identity is gone. Write poses through `pose_instances`, which respects `ProceduralOverride`.

## Tests

| Question | Test |
| --- | --- |
| Scheduling, children, overrides, uploads, materials | `crates/bevy_blender_nodes/tests/ecs.rs`, with a small asset written by hand |
| Immediate and background rebuilds, input geometry | `crates/bevy_blender_nodes/tests/rebuild_modes.rs` |
| Does any change leave old geometry in place? | `tools/codegen-behaviour/tests/regions.rs` |

`regions.rs` changes each parameter and the input geometry of every fixture and compares with a first evaluation. A dependency that no fixture has is not covered, so add a fixture for a new kind of input. When you change how staleness is generated, prove that the test still notices: leave one comparison out of `Region::staleness` for a moment and see it fail.

A headless app needs `MinimalPlugins`, `AssetPlugin` and `init_asset::<Mesh>()`. Background tests must keep calling `app.update()` until no `RebuildPending` is left.

Raise `CODEGEN_VERSION` when the generated code or the `CompiledNodeAsset` contract changes. The skill `blender-parity-proof` describes how to show that results did not change.

## Measuring

Compare whole evaluations, changes of one parameter, and many assets at once separately. Geometry that a region keeps has to be copied before another region edits it, so a new kind of region boundary can cost more than it saves. `costs_a_copy` in `regions.rs` lists the nodes whose result is not worth keeping.

On large meshes the allocator decides the result: the same evaluation took 3 or 8 ms, depending on whether glibc returned memory to the system in between. Time both versions through the same call, repeat them alternately, and confirm a difference with `MALLOC_ARENA_MAX=1 MALLOC_TRIM_THRESHOLD_=4000000000 MALLOC_MMAP_THRESHOLD_=1000000000`. Change real values, because writing the same value evaluates nothing.

`creation_eval_us` and `dynamic_eval_us` add up regions that run at the same time, so they do not tell how long a frame took.
