# `bevy_blender_nodes`

Asset-agnostic **Bevy `0.20.1`** runtime for procedural assets compiled from Blender Geometry Nodes and Shader Nodes by `bevy_blender_nodes_compiler`.

## Features

- **`CompiledNodeAsset` and `CompiledNodePlugin<A>`** separate seed and topology rebuilds (`Changed<A>`) from dynamic pose, F-Curve driver, vertex displacement and OpenPBR material updates (`Changed<A::DynamicParams>`).
- **Immediate or background rebuilds**: `RebuildMode` on an asset chooses between a rebuild inside `Update` and one on `AsyncComputeTaskPool` that keeps the current geometry on show until it is done. `CompiledNodeAsset::evaluate` returns the geometry without an `App`, on any thread.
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
