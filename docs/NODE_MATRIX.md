# Blender Node Coverage Matrix

Automated audit comparing upstream **Blender `v5.2.0`** (commit `fbe6228777e7`) C++ node registrations against `geo-bevy`'s Geometry Nodes and Shader Nodes compiler.

> **Verify without writing** using `python3 -B tools/node_matrix.py --blender-src /path/to/blender --check --check-flatpak-blender`.
>
> **Regenerate:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/node_matrix.py --blender-src /path/to/blender --out docs/NODE_MATRIX.md --verify`
>
> **Scope:** Covers all **433** built-in C++ node types usable in `GeometryNodeTree` (**360**) and `ShaderNodeTree` (**118**, with **45** shared between both trees). Excludes `CompositorNode*`, legacy `TextureNode*`, and Blender's `.blend`-backed Essential Asset node groups (which decompose into built-in nodes via `GeometryNodeGroup` on export).

## 1. Executive Summary

Coverage describes compiler handling. Supported means a handler exists with no recorded limitation. Partial means a known restriction applies. Neither status certifies numerical equivalence. See the [Blender fixture report](PARITY_REPORT.md) for measured results.

**Fixtures passed / present** counts passing fixtures among those whose inspected trees contain the node. A dash means no recorded occurrence. Disconnected nodes and untested outputs can appear in passing fixtures. Shader tests sample surface inputs. A failure may originate elsewhere in the graph.

### Overall Coverage

| Node Tree | Total Built-in | Applicable (excl. N/A) | ✅ Supported | 🟡 Partial | ❌ Missing | ⚪ N/A | Handled / Applicable |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Geometry Nodes** (`GeometryNodeTree`) | 360 | 346 | 83 | 75 | 188 | 14 | **158/346 (45.7%)** |
| **Shader Nodes** (`ShaderNodeTree`) | 118 | 110 | 27 | 21 | 62 | 8 | **48/110 (43.6%)** |

### Compiler Legacy Aliases (Not Registered in Blender)

| Tree | `bl_idname` in Compiler | Status / Explanation |
| --- | --- | --- |
| Geometry | `GeometryNodeBoundingBox` | Legacy alias for `GeometryNodeBoundBox`. |
| Geometry | `GeometryNodeDomainSize` | Legacy alias for `GeometryNodeAttributeDomainSize`. |
| Geometry | `GeometryNodeRemoveNamedAttribute` | Legacy alias for `GeometryNodeRemoveAttribute`. |
| Shader | `ShaderNodeCombineRGB` | Removed in Blender 5.0 (replaced by `ShaderNodeCombineColor`); kept for legacy IR. |
| Shader | `ShaderNodeSeparateRGB` | Removed in Blender 5.0 (replaced by `ShaderNodeSeparateColor`); kept for legacy IR. |

### Cross-Tree Asymmetries (Shared Blender Nodes Handled in Only One Tree)

Blender registers **45** node types usable in both `GeometryNodeTree` and `ShaderNodeTree`.

- **Handled in Geometry Nodes only (6):** `GeometryNodeInputSceneTime`, `GeometryNodeMenuSwitch`, `GeometryNodeRepeatInput`, `GeometryNodeRepeatOutput`, `ShaderNodeTexWhiteNoise`, `ShaderNodeVectorRotate`
- **Handled in Shader Nodes only (0):** *None*

### Geometry Nodes Rollup by Top-Level Category

| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Attribute | 9 | 0 | 5 | 4 | 0 | 55.6% |
| Color | 7 | 1 | 5 | 1 | 0 | 85.7% |
| Curve | 43 | 20 | 7 | 16 | 0 | 62.8% |
| Geometry | 39 | 10 | 13 | 13 | 3 | 63.9% |
| Grease Pencil | 6 | 0 | 0 | 6 | 0 | 0.0% |
| Group | 1 | 1 | 0 | 0 | 0 | 100.0% |
| Input | 37 | 9 | 4 | 19 | 5 | 40.6% |
| Instances | 12 | 3 | 5 | 4 | 0 | 66.7% |
| Layout | 2 | 1 | 0 | 0 | 1 | 100.0% |
| Mesh | 56 | 12 | 12 | 30 | 2 | 44.4% |
| Output | 4 | 1 | 0 | 1 | 2 | 50.0% |
| Point | 9 | 3 | 1 | 5 | 0 | 44.4% |
| Simulation | 3 | 0 | 0 | 3 | 0 | 0.0% |
| Texture | 10 | 1 | 5 | 4 | 0 | 60.0% |
| Utilities | 90 | 21 | 18 | 50 | 1 | 43.8% |
| Volume | 32 | 0 | 0 | 32 | 0 | 0.0% |
| **Total** | **360** | **83** | **75** | **188** | **14** | **45.7%** |

### Shader Nodes Rollup by Top-Level Category

| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Color | 14 | 6 | 4 | 4 | 0 | 71.4% |
| Displacement | 4 | 0 | 3 | 1 | 0 | 75.0% |
| Group | 3 | 3 | 0 | 0 | 0 | 100.0% |
| Input | 27 | 6 | 7 | 13 | 1 | 50.0% |
| Layout | 2 | 1 | 0 | 0 | 1 | 100.0% |
| Legacy | 3 | 1 | 0 | 2 | 0 | 33.3% |
| Output | 5 | 0 | 1 | 0 | 4 | 100.0% |
| Shader | 23 | 0 | 1 | 21 | 1 | 4.5% |
| Texture | 13 | 2 | 4 | 7 | 0 | 46.2% |
| Utilities | 24 | 8 | 1 | 14 | 1 | 39.1% |
| **Total** | **118** | **27** | **21** | **62** | **8** | **43.6%** |

---

## 2. Partial Support Deep Dive (Operations, Modes, Sockets & Exporter Boundaries)

### Multi-Mode Math, Comparison, Blend & Principled BSDF Parity

| Node / Property | Blender Count | `geo-bevy` Count | Missing in `geo-bevy` |
| --- | ---: | ---: | --- |
| `ShaderNodeMath.operation` (Geo & Shader) | 41 | 41 | *None (all supported)* |
| `ShaderNodeVectorMath.operation` (Geometry) | 30 | 30 | *None (all supported)* |
| `ShaderNodeVectorMath.operation` (Shader) | 30 | 30 | *None (all supported)* |
| `FunctionNodeBooleanMath.operation` | 9 | 9 | *None (all supported)* |
| `FunctionNodeIntegerMath.operation` | 18 | 18 | *None (all supported)* |
| `FunctionNodeCompare.operation` | 8 | 8 | *None (all supported)* |
| `FunctionNodeFloatToInt.rounding_mode` | 4 | 4 | *None (all supported)* |
| `ShaderNodeMix.blend_type` (Geo & Shader) | 19 | 19 | *None (all supported)* |
| `ShaderNodeBsdfPrincipled` user inputs | 31 | 26 | `Diffuse Roughness`, `Subsurface IOR`, `Specular IOR Level`, `Specular Tint`, `Anisotropic Rotation` |

### Exporter & Graph-Level Boundaries (`blender/bevy_blender_nodes_exporter/`)

- **Muted nodes:** Rejected by `graphs.py` (`muted nodes require bypass wiring`).
- **Modifier interface socket types:** Supports `Float`, `Int`, `Bool`, `Vector`, `Rotation`, `Color`, `Object`, `Collection`, `Material`, `String`, `Menu` (plus `Geometry`); rejects `Matrix`, `Image`, `Texture`, `Bundle`, `Closure`, `Shader`, and modifier attribute-override inputs.
- **Modifiers:** Expects exactly one Geometry Nodes modifier with no other enabled modifiers on the root object.
- **Shader outputs:** Active `ShaderNodeOutputMaterial.Surface` must connect directly to `ShaderNodeBsdfPrincipled` (no `Mix Shader`, `Add Shader`, other BSDFs, or BSDF-emitting node groups). `Volume` and `Thickness` are unsupported.
- **Dynamic updates & GPU stages:** Terminal `SetPosition` offsets can lower to `GpuVertex`; up to 4 driven shape targets fit in the material uniform; `ShaderNodeAmbientOcclusion` requires static baking (plus optional directional sibling visibility for `only_local=false` with a constant `CombineXYZ` normal).

---

## 3. Missing nodes by tree and category

### Geometry Nodes

- **Attribute (4)** — Blur Attribute, Get Attribute Names, Rename Attribute, Transfer Attributes
- **Color (1)** — Blackbody
- **Curve (16)** — Curve Handle Positions, Curve Tangent, Curves to Grease Pencil, Deform Curves on Surface, Fill Curve, Fillet Curve, Handle Type Selection, Interpolate Curves, Points of Curve, Set Curve Normal, Set Handle Positions, Set Handle Type, Set NURBS Order, Set NURBS Weight, Set Spline Type, Subdivide Curve
- **Geometry (13)** — Bake, Convex Hull, Geometry Proximity, Get Geometry Bundle, Get Geometry Component, Index of Nearest, Merge Points, Raycast, Replace Material, Set Geometry Bundle, Set Geometry Name, Set ID, Split to Instances
- **Grease Pencil (6)** — Grease Pencil to Curves, Merge Layers, Named Layer Selection, Set Grease Pencil Color, Set Grease Pencil Depth, Set Grease Pencil Softness
- **Input (19)** — Active Camera, Bone Info, Camera Info, Collection Children, Font, Image, Image Info, Import CSV, Import OBJ, Import PLY, Import STL, Import Text, Import VDB, Integer Vector, Is Viewport, Material, Menu, Self Object, Viewport Transform
- **Instances (4)** — Instance Bounds, Instance Reference, Instance Transform, Set Instance Transform
- **Mesh (30)** — Cluster by Connected, Corners of Edge, Corners of Face, Corners of Vertex, Dual Mesh, Edge Paths to Curves, Edge Paths to Selection, Edges of Corner, Edges of Vertex, Edges to Face Groups, Face Group Boundaries, Face of Corner, Mesh Bevel, Mesh Boolean, Mesh Island, Mesh to Curve, Mesh to Density Grid, Mesh to SDF Grid, Mesh to Volume, Offset Corner in Face, Pack UV Islands, Sample Nearest Surface, Sample UV Surface, Set Mesh Normal, Shortest Edge Paths, Split Edges, Subdivision Surface, UV Tangent, UV Unwrap, Vertex of Corner
- **Output (1)** — Enable Output
- **Point (5)** — Distribute Points in Grid, Distribute Points in Volume, Points to Curves, Points to SDF Grid, Points to Volume
- **Simulation (3)** — Simulation Input, Simulation Output, XPBD Solver
- **Texture (4)** — Brick Texture, Gabor Texture, Image Texture, Magic Texture
- **Utilities (50)** — Accumulate Field, Align Euler to Vector, Closure Input, Closure Output, Closure to List, Cluster by Distance, Combine Bundle, Combine Matrix, Combine Transform, Evaluate Closure, Evaluate at Index, Evaluate on Domain, Field Average, Field Min & Max, Field Variance, Field to List, Filter List, For Each Geometry Element Input, For Each Geometry Element Output, Format String, Get Bundle Item, Get List Item, Get Nested Bundle Paths, Hash Value, Invert Matrix, Join Bundle, List Length, Matrix Determinant, Matrix SVD, Multiply Matrices, Project Point, Quaternion to Rotation, Radial Tiling, Rotate Euler, Rotation to Axis Angle, Rotation to Quaternion, Sample Sound Frequencies, Separate Bundle, Separate Matrix, Separate Transform, Sort List, Split String, Store Bundle Item, String to Curves, String to Value, Tag Filter, Transform Direction, Transform Point, Transpose Matrix, Value to String
- **Volume (32)** — Advect Grid, Clip Grid, Cube Grid Topology, Field to Grid, Get Named Grid, Grid Curl, Grid Dilate & Erode, Grid Divergence, Grid Gradient, Grid Info, Grid Laplacian, Grid Mean, Grid Median, Grid to Mesh, Grid to Points, Prune Grid, SDF Grid Boolean, SDF Grid Fillet, SDF Grid Laplacian, SDF Grid Mean, SDF Grid Mean Curvature, SDF Grid Median, SDF Grid Offset, Sample Grid, Sample Grid Index, Set Grid Background, Set Grid Transform, Store Named Grid, Volume Cube, Volume to Mesh, Voxel Index, Voxelize Grid

### Shader Nodes

- **Color (4)** — Blackbody, Light Falloff, Shader to RGB, Wavelength
- **Displacement (1)** — Vector Displacement
- **Input (13)** — Bevel, Camera Data, Curves Info, Light Path, Menu, Object Info, Particle Info, Point Info, Raycast, Scene Time, Tangent, Volume Info, Wireframe
- **Legacy  (2)** — Glossy BSDF, Squeeze Value (Legacy)
- **Shader (21)** — Add Shader, Diffuse BSDF, Emission, Glass BSDF, Hair BSDF, Holdout, Metallic BSDF, Mix Shader, Principled Hair BSDF, Principled Volume, Ray Portal BSDF, Refraction BSDF, Sheen BSDF, Specular BSDF, Subsurface Scattering, Toon BSDF, Translucent BSDF, Transparent BSDF, Volume Absorption, Volume Coefficients, Volume Scatter
- **Texture (7)** — Brick Texture, Environment Texture, Gabor Texture, IES Texture, Magic Texture, Sky Texture, White Noise Texture
- **Utilities (14)** — Closure Input, Closure Output, Combine Bundle, Evaluate Closure, Join Bundle, Menu Switch, Normal, Radial Tiling, Repeat Input, Repeat Output, Script, Separate Bundle, Vector Rotate, Vector Transform

---

## 4. Geometry Nodes Matrix (360 Built-in Nodes)

### Attribute (5/9 applicable: 0 supported, 5 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Attribute Statistic | `GeometryNodeAttributeStatistic` | 🟡 Partial | 1/1 | [`node_geo_attribute_statistic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_statistic.cc) | Evaluates scalar/float statistics; ignores `data_type` vector/quaternion/color specializations. |
| Blur Attribute | `GeometryNodeBlurAttribute` | ❌ Missing | 0/1 | [`node_geo_blur_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_blur_attribute.cc) |  |
| Capture Attribute | `GeometryNodeCaptureAttribute` | 🟡 Partial | 1/47 | [`node_geo_attribute_capture.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_capture.cc) | Single captured item only (multi-item capture rejected); `FLOAT`, `INT`, `BOOLEAN`, `Vec3` storage (colors drop alpha; no `FLOAT2`/`INT8`/`QUATERNION`/`FLOAT4X4`). |
| Domain Size | `GeometryNodeAttributeDomainSize` | 🟡 Partial | 1/2 | [`node_geo_attribute_domain_size.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_domain_size.cc) | Supports `MESH`, `POINTCLOUD`, `CURVE`, `INSTANCES`; no `GREASEPENCIL` (`Layer Count`) or `VOLUME`. |
| Get Attribute Names | `GeometryNodeGetAttributeNames` | ❌ Missing | 0/1 | [`node_geo_get_attribute_names.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_attribute_names.cc) |  |
| Remove Named Attribute | `GeometryNodeRemoveAttribute` | 🟡 Partial | 0/1 | [`node_geo_remove_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_remove_attribute.cc) | Constant name and literal pattern mode. Supports exact matching and a single wildcard. |
| Rename Attribute | `GeometryNodeRenameAttribute` | ❌ Missing | 0/1 | [`node_geo_rename_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_rename_attribute.cc) |  |
| Store Named Attribute | `GeometryNodeStoreNamedAttribute` | 🟡 Partial | 8/96 | [`node_geo_store_named_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_named_attribute.cc) | `Name` must be constant; `FLOAT`/`INT`/`BOOLEAN`/`Vec3` storage (colors drop alpha; no `FLOAT2`/`INT8`/`QUATERNION`/`FLOAT4X4`/`LAYER`). |
| Transfer Attributes | `GeometryNodeTransferAttributes` | ❌ Missing | 0/1 | [`node_geo_transfer_attributes.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_transfer_attributes.cc) |  |

