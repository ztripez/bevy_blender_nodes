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
| **Geometry Nodes** (`GeometryNodeTree`) | 360 | 346 | 156 | 87 | 103 | 14 | **243/346 (70.2%)** |
| **Shader Nodes** (`ShaderNodeTree`) | 118 | 110 | 31 | 35 | 44 | 8 | **66/110 (60.0%)** |

### Compiler Legacy Aliases (Not Registered in Blender)

| Tree | `bl_idname` in Compiler | Status / Explanation |
| --- | --- | --- |
| Geometry | `GeometryNodeBoundingBox` | Legacy alias for `GeometryNodeBoundBox`. |
| Geometry | `GeometryNodeDomainSize` | Legacy alias for `GeometryNodeAttributeDomainSize`. |
| Geometry | `GeometryNodeRemoveNamedAttribute` | Legacy alias for `GeometryNodeRemoveAttribute`. |
| Shader | `ShaderNodeBsdfGlossy` | Alias Blender registers for `ShaderNodeBsdfAnisotropic` (Glossy BSDF). |
| Shader | `ShaderNodeCombineRGB` | Removed in Blender 5.0 (replaced by `ShaderNodeCombineColor`); kept for legacy IR. |
| Shader | `ShaderNodeSeparateRGB` | Removed in Blender 5.0 (replaced by `ShaderNodeSeparateColor`); kept for legacy IR. |

### Cross-Tree Asymmetries (Shared Blender Nodes Handled in Only One Tree)

Blender registers **45** node types usable in both `GeometryNodeTree` and `ShaderNodeTree`.

- **Handled in Geometry Nodes only (12):** `GeometryNodeRepeatInput`, `GeometryNodeRepeatOutput`, `NodeClosureInput`, `NodeClosureOutput`, `NodeCombineBundle`, `NodeEvaluateClosure`, `NodeJoinBundle`, `NodeSeparateBundle`, `ShaderNodeBlackbody`, `ShaderNodeRadialTiling`, `ShaderNodeTexWhiteNoise`, `ShaderNodeVectorRotate`
- **Handled in Shader Nodes only (0):** *None*

### Geometry Nodes Rollup by Top-Level Category

| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Attribute | 9 | 0 | 9 | 0 | 0 | 100.0% |
| Color | 7 | 2 | 5 | 0 | 0 | 100.0% |
| Curve | 43 | 27 | 4 | 12 | 0 | 72.1% |
| Geometry | 39 | 15 | 14 | 7 | 3 | 80.6% |
| Grease Pencil | 6 | 0 | 0 | 6 | 0 | 0.0% |
| Group | 1 | 1 | 0 | 0 | 0 | 100.0% |
| Input | 37 | 12 | 8 | 12 | 5 | 62.5% |
| Instances | 12 | 3 | 5 | 4 | 0 | 66.7% |
| Layout | 2 | 1 | 0 | 0 | 1 | 100.0% |
| Mesh | 56 | 33 | 6 | 15 | 2 | 72.2% |
| Output | 4 | 1 | 0 | 1 | 2 | 50.0% |
| Point | 9 | 4 | 1 | 4 | 0 | 55.6% |
| Simulation | 3 | 0 | 2 | 1 | 0 | 66.7% |
| Texture | 10 | 1 | 5 | 4 | 0 | 60.0% |
| Utilities | 90 | 56 | 28 | 5 | 1 | 94.4% |
| Volume | 32 | 0 | 0 | 32 | 0 | 0.0% |
| **Total** | **360** | **156** | **87** | **103** | **14** | **70.2%** |

### Shader Nodes Rollup by Top-Level Category

| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Color | 14 | 9 | 1 | 4 | 0 | 71.4% |
| Displacement | 4 | 0 | 3 | 1 | 0 | 75.0% |
| Group | 3 | 3 | 0 | 0 | 0 | 100.0% |
| Input | 27 | 7 | 8 | 11 | 1 | 57.7% |
| Layout | 2 | 1 | 0 | 0 | 1 | 100.0% |
| Legacy | 2 | 1 | 0 | 1 | 0 | 50.0% |
| Other | 1 | 0 | 1 | 0 | 0 | 100.0% |
| Output | 5 | 0 | 1 | 0 | 4 | 100.0% |
| Shader | 23 | 1 | 14 | 7 | 1 | 68.2% |
| Texture | 13 | 0 | 6 | 7 | 0 | 46.2% |
| Utilities | 24 | 9 | 1 | 13 | 1 | 43.5% |
| **Total** | **118** | **31** | **35** | **44** | **8** | **60.0%** |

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
- **Modifier interface socket types:** Supports `Float`, `Int`, `Bool`, `Vector`, `Rotation`, `Color`, `Object`, `Collection`, `Material`, `Image`, `Matrix`, `String`, `Menu` (plus `Geometry`); rejects `Texture`, `Bundle`, `Closure`, `Shader`, and modifier attribute-override inputs.
- **Modifiers:** Expects exactly one Geometry Nodes modifier with no other enabled modifiers on the root object.
- **Shader outputs:** Active `ShaderNodeOutputMaterial.Surface` accepts the Principled and other listed BSDFs, `Emission`, `Mix Shader`, `Add Shader` and shader node groups, flattened into one OpenPBR surface. `Volume` is rejected and `Thickness` is ignored.
- **Dynamic updates & GPU stages:** Terminal `SetPosition` offsets can lower to `GpuVertex`; up to 4 driven shape targets fit in the material uniform; `ShaderNodeAmbientOcclusion` requires static baking (plus optional directional sibling visibility for `only_local=false` with a linked constant `Normal`).

---

## 3. Missing nodes by tree and category

### Geometry Nodes

- **Curve (12)** — Curve Handle Positions, Curve Tangent, Curves to Grease Pencil, Deform Curves on Surface, Handle Type Selection, Interpolate Curves, Points of Curve, Set Curve Normal, Set Handle Positions, Set Handle Type, Set NURBS Order, Set NURBS Weight
- **Geometry (7)** — Bake, Convex Hull, Geometry Proximity, Get Geometry Component, Raycast, Set Geometry Name, Split to Instances
- **Grease Pencil (6)** — Grease Pencil to Curves, Merge Layers, Named Layer Selection, Set Grease Pencil Color, Set Grease Pencil Depth, Set Grease Pencil Softness
- **Input (12)** — Active Camera, Bone Info, Camera Info, Collection Children, Font, Image, Image Info, Import VDB, Is Viewport, Material, Self Object, Viewport Transform
- **Instances (4)** — Instance Bounds, Instance Reference, Instance Transform, Set Instance Transform
- **Mesh (15)** — Cluster by Connected, Edge Paths to Curves, Edge Paths to Selection, Mesh Bevel, Mesh Boolean, Mesh to Density Grid, Mesh to SDF Grid, Mesh to Volume, Pack UV Islands, Sample Nearest Surface, Sample UV Surface, Set Mesh Normal, Shortest Edge Paths, UV Tangent, UV Unwrap
- **Output (1)** — Enable Output
- **Point (4)** — Distribute Points in Grid, Distribute Points in Volume, Points to SDF Grid, Points to Volume
- **Simulation (1)** — XPBD Solver
- **Texture (4)** — Brick Texture, Gabor Texture, Image Texture, Magic Texture
- **Utilities (5)** — Cluster by Distance, Sample Sound Frequencies, Split String, String to Curves, String to Value
- **Volume (32)** — Advect Grid, Clip Grid, Cube Grid Topology, Field to Grid, Get Named Grid, Grid Curl, Grid Dilate & Erode, Grid Divergence, Grid Gradient, Grid Info, Grid Laplacian, Grid Mean, Grid Median, Grid to Mesh, Grid to Points, Prune Grid, SDF Grid Boolean, SDF Grid Fillet, SDF Grid Laplacian, SDF Grid Mean, SDF Grid Mean Curvature, SDF Grid Median, SDF Grid Offset, Sample Grid, Sample Grid Index, Set Grid Background, Set Grid Transform, Store Named Grid, Volume Cube, Volume to Mesh, Voxel Index, Voxelize Grid

### Shader Nodes

- **Color (4)** — Blackbody, Light Falloff, Shader to RGB, Wavelength
- **Displacement (1)** — Vector Displacement
- **Input (11)** — Bevel, Camera Data, Curves Info, Light Path, Object Info, Particle Info, Point Info, Raycast, Tangent, Volume Info, Wireframe
- **Legacy  (1)** — Squeeze Value (Legacy)
- **Shader (7)** — Hair BSDF, Principled Hair BSDF, Principled Volume, Ray Portal BSDF, Volume Absorption, Volume Coefficients, Volume Scatter
- **Texture (7)** — Brick Texture, Environment Texture, Gabor Texture, IES Texture, Magic Texture, Sky Texture, White Noise Texture
- **Utilities (13)** — Closure Input, Closure Output, Combine Bundle, Evaluate Closure, Join Bundle, Normal, Radial Tiling, Repeat Input, Repeat Output, Script, Separate Bundle, Vector Rotate, Vector Transform

---

## 4. Geometry Nodes Matrix (360 Built-in Nodes)

