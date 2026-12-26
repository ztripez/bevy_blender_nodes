# `bevy_blender_nodes`

Asset-agnostic **Bevy `0.20.1`** runtime for procedural assets compiled from Blender Geometry Nodes and Shader Nodes by `bevy_blender_nodes_compiler`.

## Features

- **A graph in ECS terms**: `CompiledNodePlugin<A>` runs each region of a compiled graph, meaning the nodes that depend on the same inputs, as a system of its own. The region's geometry is a component on the asset's root. A change evaluates only the regions that depend on it, independent regions and separate assets run in parallel, and `ProceduralSet` orders the game's systems around them.
- **Children that last**: every part is a child entity with a stable `ProceduralInstanceId`. It survives rebuilds with everything the game attached to it. `ProceduralOverride` replaces its generated pose.
- **Minimal updates**: a rebuild uploads only the meshes whose data changed, and writes only the materials that read a changed parameter.
- **Immediate or background rebuilds**: `RebuildMode` on an asset chooses between a rebuild inside `Update` and one on `AsyncComputeTaskPool` that keeps the current geometry on show until it is done. `CompiledNodeAsset::evaluate` returns the geometry without an `App`, on any thread, and a `GraphEvaluator` keeps unaffected regions between evaluations.
- **Input geometry for each entity**: `ProceduralInputGeometry` on an asset replaces the exported object's mesh at the Group Input, and `CompiledNodeAsset::evaluate_with_input` does so without an `App`.
- **Directional ambient occlusion** estimates shelter from sibling parts at four points per packed instance. Assets that request this feature reserve `MeshTag` on managed children and incur an extra CPU pass after geometry or orientation changes. Translation and material-only updates reuse visibility.
- **Per-Asset WESL Shaders & `ExtendedMaterial`**: Registers each asset's generated WESL vertex and OpenPBR `1.1.2` fragment shaders under unique shader handles, allowing arbitrarily many compiled procedural plugins to coexist in the same Bevy `App`.
- **Uniform Custom Vertex Layouts**: Populates custom vertex attributes and shape-key morph target deltas (`@location(8..)`) across both `BBNDPK02` binary mesh packs and runtime-triangulated procedural meshes.
- **No asset-specific logic**: Handles direct procedural polygon meshes, inline instanced procedural geometry, and multi-entry `CollectionInfo` prototype banks uniformly.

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

## Input geometry

A mesh for the Group Input is in Blender's units and axes. It lists its edges, and `from_mesh_ir` refuses a mesh that breaks a rule of `MeshIr::validate`.

```rust
use bevy_blender_nodes::{
    ProceduralInputGeometry,
    ir::{AttrDomainIr, AttributeValuesIr, MeshIr, NamedAttributeIr},
};

let mut lot = MeshIr {
    positions: vec![[0., 0., 0.], [9., 0., 0.], [11., 7., 0.], [6., 9., 0.], [0., 8., 0.]],
    edges: vec![[0, 1], [1, 2], [2, 3], [3, 4], [4, 0]],
    face_offsets: vec![0, 5],
    face_corners: vec![0, 1, 2, 3, 4],
    attributes: vec![NamedAttributeIr {
        name: "frontage".into(),
        domain: AttrDomainIr::Edge,
        values: AttributeValuesIr::Bool(vec![true, false, false, false, false]),
    }],
    ..MeshIr::default()
};
// Goes on the entity next to the asset's creation parameters.
let input = ProceduralInputGeometry::from_mesh_ir(&lot)?;
assert!(input.geometry().is_some());

lot.edges.pop();
lot.attributes.clear();
let error = ProceduralInputGeometry::from_mesh_ir(&lot).unwrap_err();
assert_eq!(error.to_string(), "face 0 has the side [4, 0], which is not in edges");
# Ok::<(), bevy_blender_nodes::ir::InvalidMesh>(())
```