### Color (6/7 applicable: 1 supported, 5 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Blackbody | `ShaderNodeBlackbody` | ❌ Missing | — | [`node_shader_blackbody.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_blackbody.cc) |  |
| Color Ramp | `ShaderNodeValToRGB` | 🟡 Partial | 0/2 | [`node_shader_color_ramp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_color_ramp.cc) | `Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only. |
| Combine Color | `FunctionNodeCombineColor` | 🟡 Partial | 4/7 | [`node_fn_combine_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_color.cc) | RGB channels only (ignores `HSV`/`HSL` mode and drops `Alpha`). |
| Gamma | `ShaderNodeGamma` | 🟡 Partial | — | [`node_shader_gamma.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_gamma.cc) | RGB channels only. |
| Mix | `ShaderNodeMix` | 🟡 Partial | 0/2 | [`node_shader_mix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix.cc) | All 19 RGB blend modes. Rotation and non-uniform vector factors are limited. |
| RGB Curves | `ShaderNodeRGBCurve` | ✅ Supported | 0/1 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Separate Color | `FunctionNodeSeparateColor` | 🟡 Partial | 0/2 | [`node_fn_separate_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_color.cc) | RGB channels only (ignores `HSV`/`HSL` mode and `Alpha` output). |

### Curve/Operations (5/11 applicable: 3 supported, 2 partial, 6 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve to Mesh | `GeometryNodeCurveToMesh` | 🟡 Partial | 3/67 | [`node_geo_curve_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_to_mesh.cc) | `Fill Caps` input must be literal (unlinked). |
| Curve to Points | `GeometryNodeCurveToPoints` | ✅ Supported | 0/4 | [`node_geo_curve_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_to_points.cc) |  |
| Curves to Grease Pencil | `GeometryNodeCurvesToGreasePencil` | ❌ Missing | 0/2 | [`node_geo_curves_to_grease_pencil.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curves_to_grease_pencil.cc) |  |
| Deform Curves on Surface | `GeometryNodeDeformCurvesOnSurface` | ❌ Missing | — | [`node_geo_deform_curves_on_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_deform_curves_on_surface.cc) |  |
| Fill Curve | `GeometryNodeFillCurve` | ❌ Missing | 0/3 | [`node_geo_curve_fill.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_fill.cc) |  |
| Fillet Curve | `GeometryNodeFilletCurve` | ❌ Missing | 0/2 | [`node_geo_curve_fillet.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_fillet.cc) |  |
| Interpolate Curves | `GeometryNodeInterpolateCurves` | ❌ Missing | 0/5 | [`node_geo_interpolate_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_interpolate_curves.cc) |  |
| Resample Curve | `GeometryNodeResampleCurve` | 🟡 Partial | 0/9 | [`node_geo_curve_resample.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_resample.cc) | Count, Length and Evaluated modes with per-spline fields. Mode must be literal. |
| Reverse Curve | `GeometryNodeReverseCurve` | ✅ Supported | — | [`node_geo_curve_reverse.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_reverse.cc) |  |
| Subdivide Curve | `GeometryNodeSubdivideCurve` | ❌ Missing | 0/2 | [`node_geo_curve_subdivide.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_subdivide.cc) |  |
| Trim Curve | `GeometryNodeTrimCurve` | ✅ Supported | 0/2 | [`node_geo_curve_trim.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_trim.cc) |  |

### Curve/Primitives (8/8 applicable: 4 supported, 4 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Arc | `GeometryNodeCurveArc` | ✅ Supported | 1/2 | [`node_geo_curve_primitive_arc.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_arc.cc) |  |
| Bézier Segment | `GeometryNodeCurvePrimitiveBezierSegment` | ✅ Supported | 1/4 | [`node_geo_curve_primitive_bezier_segment.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_bezier_segment.cc) |  |
| Curve Circle | `GeometryNodeCurvePrimitiveCircle` | 🟡 Partial | 0/25 | [`node_geo_curve_primitive_circle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_circle.cc) | `RADIUS` mode (`Curve` output) only; `POINTS` mode and `Center` output ignored. |
| Curve Line | `GeometryNodeCurvePrimitiveLine` | 🟡 Partial | 1/17 | [`node_geo_curve_primitive_line.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_line.cc) | `POINTS` mode (`Start`, `End`) only; `DIRECTION` mode ignored. |
| Quadratic Bézier | `GeometryNodeCurveQuadraticBezier` | ✅ Supported | 0/1 | [`node_geo_curve_primitive_quadratic_bezier.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_quadratic_bezier.cc) |  |
| Quadrilateral | `GeometryNodeCurvePrimitiveQuadrilateral` | 🟡 Partial | 0/8 | [`node_geo_curve_primitive_quadrilateral.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_quadrilateral.cc) | `RECTANGLE` mode (`Width`, `Height`) only; `PARALLELOGRAM`/`TRAPEZOID`/`KITE`/`POINTS` ignored. |
| Spiral | `GeometryNodeCurveSpiral` | 🟡 Partial | 0/6 | [`node_geo_curve_primitive_spiral.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_spiral.cc) | `Reverse` input must be literal (unlinked). |
| Star | `GeometryNodeCurveStar` | ✅ Supported | 0/5 | [`node_geo_curve_primitive_star.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_star.cc) |  |

### Curve/Read (7/10 applicable: 7 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve Handle Positions | `GeometryNodeInputCurveHandlePositions` | ❌ Missing | 0/1 | [`node_geo_input_curve_handles.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_curve_handles.cc) |  |
| Curve Length | `GeometryNodeCurveLength` | ✅ Supported | 0/1 | [`node_geo_curve_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_length.cc) |  |
| Curve Tangent | `GeometryNodeInputTangent` | ❌ Missing | 0/1 | [`node_geo_input_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_tangent.cc) |  |
| Curve Tilt | `GeometryNodeInputCurveTilt` | ✅ Supported | — | [`node_geo_input_curve_tilt.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_curve_tilt.cc) |  |
| Endpoint Selection | `GeometryNodeCurveEndpointSelection` | ✅ Supported | 0/1 | [`node_geo_curve_endpoint_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_endpoint_selection.cc) |  |
| Handle Type Selection | `GeometryNodeCurveHandleTypeSelection` | ❌ Missing | 0/1 | [`node_geo_curve_handle_type_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_handle_type_selection.cc) |  |
| Is Spline Cyclic | `GeometryNodeInputSplineCyclic` | ✅ Supported | — | [`node_geo_input_spline_cyclic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_spline_cyclic.cc) |  |
| Spline Length | `GeometryNodeSplineLength` | ✅ Supported | 0/1 | [`node_geo_input_spline_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_spline_length.cc) |  |
| Spline Parameter | `GeometryNodeSplineParameter` | ✅ Supported | 0/2 | [`node_geo_curve_spline_parameter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_spline_parameter.cc) |  |
| Spline Resolution | `GeometryNodeInputSplineResolution` | ✅ Supported | — | [`node_geo_input_spline_resolution.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_spline_resolution.cc) |  |

### Curve/Sample (1/1 applicable: 0 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Curve | `GeometryNodeSampleCurve` | 🟡 Partial | — | [`node_geo_curve_sample.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_sample.cc) | `Position`, `Tangent`, `Normal`, and `Value` only when linked to `Radius`; arbitrary `Value` fields rejected. |

### Curve/Topology (2/3 applicable: 2 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve of Point | `GeometryNodeCurveOfPoint` | ✅ Supported | 0/1 | [`node_geo_curve_topology_curve_of_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_topology_curve_of_point.cc) |  |
| Offset Point in Curve | `GeometryNodeOffsetPointInCurve` | ✅ Supported | 0/1 | [`node_geo_offset_point_in_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_offset_point_in_curve.cc) |  |
| Points of Curve | `GeometryNodePointsOfCurve` | ❌ Missing | 0/1 | [`node_geo_curve_topology_points_of_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_topology_points_of_curve.cc) |  |

### Curve/Write (4/10 applicable: 4 supported, 0 partial, 6 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Curve Normal | `GeometryNodeSetCurveNormal` | ❌ Missing | — | [`node_geo_set_curve_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_normal.cc) |  |
| Set Curve Radius | `GeometryNodeSetCurveRadius` | ✅ Supported | 0/1 | [`node_geo_set_curve_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_radius.cc) |  |
| Set Curve Tilt | `GeometryNodeSetCurveTilt` | ✅ Supported | — | [`node_geo_set_curve_tilt.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_tilt.cc) |  |
| Set Handle Positions | `GeometryNodeSetCurveHandlePositions` | ❌ Missing | 1/2 | [`node_geo_set_curve_handles.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_handles.cc) |  |
| Set Handle Type | `GeometryNodeCurveSetHandles` | ❌ Missing | 0/2 | [`node_geo_curve_set_handle_type.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_set_handle_type.cc) |  |
| Set NURBS Order | `GeometryNodeSetNURBSOrder` | ❌ Missing | — | [`node_geo_set_nurbs_order.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_nurbs_order.cc) |  |
| Set NURBS Weight | `GeometryNodeSetNURBSWeight` | ❌ Missing | — | [`node_geo_set_nurbs_weight.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_nurbs_weight.cc) |  |
| Set Spline Cyclic | `GeometryNodeSetSplineCyclic` | ✅ Supported | — | [`node_geo_set_spline_cyclic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_spline_cyclic.cc) |  |
| Set Spline Resolution | `GeometryNodeSetSplineResolution` | ✅ Supported | 0/5 | [`node_geo_set_spline_resolution.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_spline_resolution.cc) |  |
| Set Spline Type | `GeometryNodeCurveSplineType` | ❌ Missing | 1/10 | [`node_geo_curve_spline_type.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_spline_type.cc) |  |

### Geometry (2/2 applicable: 2 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Geometry to Instance | `GeometryNodeGeometryToInstance` | ✅ Supported | 0/12 | [`node_geo_geometry_to_instance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_geometry_to_instance.cc) |  |
| Join Geometry | `GeometryNodeJoinGeometry` | ✅ Supported | 5/76 | [`node_geo_join_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_geometry.cc) |  |

### Geometry/Material (4/5 applicable: 3 supported, 1 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Material Index | `GeometryNodeInputMaterialIndex` | ✅ Supported | — | [`node_geo_input_material_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_material_index.cc) |  |
| Material Selection | `GeometryNodeMaterialSelection` | ✅ Supported | 0/2 | [`node_geo_material_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_material_selection.cc) |  |
| Replace Material | `GeometryNodeReplaceMaterial` | ❌ Missing | — | [`node_geo_material_replace.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_material_replace.cc) |  |
| Set Material | `GeometryNodeSetMaterial` | 🟡 Partial | 0/8 | [`node_geo_set_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_material.cc) | Uses literal `Material` socket default only (linked material input unsupported). |
| Set Material Index | `GeometryNodeSetMaterialIndex` | ✅ Supported | — | [`node_geo_set_material_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_material_index.cc) |  |

### Geometry/Operations (8/13 applicable: 0 supported, 8 partial, 5 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bake | `GeometryNodeBake` | ❌ Missing | 0/3 | [`node_geo_bake.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bake.cc) |  |
| Bounding Box | `GeometryNodeBoundBox` | 🟡 Partial | 0/4 | [`node_geo_bounding_box.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bounding_box.cc) | Realized geometry and editable instances. Driven packed meshes cannot be converted to boxes. |
| Convex Hull | `GeometryNodeConvexHull` | ❌ Missing | 0/2 | [`node_geo_convex_hull.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_convex_hull.cc) |  |
| Delete Geometry | `GeometryNodeDeleteGeometry` | 🟡 Partial | 0/10 | [`node_geo_delete_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_delete_geometry.cc) | Only `(POINT, ALL)`, `(INSTANCE, ALL)`, and `(FACE, ONLY_FACE)`; other domains (`EDGE`, `CURVE`, `LAYER`) and modes (`EDGE_FACE`) rejected. |
| Duplicate Elements | `GeometryNodeDuplicateElements` | 🟡 Partial | 0/10 | [`node_geo_duplicate_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_duplicate_elements.cc) | Supports `POINT`, `EDGE`, `FACE`, `SPLINE`/`CURVE`, `INSTANCE`; no Grease Pencil `LAYER` domain. |
| Get Geometry Component | `GeometryNodeGetGeometryComponent` | ❌ Missing | — | [`node_geo_get_geometry_component.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_geometry_component.cc) |  |
| Merge by Distance | `GeometryNodeMergeByDistance` | 🟡 Partial | 0/5 | [`node_geo_merge_by_distance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_by_distance.cc) | `mode=ALL` and literal `Selection=true` only; `CONNECTED` and linked `Selection` rejected. |
| Merge Points | `GeometryNodeMergePoints` | ❌ Missing | 0/2 | [`node_geo_merge_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_points.cc) |  |
| Separate Components | `GeometryNodeSeparateComponents` | 🟡 Partial | 0/5 | [`node_geo_separate_components.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_components.cc) | `Mesh`, `Point Cloud`, `Curve`, `Instances` only; `Grease Pencil` and `Volume` rejected. |
| Separate Geometry | `GeometryNodeSeparateGeometry` | 🟡 Partial | 0/2 | [`node_geo_separate_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_geometry.cc) | `POINT` and `INSTANCE` domains only (`EDGE`, `FACE`, `CURVE`, `LAYER` rejected). |
| Sort Elements | `GeometryNodeSortElements` | 🟡 Partial | 1/2 | [`node_geo_sort_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sort_elements.cc) | Point, edge, face, curve and instance domains only. |
| Split to Instances | `GeometryNodeSplitToInstances` | ❌ Missing | 0/1 | [`node_geo_split_to_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_split_to_instances.cc) |  |
| Transform Geometry | `GeometryNodeTransform` | 🟡 Partial | 0/41 | [`node_geo_transform_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_transform_geometry.cc) | `Mode=Components` only (`Matrix` mode rejected). |

### Geometry/Read (6/7 applicable: 4 supported, 2 partial, 1 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Active Element | `GeometryNodeToolActiveElement` | ⚪ N/A | — | [`node_geo_tool_active_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_active_element.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Get Geometry Bundle | `GeometryNodeGetGeometryBundle` | ❌ Missing | 0/1 | [`node_geo_get_geometry_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_geometry_bundle.cc) |  |
| ID | `GeometryNodeInputID` | ✅ Supported | — | [`node_geo_input_id.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_id.cc) |  |
| Index | `GeometryNodeInputIndex` | ✅ Supported | 3/45 | [`node_geo_input_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_index.cc) |  |
| Named Attribute | `GeometryNodeInputNamedAttribute` | 🟡 Partial | 1/121 | [`node_geo_input_named_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_named_attribute.cc) | `Attribute` output only (`Exists` output rejected); `Name` must be constant; `FLOAT`/`INT`/`BOOLEAN`/`Vec3` storage. |
| Normal | `GeometryNodeInputNormal` | 🟡 Partial | 0/10 | [`node_geo_input_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_normal.cc) | `Normal` output only (`True Normal` mapped to the same smoothed `FieldNormal`). |
| Position | `GeometryNodeInputPosition` | ✅ Supported | 5/37 | [`node_geo_input_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_position.cc) |  |
| Radius | `GeometryNodeInputRadius` | ✅ Supported | 0/3 | [`node_geo_input_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_radius.cc) |  |
| Selection | `GeometryNodeToolSelection` | ⚪ N/A | — | [`node_geo_tool_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_selection.cc) | Operator/tool-mode node; unavailable in modifiers. |

### Geometry/Sample (2/5 applicable: 0 supported, 2 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Geometry Proximity | `GeometryNodeProximity` | ❌ Missing | 0/1 | [`node_geo_proximity.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_proximity.cc) |  |
| Index of Nearest | `GeometryNodeIndexOfNearest` | ❌ Missing | 0/1 | [`node_geo_index_of_nearest.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_index_of_nearest.cc) |  |
| Raycast | `GeometryNodeRaycast` | ❌ Missing | 0/3 | [`node_geo_raycast.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_raycast.cc) |  |
| Sample Index | `GeometryNodeSampleIndex` | 🟡 Partial | 0/2 | [`node_geo_sample_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_index.cc) | Supports `POINT`/`EDGE`/`FACE`/`CORNER`/`CURVE`/`INSTANCE` domains; no `LAYER` or matrix/string/color-alpha types. |
| Sample Nearest | `GeometryNodeSampleNearest` | 🟡 Partial | 0/1 | [`node_geo_sample_nearest.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_nearest.cc) | Point domain only (ignores `EDGE`/`FACE`/`CORNER` domain property). |

### Geometry/Write (1/4 applicable: 1 supported, 0 partial, 3 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Geometry Bundle | `GeometryNodeSetGeometryBundle` | ❌ Missing | 0/1 | [`node_geo_set_geometry_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_geometry_bundle.cc) |  |
| Set Geometry Name | `GeometryNodeSetGeometryName` | ❌ Missing | — | [`node_geo_set_geometry_name.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_geometry_name.cc) |  |
| Set ID | `GeometryNodeSetID` | ❌ Missing | 0/2 | [`node_geo_set_id.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_id.cc) |  |
| Set Position | `GeometryNodeSetPosition` | ✅ Supported | 5/61 | [`node_geo_set_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_position.cc) |  |
| Set Selection | `GeometryNodeToolSetSelection` | ⚪ N/A | — | [`node_geo_tool_set_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_set_selection.cc) | Operator/tool-mode node; unavailable in modifiers. |

### Grease Pencil/Operations (0/2 applicable: 0 supported, 0 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Grease Pencil to Curves | `GeometryNodeGreasePencilToCurves` | ❌ Missing | 0/2 | [`node_geo_grease_pencil_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grease_pencil_to_curves.cc) |  |
| Merge Layers | `GeometryNodeMergeLayers` | ❌ Missing | — | [`node_geo_merge_layers.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_layers.cc) |  |

### Grease Pencil/Read (0/1 applicable: 0 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Named Layer Selection | `GeometryNodeInputNamedLayerSelection` | ❌ Missing | — | [`node_geo_input_named_layer_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_named_layer_selection.cc) |  |

### Grease Pencil/Write (0/3 applicable: 0 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Grease Pencil Color | `GeometryNodeSetGreasePencilColor` | ❌ Missing | — | [`node_geo_set_grease_pencil_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grease_pencil_color.cc) |  |
| Set Grease Pencil Depth | `GeometryNodeSetGreasePencilDepth` | ❌ Missing | — | [`node_geo_set_grease_pencil_depth_mode.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grease_pencil_depth_mode.cc) |  |
| Set Grease Pencil Softness | `GeometryNodeSetGreasePencilSoftness` | ❌ Missing | — | [`node_geo_set_grease_pencil_softness.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grease_pencil_softness.cc) |  |

### Group (1/1 applicable: 1 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group | `GeometryNodeGroup` | ✅ Supported | 0/26 | [`node_geo_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_common.cc) |  |

### Input/Constant (9/14 applicable: 7 supported, 2 partial, 5 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Boolean | `FunctionNodeInputBool` | ✅ Supported | 0/1 | [`node_fn_input_bool.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_bool.cc) |  |
| Collection | `GeometryNodeInputCollection` | ✅ Supported | — | [`node_geo_input_collection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_collection.cc) |  |
| Color | `FunctionNodeInputColor` | 🟡 Partial | — | [`node_fn_input_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_color.cc) | RGB only. Alpha is not represented in geometry fields. |
| Font | `GeometryNodeInputFont` | ❌ Missing | — | [`node_geo_input_font.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_font.cc) |  |
| Image | `GeometryNodeInputImage` | ❌ Missing | — | [`node_geo_image.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image.cc) |  |
| Integer | `FunctionNodeInputInt` | ✅ Supported | 0/5 | [`node_fn_input_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int.cc) |  |
| Integer Vector | `FunctionNodeInputIntVector` | ❌ Missing | — | [`node_fn_input_int_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int_vector.cc) |  |
| Material | `GeometryNodeInputMaterial` | ❌ Missing | — | [`node_geo_input_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_material.cc) |  |
| Menu | `FunctionNodeInputMenu` | ❌ Missing | — | [`node_fn_input_menu.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_menu.cc) |  |
| Object | `GeometryNodeInputObject` | ✅ Supported | — | [`node_geo_input_object.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_object.cc) |  |
| Rotation | `FunctionNodeInputRotation` | ✅ Supported | — | [`node_fn_input_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_rotation.cc) |  |
| String | `FunctionNodeInputString` | 🟡 Partial | 0/8 | [`node_fn_input_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Value | `ShaderNodeValue` | ✅ Supported | 0/84 | [`node_shader_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_value.cc) |  |
| Vector | `FunctionNodeInputVector` | ✅ Supported | 0/9 | [`node_fn_input_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_vector.cc) |  |

### Input/Gizmo (0/0 applicable: 0 supported, 0 partial, 0 missing, 3 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Dial Gizmo | `GeometryNodeGizmoDial` | ⚪ N/A | — | [`node_geo_gizmo_dial.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_dial.cc) | Blender viewport editing gizmo. |
| Linear Gizmo | `GeometryNodeGizmoLinear` | ⚪ N/A | — | [`node_geo_gizmo_linear.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_linear.cc) | Blender viewport editing gizmo. |
| Transform Gizmo | `GeometryNodeGizmoTransform` | ⚪ N/A | — | [`node_geo_gizmo_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_transform.cc) | Blender viewport editing gizmo. |

### Input/Group (1/1 applicable: 1 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group Input | `NodeGroupInput` | ✅ Supported | 15/303 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Input/Import (0/6 applicable: 0 supported, 0 partial, 6 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Import CSV | `GeometryNodeImportCSV` | ❌ Missing | 0/4 | [`node_geo_import_csv.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_csv.cc) |  |
| Import OBJ | `GeometryNodeImportOBJ` | ❌ Missing | 0/1 | [`node_geo_import_obj.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_obj.cc) |  |
| Import PLY | `GeometryNodeImportPLY` | ❌ Missing | 0/1 | [`node_geo_import_ply.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_ply.cc) |  |
| Import STL | `GeometryNodeImportSTL` | ❌ Missing | 0/1 | [`node_geo_import_stl.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_stl.cc) |  |
| Import Text | `GeometryNodeImportText` | ❌ Missing | — | [`node_geo_import_text.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_text.cc) |  |
| Import VDB | `GeometryNodeImportVDB` | ❌ Missing | — | [`node_geo_import_vdb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_vdb.cc) |  |

### Input/Scene (3/11 applicable: 1 supported, 2 partial, 8 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| 3D Cursor | `GeometryNodeTool3DCursor` | ⚪ N/A | — | [`node_geo_tool_3d_cursor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_3d_cursor.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Active Camera | `GeometryNodeInputActiveCamera` | ❌ Missing | — | [`node_geo_input_active_camera.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_active_camera.cc) |  |
| Bone Info | `GeometryNodeBoneInfo` | ❌ Missing | 0/1 | [`node_geo_bone_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bone_info.cc) |  |
| Camera Info | `GeometryNodeCameraInfo` | ❌ Missing | — | [`node_geo_camera_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_camera_info.cc) |  |
| Collection Children | `GeometryNodeCollectionChildren` | ❌ Missing | — | [`node_geo_collection_children.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_collection_children.cc) |  |
| Collection Info | `GeometryNodeCollectionInfo` | 🟡 Partial | 0/6 | [`node_geo_collection_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_collection_info.cc) | `transform_space=ORIGINAL` and `Reset Children=false` only; `RELATIVE` and `Reset Children=true` rejected. |
| Image Info | `GeometryNodeImageInfo` | ❌ Missing | — | [`node_geo_image_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image_info.cc) |  |
| Is Viewport | `GeometryNodeIsViewport` | ❌ Missing | — | [`node_geo_is_viewport.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_is_viewport.cc) |  |
| Mouse Position | `GeometryNodeToolMousePosition` | ⚪ N/A | — | [`node_geo_mouse_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mouse_position.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Object Info | `GeometryNodeObjectInfo` | 🟡 Partial | 1/38 | [`node_geo_object_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_object_info.cc) | `Geometry` output only (no `Transform`/`Location`/`Rotation`/`Scale`), `As Instance=false` only, exported mesh/curve objects only. |
| Scene Time | `GeometryNodeInputSceneTime` | ✅ Supported | 0/3 | [`node_geo_input_scene_time.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_scene_time.cc) |  |
| Self Object | `GeometryNodeSelfObject` | ❌ Missing | — | [`node_geo_self_object.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_self_object.cc) |  |
| Viewport Transform | `GeometryNodeViewportTransform` | ❌ Missing | — | [`node_geo_viewport_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_viewport_transform.cc) |  |

### Instances (8/12 applicable: 3 supported, 5 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Instance Bounds | `GeometryNodeInputInstanceBounds` | ❌ Missing | — | [`node_geo_input_instance_bounds.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_bounds.cc) |  |
| Instance on Points | `GeometryNodeInstanceOnPoints` | 🟡 Partial | 0/28 | [`node_geo_instance_on_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_instance_on_points.cc) | `Pick Instance` must be literal (unlinked). |
| Instance Reference | `GeometryNodeInputInstanceReference` | ❌ Missing | — | [`node_geo_input_instance_reference.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_reference.cc) |  |
| Instance Rotation | `GeometryNodeInputInstanceRotation` | ✅ Supported | 0/1 | [`node_geo_input_instance_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_rotation.cc) |  |
| Instance Scale | `GeometryNodeInputInstanceScale` | ✅ Supported | 0/1 | [`node_geo_input_instance_scale.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_scale.cc) |  |
| Instance Transform | `GeometryNodeInstanceTransform` | ❌ Missing | — | [`node_geo_input_instance_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_transform.cc) |  |
| Instances to Points | `GeometryNodeInstancesToPoints` | ✅ Supported | 0/1 | [`node_geo_instances_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_instances_to_points.cc) |  |
| Realize Instances | `GeometryNodeRealizeInstances` | 🟡 Partial | 0/61 | [`node_geo_realize_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_realize_instances.cc) | Supports `Selection`, `Realize All`, `Depth`; rejects `Preserve Normals=true`, driven meshes, or missing exported source meshes. |
| Rotate Instances | `GeometryNodeRotateInstances` | 🟡 Partial | 0/2 | [`node_geo_rotate_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_rotate_instances.cc) | Requires literal `Pivot Point=(0,0,0)` and `Local Space=true`. |
| Scale Instances | `GeometryNodeScaleInstances` | 🟡 Partial | 0/2 | [`node_geo_scale_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_scale_instances.cc) | Requires literal `Center=(0,0,0)` and `Local Space=true`. |
| Set Instance Transform | `GeometryNodeSetInstanceTransform` | ❌ Missing | 0/1 | [`node_geo_set_instance_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_instance_transform.cc) |  |
| Translate Instances | `GeometryNodeTranslateInstances` | 🟡 Partial | 0/5 | [`node_geo_translate_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_translate_instances.cc) | `Local Space` must be literal (unlinked). |

### Layout (1/1 applicable: 1 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Frame | `NodeFrame` | ⚪ N/A | 0/13 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Visual layout frame; no semantic effect. |
| Reroute | `NodeReroute` | ✅ Supported | 0/25 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Mesh/Operations (6/17 applicable: 2 supported, 4 partial, 11 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Dual Mesh | `GeometryNodeDualMesh` | ❌ Missing | 0/8 | [`node_geo_dual_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_dual_mesh.cc) |  |
| Edge Paths to Curves | `GeometryNodeEdgePathsToCurves` | ❌ Missing | 0/1 | [`node_geo_edge_paths_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_paths_to_curves.cc) |  |
| Edge Paths to Selection | `GeometryNodeEdgePathsToSelection` | ❌ Missing | 0/1 | [`node_geo_edge_paths_to_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_paths_to_selection.cc) |  |
| Extrude Mesh | `GeometryNodeExtrudeMesh` | 🟡 Partial | 0/42 | [`node_geo_extrude_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_extrude_mesh.cc) | `mode=FACES` and literal `Individual=true` only; `VERTICES`/`EDGES` and `Individual=false` rejected. |
| Flip Faces | `GeometryNodeFlipFaces` | ✅ Supported | 0/2 | [`node_geo_flip_faces.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_flip_faces.cc) |  |
| Mesh Bevel | `GeometryNodeMeshBevel` | ❌ Missing | 0/78 | [`node_geo_mesh_bevel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_bevel.cc) |  |
| Mesh Boolean | `GeometryNodeMeshBoolean` | ❌ Missing | 0/3 | [`node_geo_boolean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_boolean.cc) |  |
| Mesh to Curve | `GeometryNodeMeshToCurve` | ❌ Missing | 0/13 | [`node_geo_mesh_to_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_curve.cc) |  |
| Mesh to Density Grid | `GeometryNodeMeshToDensityGrid` | ❌ Missing | 0/1 | [`node_geo_mesh_to_density_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_density_grid.cc) |  |
| Mesh to Points | `GeometryNodeMeshToPoints` | 🟡 Partial | 0/6 | [`node_geo_mesh_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_points.cc) | All four source domains. Some cross-domain attribute transfers are omitted. |
| Mesh to SDF Grid | `GeometryNodeMeshToSDFGrid` | ❌ Missing | 0/3 | [`node_geo_mesh_to_sdf_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_sdf_grid.cc) |  |
| Mesh to Volume | `GeometryNodeMeshToVolume` | ❌ Missing | 0/1 | [`node_geo_mesh_to_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_volume.cc) |  |
| Scale Elements | `GeometryNodeScaleElements` | 🟡 Partial | 0/2 | [`node_geo_scale_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_scale_elements.cc) | `domain=FACE`, `scale_mode=UNIFORM`, and literal `Center=(0,0,0)` only (`EDGE`, `SINGLE_AXIS`, non-origin center rejected). |
| Split Edges | `GeometryNodeSplitEdges` | ❌ Missing | 0/12 | [`node_geo_edge_split.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_split.cc) |  |
| Subdivide Mesh | `GeometryNodeSubdivideMesh` | ✅ Supported | 0/5 | [`node_geo_mesh_subdivide.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_subdivide.cc) |  |
| Subdivision Surface | `GeometryNodeSubdivisionSurface` | ❌ Missing | 0/6 | [`node_geo_subdivision_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_subdivision_surface.cc) |  |
| Triangulate | `GeometryNodeTriangulate` | 🟡 Partial | 0/9 | [`node_geo_triangulate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_triangulate.cc) | Provably triangle/quad upstream meshes only (no n-gons); 4 deterministic quad methods only (`Beauty` and linked `Quad Method` rejected). |

### Mesh/Primitives (8/8 applicable: 1 supported, 7 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cone | `GeometryNodeMeshCone` | 🟡 Partial | 0/6 | [`node_geo_mesh_primitive_cone.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cone.cc) | `Mesh` output only (no `Top`/`Bottom`/`Side`/`UV Map`), `fill_type=NGON`, and `Fill Segments=1` only. |
| Cube | `GeometryNodeMeshCube` | 🟡 Partial | 0/27 | [`node_geo_mesh_primitive_cube.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cube.cc) | `Mesh` output only (`UV Map` output rejected). |
| Cylinder | `GeometryNodeMeshCylinder` | 🟡 Partial | 0/19 | [`node_geo_mesh_primitive_cylinder.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cylinder.cc) | `Mesh` output only (no `Top`/`Side`/`Bottom`/`UV Map`), `fill_type=NGON`, and `Fill Segments=1` only. |
| Grid | `GeometryNodeMeshGrid` | 🟡 Partial | 2/33 | [`node_geo_mesh_primitive_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_grid.cc) | `Mesh` output only (`UV Map` output rejected). |
| Ico Sphere | `GeometryNodeMeshIcoSphere` | 🟡 Partial | 0/11 | [`node_geo_mesh_primitive_ico_sphere.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_ico_sphere.cc) | `Mesh` output only (`UV Map` output rejected). |
| Mesh Circle | `GeometryNodeMeshCircle` | ✅ Supported | 1/5 | [`node_geo_mesh_primitive_circle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_circle.cc) |  |
| Mesh Line | `GeometryNodeMeshLine` | 🟡 Partial | 1/15 | [`node_geo_mesh_primitive_line.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_line.cc) | `OFFSET` and `END_POINTS` modes supported; ignores `count_mode=RESOLUTION`. |
| UV Sphere | `GeometryNodeMeshUVSphere` | 🟡 Partial | 0/5 | [`node_geo_mesh_primitive_uv_sphere.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_uv_sphere.cc) | `Mesh` output only (`UV Map` output rejected). |

### Mesh/Read (9/14 applicable: 9 supported, 0 partial, 5 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cluster by Connected | `GeometryNodeClusterByConnected` | ❌ Missing | 0/1 | [`node_geo_cluster_by_connected.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cluster_by_connected.cc) |  |
| Edge Angle | `GeometryNodeInputMeshEdgeAngle` | ✅ Supported | 0/3 | [`node_geo_input_mesh_edge_angle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_angle.cc) |  |
| Edge Neighbors | `GeometryNodeInputMeshEdgeNeighbors` | ✅ Supported | 0/1 | [`node_geo_input_mesh_edge_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_neighbors.cc) |  |
| Edge Vertices | `GeometryNodeInputMeshEdgeVertices` | ✅ Supported | 0/2 | [`node_geo_input_mesh_edge_vertices.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_vertices.cc) |  |
| Edges to Face Groups | `GeometryNodeEdgesToFaceGroups` | ❌ Missing | 0/1 | [`node_geo_edges_to_face_groups.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edges_to_face_groups.cc) |  |
| Face Area | `GeometryNodeInputMeshFaceArea` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_area.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_area.cc) |  |
| Face Group Boundaries | `GeometryNodeMeshFaceSetBoundaries` | ❌ Missing | 0/1 | [`node_geo_mesh_face_group_boundaries.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_face_group_boundaries.cc) |  |
| Face Neighbors | `GeometryNodeInputMeshFaceNeighbors` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_neighbors.cc) |  |
| Face Set | `GeometryNodeToolFaceSet` | ⚪ N/A | — | [`node_geo_tool_face_set.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_face_set.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Is Edge Smooth | `GeometryNodeInputEdgeSmooth` | ✅ Supported | — | [`node_geo_input_edge_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_edge_smooth.cc) |  |
| Is Face Planar | `GeometryNodeInputMeshFaceIsPlanar` | ✅ Supported | 0/1 | [`node_geo_input_mesh_face_is_planar.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_is_planar.cc) |  |
| Is Face Smooth | `GeometryNodeInputShadeSmooth` | ✅ Supported | 0/10 | [`node_geo_input_face_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_face_smooth.cc) |  |
| Mesh Island | `GeometryNodeInputMeshIsland` | ❌ Missing | 0/1 | [`node_geo_input_mesh_island.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_island.cc) |  |
| Shortest Edge Paths | `GeometryNodeInputShortestEdgePaths` | ❌ Missing | 0/1 | [`node_geo_input_shortest_edge_paths.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_shortest_edge_paths.cc) |  |
| Vertex Neighbors | `GeometryNodeInputMeshVertexNeighbors` | ✅ Supported | 0/1 | [`node_geo_input_mesh_vertex_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_vertex_neighbors.cc) |  |

### Mesh/Sample (0/2 applicable: 0 supported, 0 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Nearest Surface | `GeometryNodeSampleNearestSurface` | ❌ Missing | 0/1 | [`node_geo_sample_nearest_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_nearest_surface.cc) |  |
| Sample UV Surface | `GeometryNodeSampleUVSurface` | ❌ Missing | 0/2 | [`node_geo_sample_uv_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_uv_surface.cc) |  |

### Mesh/Topology (0/8 applicable: 0 supported, 0 partial, 8 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Corners of Edge | `GeometryNodeCornersOfEdge` | ❌ Missing | — | [`node_geo_mesh_topology_corners_of_edge.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_edge.cc) |  |
| Corners of Face | `GeometryNodeCornersOfFace` | ❌ Missing | 0/1 | [`node_geo_mesh_topology_corners_of_face.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_face.cc) |  |
| Corners of Vertex | `GeometryNodeCornersOfVertex` | ❌ Missing | 0/1 | [`node_geo_mesh_topology_corners_of_vertex.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_vertex.cc) |  |
| Edges of Corner | `GeometryNodeEdgesOfCorner` | ❌ Missing | 0/1 | [`node_geo_mesh_topology_edges_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_edges_of_corner.cc) |  |
| Edges of Vertex | `GeometryNodeEdgesOfVertex` | ❌ Missing | 0/1 | [`node_geo_mesh_topology_edges_of_vertex.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_edges_of_vertex.cc) |  |
| Face of Corner | `GeometryNodeFaceOfCorner` | ❌ Missing | 0/1 | [`node_geo_mesh_topology_face_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_face_of_corner.cc) |  |
| Offset Corner in Face | `GeometryNodeOffsetCornerInFace` | ❌ Missing | 0/2 | [`node_geo_mesh_topology_offset_corner_in_face.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_offset_corner_in_face.cc) |  |
| Vertex of Corner | `GeometryNodeVertexOfCorner` | ❌ Missing | 0/1 | [`node_geo_mesh_topology_vertex_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_vertex_of_corner.cc) |  |

### Mesh/UV (0/3 applicable: 0 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Pack UV Islands | `GeometryNodeUVPackIslands` | ❌ Missing | — | [`node_geo_uv_pack_islands.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_uv_pack_islands.cc) |  |
| UV Tangent | `GeometryNodeUVTangent` | ❌ Missing | 0/1 | [`node_geo_uv_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_uv_tangent.cc) |  |
| UV Unwrap | `GeometryNodeUVUnwrap` | ❌ Missing | 0/1 | [`node_geo_uv_unwrap.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_uv_unwrap.cc) |  |

### Mesh/Write (1/2 applicable: 0 supported, 1 partial, 1 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Face Set | `GeometryNodeToolSetFaceSet` | ⚪ N/A | — | [`node_geo_tool_set_face_set.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_set_face_set.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Set Mesh Normal | `GeometryNodeSetMeshNormal` | ❌ Missing | 0/1 | [`node_geo_set_mesh_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_mesh_normal.cc) |  |
| Set Shade Smooth | `GeometryNodeSetShadeSmooth` | 🟡 Partial | 0/11 | [`node_geo_set_shade_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_shade_smooth.cc) | `domain=FACE` only (`EDGE` rejected). |

### Output (1/2 applicable: 1 supported, 0 partial, 1 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Enable Output | `NodeEnableOutput` | ❌ Missing | 0/1 | [`node_geo_enable_output.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_enable_output.cc) |  |
| Group Output | `NodeGroupOutput` | ✅ Supported | 18/379 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |
| Viewer | `GeometryNodeViewer` | ⚪ N/A | 2/6 | [`node_geo_viewer.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_viewer.cc) | Blender viewport / spreadsheet inspection node. |
| Warning | `GeometryNodeWarning` | ⚪ N/A | 0/1 | [`node_geo_warning.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_warning.cc) | Blender editor diagnostic node. |

### Point (4/9 applicable: 3 supported, 1 partial, 5 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Distribute Points in Grid | `GeometryNodeDistributePointsInGrid` | ❌ Missing | — | [`node_geo_distribute_points_in_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_in_grid.cc) |  |
| Distribute Points in Volume | `GeometryNodeDistributePointsInVolume` | ❌ Missing | 0/1 | [`node_geo_distribute_points_in_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_in_volume.cc) |  |
| Distribute Points on Faces | `GeometryNodeDistributePointsOnFaces` | 🟡 Partial | 0/11 | [`node_geo_distribute_points_on_faces.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_on_faces.cc) | `RANDOM` and `POISSON` supported, but `POISSON` requires literal `Density Factor = 1.0`. |
| Points | `GeometryNodePoints` | ✅ Supported | 3/22 | [`node_geo_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points.cc) |  |
| Points to Curves | `GeometryNodePointsToCurves` | ❌ Missing | 0/1 | [`node_geo_points_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_curves.cc) |  |
| Points to SDF Grid | `GeometryNodePointsToSDFGrid` | ❌ Missing | 0/1 | [`node_geo_points_to_sdf_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_sdf_grid.cc) |  |
| Points to Vertices | `GeometryNodePointsToVertices` | ✅ Supported | 3/32 | [`node_geo_points_to_vertices.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_vertices.cc) |  |
| Points to Volume | `GeometryNodePointsToVolume` | ❌ Missing | — | [`node_geo_points_to_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_volume.cc) |  |
| Set Point Radius | `GeometryNodeSetPointRadius` | ✅ Supported | 0/2 | [`node_geo_set_point_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_point_radius.cc) |  |

### Simulation (0/3 applicable: 0 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Simulation Input | `GeometryNodeSimulationInput` | ❌ Missing | 0/8 | [`node_geo_simulation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_simulation.cc) |  |
| Simulation Output | `GeometryNodeSimulationOutput` | ❌ Missing | 0/8 | [`node_geo_simulation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_simulation.cc) |  |
| XPBD Solver | `GeometryNodeXPBDSolver` | ❌ Missing | — | [`node_geo_xpbd_solver.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_xpbd_solver.cc) |  |

### Texture (6/10 applicable: 1 supported, 5 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Brick Texture | `ShaderNodeTexBrick` | ❌ Missing | — | [`node_shader_tex_brick.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_brick.cc) |  |
| Checker Texture | `ShaderNodeTexChecker` | 🟡 Partial | — | [`node_shader_tex_checker.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_checker.cc) | Pattern factor only (ignores `Color1`/`Color2` inputs). |
| Gabor Texture | `ShaderNodeTexGabor` | ❌ Missing | — | [`node_shader_tex_gabor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gabor.cc) |  |
| Gradient Texture | `ShaderNodeTexGradient` | ✅ Supported | — | [`node_shader_tex_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gradient.cc) |  |
| Image Texture | `GeometryNodeImageTexture` | ❌ Missing | 0/1 | [`node_geo_image_texture.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image_texture.cc) |  |
| Magic Texture | `ShaderNodeTexMagic` | ❌ Missing | — | [`node_shader_tex_magic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_magic.cc) |  |
| Noise Texture | `ShaderNodeTexNoise` | 🟡 Partial | 0/8 | [`node_shader_tex_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_noise.cc) | 3D FBM only (`noise_dimensions` 1D/2D/4D, `noise_type`, `Offset`, `Gain`, `Distortion`, `normalize` ignored). |
| Voronoi Texture | `ShaderNodeTexVoronoi` | 🟡 Partial | 0/5 | [`node_shader_tex_voronoi.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_voronoi.cc) | 3D Euclidean F1 distance only (`Scale`, `Randomness`; ignores dimensions, `F2`/`SMOOTH_F1`/`DISTANCE_TO_EDGE`/`N_SPHERE_RADIUS`, metrics, fractal detail, `Color`/`Position`/`Radius` outputs). |
| Wave Texture | `ShaderNodeTexWave` | 🟡 Partial | — | [`node_shader_tex_wave.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_wave.cc) | `BANDS`/`RINGS` and `SIN`/`SAW`/`TRI` only; ignores direction, `Detail Scale`, `Detail Roughness`, `Phase Offset`. |
| White Noise Texture | `ShaderNodeTexWhiteNoise` | 🟡 Partial | 0/3 | [`node_shader_tex_white_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_white_noise.cc) | 3D scalar hash only (ignores 1D/2D/4D `noise_dimensions`, `W` input, and `Color` output). |

### Utilities (4/4 applicable: 0 supported, 4 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Implicit Conversion | `NodeImplicitConversion` | ⚪ N/A | — | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Internal conversion inserted by Blender for socket links. |
| Index Switch | `GeometryNodeIndexSwitch` | 🟡 Partial | 0/7 | [`node_geo_index_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_index_switch.cc) | Supports `GEOMETRY`, `FLOAT`, `INT`, `BOOLEAN`, `VECTOR`, `RGBA` (Vec3), `ROTATION`, `COLLECTION`, `OBJECT`; no `STRING`/`MATERIAL`/`IMAGE`/`MATRIX`/`MENU`/`BUNDLE`/`CLOSURE`. |
| Menu Switch | `GeometryNodeMenuSwitch` | 🟡 Partial | 0/7 | [`node_geo_menu_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_menu_switch.cc) | Same type subset as Index Switch; `COLLECTION`/`OBJECT` require a unique literal menu choice. |
| Random Value | `FunctionNodeRandomValue` | 🟡 Partial | 0/55 | [`node_fn_random_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_random_value.cc) | `FLOAT`, `INT`, `BOOLEAN`, `FLOAT_VECTOR` only. |
| Switch | `GeometryNodeSwitch` | 🟡 Partial | 0/34 | [`node_geo_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_switch.cc) | Supports `GEOMETRY`, `FLOAT`, `INT`, `BOOLEAN`, `VECTOR`, `RGBA` (Vec3), `ROTATION`, `COLLECTION`, `OBJECT`; no `STRING`/`MATERIAL`/`IMAGE`/`MATRIX`/`MENU`/`BUNDLE`/`CLOSURE`. |

### Utilities/Bundle (0/6 applicable: 0 supported, 0 partial, 6 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Bundle | `NodeCombineBundle` | ❌ Missing | 0/4 | [`node_geo_combine_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_combine_bundle.cc) |  |
| Get Bundle Item | `NodeGetBundleItem` | ❌ Missing | 0/2 | [`node_geo_get_bundle_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_bundle_item.cc) |  |
| Get Nested Bundle Paths | `NodeGetNestedBundlePaths` | ❌ Missing | — | [`node_geo_get_nested_bundle_paths.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_nested_bundle_paths.cc) |  |
| Join Bundle | `NodeJoinBundle` | ❌ Missing | 0/1 | [`node_geo_join_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_bundle.cc) |  |
| Separate Bundle | `NodeSeparateBundle` | ❌ Missing | 0/4 | [`node_geo_separate_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_bundle.cc) |  |
| Store Bundle Item | `NodeStoreBundleItem` | ❌ Missing | 0/1 | [`node_geo_store_bundle_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_bundle_item.cc) |  |

### Utilities/Closure (0/3 applicable: 0 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure Input | `NodeClosureInput` | ❌ Missing | 0/12 | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Closure Output | `NodeClosureOutput` | ❌ Missing | 0/12 | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Evaluate Closure | `NodeEvaluateClosure` | ❌ Missing | 0/11 | [`node_geo_evaluate_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_closure.cc) |  |

### Utilities/Deprecated (1/3 applicable: 0 supported, 1 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Align Euler to Vector | `FunctionNodeAlignEulerToVector` | ❌ Missing | 0/2 | [`node_fn_align_euler_to_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_align_euler_to_vector.cc) |  |
| Mix (Legacy) | `ShaderNodeMixRGB` | 🟡 Partial | — | [`node_shader_mix_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_rgb.cc) | All 19 RGB modes. Geometry colors do not carry alpha. |
| Rotate Euler | `FunctionNodeRotateEuler` | ❌ Missing | — | [`node_fn_rotate_euler.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_euler.cc) |  |

### Utilities/Field (0/7 applicable: 0 supported, 0 partial, 7 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Accumulate Field | `GeometryNodeAccumulateField` | ❌ Missing | 0/1 | [`node_geo_accumulate_field.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_accumulate_field.cc) |  |
| Cluster by Distance | `GeometryNodeClusterByDistance` | ❌ Missing | 0/2 | [`node_geo_cluster_by_distance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cluster_by_distance.cc) |  |
| Evaluate at Index | `GeometryNodeFieldAtIndex` | ❌ Missing | 0/2 | [`node_geo_evaluate_at_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_at_index.cc) |  |
| Evaluate on Domain | `GeometryNodeFieldOnDomain` | ❌ Missing | 0/2 | [`node_geo_evaluate_on_domain.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_on_domain.cc) |  |
| Field Average | `GeometryNodeFieldAverage` | ❌ Missing | — | [`node_geo_field_average.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_average.cc) |  |
| Field Min & Max | `GeometryNodeFieldMinAndMax` | ❌ Missing | — | [`node_geo_field_min_and_max.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_min_and_max.cc) |  |
| Field Variance | `GeometryNodeFieldVariance` | ❌ Missing | — | [`node_geo_field_variance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_variance.cc) |  |

### Utilities/For Each Element Zone (0/2 applicable: 0 supported, 0 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| For Each Geometry Element Input | `GeometryNodeForeachGeometryElementInput` | ❌ Missing | 0/11 | [`node_geo_foreach_geometry_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_foreach_geometry_element.cc) |  |
| For Each Geometry Element Output | `GeometryNodeForeachGeometryElementOutput` | ❌ Missing | 0/11 | [`node_geo_foreach_geometry_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_foreach_geometry_element.cc) |  |

### Utilities/List (0/6 applicable: 0 supported, 0 partial, 6 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure to List | `GeometryNodeClosureToList` | ❌ Missing | 0/2 | [`node_geo_closure_to_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure_to_list.cc) |  |
| Field to List | `GeometryNodeFieldToList` | ❌ Missing | 0/8 | [`node_geo_field_to_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_to_list.cc) |  |
| Filter List | `GeometryNodeFilterList` | ❌ Missing | 0/1 | [`node_geo_filter_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_filter_list.cc) |  |
| Get List Item | `GeometryNodeListGetItem` | ❌ Missing | 0/9 | [`node_geo_list_get_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_list_get_item.cc) |  |
| List Length | `GeometryNodeListLength` | ❌ Missing | 0/3 | [`node_geo_list_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_list_length.cc) |  |
| Sort List | `GeometryNodeSortList` | ❌ Missing | 0/1 | [`node_geo_sort_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sort_list.cc) |  |

### Utilities/Math (9/10 applicable: 8 supported, 1 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bit Math | `FunctionNodeBitMath` | ✅ Supported | 0/1 | [`node_fn_bit_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_bit_math.cc) |  |
| Boolean Math | `FunctionNodeBooleanMath` | ✅ Supported | 0/7 | [`node_fn_boolean_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_boolean_math.cc) |  |
| Clamp | `ShaderNodeClamp` | ✅ Supported | 0/3 | [`node_shader_clamp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_clamp.cc) |  |
| Compare | `FunctionNodeCompare` | 🟡 Partial | 4/34 | [`node_fn_compare.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_compare.cc) | Strings must be constant and data-block operands must be literal. Geometry colors omit alpha. |
| Float Curve | `ShaderNodeFloatCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Float to Integer | `FunctionNodeFloatToInt` | ✅ Supported | 0/1 | [`node_fn_float_to_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_float_to_int.cc) |  |
| Hash Value | `FunctionNodeHashValue` | ❌ Missing | — | [`node_fn_hash_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_hash_value.cc) |  |
| Integer Math | `FunctionNodeIntegerMath` | ✅ Supported | 0/8 | [`node_fn_integer_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_integer_math.cc) |  |
| Map Range | `ShaderNodeMapRange` | ✅ Supported | 0/7 | [`node_shader_map_range.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_map_range.cc) |  |
| Math | `ShaderNodeMath` | ✅ Supported | 3/51 | [`node_shader_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_math.cc) |  |

### Utilities/Matrix (0/12 applicable: 0 supported, 0 partial, 12 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Matrix | `FunctionNodeCombineMatrix` | ❌ Missing | 0/1 | [`node_fn_combine_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_matrix.cc) |  |
| Combine Transform | `FunctionNodeCombineTransform` | ❌ Missing | 0/6 | [`node_fn_combine_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_transform.cc) |  |
| Invert Matrix | `FunctionNodeInvertMatrix` | ❌ Missing | 0/2 | [`node_fn_invert_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_invert_matrix.cc) |  |
| Matrix Determinant | `FunctionNodeMatrixDeterminant` | ❌ Missing | — | [`node_fn_matrix_determinant.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_determinant.cc) |  |
| Matrix SVD | `FunctionNodeMatrixSVD` | ❌ Missing | 0/1 | [`node_fn_matrix_svd.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_svd.cc) |  |
| Multiply Matrices | `FunctionNodeMatrixMultiply` | ❌ Missing | 0/5 | [`node_fn_matrix_multiply.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_multiply.cc) |  |
| Project Point | `FunctionNodeProjectPoint` | ❌ Missing | — | [`node_fn_project_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_project_point.cc) |  |
| Separate Matrix | `FunctionNodeSeparateMatrix` | ❌ Missing | 0/1 | [`node_fn_separate_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_matrix.cc) |  |
| Separate Transform | `FunctionNodeSeparateTransform` | ❌ Missing | 0/1 | [`node_fn_separate_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_transform.cc) |  |
| Transform Direction | `FunctionNodeTransformDirection` | ❌ Missing | — | [`node_fn_transform_direction.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transform_direction.cc) |  |
| Transform Point | `FunctionNodeTransformPoint` | ❌ Missing | — | [`node_fn_transform_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transform_point.cc) |  |
| Transpose Matrix | `FunctionNodeTransposeMatrix` | ❌ Missing | 0/1 | [`node_fn_transpose_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transpose_matrix.cc) |  |

### Utilities/Repeat Zone (2/2 applicable: 0 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Repeat Input | `GeometryNodeRepeatInput` | 🟡 Partial | 0/18 | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Single geometry state item + `Iteration` only; extra carried items rejected. |
| Repeat Output | `GeometryNodeRepeatOutput` | 🟡 Partial | 0/18 | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Single geometry state item only; extra carried items rejected. |

### Utilities/Rotation (8/11 applicable: 8 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Align Rotation to Vector | `FunctionNodeAlignRotationToVector` | ✅ Supported | 0/1 | [`node_fn_align_rotation_to_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_align_rotation_to_vector.cc) |  |
| Axes to Rotation | `FunctionNodeAxesToRotation` | ✅ Supported | — | [`node_fn_axes_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_axes_to_rotation.cc) |  |
| Axis Angle to Rotation | `FunctionNodeAxisAngleToRotation` | ✅ Supported | — | [`node_fn_axis_angle_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_axis_angle_to_rotation.cc) |  |
| Euler to Rotation | `FunctionNodeEulerToRotation` | ✅ Supported | — | [`node_fn_euler_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_euler_to_rotation.cc) |  |
| Invert Rotation | `FunctionNodeInvertRotation` | ✅ Supported | — | [`node_fn_invert_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_invert_rotation.cc) |  |
| Quaternion to Rotation | `FunctionNodeQuaternionToRotation` | ❌ Missing | — | [`node_fn_quaternion_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_quaternion_to_rotation.cc) |  |
| Rotate Rotation | `FunctionNodeRotateRotation` | ✅ Supported | — | [`node_fn_rotate_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_rotation.cc) |  |
| Rotate Vector | `FunctionNodeRotateVector` | ✅ Supported | 0/1 | [`node_fn_rotate_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_vector.cc) |  |
| Rotation to Axis Angle | `FunctionNodeRotationToAxisAngle` | ❌ Missing | — | [`node_fn_rotation_to_axis_angle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotation_to_axis_angle.cc) |  |
| Rotation to Euler | `FunctionNodeRotationToEuler` | ✅ Supported | — | [`node_fn_rotation_to_euler.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotation_to_euler.cc) |  |
| Rotation to Quaternion | `FunctionNodeRotationToQuaternion` | ❌ Missing | — | [`node_fn_rotation_to_quaternion.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotation_to_quaternion.cc) |  |

### Utilities/Sound (0/1 applicable: 0 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Sound Frequencies | `GeometryNodeSampleSoundFrequencies` | ❌ Missing | — | [`node_geo_sample_sound_frequencies.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_sound_frequencies.cc) |  |

### Utilities/Text (10/16 applicable: 0 supported, 10 partial, 6 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Find in String | `FunctionNodeFindInString` | 🟡 Partial | 1/2 | [`node_fn_find_in_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_find_in_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Format String | `FunctionNodeFormatString` | ❌ Missing | 0/2 | [`node_fn_format_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_format_string.cc) |  |
| Join Strings | `GeometryNodeStringJoin` | 🟡 Partial | 0/3 | [`node_geo_string_join.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_string_join.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Match String | `FunctionNodeMatchString` | 🟡 Partial | 0/1 | [`node_fn_match_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_match_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Replace String | `FunctionNodeReplaceString` | 🟡 Partial | — | [`node_fn_replace_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_replace_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Reverse String | `FunctionNodeReverseString` | 🟡 Partial | 1/1 | [`node_fn_reverse_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_reverse_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Set String Case | `FunctionNodeSetStringCase` | 🟡 Partial | 0/1 | [`node_fn_set_string_case.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_set_string_case.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Slice String | `FunctionNodeSliceString` | 🟡 Partial | 0/1 | [`node_fn_slice_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_slice_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Special Characters | `FunctionNodeInputSpecialCharacters` | 🟡 Partial | — | [`node_fn_input_special_characters.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_special_characters.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Split String | `FunctionNodeSplitString` | ❌ Missing | 0/1 | [`node_fn_split_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_split_string.cc) |  |
| String Length | `FunctionNodeStringLength` | 🟡 Partial | 0/1 | [`node_fn_string_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_string_length.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| String to Curves | `GeometryNodeStringToCurves` | ❌ Missing | 0/5 | [`node_geo_string_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_string_to_curves.cc) |  |
| String to Value | `FunctionNodeStringToValue` | ❌ Missing | 0/2 | [`node_fn_string_to_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_string_to_value.cc) |  |
| Tag Filter | `GeometryNodeTagFilter` | ❌ Missing | — | [`node_geo_tag_filter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tag_filter.cc) |  |
| Trim String | `FunctionNodeTrimString` | 🟡 Partial | 1/2 | [`node_fn_trim_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_trim_string.cc) | Constant string graphs only. Supports attribute names, comparisons and string queries. |
| Value to String | `FunctionNodeValueToString` | ❌ Missing | 0/3 | [`node_fn_value_to_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_value_to_string.cc) |  |

### Utilities/Vector (5/6 applicable: 5 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine XYZ | `ShaderNodeCombineXYZ` | ✅ Supported | 1/34 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Radial Tiling | `ShaderNodeRadialTiling` | ❌ Missing | 0/1 | [`node_shader_radial_tiling.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_radial_tiling.cc) |  |
| Separate XYZ | `ShaderNodeSeparateXYZ` | ✅ Supported | 5/22 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Vector Curves | `ShaderNodeVectorCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Vector Math | `ShaderNodeVectorMath` | ✅ Supported | 3/31 | [`node_shader_vector_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_math.cc) |  |
| Vector Rotate | `ShaderNodeVectorRotate` | ✅ Supported | 0/1 | [`node_shader_vector_rotate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_rotate.cc) |  |

### Volume/Operations (0/17 applicable: 0 supported, 0 partial, 17 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Clip Grid | `GeometryNodeGridClip` | ❌ Missing | 0/1 | [`node_geo_grid_clip.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_clip.cc) |  |
| Field to Grid | `GeometryNodeFieldToGrid` | ❌ Missing | 0/4 | [`node_geo_field_to_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_to_grid.cc) |  |
| Grid Dilate & Erode | `GeometryNodeGridDilateAndErode` | ❌ Missing | 0/1 | [`node_geo_grid_dilate_erode.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_dilate_erode.cc) |  |
| Grid Mean | `GeometryNodeGridMean` | ❌ Missing | — | [`node_geo_grid_mean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_mean.cc) |  |
| Grid Median | `GeometryNodeGridMedian` | ❌ Missing | — | [`node_geo_grid_median.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_median.cc) |  |
| Grid to Mesh | `GeometryNodeGridToMesh` | ❌ Missing | 0/7 | [`node_geo_grid_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_to_mesh.cc) |  |
| Grid to Points | `GeometryNodeGridToPoints` | ❌ Missing | 0/1 | [`node_geo_grid_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_to_points.cc) |  |
| Prune Grid | `GeometryNodeGridPrune` | ❌ Missing | 0/1 | [`node_geo_grid_prune.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_prune.cc) |  |
| SDF Grid Boolean | `GeometryNodeSDFGridBoolean` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_boolean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_boolean.cc) |  |
| SDF Grid Fillet | `GeometryNodeSDFGridFillet` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_fillet.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_fillet.cc) |  |
| SDF Grid Laplacian | `GeometryNodeSDFGridLaplacian` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_laplacian.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_laplacian.cc) |  |
| SDF Grid Mean | `GeometryNodeSDFGridMean` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_mean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_mean.cc) |  |
| SDF Grid Mean Curvature | `GeometryNodeSDFGridMeanCurvature` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_mean_curvature.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_mean_curvature.cc) |  |
| SDF Grid Median | `GeometryNodeSDFGridMedian` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_median.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_median.cc) |  |
| SDF Grid Offset | `GeometryNodeSDFGridOffset` | ❌ Missing | 0/1 | [`node_geo_sdf_grid_offset.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_offset.cc) |  |
| Volume to Mesh | `GeometryNodeVolumeToMesh` | ❌ Missing | 0/2 | [`node_geo_volume_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_volume_to_mesh.cc) |  |
| Voxelize Grid | `GeometryNodeGridVoxelize` | ❌ Missing | — | [`node_geo_grid_voxelize.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_voxelize.cc) |  |

### Volume/Primitives (0/2 applicable: 0 supported, 0 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cube Grid Topology | `GeometryNodeCubeGridTopology` | ❌ Missing | 0/3 | [`node_geo_cube_grid_topology.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cube_grid_topology.cc) |  |
| Volume Cube | `GeometryNodeVolumeCube` | ❌ Missing | 0/3 | [`node_geo_volume_cube.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_volume_cube.cc) |  |

### Volume/Read (0/3 applicable: 0 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Get Named Grid | `GeometryNodeGetNamedGrid` | ❌ Missing | 0/1 | [`node_geo_get_named_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_named_grid.cc) |  |
| Grid Info | `GeometryNodeGridInfo` | ❌ Missing | 0/4 | [`node_geo_grid_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_info.cc) |  |
| Voxel Index | `GeometryNodeInputVoxelIndex` | ❌ Missing | — | [`node_geo_input_voxel_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_voxel_index.cc) |  |

### Volume/Sample (0/7 applicable: 0 supported, 0 partial, 7 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Advect Grid | `GeometryNodeGridAdvect` | ❌ Missing | 0/1 | [`node_geo_grid_advect.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_advect.cc) |  |
| Grid Curl | `GeometryNodeGridCurl` | ❌ Missing | 0/1 | [`node_geo_grid_curl.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_curl.cc) |  |
| Grid Divergence | `GeometryNodeGridDivergence` | ❌ Missing | 0/1 | [`node_geo_grid_divergence.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_divergence.cc) |  |
| Grid Gradient | `GeometryNodeGridGradient` | ❌ Missing | 0/1 | [`node_geo_grid_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_gradient.cc) |  |
| Grid Laplacian | `GeometryNodeGridLaplacian` | ❌ Missing | 0/1 | [`node_geo_grid_laplacian.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_laplacian.cc) |  |
| Sample Grid | `GeometryNodeSampleGrid` | ❌ Missing | 0/1 | [`node_geo_sample_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_grid.cc) |  |
| Sample Grid Index | `GeometryNodeSampleGridIndex` | ❌ Missing | — | [`node_geo_sample_grid_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_grid_index.cc) |  |

### Volume/Write (0/3 applicable: 0 supported, 0 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Grid Background | `GeometryNodeSetGridBackground` | ❌ Missing | 0/1 | [`node_geo_set_grid_background.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grid_background.cc) |  |
| Set Grid Transform | `GeometryNodeSetGridTransform` | ❌ Missing | 0/3 | [`node_geo_set_grid_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grid_transform.cc) |  |
| Store Named Grid | `GeometryNodeStoreNamedGrid` | ❌ Missing | — | [`node_geo_store_named_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_named_grid.cc) |  |

---

## 5. Shader Nodes Matrix (118 Built-in Nodes)

### Color (10/14 applicable: 6 supported, 4 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Blackbody | `ShaderNodeBlackbody` | ❌ Missing | 0/1 | [`node_shader_blackbody.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_blackbody.cc) |  |
| Brightness/Contrast | `ShaderNodeBrightContrast` | ✅ Supported | 0/2 | [`node_shader_brightness.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_brightness.cc) |  |
| Color Ramp | `ShaderNodeValToRGB` | 🟡 Partial | 0/1 | [`node_shader_color_ramp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_color_ramp.cc) | `Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only. |
| Combine Color | `ShaderNodeCombineColor` | 🟡 Partial | 0/7 | [`node_shader_sepcomb_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_color.cc) | RGB mode only (ignores `HSV`/`HSL`). |
| Gamma | `ShaderNodeGamma` | ✅ Supported | 0/2 | [`node_shader_gamma.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_gamma.cc) |  |
| Hue/Saturation/Value | `ShaderNodeHueSaturation` | ✅ Supported | 0/1 | [`node_shader_hueSatVal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_hueSatVal.cc) |  |
| Invert Color | `ShaderNodeInvert` | ✅ Supported | 0/2 | [`node_shader_invert.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_invert.cc) |  |
| Light Falloff | `ShaderNodeLightFalloff` | ❌ Missing | — | [`node_shader_light_falloff.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_light_falloff.cc) |  |
| Mix | `ShaderNodeMix` | 🟡 Partial | 0/8 | [`node_shader_mix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix.cc) | All 19 RGB blend modes. Rotation and non-uniform vector factors are limited. |
| RGB Curves | `ShaderNodeRGBCurve` | ✅ Supported | 0/7 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| RGB to BW | `ShaderNodeRGBToBW` | ✅ Supported | — | [`node_shader_rgb_to_bw.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_rgb_to_bw.cc) |  |
| Separate Color | `ShaderNodeSeparateColor` | 🟡 Partial | 0/3 | [`node_shader_sepcomb_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_color.cc) | RGB mode only (ignores `HSV`/`HSL`). |
| Shader to RGB | `ShaderNodeShaderToRGB` | ❌ Missing | — | [`node_shader_shader_to_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_shader_to_rgb.cc) |  |
| Wavelength | `ShaderNodeWavelength` | ❌ Missing | 0/1 | [`node_shader_wavelength.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_wavelength.cc) |  |

### Displacement (3/4 applicable: 0 supported, 3 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bump | `ShaderNodeBump` | 🟡 Partial | 3/7 | [`node_shader_bump.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bump.cc) | Supports `Strength`, `Distance`, `Height`, `Normal`, `invert`; ignores Blender 5.2 `Filter Width`. |
| Displacement | `ShaderNodeDisplacement` | 🟡 Partial | 4/17 | [`node_shader_displacement.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_displacement.cc) | Supports `Height`, `Midlevel`, `Scale`, and `OBJECT`/`WORLD` space; ignores custom `Normal` input socket. |
| Normal Map | `ShaderNodeNormalMap` | 🟡 Partial | 1/4 | [`node_shader_normal_map.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_normal_map.cc) | `space=TANGENT` on active UV map only (rejects non-tangent space or named UV map; ignores `convention`/`base`). |
| Vector Displacement | `ShaderNodeVectorDisplacement` | ❌ Missing | 0/2 | [`node_shader_vector_displacement.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_displacement.cc) |  |

### Group (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group | `ShaderNodeGroup` | ✅ Supported | 0/38 | [`node_shader_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_common.cc) |  |
| Group Input | `NodeGroupInput` | ✅ Supported | 0/8 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |
| Group Output | `NodeGroupOutput` | ✅ Supported | 0/38 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Input (8/20 applicable: 1 supported, 7 partial, 12 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Ambient Occlusion | `ShaderNodeAmbientOcclusion` | 🟡 Partial | 0/2 | [`node_shader_ambient_occlusion.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_ambient_occlusion.cc) | Static-baked only (requires exported `bbn_baked_ao` & constant `Distance`/`Color`); optional sibling visibility only with `only_local=false` + constant `CombineXYZ` normal. |
| Attribute | `ShaderNodeAttribute` | 🟡 Partial | 0/4 | [`node_shader_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_attribute.cc) | `attribute_type=GEOMETRY` only (`OBJECT`, `INSTANCER`, `VIEW_LAYER` rejected). |
| Bevel | `ShaderNodeBevel` | ❌ Missing | 0/2 | [`node_shader_bevel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bevel.cc) |  |
| Camera Data | `ShaderNodeCameraData` | ❌ Missing | 0/2 | [`node_shader_camera.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_camera.cc) |  |
| Color Attribute | `ShaderNodeVertexColor` | ✅ Supported | 0/1 | [`node_shader_vertex_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vertex_color.cc) |  |
| Curves Info | `ShaderNodeHairInfo` | ❌ Missing | — | [`node_shader_hair_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_hair_info.cc) |  |
| Fresnel | `ShaderNodeFresnel` | 🟡 Partial | 0/1 | [`node_shader_fresnel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_fresnel.cc) | Ignores custom `Normal` input socket. |
| Geometry | `ShaderNodeNewGeometry` | 🟡 Partial | 1/6 | [`node_shader_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_geometry.cc) | `Normal`/`True Normal`/`Tangent` all map to `WorldNormal`; `Backfacing` supported; other outputs (`Incoming`, `Parametric`, `Pointiness`, `Random Per Island`) map to `WorldPosition`. |
| Layer Weight | `ShaderNodeLayerWeight` | 🟡 Partial | 0/1 | [`node_shader_layer_weight.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_layer_weight.cc) | `Fresnel` approximates IOR via `mix(1.01, 2.5, blend)`; ignores custom `Normal` input socket. |
| Light Path | `ShaderNodeLightPath` | ❌ Missing | — | [`node_shader_light_path.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_light_path.cc) |  |
| Object Info | `ShaderNodeObjectInfo` | ❌ Missing | 0/1 | [`node_shader_object_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_object_info.cc) |  |
| Particle Info | `ShaderNodeParticleInfo` | ❌ Missing | — | [`node_shader_particle_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_particle_info.cc) |  |
| Point Info | `ShaderNodePointInfo` | ❌ Missing | — | [`node_shader_point_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_point_info.cc) |  |
| Raycast | `ShaderNodeRaycast` | ❌ Missing | — | [`node_shader_raycast.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_raycast.cc) |  |
| Scene Time | `GeometryNodeInputSceneTime` | ❌ Missing | 0/1 | [`node_geo_input_scene_time.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_scene_time.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
| Tangent | `ShaderNodeTangent` | ❌ Missing | — | [`node_shader_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tangent.cc) |  |
| Texture Coordinate | `ShaderNodeTexCoord` | 🟡 Partial | 0/66 | [`node_shader_tex_coord.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_coord.cc) | `Normal` -> `WorldNormal`, `UV` -> `Uv0`; all other outputs (`Generated`, `Object`, `Camera`, `Window`, `Reflection`) map to `ObjectPosition`. |
| UV Along Stroke | `ShaderNodeUVAlongStroke` | ⚪ N/A | — | [`node_shader_uv_along_stroke.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_uv_along_stroke.cc) | Freestyle line-style input; outside surface-material profile. |
| UV Map | `ShaderNodeUVMap` | 🟡 Partial | 0/3 | [`node_shader_uvmap.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_uvmap.cc) | Always reads `Uv0` (ignores `uv_map` name). |
| Volume Info | `ShaderNodeVolumeInfo` | ❌ Missing | — | [`node_shader_volume_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_info.cc) |  |
| Wireframe | `ShaderNodeWireframe` | ❌ Missing | 0/4 | [`node_shader_wireframe.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_wireframe.cc) |  |

### Input/Constant (5/6 applicable: 5 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Boolean | `FunctionNodeInputBool` | ✅ Supported | 0/1 | [`node_fn_input_bool.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_bool.cc) |  |
| Color | `ShaderNodeRGB` | ✅ Supported | 0/2 | [`node_shader_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_rgb.cc) |  |
| Integer | `FunctionNodeInputInt` | ✅ Supported | 0/1 | [`node_fn_input_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int.cc) |  |
| Menu | `FunctionNodeInputMenu` | ❌ Missing | 0/1 | [`node_fn_input_menu.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_menu.cc) |  |
| Value | `ShaderNodeValue` | ✅ Supported | 1/11 | [`node_shader_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_value.cc) |  |
| Vector | `FunctionNodeInputVector` | ✅ Supported | 0/2 | [`node_fn_input_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_vector.cc) |  |

### Layout (1/1 applicable: 1 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Frame | `NodeFrame` | ⚪ N/A | 0/4 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Visual layout frame; no semantic effect. |
| Reroute | `NodeReroute` | ✅ Supported | 0/1 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Legacy / Deprecated (1/3 applicable: 1 supported, 0 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Glossy BSDF | `ShaderNodeBsdfAnisotropic` | ❌ Missing | 0/9 | [`node_shader_bsdf_glossy.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_glossy.cc) | Legacy alias/node (superseded by `ShaderNodeBsdfGlossy` / `ShaderNodeBsdfPrincipled`). |
| Mix (Legacy) | `ShaderNodeMixRGB` | ✅ Supported | — | [`node_shader_mix_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_rgb.cc) |  |
| Squeeze Value (Legacy) | `ShaderNodeSqueeze` | ❌ Missing | — | [`node_shader_squeeze.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_squeeze.cc) | Legacy deprecated shader node. |

### Output (1/1 applicable: 0 supported, 1 partial, 0 missing, 4 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| AOV Output | `ShaderNodeOutputAOV` | ⚪ N/A | — | [`node_shader_output_aov.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_aov.cc) | Compositor AOV pass output; outside surface-material profile. |
| Light Output | `ShaderNodeOutputLight` | ⚪ N/A | — | [`node_shader_output_light.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_light.cc) | Light shader output; outside surface-material profile. |
| Line Style Output | `ShaderNodeOutputLineStyle` | ⚪ N/A | — | [`node_shader_output_linestyle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_linestyle.cc) | Freestyle line-style output; outside surface-material profile. |
| Material Output | `ShaderNodeOutputMaterial` | 🟡 Partial | 19/134 | [`node_shader_output_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_material.cc) | `Surface` must be a direct `ShaderNodeBsdfPrincipled`; `Displacement` must be `ShaderNodeDisplacement`; `Volume` and `Thickness` unsupported. |
| World Output | `ShaderNodeOutputWorld` | ⚪ N/A | — | [`node_shader_output_world.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_world.cc) | World shader output; outside surface-material profile. |

### Shader (1/22 applicable: 0 supported, 1 partial, 21 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Add Shader | `ShaderNodeAddShader` | ❌ Missing | — | [`node_shader_add_shader.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_add_shader.cc) |  |
| Background | `ShaderNodeBackground` | ⚪ N/A | — | [`node_shader_background.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_background.cc) | World background shader; outside surface-material profile. |
| Diffuse BSDF | `ShaderNodeBsdfDiffuse` | ❌ Missing | 0/46 | [`node_shader_bsdf_diffuse.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_diffuse.cc) |  |
| Emission | `ShaderNodeEmission` | ❌ Missing | 0/30 | [`node_shader_emission.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_emission.cc) |  |
| Glass BSDF | `ShaderNodeBsdfGlass` | ❌ Missing | 0/3 | [`node_shader_bsdf_glass.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_glass.cc) |  |
| Hair BSDF | `ShaderNodeBsdfHair` | ❌ Missing | — | [`node_shader_bsdf_hair.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_hair.cc) |  |
| Holdout | `ShaderNodeHoldout` | ❌ Missing | — | [`node_shader_holdout.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_holdout.cc) |  |
| Metallic BSDF | `ShaderNodeBsdfMetallic` | ❌ Missing | — | [`node_shader_bsdf_metallic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_metallic.cc) |  |
| Mix Shader | `ShaderNodeMixShader` | ❌ Missing | — | [`node_shader_mix_shader.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_shader.cc) |  |
| Principled BSDF | `ShaderNodeBsdfPrincipled` | 🟡 Partial | 19/25 | [`node_shader_bsdf_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_principled.cc) | Maps 26 of 31 user-facing inputs to OpenPBR/Bevy PBR; unmapped: `Diffuse Roughness`, `Subsurface IOR`, `Specular IOR Level`, `Specular Tint`, `Anisotropic Rotation` (and `distribution`/`subsurface_method`). |
| Principled Hair BSDF | `ShaderNodeBsdfHairPrincipled` | ❌ Missing | — | [`node_shader_bsdf_hair_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_hair_principled.cc) |  |
| Principled Volume | `ShaderNodeVolumePrincipled` | ❌ Missing | 0/1 | [`node_shader_volume_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_principled.cc) |  |
| Ray Portal BSDF | `ShaderNodeBsdfRayPortal` | ❌ Missing | — | [`node_shader_bsdf_ray_portal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_ray_portal.cc) |  |
| Refraction BSDF | `ShaderNodeBsdfRefraction` | ❌ Missing | — | [`node_shader_bsdf_refraction.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_refraction.cc) |  |
| Sheen BSDF | `ShaderNodeBsdfSheen` | ❌ Missing | — | [`node_shader_bsdf_sheen.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_sheen.cc) |  |
| Specular BSDF | `ShaderNodeEeveeSpecular` | ❌ Missing | — | [`node_shader_eevee_specular.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_eevee_specular.cc) |  |
| Subsurface Scattering | `ShaderNodeSubsurfaceScattering` | ❌ Missing | — | [`node_shader_subsurface_scattering.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_subsurface_scattering.cc) |  |
| Toon BSDF | `ShaderNodeBsdfToon` | ❌ Missing | — | [`node_shader_bsdf_toon.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_toon.cc) |  |
| Translucent BSDF | `ShaderNodeBsdfTranslucent` | ❌ Missing | — | [`node_shader_bsdf_translucent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_translucent.cc) |  |
| Transparent BSDF | `ShaderNodeBsdfTransparent` | ❌ Missing | — | [`node_shader_bsdf_transparent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_transparent.cc) |  |
| Volume Absorption | `ShaderNodeVolumeAbsorption` | ❌ Missing | — | [`node_shader_volume_absorption.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_absorption.cc) |  |
| Volume Coefficients | `ShaderNodeVolumeCoefficients` | ❌ Missing | — | [`node_shader_volume_coefficients.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_coefficients.cc) |  |
| Volume Scatter | `ShaderNodeVolumeScatter` | ❌ Missing | — | [`node_shader_volume_scatter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_scatter.cc) |  |

### Texture (6/13 applicable: 2 supported, 4 partial, 7 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Brick Texture | `ShaderNodeTexBrick` | ❌ Missing | 0/2 | [`node_shader_tex_brick.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_brick.cc) |  |
| Checker Texture | `ShaderNodeTexChecker` | ✅ Supported | 0/29 | [`node_shader_tex_checker.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_checker.cc) |  |
| Environment Texture | `ShaderNodeTexEnvironment` | ❌ Missing | 0/2 | [`node_shader_tex_environment.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_environment.cc) |  |
| Gabor Texture | `ShaderNodeTexGabor` | ❌ Missing | 0/1 | [`node_shader_tex_gabor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gabor.cc) |  |
| Gradient Texture | `ShaderNodeTexGradient` | ✅ Supported | 0/5 | [`node_shader_tex_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gradient.cc) |  |
| IES Texture | `ShaderNodeTexIES` | ❌ Missing | — | [`node_shader_ies_light.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_ies_light.cc) |  |
| Image Texture | `ShaderNodeTexImage` | 🟡 Partial | 1/7 | [`node_shader_tex_image.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_image.cc) | Only reads `uv_scale`/`uv_offset` from a directly linked `ShaderNodeMapping` (ignores rotation & arbitrary vector expressions, `projection`, `interpolation`). |
| Magic Texture | `ShaderNodeTexMagic` | ❌ Missing | 0/3 | [`node_shader_tex_magic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_magic.cc) |  |
| Noise Texture | `ShaderNodeTexNoise` | 🟡 Partial | 7/38 | [`node_shader_tex_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_noise.cc) | 3D FBM only (`noise_dimensions`, `noise_type`, `Offset`, `Gain`, `Distortion`, `normalize` ignored). |
| Sky Texture | `ShaderNodeTexSky` | ❌ Missing | 0/2 | [`node_shader_tex_sky.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_sky.cc) |  |
| Voronoi Texture | `ShaderNodeTexVoronoi` | 🟡 Partial | 0/12 | [`node_shader_tex_voronoi.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_voronoi.cc) | Requires 3D Euclidean F1 `Distance`, zero `Detail`, and explicit linked `Vector`; other features/metrics/dimensions/outputs rejected. |
| Wave Texture | `ShaderNodeTexWave` | 🟡 Partial | 0/10 | [`node_shader_tex_wave.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_wave.cc) | `BANDS`/`RINGS` and `SIN`/`SAW`/`TRI` only; ignores direction, `Detail Scale`, `Detail Roughness`, `Phase Offset`. |
| White Noise Texture | `ShaderNodeTexWhiteNoise` | ❌ Missing | 0/2 | [`node_shader_tex_white_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_white_noise.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |

### Utilities (0/6 applicable: 0 supported, 0 partial, 6 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Bundle | `NodeCombineBundle` | ❌ Missing | — | [`node_geo_combine_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_combine_bundle.cc) |  |
| Evaluate Closure | `NodeEvaluateClosure` | ❌ Missing | — | [`node_geo_evaluate_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_closure.cc) |  |
| Implicit Conversion | `NodeImplicitConversion` | ⚪ N/A | — | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Internal conversion inserted by Blender for socket links. |
| Join Bundle | `NodeJoinBundle` | ❌ Missing | — | [`node_geo_join_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_bundle.cc) |  |
| Menu Switch | `GeometryNodeMenuSwitch` | ❌ Missing | 0/2 | [`node_geo_menu_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_menu_switch.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
| Script | `ShaderNodeScript` | ❌ Missing | — | [`node_shader_script.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_script.cc) |  |
| Separate Bundle | `NodeSeparateBundle` | ❌ Missing | — | [`node_geo_separate_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_bundle.cc) |  |

### Utilities/Math (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Clamp | `ShaderNodeClamp` | ✅ Supported | — | [`node_shader_clamp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_clamp.cc) |  |
| Float Curve | `ShaderNodeFloatCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Math | `ShaderNodeMath` | ✅ Supported | 0/29 | [`node_shader_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_math.cc) |  |

### Utilities/Vector (6/10 applicable: 5 supported, 1 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine XYZ | `ShaderNodeCombineXYZ` | ✅ Supported | 0/12 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Map Range | `ShaderNodeMapRange` | ✅ Supported | 0/14 | [`node_shader_map_range.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_map_range.cc) |  |
| Mapping | `ShaderNodeMapping` | 🟡 Partial | 0/3 | [`node_shader_mapping.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mapping.cc) | Requires constant `Location`/`Rotation`/`Scale`; ignores `vector_type` (`POINT` only). |
| Normal | `ShaderNodeNormal` | ❌ Missing | 0/1 | [`node_shader_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_normal.cc) |  |
| Radial Tiling | `ShaderNodeRadialTiling` | ❌ Missing | — | [`node_shader_radial_tiling.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_radial_tiling.cc) |  |
| Separate XYZ | `ShaderNodeSeparateXYZ` | ✅ Supported | 0/39 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Vector Curves | `ShaderNodeVectorCurve` | ✅ Supported | 0/1 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Vector Math | `ShaderNodeVectorMath` | ✅ Supported | 1/9 | [`node_shader_vector_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_math.cc) |  |
| Vector Rotate | `ShaderNodeVectorRotate` | ❌ Missing | — | [`node_shader_vector_rotate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_rotate.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
| Vector Transform | `ShaderNodeVectorTransform` | ❌ Missing | 0/1 | [`node_shader_vector_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_transform.cc) |  |

### Utilities/Zones (0/4 applicable: 0 supported, 0 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure Input | `NodeClosureInput` | ❌ Missing | — | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Closure Output | `NodeClosureOutput` | ❌ Missing | — | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Repeat Input | `GeometryNodeRepeatInput` | ❌ Missing | — | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
| Repeat Output | `GeometryNodeRepeatOutput` | ❌ Missing | — | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