### Attribute (9/9 applicable: 0 supported, 9 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Attribute Statistic | `GeometryNodeAttributeStatistic` | 🟡 Partial | 1/1 | [`node_geo_attribute_statistic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_statistic.cc) | Evaluates scalar/float statistics; ignores `data_type` vector/quaternion/color specializations. |
| Blur Attribute | `GeometryNodeBlurAttribute` | 🟡 Partial | 0/1 | [`node_geo_blur_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_blur_attribute.cc) | Face corner domain passes through unblurred; curves blur points only; colors drop alpha. |
| Capture Attribute | `GeometryNodeCaptureAttribute` | 🟡 Partial | 10/47 | [`node_geo_attribute_capture.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_capture.cc) | Colors are stored without alpha. |
| Domain Size | `GeometryNodeAttributeDomainSize` | 🟡 Partial | 2/2 | [`node_geo_attribute_domain_size.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_domain_size.cc) | Supports `MESH`, `POINTCLOUD`, `CURVE`, `INSTANCES`; no `GREASEPENCIL` (`Layer Count`) or `VOLUME`. |
| Get Attribute Names | `GeometryNodeGetAttributeNames` | 🟡 Partial | 0/1 | [`node_geo_get_attribute_names.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_attribute_names.cc) | Only usable as the Transfer Attributes `Attribute Names` source. |
| Remove Named Attribute | `GeometryNodeRemoveAttribute` | 🟡 Partial | 1/1 | [`node_geo_remove_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_remove_attribute.cc) | Constant name and literal pattern mode. Supports exact matching and a single wildcard. |
| Rename Attribute | `GeometryNodeRenameAttribute` | 🟡 Partial | 0/1 | [`node_geo_rename_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_rename_attribute.cc) | `Mode` must be literal; `Old`/`New` must be constant strings. |
| Store Named Attribute | `GeometryNodeStoreNamedAttribute` | 🟡 Partial | 29/96 | [`node_geo_store_named_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_named_attribute.cc) | Colors drop alpha; `FLOAT2` is stored as Vec3, `INT8`/2D integer types as Float; `LAYER` domain silently becomes Point. |
| Transfer Attributes | `GeometryNodeTransferAttributes` | 🟡 Partial | 0/1 | [`node_geo_transfer_attributes.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_transfer_attributes.cc) | `Transferred Names` output unsupported; menus and filters must be literal; `Attribute Names` must come from a constant string, single-item Field to List or Get Attribute Names. |

