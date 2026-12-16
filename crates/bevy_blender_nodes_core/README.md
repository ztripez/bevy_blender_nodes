# `bevy_blender_nodes_core`

`bevy_blender_nodes_core` provides the pure-Rust procedural geometry, curve, mesh, multi-domain attribute, and deterministic Blender 5.x math/hash kernel used by both compiled `bevy_blender_nodes` plugins and the compiler's verification interpreter.

## Example

```rust
use bevy_blender_nodes_core::{
    CoordSpace, EvaluatedCurve, curve_to_mesh, extrude_faces, mesh_cube, random_value_float,
};
use bevy_math::Vec3;

// Bit-exact Blender 5.x `FunctionNodeRandomValue` Jenkins lookup3 float hash:
let jitter = random_value_float(0.0, 1.0, 1, 94);
assert!((jitter - 0.953_006_86).abs() < 1e-7);

// Procedural mesh generation and face extrusion:
let base = mesh_cube(Vec3::ONE, 2, 2, 2);
let (extruded, top_mask, _side_mask) = extrude_faces(base, |_, n| n.z > 0.9, 0.25);
assert!(top_mask.iter().any(|&is_top| is_top));
assert!(!extruded.triangulate_by_material(CoordSpace::BevyYUp).is_empty());

// Sweep a circular profile along a spiral curve (`CurveToMesh`):
let path = EvaluatedCurve::spiral(24, 1.5, 0.4, 0.2, 1.2, false);
let profile = EvaluatedCurve::circle(12, 0.05);
let pipe = curve_to_mesh(&path, Some(&profile), 1.0, true);
assert!(!pipe.points.is_empty());
```
