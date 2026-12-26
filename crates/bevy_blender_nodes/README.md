# `bevy_blender_nodes`

Asset-agnostic **Bevy `0.20.1`** runtime for procedural assets compiled from Blender Geometry Nodes and Shader Nodes by `bevy_blender_nodes_compiler`.

## Features

- **`CompiledNodeAsset` and `CompiledNodePlugin<A>`** separate seed and topology rebuilds (`Changed<A>`) from dynamic pose, F-Curve driver, vertex displacement and OpenPBR material updates (`Changed<A::DynamicParams>`).
- **Directional ambient occlusion** estimates shelter from sibling parts at four points per packed instance. Assets that request this feature reserve `MeshTag` on managed children and incur an extra CPU pass after geometry or orientation changes. Translation and material-only updates reuse visibility.
- **Per-Asset WESL Shaders & `ExtendedMaterial`**: Registers each asset's generated WESL vertex and OpenPBR `1.1.2` fragment shaders under unique shader handles, allowing arbitrarily many compiled procedural plugins to coexist in the same Bevy `App`.
- **Uniform Custom Vertex Layouts**: Populates custom vertex attributes and shape-key morph target deltas (`@location(8..)`) across both `BBNDPK02` binary mesh packs and runtime-triangulated procedural meshes.
- **Zero Botanical or Asset-Specific Logic**: Handles direct procedural polygon meshes, inline instanced procedural geometry, and multi-entry `CollectionInfo` prototype banks uniformly.

## Quick Example

```rust
use bevy_blender_nodes::{
    StaticAssetContext, triangulated_part_to_bevy_mesh,
    core::{CoordSpace, mesh_cube},
};
use bevy_math::Vec3;

let ctx = StaticAssetContext::default();
let cube = mesh_cube(Vec3::ONE, 2, 2, 2);
let scene = ctx.assemble_scene_output(cube, &|_| 0.0, &[]);
assert_eq!(scene.procedural_meshes.len(), 1);
assert_eq!(scene.placed_parts.len(), 1);

let bevy_mesh = triangulated_part_to_bevy_mesh(&scene.procedural_meshes[0], &[]);
assert_eq!(bevy_mesh.count_vertices(), 24);
```

## Scheduling and gameplay

Register the generated plugin before spawning its creation component. Each root holds one procedural asset. The plugin supplies missing dynamic inputs, transform, visibility, output and private caches at insertion.

Write parameters in `ProceduralSet::Inputs` during `Update`. `Evaluate` schedules independent graph regions and evaluates changed roots in parallel. `Prepare` commits input snapshots and converts changed mesh slices. `Apply` updates shared mesh and material assets. Read `ComputedNodeOutput` and managed children after `Reconcile`. For assets with directional occlusion, read the resulting mesh tags after `ProceduralSet::Occlusion` in `PostUpdate`.

Query `ProceduralInstance` on a child for its prototype name, attributes, root-local identity and generated pose. Add `ProceduralOverride` to replace its local transform or visibility. Remove the override to resume the current generated pose. Output counts and occlusion describe the generated scene before gameplay edits.

A unique integer instance attribute named `id` preserves identity through reordering. Repeated IDs use occurrence order within the ID. Without an integer ID, gameplay state follows the output slot. Removing a part despawns its child and any gameplay components on it.

Regenerate plugins to enable per-region ECS scheduling, geometry reuse and per-material input comparisons. The creation and dynamic timers sum the work of executed kernels. They can exceed elapsed time when systems overlap. The runtime can still run the original two-stage evaluators.