### Color (7/7 applicable: 2 supported, 5 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Blackbody | `ShaderNodeBlackbody` | ✅ Supported | — | [`node_shader_blackbody.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_blackbody.cc) |  |
| Color Ramp | `ShaderNodeValToRGB` | 🟡 Partial | 0/2 | [`node_shader_color_ramp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_color_ramp.cc) | `Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only. |
| Combine Color | `FunctionNodeCombineColor` | 🟡 Partial | 4/7 | [`node_fn_combine_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_color.cc) | RGB channels only (ignores `HSV`/`HSL` mode and drops `Alpha`). |
| Gamma | `ShaderNodeGamma` | 🟡 Partial | — | [`node_shader_gamma.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_gamma.cc) | RGB channels only. |
| Mix | `ShaderNodeMix` | 🟡 Partial | 0/2 | [`node_shader_mix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix.cc) | All 19 RGB blend modes. Geometry colors do not carry alpha. |
| RGB Curves | `ShaderNodeRGBCurve` | ✅ Supported | 0/1 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Separate Color | `FunctionNodeSeparateColor` | 🟡 Partial | 0/2 | [`node_fn_separate_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_color.cc) | RGB channels only (ignores `HSV`/`HSL` mode and `Alpha` output). |

### Curve/Operations (8/11 applicable: 6 supported, 2 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve to Mesh | `GeometryNodeCurveToMesh` | 🟡 Partial | 11/67 | [`node_geo_curve_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_to_mesh.cc) | `Fill Caps` input must be literal (unlinked). |
| Curve to Points | `GeometryNodeCurveToPoints` | ✅ Supported | 2/4 | [`node_geo_curve_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_to_points.cc) |  |
| Curves to Grease Pencil | `GeometryNodeCurvesToGreasePencil` | ❌ Missing | 0/2 | [`node_geo_curves_to_grease_pencil.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curves_to_grease_pencil.cc) |  |
| Deform Curves on Surface | `GeometryNodeDeformCurvesOnSurface` | ❌ Missing | — | [`node_geo_deform_curves_on_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_deform_curves_on_surface.cc) |  |
| Fill Curve | `GeometryNodeFillCurve` | ✅ Supported | 0/3 | [`node_geo_curve_fill.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_fill.cc) |  |
| Fillet Curve | `GeometryNodeFilletCurve` | ✅ Supported | 1/2 | [`node_geo_curve_fillet.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_fillet.cc) |  |
| Interpolate Curves | `GeometryNodeInterpolateCurves` | ❌ Missing | 0/5 | [`node_geo_interpolate_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_interpolate_curves.cc) |  |
| Resample Curve | `GeometryNodeResampleCurve` | 🟡 Partial | 1/9 | [`node_geo_curve_resample.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_resample.cc) | Count, Length and Evaluated modes with per-spline fields. Mode must be literal. |
| Reverse Curve | `GeometryNodeReverseCurve` | ✅ Supported | — | [`node_geo_curve_reverse.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_reverse.cc) |  |
| Subdivide Curve | `GeometryNodeSubdivideCurve` | ✅ Supported | 0/2 | [`node_geo_curve_subdivide.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_subdivide.cc) |  |
| Trim Curve | `GeometryNodeTrimCurve` | ✅ Supported | 1/2 | [`node_geo_curve_trim.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_trim.cc) |  |

### Curve/Primitives (8/8 applicable: 7 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Arc | `GeometryNodeCurveArc` | ✅ Supported | 1/2 | [`node_geo_curve_primitive_arc.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_arc.cc) |  |
| Bézier Segment | `GeometryNodeCurvePrimitiveBezierSegment` | ✅ Supported | 2/4 | [`node_geo_curve_primitive_bezier_segment.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_bezier_segment.cc) |  |
| Curve Circle | `GeometryNodeCurvePrimitiveCircle` | ✅ Supported | 1/25 | [`node_geo_curve_primitive_circle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_circle.cc) |  |
| Curve Line | `GeometryNodeCurvePrimitiveLine` | ✅ Supported | 2/17 | [`node_geo_curve_primitive_line.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_line.cc) |  |
| Quadratic Bézier | `GeometryNodeCurveQuadraticBezier` | ✅ Supported | 0/1 | [`node_geo_curve_primitive_quadratic_bezier.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_quadratic_bezier.cc) |  |
| Quadrilateral | `GeometryNodeCurvePrimitiveQuadrilateral` | ✅ Supported | 3/8 | [`node_geo_curve_primitive_quadrilateral.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_quadrilateral.cc) |  |
| Spiral | `GeometryNodeCurveSpiral` | 🟡 Partial | 2/6 | [`node_geo_curve_primitive_spiral.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_spiral.cc) | `Reverse` input must be literal (unlinked). |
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
| Sample Curve | `GeometryNodeSampleCurve` | 🟡 Partial | — | [`node_geo_curve_sample.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_sample.cc) | Rotation and matrix `Value` types rejected; colors drop alpha. |

### Curve/Topology (2/3 applicable: 2 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve of Point | `GeometryNodeCurveOfPoint` | ✅ Supported | 0/1 | [`node_geo_curve_topology_curve_of_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_topology_curve_of_point.cc) |  |
| Offset Point in Curve | `GeometryNodeOffsetPointInCurve` | ✅ Supported | 0/1 | [`node_geo_offset_point_in_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_offset_point_in_curve.cc) |  |
| Points of Curve | `GeometryNodePointsOfCurve` | ❌ Missing | 0/1 | [`node_geo_curve_topology_points_of_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_topology_points_of_curve.cc) |  |

### Curve/Write (5/10 applicable: 5 supported, 0 partial, 5 missing)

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
| Set Spline Type | `GeometryNodeCurveSplineType` | ✅ Supported | 2/10 | [`node_geo_curve_spline_type.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_spline_type.cc) |  |

### Geometry (2/2 applicable: 2 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Geometry to Instance | `GeometryNodeGeometryToInstance` | ✅ Supported | 2/12 | [`node_geo_geometry_to_instance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_geometry_to_instance.cc) |  |
| Join Geometry | `GeometryNodeJoinGeometry` | ✅ Supported | 16/76 | [`node_geo_join_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_geometry.cc) |  |

### Geometry/Material (5/5 applicable: 2 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Material Index | `GeometryNodeInputMaterialIndex` | ✅ Supported | — | [`node_geo_input_material_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_material_index.cc) |  |
| Material Selection | `GeometryNodeMaterialSelection` | 🟡 Partial | 0/2 | [`node_geo_material_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_material_selection.cc) | `Material` must be an unlinked value. |
| Replace Material | `GeometryNodeReplaceMaterial` | 🟡 Partial | — | [`node_geo_material_replace.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_material_replace.cc) | `Old`/`New` must be unlinked material values. |
| Set Material | `GeometryNodeSetMaterial` | 🟡 Partial | 0/8 | [`node_geo_set_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_material.cc) | Uses literal `Material` socket default only (linked material input unsupported). |
| Set Material Index | `GeometryNodeSetMaterialIndex` | ✅ Supported | — | [`node_geo_set_material_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_material_index.cc) |  |

### Geometry/Operations (9/13 applicable: 3 supported, 6 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bake | `GeometryNodeBake` | ❌ Missing | 0/3 | [`node_geo_bake.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bake.cc) |  |
| Bounding Box | `GeometryNodeBoundBox` | 🟡 Partial | 1/4 | [`node_geo_bounding_box.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bounding_box.cc) | Realized geometry and editable instances. Driven packed meshes cannot be converted to boxes. |
| Convex Hull | `GeometryNodeConvexHull` | ❌ Missing | 0/2 | [`node_geo_convex_hull.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_convex_hull.cc) |  |
| Delete Geometry | `GeometryNodeDeleteGeometry` | 🟡 Partial | 0/10 | [`node_geo_delete_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_delete_geometry.cc) | No Grease Pencil `LAYER` domain. |
| Duplicate Elements | `GeometryNodeDuplicateElements` | 🟡 Partial | 0/10 | [`node_geo_duplicate_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_duplicate_elements.cc) | Supports `POINT`, `EDGE`, `FACE`, `SPLINE`/`CURVE`, `INSTANCE`; no Grease Pencil `LAYER` domain. |
| Get Geometry Component | `GeometryNodeGetGeometryComponent` | ❌ Missing | — | [`node_geo_get_geometry_component.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_geometry_component.cc) |  |
| Merge by Distance | `GeometryNodeMergeByDistance` | ✅ Supported | 0/5 | [`node_geo_merge_by_distance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_by_distance.cc) |  |
| Merge Points | `GeometryNodeMergePoints` | ✅ Supported | 0/2 | [`node_geo_merge_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_points.cc) |  |
| Separate Components | `GeometryNodeSeparateComponents` | 🟡 Partial | 1/5 | [`node_geo_separate_components.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_components.cc) | `Mesh`, `Point Cloud`, `Curve`, `Instances` only; `Grease Pencil` and `Volume` rejected. |
| Separate Geometry | `GeometryNodeSeparateGeometry` | 🟡 Partial | 0/2 | [`node_geo_separate_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_geometry.cc) | No Grease Pencil `LAYER` domain. |
| Sort Elements | `GeometryNodeSortElements` | 🟡 Partial | 1/2 | [`node_geo_sort_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sort_elements.cc) | Point, edge, face, curve and instance domains only. |
| Split to Instances | `GeometryNodeSplitToInstances` | ❌ Missing | 0/1 | [`node_geo_split_to_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_split_to_instances.cc) |  |
| Transform Geometry | `GeometryNodeTransform` | ✅ Supported | 8/41 | [`node_geo_transform_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_transform_geometry.cc) |  |

### Geometry/Read (7/7 applicable: 5 supported, 2 partial, 0 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Active Element | `GeometryNodeToolActiveElement` | ⚪ N/A | — | [`node_geo_tool_active_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_active_element.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Get Geometry Bundle | `GeometryNodeGetGeometryBundle` | ✅ Supported | 0/1 | [`node_geo_get_geometry_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_geometry_bundle.cc) |  |
| ID | `GeometryNodeInputID` | ✅ Supported | — | [`node_geo_input_id.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_id.cc) |  |
| Index | `GeometryNodeInputIndex` | ✅ Supported | 9/45 | [`node_geo_input_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_index.cc) |  |
| Named Attribute | `GeometryNodeInputNamedAttribute` | 🟡 Partial | 4/121 | [`node_geo_input_named_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_named_attribute.cc) | `Name` must be constant; colors drop alpha; `INT8` and 2D integer types read as Float. |
| Normal | `GeometryNodeInputNormal` | 🟡 Partial | 0/10 | [`node_geo_input_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_normal.cc) | `Normal` output only (`True Normal` mapped to the same smoothed `FieldNormal`). |
| Position | `GeometryNodeInputPosition` | ✅ Supported | 10/37 | [`node_geo_input_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_position.cc) |  |
| Radius | `GeometryNodeInputRadius` | ✅ Supported | 1/3 | [`node_geo_input_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_radius.cc) |  |
| Selection | `GeometryNodeToolSelection` | ⚪ N/A | — | [`node_geo_tool_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_selection.cc) | Operator/tool-mode node; unavailable in modifiers. |

### Geometry/Sample (3/5 applicable: 1 supported, 2 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Geometry Proximity | `GeometryNodeProximity` | ❌ Missing | 0/1 | [`node_geo_proximity.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_proximity.cc) |  |
| Index of Nearest | `GeometryNodeIndexOfNearest` | 🟡 Partial | 0/1 | [`node_geo_index_of_nearest.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_index_of_nearest.cc) | Interpreter only: generated code returns zero/false. |
| Raycast | `GeometryNodeRaycast` | ❌ Missing | 1/3 | [`node_geo_raycast.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_raycast.cc) |  |
| Sample Index | `GeometryNodeSampleIndex` | 🟡 Partial | 0/2 | [`node_geo_sample_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_index.cc) | No Grease Pencil `LAYER` domain; colors drop alpha. |
| Sample Nearest | `GeometryNodeSampleNearest` | ✅ Supported | 0/1 | [`node_geo_sample_nearest.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_nearest.cc) |  |

### Geometry/Write (3/4 applicable: 2 supported, 1 partial, 1 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Geometry Bundle | `GeometryNodeSetGeometryBundle` | ✅ Supported | 0/1 | [`node_geo_set_geometry_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_geometry_bundle.cc) |  |
| Set Geometry Name | `GeometryNodeSetGeometryName` | ❌ Missing | — | [`node_geo_set_geometry_name.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_geometry_name.cc) |  |
| Set ID | `GeometryNodeSetID` | ✅ Supported | 0/2 | [`node_geo_set_id.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_id.cc) |  |
| Set Position | `GeometryNodeSetPosition` | 🟡 Partial | 14/61 | [`node_geo_set_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_position.cc) | Instances are not moved; the edit applies to inline instance geometry. |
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
| Group | `GeometryNodeGroup` | ✅ Supported | 4/26 | [`node_geo_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_common.cc) |  |

### Input/Constant (11/14 applicable: 10 supported, 1 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Boolean | `FunctionNodeInputBool` | ✅ Supported | 0/1 | [`node_fn_input_bool.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_bool.cc) |  |
| Collection | `GeometryNodeInputCollection` | ✅ Supported | — | [`node_geo_input_collection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_collection.cc) |  |
| Color | `FunctionNodeInputColor` | 🟡 Partial | — | [`node_fn_input_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_color.cc) | RGB only. Alpha is not represented in geometry fields. |
| Font | `GeometryNodeInputFont` | ❌ Missing | — | [`node_geo_input_font.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_font.cc) |  |
| Image | `GeometryNodeInputImage` | ❌ Missing | — | [`node_geo_image.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image.cc) |  |
| Integer | `FunctionNodeInputInt` | ✅ Supported | 1/5 | [`node_fn_input_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int.cc) |  |
| Integer Vector | `FunctionNodeInputIntVector` | ✅ Supported | — | [`node_fn_input_int_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int_vector.cc) |  |
| Material | `GeometryNodeInputMaterial` | ❌ Missing | — | [`node_geo_input_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_material.cc) |  |
| Menu | `FunctionNodeInputMenu` | ✅ Supported | — | [`node_fn_input_menu.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_menu.cc) |  |
| Object | `GeometryNodeInputObject` | ✅ Supported | — | [`node_geo_input_object.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_object.cc) |  |
| Rotation | `FunctionNodeInputRotation` | ✅ Supported | — | [`node_fn_input_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_rotation.cc) |  |
| String | `FunctionNodeInputString` | ✅ Supported | 5/8 | [`node_fn_input_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_string.cc) |  |
| Value | `ShaderNodeValue` | ✅ Supported | 2/84 | [`node_shader_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_value.cc) |  |
| Vector | `FunctionNodeInputVector` | ✅ Supported | 2/9 | [`node_fn_input_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_vector.cc) |  |

### Input/Gizmo (0/0 applicable: 0 supported, 0 partial, 0 missing, 3 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Dial Gizmo | `GeometryNodeGizmoDial` | ⚪ N/A | — | [`node_geo_gizmo_dial.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_dial.cc) | Blender viewport editing gizmo. |
| Linear Gizmo | `GeometryNodeGizmoLinear` | ⚪ N/A | — | [`node_geo_gizmo_linear.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_linear.cc) | Blender viewport editing gizmo. |
| Transform Gizmo | `GeometryNodeGizmoTransform` | ⚪ N/A | — | [`node_geo_gizmo_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_transform.cc) | Blender viewport editing gizmo. |

### Input/Group (1/1 applicable: 1 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group Input | `NodeGroupInput` | ✅ Supported | 46/303 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Input/Import (5/6 applicable: 0 supported, 5 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Import CSV | `GeometryNodeImportCSV` | 🟡 Partial | 4/4 | [`node_geo_import_csv.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_csv.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. Columns are Int or Float only. |
| Import OBJ | `GeometryNodeImportOBJ` | 🟡 Partial | 0/1 | [`node_geo_import_obj.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_obj.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. Drops `vn` normals, `l` edges and material definitions (`usemtl` only sets the slot index). |
| Import PLY | `GeometryNodeImportPLY` | 🟡 Partial | 1/1 | [`node_geo_import_ply.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_ply.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. Only positions, faces and vertex UVs are kept. |
| Import STL | `GeometryNodeImportSTL` | 🟡 Partial | 1/1 | [`node_geo_import_stl.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_stl.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. |
| Import Text | `GeometryNodeImportText` | 🟡 Partial | — | [`node_geo_import_text.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_text.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. |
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
| Object Info | `GeometryNodeObjectInfo` | 🟡 Partial | 4/38 | [`node_geo_object_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_object_info.cc) | `Geometry` output only (no `Transform`/`Location`/`Rotation`/`Scale`), `As Instance=false` only, exported mesh/curve objects only. |
| Scene Time | `GeometryNodeInputSceneTime` | ✅ Supported | 0/3 | [`node_geo_input_scene_time.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_scene_time.cc) |  |
| Self Object | `GeometryNodeSelfObject` | ❌ Missing | — | [`node_geo_self_object.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_self_object.cc) |  |
| Viewport Transform | `GeometryNodeViewportTransform` | ❌ Missing | — | [`node_geo_viewport_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_viewport_transform.cc) |  |

### Instances (8/12 applicable: 3 supported, 5 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Instance Bounds | `GeometryNodeInputInstanceBounds` | ❌ Missing | — | [`node_geo_input_instance_bounds.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_bounds.cc) |  |
| Instance on Points | `GeometryNodeInstanceOnPoints` | 🟡 Partial | 4/28 | [`node_geo_instance_on_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_instance_on_points.cc) | `Pick Instance` must be literal (unlinked). |
| Instance Reference | `GeometryNodeInputInstanceReference` | ❌ Missing | — | [`node_geo_input_instance_reference.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_reference.cc) |  |
| Instance Rotation | `GeometryNodeInputInstanceRotation` | ✅ Supported | 0/1 | [`node_geo_input_instance_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_rotation.cc) |  |
| Instance Scale | `GeometryNodeInputInstanceScale` | ✅ Supported | 0/1 | [`node_geo_input_instance_scale.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_scale.cc) |  |
| Instance Transform | `GeometryNodeInstanceTransform` | ❌ Missing | — | [`node_geo_input_instance_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_transform.cc) |  |
| Instances to Points | `GeometryNodeInstancesToPoints` | ✅ Supported | 0/1 | [`node_geo_instances_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_instances_to_points.cc) |  |
| Realize Instances | `GeometryNodeRealizeInstances` | 🟡 Partial | 7/61 | [`node_geo_realize_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_realize_instances.cc) | Supports `Selection`, `Realize All`, `Depth`; rejects `Preserve Normals=true`, driven meshes, or missing exported source meshes. |
| Rotate Instances | `GeometryNodeRotateInstances` | 🟡 Partial | 0/2 | [`node_geo_rotate_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_rotate_instances.cc) | Requires literal `Pivot Point=(0,0,0)` and `Local Space=true`. |
| Scale Instances | `GeometryNodeScaleInstances` | 🟡 Partial | 0/2 | [`node_geo_scale_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_scale_instances.cc) | Requires literal `Center=(0,0,0)` and `Local Space=true`. |
| Set Instance Transform | `GeometryNodeSetInstanceTransform` | ❌ Missing | 0/1 | [`node_geo_set_instance_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_instance_transform.cc) |  |
| Translate Instances | `GeometryNodeTranslateInstances` | 🟡 Partial | 0/5 | [`node_geo_translate_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_translate_instances.cc) | `Local Space` must be literal (unlinked). |

### Layout (1/1 applicable: 1 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Frame | `NodeFrame` | ⚪ N/A | 3/13 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Visual layout frame; no semantic effect. |
| Reroute | `NodeReroute` | ✅ Supported | 2/25 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Mesh/Operations (10/17 applicable: 6 supported, 4 partial, 7 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Dual Mesh | `GeometryNodeDualMesh` | ✅ Supported | 1/8 | [`node_geo_dual_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_dual_mesh.cc) |  |
| Edge Paths to Curves | `GeometryNodeEdgePathsToCurves` | ❌ Missing | 0/1 | [`node_geo_edge_paths_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_paths_to_curves.cc) |  |
| Edge Paths to Selection | `GeometryNodeEdgePathsToSelection` | ❌ Missing | 0/1 | [`node_geo_edge_paths_to_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_paths_to_selection.cc) |  |
| Extrude Mesh | `GeometryNodeExtrudeMesh` | ✅ Supported | 6/42 | [`node_geo_extrude_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_extrude_mesh.cc) |  |
| Flip Faces | `GeometryNodeFlipFaces` | ✅ Supported | 0/2 | [`node_geo_flip_faces.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_flip_faces.cc) |  |
| Mesh Bevel | `GeometryNodeMeshBevel` | ❌ Missing | 0/78 | [`node_geo_mesh_bevel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_bevel.cc) |  |
| Mesh Boolean | `GeometryNodeMeshBoolean` | ❌ Missing | 0/3 | [`node_geo_boolean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_boolean.cc) |  |
| Mesh to Curve | `GeometryNodeMeshToCurve` | ✅ Supported | 0/13 | [`node_geo_mesh_to_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_curve.cc) |  |
| Mesh to Density Grid | `GeometryNodeMeshToDensityGrid` | ❌ Missing | 0/1 | [`node_geo_mesh_to_density_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_density_grid.cc) |  |
| Mesh to Points | `GeometryNodeMeshToPoints` | 🟡 Partial | 2/6 | [`node_geo_mesh_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_points.cc) | All four source domains. Some cross-domain attribute transfers are omitted. |
| Mesh to SDF Grid | `GeometryNodeMeshToSDFGrid` | ❌ Missing | 0/3 | [`node_geo_mesh_to_sdf_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_sdf_grid.cc) |  |
| Mesh to Volume | `GeometryNodeMeshToVolume` | ❌ Missing | 0/1 | [`node_geo_mesh_to_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_volume.cc) |  |
| Scale Elements | `GeometryNodeScaleElements` | 🟡 Partial | 0/2 | [`node_geo_scale_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_scale_elements.cc) | `domain=FACE`, `scale_mode=UNIFORM`, and literal `Center=(0,0,0)` only (`EDGE`, `SINGLE_AXIS`, non-origin center rejected). |
| Split Edges | `GeometryNodeSplitEdges` | 🟡 Partial | 0/12 | [`node_geo_edge_split.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_split.cc) | Interpreter only: generated code returns empty geometry. |
| Subdivide Mesh | `GeometryNodeSubdivideMesh` | ✅ Supported | 0/5 | [`node_geo_mesh_subdivide.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_subdivide.cc) |  |
| Subdivision Surface | `GeometryNodeSubdivisionSurface` | ✅ Supported | 1/6 | [`node_geo_subdivision_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_subdivision_surface.cc) |  |
| Triangulate | `GeometryNodeTriangulate` | 🟡 Partial | 1/9 | [`node_geo_triangulate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_triangulate.cc) | `Quad Method` and `N-gon Method` must be literal (unlinked). |

### Mesh/Primitives (8/8 applicable: 7 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cone | `GeometryNodeMeshCone` | ✅ Supported | 1/6 | [`node_geo_mesh_primitive_cone.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cone.cc) |  |
| Cube | `GeometryNodeMeshCube` | ✅ Supported | 10/27 | [`node_geo_mesh_primitive_cube.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cube.cc) |  |
| Cylinder | `GeometryNodeMeshCylinder` | ✅ Supported | 6/19 | [`node_geo_mesh_primitive_cylinder.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cylinder.cc) |  |
| Grid | `GeometryNodeMeshGrid` | ✅ Supported | 9/33 | [`node_geo_mesh_primitive_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_grid.cc) |  |
| Ico Sphere | `GeometryNodeMeshIcoSphere` | ✅ Supported | 4/11 | [`node_geo_mesh_primitive_ico_sphere.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_ico_sphere.cc) |  |
| Mesh Circle | `GeometryNodeMeshCircle` | ✅ Supported | 2/5 | [`node_geo_mesh_primitive_circle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_circle.cc) |  |
| Mesh Line | `GeometryNodeMeshLine` | 🟡 Partial | 4/15 | [`node_geo_mesh_primitive_line.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_line.cc) | `OFFSET` and `END_POINTS` modes supported; ignores `count_mode=RESOLUTION`. |
| UV Sphere | `GeometryNodeMeshUVSphere` | ✅ Supported | 1/5 | [`node_geo_mesh_primitive_uv_sphere.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_uv_sphere.cc) |  |

### Mesh/Read (12/14 applicable: 12 supported, 0 partial, 2 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cluster by Connected | `GeometryNodeClusterByConnected` | ❌ Missing | 0/1 | [`node_geo_cluster_by_connected.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cluster_by_connected.cc) |  |
| Edge Angle | `GeometryNodeInputMeshEdgeAngle` | ✅ Supported | 0/3 | [`node_geo_input_mesh_edge_angle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_angle.cc) |  |
| Edge Neighbors | `GeometryNodeInputMeshEdgeNeighbors` | ✅ Supported | 0/1 | [`node_geo_input_mesh_edge_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_neighbors.cc) |  |
| Edge Vertices | `GeometryNodeInputMeshEdgeVertices` | ✅ Supported | 0/2 | [`node_geo_input_mesh_edge_vertices.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_vertices.cc) |  |
| Edges to Face Groups | `GeometryNodeEdgesToFaceGroups` | ✅ Supported | 0/1 | [`node_geo_edges_to_face_groups.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edges_to_face_groups.cc) |  |
| Face Area | `GeometryNodeInputMeshFaceArea` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_area.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_area.cc) |  |
| Face Group Boundaries | `GeometryNodeMeshFaceSetBoundaries` | ✅ Supported | 0/1 | [`node_geo_mesh_face_group_boundaries.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_face_group_boundaries.cc) |  |
| Face Neighbors | `GeometryNodeInputMeshFaceNeighbors` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_neighbors.cc) |  |
| Face Set | `GeometryNodeToolFaceSet` | ⚪ N/A | — | [`node_geo_tool_face_set.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_face_set.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Is Edge Smooth | `GeometryNodeInputEdgeSmooth` | ✅ Supported | — | [`node_geo_input_edge_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_edge_smooth.cc) |  |
| Is Face Planar | `GeometryNodeInputMeshFaceIsPlanar` | ✅ Supported | 0/1 | [`node_geo_input_mesh_face_is_planar.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_is_planar.cc) |  |
| Is Face Smooth | `GeometryNodeInputShadeSmooth` | ✅ Supported | 1/10 | [`node_geo_input_face_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_face_smooth.cc) |  |
| Mesh Island | `GeometryNodeInputMeshIsland` | ✅ Supported | 0/1 | [`node_geo_input_mesh_island.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_island.cc) |  |
| Shortest Edge Paths | `GeometryNodeInputShortestEdgePaths` | ❌ Missing | 0/1 | [`node_geo_input_shortest_edge_paths.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_shortest_edge_paths.cc) |  |
| Vertex Neighbors | `GeometryNodeInputMeshVertexNeighbors` | ✅ Supported | 0/1 | [`node_geo_input_mesh_vertex_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_vertex_neighbors.cc) |  |

### Mesh/Sample (0/2 applicable: 0 supported, 0 partial, 2 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Nearest Surface | `GeometryNodeSampleNearestSurface` | ❌ Missing | 0/1 | [`node_geo_sample_nearest_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_nearest_surface.cc) |  |
| Sample UV Surface | `GeometryNodeSampleUVSurface` | ❌ Missing | 0/2 | [`node_geo_sample_uv_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_uv_surface.cc) |  |

### Mesh/Topology (8/8 applicable: 8 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Corners of Edge | `GeometryNodeCornersOfEdge` | ✅ Supported | — | [`node_geo_mesh_topology_corners_of_edge.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_edge.cc) |  |
| Corners of Face | `GeometryNodeCornersOfFace` | ✅ Supported | 0/1 | [`node_geo_mesh_topology_corners_of_face.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_face.cc) |  |
| Corners of Vertex | `GeometryNodeCornersOfVertex` | ✅ Supported | 0/1 | [`node_geo_mesh_topology_corners_of_vertex.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_vertex.cc) |  |
| Edges of Corner | `GeometryNodeEdgesOfCorner` | ✅ Supported | 0/1 | [`node_geo_mesh_topology_edges_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_edges_of_corner.cc) |  |
| Edges of Vertex | `GeometryNodeEdgesOfVertex` | ✅ Supported | 0/1 | [`node_geo_mesh_topology_edges_of_vertex.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_edges_of_vertex.cc) |  |
| Face of Corner | `GeometryNodeFaceOfCorner` | ✅ Supported | 0/1 | [`node_geo_mesh_topology_face_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_face_of_corner.cc) |  |
| Offset Corner in Face | `GeometryNodeOffsetCornerInFace` | ✅ Supported | 0/2 | [`node_geo_mesh_topology_offset_corner_in_face.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_offset_corner_in_face.cc) |  |
| Vertex of Corner | `GeometryNodeVertexOfCorner` | ✅ Supported | 0/1 | [`node_geo_mesh_topology_vertex_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_vertex_of_corner.cc) |  |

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
| Set Shade Smooth | `GeometryNodeSetShadeSmooth` | 🟡 Partial | 1/11 | [`node_geo_set_shade_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_shade_smooth.cc) | `domain=FACE` only (`EDGE` rejected). |

### Output (1/2 applicable: 1 supported, 0 partial, 1 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Enable Output | `NodeEnableOutput` | ❌ Missing | 1/1 | [`node_geo_enable_output.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_enable_output.cc) |  |
| Group Output | `NodeGroupOutput` | ✅ Supported | 76/379 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |
| Viewer | `GeometryNodeViewer` | ⚪ N/A | 2/6 | [`node_geo_viewer.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_viewer.cc) | Blender viewport / spreadsheet inspection node. |
| Warning | `GeometryNodeWarning` | ⚪ N/A | 0/1 | [`node_geo_warning.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_warning.cc) | Blender editor diagnostic node. |

### Point (5/9 applicable: 4 supported, 1 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Distribute Points in Grid | `GeometryNodeDistributePointsInGrid` | ❌ Missing | — | [`node_geo_distribute_points_in_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_in_grid.cc) |  |
| Distribute Points in Volume | `GeometryNodeDistributePointsInVolume` | ❌ Missing | 0/1 | [`node_geo_distribute_points_in_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_in_volume.cc) |  |
| Distribute Points on Faces | `GeometryNodeDistributePointsOnFaces` | 🟡 Partial | 0/11 | [`node_geo_distribute_points_on_faces.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_on_faces.cc) | `RANDOM` and `POISSON` supported, but `POISSON` requires literal `Density Factor = 1.0`. |
| Points | `GeometryNodePoints` | ✅ Supported | 5/22 | [`node_geo_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points.cc) |  |
| Points to Curves | `GeometryNodePointsToCurves` | ✅ Supported | 1/1 | [`node_geo_points_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_curves.cc) |  |
| Points to SDF Grid | `GeometryNodePointsToSDFGrid` | ❌ Missing | 0/1 | [`node_geo_points_to_sdf_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_sdf_grid.cc) |  |
| Points to Vertices | `GeometryNodePointsToVertices` | ✅ Supported | 11/32 | [`node_geo_points_to_vertices.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_vertices.cc) |  |
| Points to Volume | `GeometryNodePointsToVolume` | ❌ Missing | — | [`node_geo_points_to_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_volume.cc) |  |
| Set Point Radius | `GeometryNodeSetPointRadius` | ✅ Supported | 1/2 | [`node_geo_set_point_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_point_radius.cc) |  |

### Simulation (2/3 applicable: 0 supported, 2 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Simulation Input | `GeometryNodeSimulationInput` | 🟡 Partial | 3/8 | [`node_geo_simulation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_simulation.cc) | No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps. |
| Simulation Output | `GeometryNodeSimulationOutput` | 🟡 Partial | 3/8 | [`node_geo_simulation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_simulation.cc) | No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps. |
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
| Voronoi Texture | `ShaderNodeTexVoronoi` | 🟡 Partial | 1/5 | [`node_shader_tex_voronoi.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_voronoi.cc) | 3D Euclidean F1 distance only (`Scale`, `Randomness`; ignores dimensions, `F2`/`SMOOTH_F1`/`DISTANCE_TO_EDGE`/`N_SPHERE_RADIUS`, metrics, fractal detail, `Color`/`Position`/`Radius` outputs). |
| Wave Texture | `ShaderNodeTexWave` | 🟡 Partial | — | [`node_shader_tex_wave.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_wave.cc) | `BANDS`/`RINGS` and `SIN`/`SAW`/`TRI` only; ignores direction, `Detail Scale`, `Detail Roughness`, `Phase Offset`. |
| White Noise Texture | `ShaderNodeTexWhiteNoise` | 🟡 Partial | 0/3 | [`node_shader_tex_white_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_white_noise.cc) | 3D scalar hash only (ignores 1D/2D/4D `noise_dimensions`, `W` input, and `Color` output). |

### Utilities (4/4 applicable: 0 supported, 4 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Implicit Conversion | `NodeImplicitConversion` | ⚪ N/A | — | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Internal conversion inserted by Blender for socket links. |
| Index Switch | `GeometryNodeIndexSwitch` | 🟡 Partial | 0/7 | [`node_geo_index_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_index_switch.cc) | `MATERIAL`, `IMAGE` and `FONT` values are unsupported. |
| Menu Switch | `GeometryNodeMenuSwitch` | 🟡 Partial | 2/7 | [`node_geo_menu_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_menu_switch.cc) | A runtime menu selection does not support `STRING`, `MATERIAL`, `IMAGE`, `FONT`, `BUNDLE` or `CLOSURE` values. |
| Random Value | `FunctionNodeRandomValue` | 🟡 Partial | 1/55 | [`node_fn_random_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_random_value.cc) | `FLOAT`, `INT`, `BOOLEAN`, `FLOAT_VECTOR` only. |
| Switch | `GeometryNodeSwitch` | 🟡 Partial | 2/34 | [`node_geo_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_switch.cc) | `MATERIAL`, `IMAGE` and `FONT` values are unsupported. |

### Utilities/Bundle (6/6 applicable: 5 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Bundle | `NodeCombineBundle` | ✅ Supported | 1/4 | [`node_geo_combine_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_combine_bundle.cc) |  |
| Get Bundle Item | `NodeGetBundleItem` | ✅ Supported | 2/2 | [`node_geo_get_bundle_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_bundle_item.cc) |  |
| Get Nested Bundle Paths | `NodeGetNestedBundlePaths` | 🟡 Partial | — | [`node_geo_get_nested_bundle_paths.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_nested_bundle_paths.cc) | `Bundle Type` mode yields an empty list; the generated `Data Type` filter cannot match Object, Collection, Material, Image or Menu. |
| Join Bundle | `NodeJoinBundle` | ✅ Supported | 0/1 | [`node_geo_join_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_bundle.cc) |  |
| Separate Bundle | `NodeSeparateBundle` | ✅ Supported | 1/4 | [`node_geo_separate_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_bundle.cc) |  |
| Store Bundle Item | `NodeStoreBundleItem` | ✅ Supported | 1/1 | [`node_geo_store_bundle_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_bundle_item.cc) |  |

### Utilities/Closure (3/3 applicable: 2 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure Input | `NodeClosureInput` | ✅ Supported | 4/12 | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Closure Output | `NodeClosureOutput` | ✅ Supported | 4/12 | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Evaluate Closure | `NodeEvaluateClosure` | 🟡 Partial | 5/11 | [`node_geo_evaluate_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_closure.cc) | Closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else matching inputs pass through; recursion stops after 3 levels. |

### Utilities/Deprecated (3/3 applicable: 2 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Align Euler to Vector | `FunctionNodeAlignEulerToVector` | ✅ Supported | 0/2 | [`node_fn_align_euler_to_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_align_euler_to_vector.cc) |  |
| Mix (Legacy) | `ShaderNodeMixRGB` | 🟡 Partial | — | [`node_shader_mix_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_rgb.cc) | All 19 RGB modes. Geometry colors do not carry alpha. |
| Rotate Euler | `FunctionNodeRotateEuler` | ✅ Supported | — | [`node_fn_rotate_euler.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_euler.cc) |  |

### Utilities/Field (6/7 applicable: 4 supported, 2 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Accumulate Field | `GeometryNodeAccumulateField` | ✅ Supported | 1/1 | [`node_geo_accumulate_field.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_accumulate_field.cc) |  |
| Cluster by Distance | `GeometryNodeClusterByDistance` | ❌ Missing | 0/2 | [`node_geo_cluster_by_distance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cluster_by_distance.cc) |  |
| Evaluate at Index | `GeometryNodeFieldAtIndex` | 🟡 Partial | 0/2 | [`node_geo_evaluate_at_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_at_index.cc) | Interpreter only: generated code returns zero. |
| Evaluate on Domain | `GeometryNodeFieldOnDomain` | 🟡 Partial | 0/2 | [`node_geo_evaluate_on_domain.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_on_domain.cc) | `QUATERNION` data type is reduced to Float. |
| Field Average | `GeometryNodeFieldAverage` | ✅ Supported | — | [`node_geo_field_average.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_average.cc) |  |
| Field Min & Max | `GeometryNodeFieldMinAndMax` | ✅ Supported | — | [`node_geo_field_min_and_max.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_min_and_max.cc) |  |
| Field Variance | `GeometryNodeFieldVariance` | ✅ Supported | — | [`node_geo_field_variance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_variance.cc) |  |

### Utilities/For Each Element Zone (2/2 applicable: 0 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| For Each Geometry Element Input | `GeometryNodeForeachGeometryElementInput` | 🟡 Partial | 3/11 | [`node_geo_foreach_geometry_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_foreach_geometry_element.cc) | Interpreter only: generated code emits empty outputs. |
| For Each Geometry Element Output | `GeometryNodeForeachGeometryElementOutput` | 🟡 Partial | 3/11 | [`node_geo_foreach_geometry_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_foreach_geometry_element.cc) | Interpreter only: generated code emits empty outputs. |

### Utilities/List (6/6 applicable: 5 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure to List | `GeometryNodeClosureToList` | 🟡 Partial | 0/2 | [`node_geo_closure_to_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure_to_list.cc) | Closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else the list is empty. |
| Field to List | `GeometryNodeFieldToList` | ✅ Supported | 0/8 | [`node_geo_field_to_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_to_list.cc) |  |
| Filter List | `GeometryNodeFilterList` | ✅ Supported | 0/1 | [`node_geo_filter_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_filter_list.cc) |  |
| Get List Item | `GeometryNodeListGetItem` | ✅ Supported | 0/9 | [`node_geo_list_get_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_list_get_item.cc) |  |
| List Length | `GeometryNodeListLength` | ✅ Supported | 0/3 | [`node_geo_list_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_list_length.cc) |  |
| Sort List | `GeometryNodeSortList` | ✅ Supported | 0/1 | [`node_geo_sort_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sort_list.cc) |  |

### Utilities/Math (10/10 applicable: 8 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bit Math | `FunctionNodeBitMath` | ✅ Supported | 0/1 | [`node_fn_bit_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_bit_math.cc) |  |
| Boolean Math | `FunctionNodeBooleanMath` | ✅ Supported | 3/7 | [`node_fn_boolean_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_boolean_math.cc) |  |
| Clamp | `ShaderNodeClamp` | ✅ Supported | 0/3 | [`node_shader_clamp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_clamp.cc) |  |
| Compare | `FunctionNodeCompare` | 🟡 Partial | 7/34 | [`node_fn_compare.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_compare.cc) | Strings must be constant and data-block operands must be literal. Geometry colors omit alpha. |
| Float Curve | `ShaderNodeFloatCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Float to Integer | `FunctionNodeFloatToInt` | ✅ Supported | 0/1 | [`node_fn_float_to_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_float_to_int.cc) |  |
| Hash Value | `FunctionNodeHashValue` | 🟡 Partial | — | [`node_fn_hash_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_hash_value.cc) | `STRING` input must be constant. |
| Integer Math | `FunctionNodeIntegerMath` | ✅ Supported | 1/8 | [`node_fn_integer_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_integer_math.cc) |  |
| Map Range | `ShaderNodeMapRange` | ✅ Supported | 0/7 | [`node_shader_map_range.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_map_range.cc) |  |
| Math | `ShaderNodeMath` | ✅ Supported | 13/51 | [`node_shader_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_math.cc) |  |

### Utilities/Matrix (12/12 applicable: 12 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Matrix | `FunctionNodeCombineMatrix` | ✅ Supported | 0/1 | [`node_fn_combine_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_matrix.cc) |  |
| Combine Transform | `FunctionNodeCombineTransform` | ✅ Supported | 0/6 | [`node_fn_combine_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_transform.cc) |  |
| Invert Matrix | `FunctionNodeInvertMatrix` | ✅ Supported | 0/2 | [`node_fn_invert_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_invert_matrix.cc) |  |
| Matrix Determinant | `FunctionNodeMatrixDeterminant` | ✅ Supported | — | [`node_fn_matrix_determinant.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_determinant.cc) |  |
| Matrix SVD | `FunctionNodeMatrixSVD` | ✅ Supported | 0/1 | [`node_fn_matrix_svd.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_svd.cc) |  |
| Multiply Matrices | `FunctionNodeMatrixMultiply` | ✅ Supported | 0/5 | [`node_fn_matrix_multiply.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_multiply.cc) |  |
| Project Point | `FunctionNodeProjectPoint` | ✅ Supported | — | [`node_fn_project_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_project_point.cc) |  |
| Separate Matrix | `FunctionNodeSeparateMatrix` | ✅ Supported | 0/1 | [`node_fn_separate_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_matrix.cc) |  |
| Separate Transform | `FunctionNodeSeparateTransform` | ✅ Supported | 0/1 | [`node_fn_separate_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_transform.cc) |  |
| Transform Direction | `FunctionNodeTransformDirection` | ✅ Supported | — | [`node_fn_transform_direction.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transform_direction.cc) |  |
| Transform Point | `FunctionNodeTransformPoint` | ✅ Supported | — | [`node_fn_transform_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transform_point.cc) |  |
| Transpose Matrix | `FunctionNodeTransposeMatrix` | ✅ Supported | 0/1 | [`node_fn_transpose_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transpose_matrix.cc) |  |

### Utilities/Repeat Zone (2/2 applicable: 0 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Repeat Input | `GeometryNodeRepeatInput` | 🟡 Partial | 7/18 | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Iterations are capped at 1024. |
| Repeat Output | `GeometryNodeRepeatOutput` | 🟡 Partial | 7/18 | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Iterations are capped at 1024. |

### Utilities/Rotation (11/11 applicable: 11 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Align Rotation to Vector | `FunctionNodeAlignRotationToVector` | ✅ Supported | 0/1 | [`node_fn_align_rotation_to_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_align_rotation_to_vector.cc) |  |
| Axes to Rotation | `FunctionNodeAxesToRotation` | ✅ Supported | — | [`node_fn_axes_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_axes_to_rotation.cc) |  |
| Axis Angle to Rotation | `FunctionNodeAxisAngleToRotation` | ✅ Supported | — | [`node_fn_axis_angle_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_axis_angle_to_rotation.cc) |  |
| Euler to Rotation | `FunctionNodeEulerToRotation` | ✅ Supported | — | [`node_fn_euler_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_euler_to_rotation.cc) |  |
| Invert Rotation | `FunctionNodeInvertRotation` | ✅ Supported | — | [`node_fn_invert_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_invert_rotation.cc) |  |
| Quaternion to Rotation | `FunctionNodeQuaternionToRotation` | ✅ Supported | — | [`node_fn_quaternion_to_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_quaternion_to_rotation.cc) |  |
| Rotate Rotation | `FunctionNodeRotateRotation` | ✅ Supported | — | [`node_fn_rotate_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_rotation.cc) |  |
| Rotate Vector | `FunctionNodeRotateVector` | ✅ Supported | 0/1 | [`node_fn_rotate_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_vector.cc) |  |
| Rotation to Axis Angle | `FunctionNodeRotationToAxisAngle` | ✅ Supported | — | [`node_fn_rotation_to_axis_angle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotation_to_axis_angle.cc) |  |
| Rotation to Euler | `FunctionNodeRotationToEuler` | ✅ Supported | — | [`node_fn_rotation_to_euler.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotation_to_euler.cc) |  |
| Rotation to Quaternion | `FunctionNodeRotationToQuaternion` | ✅ Supported | — | [`node_fn_rotation_to_quaternion.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotation_to_quaternion.cc) |  |

### Utilities/Sound (0/1 applicable: 0 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Sound Frequencies | `GeometryNodeSampleSoundFrequencies` | ❌ Missing | — | [`node_geo_sample_sound_frequencies.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_sound_frequencies.cc) |  |

### Utilities/Text (13/16 applicable: 1 supported, 12 partial, 3 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Find in String | `FunctionNodeFindInString` | 🟡 Partial | 1/2 | [`node_fn_find_in_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_find_in_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Format String | `FunctionNodeFormatString` | 🟡 Partial | 0/2 | [`node_fn_format_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_format_string.cc) | Runtime strings only; cannot feed constant-string sinks (read/remove attribute names, Compare, string queries). |
| Join Strings | `GeometryNodeStringJoin` | 🟡 Partial | 1/3 | [`node_geo_string_join.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_string_join.cc) | Runtime joins follow exporter link order rather than socket order, and cannot feed constant-string sinks. |
| Match String | `FunctionNodeMatchString` | 🟡 Partial | 0/1 | [`node_fn_match_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_match_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Replace String | `FunctionNodeReplaceString` | 🟡 Partial | — | [`node_fn_replace_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_replace_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Reverse String | `FunctionNodeReverseString` | 🟡 Partial | 1/1 | [`node_fn_reverse_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_reverse_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Set String Case | `FunctionNodeSetStringCase` | 🟡 Partial | 0/1 | [`node_fn_set_string_case.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_set_string_case.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Slice String | `FunctionNodeSliceString` | 🟡 Partial | 0/1 | [`node_fn_slice_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_slice_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Special Characters | `FunctionNodeInputSpecialCharacters` | 🟡 Partial | — | [`node_fn_input_special_characters.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_special_characters.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Split String | `FunctionNodeSplitString` | ❌ Missing | 0/1 | [`node_fn_split_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_split_string.cc) |  |
| String Length | `FunctionNodeStringLength` | 🟡 Partial | 0/1 | [`node_fn_string_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_string_length.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| String to Curves | `GeometryNodeStringToCurves` | ❌ Missing | 0/5 | [`node_geo_string_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_string_to_curves.cc) |  |
| String to Value | `FunctionNodeStringToValue` | ❌ Missing | 0/2 | [`node_fn_string_to_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_string_to_value.cc) |  |
| Tag Filter | `GeometryNodeTagFilter` | ✅ Supported | — | [`node_geo_tag_filter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tag_filter.cc) |  |
| Trim String | `FunctionNodeTrimString` | 🟡 Partial | 1/2 | [`node_fn_trim_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_trim_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Value to String | `FunctionNodeValueToString` | 🟡 Partial | 1/3 | [`node_fn_value_to_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_value_to_string.cc) | Runtime strings only; cannot feed constant-string sinks (read/remove attribute names, Compare, string queries). |

### Utilities/Vector (6/6 applicable: 6 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine XYZ | `ShaderNodeCombineXYZ` | ✅ Supported | 6/34 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Radial Tiling | `ShaderNodeRadialTiling` | ✅ Supported | 0/1 | [`node_shader_radial_tiling.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_radial_tiling.cc) |  |
| Separate XYZ | `ShaderNodeSeparateXYZ` | ✅ Supported | 6/22 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Vector Curves | `ShaderNodeVectorCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Vector Math | `ShaderNodeVectorMath` | ✅ Supported | 4/31 | [`node_shader_vector_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_math.cc) |  |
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

### Color (10/14 applicable: 9 supported, 1 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Blackbody | `ShaderNodeBlackbody` | ❌ Missing | 0/1 | [`node_shader_blackbody.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_blackbody.cc) |  |
| Brightness/Contrast | `ShaderNodeBrightContrast` | ✅ Supported | 1/2 | [`node_shader_brightness.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_brightness.cc) |  |
| Color Ramp | `ShaderNodeValToRGB` | 🟡 Partial | 1/1 | [`node_shader_color_ramp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_color_ramp.cc) | `Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only. |
| Combine Color | `ShaderNodeCombineColor` | ✅ Supported | 2/7 | [`node_shader_sepcomb_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_color.cc) |  |
| Gamma | `ShaderNodeGamma` | ✅ Supported | 1/2 | [`node_shader_gamma.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_gamma.cc) |  |
| Hue/Saturation/Value | `ShaderNodeHueSaturation` | ✅ Supported | 0/1 | [`node_shader_hueSatVal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_hueSatVal.cc) |  |
| Invert Color | `ShaderNodeInvert` | ✅ Supported | 1/2 | [`node_shader_invert.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_invert.cc) |  |
| Light Falloff | `ShaderNodeLightFalloff` | ❌ Missing | — | [`node_shader_light_falloff.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_light_falloff.cc) |  |
| Mix | `ShaderNodeMix` | ✅ Supported | 3/8 | [`node_shader_mix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix.cc) |  |
| RGB Curves | `ShaderNodeRGBCurve` | ✅ Supported | 7/7 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| RGB to BW | `ShaderNodeRGBToBW` | ✅ Supported | — | [`node_shader_rgb_to_bw.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_rgb_to_bw.cc) |  |
| Separate Color | `ShaderNodeSeparateColor` | ✅ Supported | 1/3 | [`node_shader_sepcomb_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_color.cc) |  |
| Shader to RGB | `ShaderNodeShaderToRGB` | ❌ Missing | — | [`node_shader_shader_to_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_shader_to_rgb.cc) |  |
| Wavelength | `ShaderNodeWavelength` | ❌ Missing | 0/1 | [`node_shader_wavelength.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_wavelength.cc) |  |

### Displacement (3/4 applicable: 0 supported, 3 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bump | `ShaderNodeBump` | 🟡 Partial | 5/7 | [`node_shader_bump.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bump.cc) | Supports `Strength`, `Distance`, `Height`, `Normal`, `invert`; ignores Blender 5.2 `Filter Width`. |
| Displacement | `ShaderNodeDisplacement` | 🟡 Partial | 12/17 | [`node_shader_displacement.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_displacement.cc) | Supports `Height`, `Midlevel`, `Scale`, and `OBJECT`/`WORLD` space; ignores custom `Normal` input socket. |
| Normal Map | `ShaderNodeNormalMap` | 🟡 Partial | 2/4 | [`node_shader_normal_map.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_normal_map.cc) | `space=TANGENT` on active UV map only (rejects non-tangent space or named UV map; ignores `convention`/`base`). |
| Vector Displacement | `ShaderNodeVectorDisplacement` | ❌ Missing | 0/2 | [`node_shader_vector_displacement.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_displacement.cc) |  |

### Group (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group | `ShaderNodeGroup` | ✅ Supported | 12/38 | [`node_shader_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_common.cc) |  |
| Group Input | `NodeGroupInput` | ✅ Supported | 5/8 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |
| Group Output | `NodeGroupOutput` | ✅ Supported | 12/38 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Input (9/20 applicable: 1 supported, 8 partial, 11 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Ambient Occlusion | `ShaderNodeAmbientOcclusion` | 🟡 Partial | 0/2 | [`node_shader_ambient_occlusion.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_ambient_occlusion.cc) | Static-baked only (requires exported `bbn_baked_ao` and undriven `Distance`/`Color`); sibling visibility only with `only_local=false` and a linked constant `Normal`. |
| Attribute | `ShaderNodeAttribute` | 🟡 Partial | 0/4 | [`node_shader_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_attribute.cc) | `attribute_type=GEOMETRY` only (`OBJECT`, `INSTANCER`, `VIEW_LAYER` rejected); `Fac` reads the first channel and `Alpha` the third. |
| Bevel | `ShaderNodeBevel` | ❌ Missing | 0/2 | [`node_shader_bevel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bevel.cc) |  |
| Camera Data | `ShaderNodeCameraData` | ❌ Missing | 0/2 | [`node_shader_camera.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_camera.cc) |  |
| Color Attribute | `ShaderNodeVertexColor` | 🟡 Partial | 1/1 | [`node_shader_vertex_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vertex_color.cc) | `Alpha` reads the third color channel; an empty layer name means `Col`, not the active color attribute. |
| Curves Info | `ShaderNodeHairInfo` | ❌ Missing | — | [`node_shader_hair_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_hair_info.cc) |  |
| Fresnel | `ShaderNodeFresnel` | 🟡 Partial | 1/1 | [`node_shader_fresnel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_fresnel.cc) | Ignores custom `Normal` input socket. |
| Geometry | `ShaderNodeNewGeometry` | 🟡 Partial | 1/6 | [`node_shader_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_geometry.cc) | `Normal`/`True Normal`/`Tangent` all map to `WorldNormal`; `Backfacing` supported; other outputs (`Incoming`, `Parametric`, `Pointiness`, `Random Per Island`) map to `WorldPosition`. |
| Layer Weight | `ShaderNodeLayerWeight` | 🟡 Partial | 1/1 | [`node_shader_layer_weight.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_layer_weight.cc) | Ignores custom `Normal` input socket. |
| Light Path | `ShaderNodeLightPath` | ❌ Missing | — | [`node_shader_light_path.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_light_path.cc) |  |
| Object Info | `ShaderNodeObjectInfo` | ❌ Missing | 0/1 | [`node_shader_object_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_object_info.cc) |  |
| Particle Info | `ShaderNodeParticleInfo` | ❌ Missing | — | [`node_shader_particle_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_particle_info.cc) |  |
| Point Info | `ShaderNodePointInfo` | ❌ Missing | — | [`node_shader_point_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_point_info.cc) |  |
| Raycast | `ShaderNodeRaycast` | ❌ Missing | — | [`node_shader_raycast.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_raycast.cc) |  |
| Scene Time | `GeometryNodeInputSceneTime` | ✅ Supported | 1/1 | [`node_geo_input_scene_time.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_scene_time.cc) |  |
| Tangent | `ShaderNodeTangent` | ❌ Missing | — | [`node_shader_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tangent.cc) |  |
| Texture Coordinate | `ShaderNodeTexCoord` | 🟡 Partial | 28/66 | [`node_shader_tex_coord.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_coord.cc) | `Generated` and `Object` map to object position (`Object` reference ignored), as does `Camera`; `Window` is zero; `Normal` is world space. |
| UV Along Stroke | `ShaderNodeUVAlongStroke` | ⚪ N/A | — | [`node_shader_uv_along_stroke.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_uv_along_stroke.cc) | Freestyle line-style input; outside surface-material profile. |
| UV Map | `ShaderNodeUVMap` | 🟡 Partial | 0/3 | [`node_shader_uvmap.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_uvmap.cc) | Always reads `Uv0` (ignores `uv_map` name). |
| Volume Info | `ShaderNodeVolumeInfo` | ❌ Missing | — | [`node_shader_volume_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_info.cc) |  |
| Wireframe | `ShaderNodeWireframe` | ❌ Missing | 0/4 | [`node_shader_wireframe.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_wireframe.cc) |  |

### Input/Constant (6/6 applicable: 6 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Boolean | `FunctionNodeInputBool` | ✅ Supported | 1/1 | [`node_fn_input_bool.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_bool.cc) |  |
| Color | `ShaderNodeRGB` | ✅ Supported | 2/2 | [`node_shader_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_rgb.cc) |  |
| Integer | `FunctionNodeInputInt` | ✅ Supported | 1/1 | [`node_fn_input_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int.cc) |  |
| Menu | `FunctionNodeInputMenu` | ✅ Supported | 1/1 | [`node_fn_input_menu.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_menu.cc) |  |
| Value | `ShaderNodeValue` | ✅ Supported | 8/11 | [`node_shader_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_value.cc) |  |
| Vector | `FunctionNodeInputVector` | ✅ Supported | 2/2 | [`node_fn_input_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_vector.cc) |  |

### Layout (1/1 applicable: 1 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Frame | `NodeFrame` | ⚪ N/A | 1/4 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Visual layout frame; no semantic effect. |
| Reroute | `NodeReroute` | ✅ Supported | 0/1 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Legacy / Deprecated (1/2 applicable: 1 supported, 0 partial, 1 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Mix (Legacy) | `ShaderNodeMixRGB` | ✅ Supported | — | [`node_shader_mix_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_rgb.cc) |  |
| Squeeze Value (Legacy) | `ShaderNodeSqueeze` | ❌ Missing | — | [`node_shader_squeeze.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_squeeze.cc) | Legacy deprecated shader node. |

### Other (1/1 applicable: 0 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Glossy BSDF | `ShaderNodeBsdfAnisotropic` | 🟡 Partial | 6/9 | [`node_shader_bsdf_glossy.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_glossy.cc) | Non-zero or linked `Rotation` rejected; `distribution` ignored; `Anisotropy`/`Tangent` not applied by the generated shader. |

### Output (1/1 applicable: 0 supported, 1 partial, 0 missing, 4 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| AOV Output | `ShaderNodeOutputAOV` | ⚪ N/A | — | [`node_shader_output_aov.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_aov.cc) | Compositor AOV pass output; outside surface-material profile. |
| Light Output | `ShaderNodeOutputLight` | ⚪ N/A | — | [`node_shader_output_light.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_light.cc) | Light shader output; outside surface-material profile. |
| Line Style Output | `ShaderNodeOutputLineStyle` | ⚪ N/A | — | [`node_shader_output_linestyle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_linestyle.cc) | Freestyle line-style output; outside surface-material profile. |
| Material Output | `ShaderNodeOutputMaterial` | 🟡 Partial | 60/126 | [`node_shader_output_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_material.cc) | Surface closures are flattened into one OpenPBR surface; `Displacement` must link directly from `ShaderNodeDisplacement`; `Volume` rejected, `Thickness` ignored. |
| World Output | `ShaderNodeOutputWorld` | ⚪ N/A | — | [`node_shader_output_world.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_world.cc) | World shader output; outside surface-material profile. |

### Shader (15/22 applicable: 1 supported, 14 partial, 7 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Add Shader | `ShaderNodeAddShader` | 🟡 Partial | — | [`node_shader_add_shader.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_add_shader.cc) | Sums color, lobe weights, emission and opacity; roughness, IOR and normals come from the first shader. |
| Background | `ShaderNodeBackground` | ⚪ N/A | — | [`node_shader_background.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_background.cc) | World background shader; outside surface-material profile. |
| Diffuse BSDF | `ShaderNodeBsdfDiffuse` | 🟡 Partial | 22/38 | [`node_shader_bsdf_diffuse.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_diffuse.cc) | `Roughness` only sets specular roughness at IOR 1; no rough diffuse effect. |
| Emission | `ShaderNodeEmission` | ✅ Supported | 16/30 | [`node_shader_emission.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_emission.cc) |  |
| Glass BSDF | `ShaderNodeBsdfGlass` | 🟡 Partial | 1/3 | [`node_shader_bsdf_glass.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_glass.cc) | `Color` tint not applied by the generated shader; `distribution` ignored. |
| Hair BSDF | `ShaderNodeBsdfHair` | ❌ Missing | — | [`node_shader_bsdf_hair.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_hair.cc) |  |
| Holdout | `ShaderNodeHoldout` | 🟡 Partial | — | [`node_shader_holdout.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_holdout.cc) | Rendered as zero opacity; no film holdout. |
| Metallic BSDF | `ShaderNodeBsdfMetallic` | 🟡 Partial | — | [`node_shader_bsdf_metallic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_metallic.cc) | `Edge Tint`, `Rotation`, `distribution` ignored; `PHYSICAL_CONDUCTOR` is reduced to F0; `Anisotropy`/`Tangent` not applied. |
| Mix Shader | `ShaderNodeMixShader` | 🟡 Partial | — | [`node_shader_mix_shader.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_shader.cc) | Blends surface parameters rather than closures. |
| Principled BSDF | `ShaderNodeBsdfPrincipled` | 🟡 Partial | 21/25 | [`node_shader_bsdf_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_principled.cc) | Maps 26 of 31 inputs; linking `Diffuse Roughness`, `Subsurface IOR`, `Specular IOR Level`, `Specular Tint` or `Anisotropic Rotation` is an error (constants and `distribution`/`subsurface_method` are ignored). The generated shader also drops `Anisotropic`, `Tangent`, `Subsurface Scale`/`Radius`/`Anisotropy` and `Thin Wall`; `Subsurface Weight` blends the base color toward grey. |
| Principled Hair BSDF | `ShaderNodeBsdfHairPrincipled` | ❌ Missing | — | [`node_shader_bsdf_hair_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_hair_principled.cc) |  |
| Principled Volume | `ShaderNodeVolumePrincipled` | ❌ Missing | 0/1 | [`node_shader_volume_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_principled.cc) |  |
| Ray Portal BSDF | `ShaderNodeBsdfRayPortal` | ❌ Missing | — | [`node_shader_bsdf_ray_portal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_ray_portal.cc) |  |
| Refraction BSDF | `ShaderNodeBsdfRefraction` | 🟡 Partial | — | [`node_shader_bsdf_refraction.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_refraction.cc) | `Color` tint not applied by the generated shader; `distribution` ignored; also gets Fresnel reflection, like Glass. |
| Sheen BSDF | `ShaderNodeBsdfSheen` | 🟡 Partial | — | [`node_shader_bsdf_sheen.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_sheen.cc) | Approximated as an edge tint; `distribution` ignored. |
| Specular BSDF | `ShaderNodeEeveeSpecular` | 🟡 Partial | — | [`node_shader_eevee_specular.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_eevee_specular.cc) | `Specular` color ignored. |
| Subsurface Scattering | `ShaderNodeSubsurfaceScattering` | 🟡 Partial | — | [`node_shader_subsurface_scattering.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_subsurface_scattering.cc) | Diffuse transmission with base color blended 35% toward grey; `Scale`, `Radius`, `Anisotropy`, `IOR` and method not applied. |
| Toon BSDF | `ShaderNodeBsdfToon` | 🟡 Partial | — | [`node_shader_bsdf_toon.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_toon.cc) | `Size` maps to roughness; `Smooth` and `component` ignored (no toon banding). |
| Translucent BSDF | `ShaderNodeBsdfTranslucent` | 🟡 Partial | — | [`node_shader_bsdf_translucent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_translucent.cc) | Approximated as diffuse transmission; base color is blended 35% toward grey. |
| Transparent BSDF | `ShaderNodeBsdfTransparent` | 🟡 Partial | — | [`node_shader_bsdf_transparent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_transparent.cc) | Rendered as zero opacity; `Color` does not tint the background. |
| Volume Absorption | `ShaderNodeVolumeAbsorption` | ❌ Missing | — | [`node_shader_volume_absorption.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_absorption.cc) |  |
| Volume Coefficients | `ShaderNodeVolumeCoefficients` | ❌ Missing | — | [`node_shader_volume_coefficients.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_coefficients.cc) |  |
| Volume Scatter | `ShaderNodeVolumeScatter` | ❌ Missing | — | [`node_shader_volume_scatter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_scatter.cc) |  |

### Texture (6/13 applicable: 0 supported, 6 partial, 7 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Brick Texture | `ShaderNodeTexBrick` | ❌ Missing | 0/2 | [`node_shader_tex_brick.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_brick.cc) |  |
| Checker Texture | `ShaderNodeTexChecker` | 🟡 Partial | 20/29 | [`node_shader_tex_checker.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_checker.cc) | An unlinked `Vector` uses object position, not Generated coordinates. |
| Environment Texture | `ShaderNodeTexEnvironment` | ❌ Missing | 0/2 | [`node_shader_tex_environment.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_environment.cc) |  |
| Gabor Texture | `ShaderNodeTexGabor` | ❌ Missing | 0/1 | [`node_shader_tex_gabor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gabor.cc) |  |
| Gradient Texture | `ShaderNodeTexGradient` | 🟡 Partial | 2/5 | [`node_shader_tex_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gradient.cc) | An unlinked `Vector` uses object position, not Generated coordinates. |
| IES Texture | `ShaderNodeTexIES` | ❌ Missing | — | [`node_shader_ies_light.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_ies_light.cc) |  |
| Image Texture | `ShaderNodeTexImage` | 🟡 Partial | 4/7 | [`node_shader_tex_image.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_image.cc) | Only reads `uv_scale`/`uv_offset` from a directly linked `ShaderNodeMapping` (ignores rotation & arbitrary vector expressions, `projection`, `interpolation`). |
| Magic Texture | `ShaderNodeTexMagic` | ❌ Missing | 0/3 | [`node_shader_tex_magic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_magic.cc) |  |
| Noise Texture | `ShaderNodeTexNoise` | 🟡 Partial | 15/30 | [`node_shader_tex_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_noise.cc) | 3D FBM only (`noise_dimensions`, `noise_type`, `Offset`, `Gain`, `Distortion`, `normalize` ignored); pattern does not match Cycles; unlinked `Vector` uses object position, not Generated coordinates. |
| Sky Texture | `ShaderNodeTexSky` | ❌ Missing | 0/2 | [`node_shader_tex_sky.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_sky.cc) |  |
| Voronoi Texture | `ShaderNodeTexVoronoi` | 🟡 Partial | 0/12 | [`node_shader_tex_voronoi.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_voronoi.cc) | Requires 3D Euclidean F1 `Distance`, zero `Detail` and a linked `Vector`; other features/metrics/dimensions/outputs rejected. |
| Wave Texture | `ShaderNodeTexWave` | 🟡 Partial | 0/10 | [`node_shader_tex_wave.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_wave.cc) | `BANDS` are always diagonal and `RINGS` spherical (direction ignored); ignores `Detail Scale`, `Detail Roughness`, `Phase Offset`; unlinked `Vector` uses object position, not Generated coordinates. |
| White Noise Texture | `ShaderNodeTexWhiteNoise` | ❌ Missing | 0/2 | [`node_shader_tex_white_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_white_noise.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |

### Utilities (1/6 applicable: 1 supported, 0 partial, 5 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Bundle | `NodeCombineBundle` | ❌ Missing | — | [`node_geo_combine_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_combine_bundle.cc) |  |
| Evaluate Closure | `NodeEvaluateClosure` | ❌ Missing | — | [`node_geo_evaluate_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_closure.cc) |  |
| Implicit Conversion | `NodeImplicitConversion` | ⚪ N/A | — | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Internal conversion inserted by Blender for socket links. |
| Join Bundle | `NodeJoinBundle` | ❌ Missing | — | [`node_geo_join_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_bundle.cc) |  |
| Menu Switch | `GeometryNodeMenuSwitch` | ✅ Supported | 2/2 | [`node_geo_menu_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_menu_switch.cc) |  |
| Script | `ShaderNodeScript` | ❌ Missing | — | [`node_shader_script.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_script.cc) |  |
| Separate Bundle | `NodeSeparateBundle` | ❌ Missing | — | [`node_geo_separate_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_bundle.cc) |  |

### Utilities/Math (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Clamp | `ShaderNodeClamp` | ✅ Supported | — | [`node_shader_clamp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_clamp.cc) |  |
| Float Curve | `ShaderNodeFloatCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Math | `ShaderNodeMath` | ✅ Supported | 9/29 | [`node_shader_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_math.cc) |  |

### Utilities/Vector (6/10 applicable: 5 supported, 1 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine XYZ | `ShaderNodeCombineXYZ` | ✅ Supported | 7/12 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Map Range | `ShaderNodeMapRange` | ✅ Supported | 5/12 | [`node_shader_map_range.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_map_range.cc) |  |
| Mapping | `ShaderNodeMapping` | 🟡 Partial | 0/2 | [`node_shader_mapping.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mapping.cc) | Non-constant `Location`/`Rotation`/`Scale` silently use defaults; `vector_type` ignored (`POINT` only). |
| Normal | `ShaderNodeNormal` | ❌ Missing | 0/1 | [`node_shader_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_normal.cc) |  |
| Radial Tiling | `ShaderNodeRadialTiling` | ❌ Missing | — | [`node_shader_radial_tiling.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_radial_tiling.cc) |  |
| Separate XYZ | `ShaderNodeSeparateXYZ` | ✅ Supported | 8/39 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Vector Curves | `ShaderNodeVectorCurve` | ✅ Supported | 1/1 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Vector Math | `ShaderNodeVectorMath` | ✅ Supported | 2/9 | [`node_shader_vector_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_math.cc) |  |
| Vector Rotate | `ShaderNodeVectorRotate` | ❌ Missing | — | [`node_shader_vector_rotate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_rotate.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
| Vector Transform | `ShaderNodeVectorTransform` | ❌ Missing | 0/1 | [`node_shader_vector_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_transform.cc) |  |

### Utilities/Zones (0/4 applicable: 0 supported, 0 partial, 4 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure Input | `NodeClosureInput` | ❌ Missing | — | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Closure Output | `NodeClosureOutput` | ❌ Missing | — | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Repeat Input | `GeometryNodeRepeatInput` | ❌ Missing | — | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
| Repeat Output | `GeometryNodeRepeatOutput` | ❌ Missing | — | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Implemented in Geometry Nodes (`geo_lower.rs`), not supported in `shader_lower.rs`. |
