---
name: geo-bevy-ecs
description: Use when changing geo-bevy's generated Bevy plugins, graph invalidation, procedural child identity, pose overrides, or CPU asset updates. Covers the runtime and compiler boundary and headless fixture checks.
---

# Procedural ECS changes

Start at `crates/bevy_blender_nodes/src/runtime.rs` and the generated trait implementation in `crates/bevy_blender_nodes_compiler/src/codegen/mod.rs`. Keep one generated asset type per root. Register the plugin before spawning its creation component. Required components supply defaults without overwriting explicit spawn values.

## Follow an edit

- Write host inputs in `ProceduralSet::Inputs`. Read evaluated results after `Reconcile`. Directional tags become available after `Occlusion` in `PostUpdate`.
- Check `analysis.rs` for the CPU stage cut. In `codegen/rust_ssa/regions.rs`, group geometry by transitive parameter dependencies. Keep field closures and loop-owned registers inside the kernel. Cache only geometry needed by another group or the stage output. Emit a region component for each group. Each system reads its producer components and orders itself after those systems. Compare transitive dependencies against both previous input groups, including creation inputs used by dynamic kernels. Keep the same kernel for standalone calls and ECS.
- Keep `PreviousInputs` read-only throughout `Evaluate`. Commit it in `Prepare` after every region has run. Keep graph evaluation and mesh conversion free of mutable shared assets. Apply prepared uploads and material changes independently. Compare material dependencies against both generated input components and include hoisted vertex inputs.
- Inspect `runtime/instances.rs` for identity. Authored integer `id` values use occurrence order for duplicates. Slot identities cannot follow arbitrary reorders. A gameplay system owns `ProceduralOverride`, while the runtime owns the generated base pose. Keep origin-relative local edits on packed children until their drivers run.

## Demonstrate the changed behavior

Check free space and set a worktree-specific external `CARGO_TARGET_DIR` and `PYTHONDONTWRITEBYTECODE=1`. Keep Blender output, generated plugins and consumers outside the checkout. Regenerate plugins after changing the compiler.

- For scheduling or local pivots, use `python3 tools/check_blender_plugin.py --work-dir "$WORK/panels"` with a fresh directory. This exercises four plugins together.
- For resize, weather or overrides, use the TransferDeck consumer and Blender references described in `tools/fixtures/transfer_deck/README.md`. Compare the same inputs and build profiles. Worker overlap needs direct observation separate from timings. Count simultaneous kernel invocations on one root separately from simultaneous roots in the same kernel. The stage timers sum kernel durations and can overlap.
- For driven poses and occlusion, follow `tools/asset-bench/README.md`. The reference must contain seeds, poses and template bounds. A legacy socket-only array cannot drive the current consumer.
