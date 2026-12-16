# `openpbr-core`

`openpbr-core` provides a shared, procedural **OpenPBR `1.1.2`** surface model for Rust material pipelines, shader compilers, and **Bevy `0.20`** renderers.

Every surface input on [`OpenPbrSurface`] is parameterized by [`Input<T>`]—a constant value, a 2D texture binding, a mesh/instance vertex attribute, or a node in a typed SSA [`expr::ExprGraph`]:

```rust
use openpbr_core::{Input, OpenPbrSurface, SurfaceSampleCtx, expr::ExprGraph, math::evaluate_openpbr};

let mut graph = ExprGraph::new();
let wear = graph.param("edge_wear", 0.25);

let mut surface = OpenPbrSurface::new("PaintedSteel");
surface.base_color = Input::Constant([0.12, 0.28, 0.42]);
surface.specular_roughness = Input::Expression(wear);
surface.coat_weight = Input::Constant(0.85);

let sample = evaluate_openpbr(&surface, &graph, &SurfaceSampleCtx::standard_test());
assert!((sample.specular_roughness - 0.25).abs() < 1e-6);
```

## Capabilities

- **31 OpenPBR `1.1.2` BSDF ports + signed `base_height` & `coat_height`**, matching the shared `Substansiate` and `bevy_blender_nodes` profile.
- **MaterialX `1.39` importer** (`open_pbr_surface` `1.1.1` and `1.1.2`) with length-unit normalization, constant folding, procedural nodegraph lowering, and strict out-of-profile diagnostics.
- **Multi-layer compositor** lowering `Substansiate`-style layer stacks (`Mix`, `Multiply`, `Add`, `Screen`, `Subtract`, Reoriented Normal Mapping `rnm`, hemisphere-aligned `axis_mix`, and millimeter height accumulation) into a single procedural `OpenPbrSurface`.
- **Cycles `Principled BSDF` socket adapter** mapping Blender socket names and nanometer thin-film units to OpenPBR `1.1.2`.
- **Compile-time UV baker** rasterizing parameter-free UV procedural expressions and bump maps into RGBA8 color, scalar, or tangent-space normal maps.
- **Deterministic CPU evaluator & WESL emitter** targeting Bevy `0.20.1`'s `PbrInput` while retaining Bevy's native PBR lighting, shadows, and tonemapping.
