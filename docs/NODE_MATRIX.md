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
| **Geometry Nodes** (`GeometryNodeTree`) | 360 | 331 | 201 | 130 | 0 | 29 | **331/331 (100.0%)** |
| **Shader Nodes** (`ShaderNodeTree`) | 118 | 92 | 44 | 48 | 0 | 26 | **92/92 (100.0%)** |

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

- **Handled in Geometry Nodes only (0):** *None*
- **Handled in Shader Nodes only (0):** *None*

### Geometry Nodes Rollup by Top-Level Category

| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Attribute | 9 | 2 | 7 | 0 | 0 | 100.0% |
| Color | 7 | 4 | 3 | 0 | 0 | 100.0% |
| Curve | 43 | 35 | 6 | 0 | 2 | 100.0% |
| Geometry | 39 | 18 | 18 | 0 | 3 | 100.0% |
| Grease Pencil | 6 | 0 | 0 | 0 | 6 | — |
| Group | 1 | 1 | 0 | 0 | 0 | 100.0% |
| Input | 37 | 13 | 14 | 0 | 10 | 100.0% |
| Instances | 12 | 5 | 7 | 0 | 0 | 100.0% |
| Layout | 2 | 1 | 0 | 0 | 1 | 100.0% |
| Mesh | 56 | 39 | 15 | 0 | 2 | 100.0% |
| Output | 4 | 1 | 1 | 0 | 2 | 100.0% |
| Point | 9 | 4 | 5 | 0 | 0 | 100.0% |
| Simulation | 3 | 0 | 2 | 0 | 1 | 100.0% |
| Texture | 10 | 7 | 3 | 0 | 0 | 100.0% |
| Utilities | 90 | 59 | 29 | 0 | 2 | 100.0% |
| Volume | 32 | 12 | 20 | 0 | 0 | 100.0% |
| **Total** | **360** | **201** | **130** | **0** | **29** | **100.0%** |

### Shader Nodes Rollup by Top-Level Category

| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Color | 14 | 11 | 2 | 0 | 1 | 100.0% |
| Displacement | 4 | 0 | 4 | 0 | 0 | 100.0% |
| Group | 3 | 3 | 0 | 0 | 0 | 100.0% |
| Input | 27 | 7 | 13 | 0 | 7 | 100.0% |
| Layout | 2 | 1 | 0 | 0 | 1 | 100.0% |
| Legacy | 2 | 2 | 0 | 0 | 0 | 100.0% |
| Other | 1 | 0 | 1 | 0 | 0 | 100.0% |
| Output | 5 | 0 | 1 | 0 | 4 | 100.0% |
| Shader | 23 | 1 | 14 | 0 | 8 | 100.0% |
| Texture | 13 | 6 | 4 | 0 | 3 | 100.0% |
| Utilities | 24 | 13 | 9 | 0 | 2 | 100.0% |
| **Total** | **118** | **44** | **48** | **0** | **26** | **100.0%** |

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
| `ShaderNodeBsdfPrincipled` user inputs | 31 | 27 | `Diffuse Roughness`, `Subsurface IOR`, `Specular IOR Level`, `Anisotropic Rotation` |

### Exporter & Graph-Level Boundaries (`blender/bevy_blender_nodes_exporter/`)

- **Muted nodes:** Rejected by `graphs.py` (`muted nodes require bypass wiring`).
- **Modifier interface socket types:** Supports `Float`, `Int`, `Bool`, `Vector`, `Rotation`, `Color`, `Object`, `Collection`, `Material`, `Image`, `Matrix`, `String`, `Menu` (plus `Geometry`); rejects `Texture`, `Bundle`, `Closure`, `Shader`, and modifier attribute-override inputs.
- **Modifiers:** Expects exactly one Geometry Nodes modifier with no other enabled modifiers on the root object.
- **Shader outputs:** Active `ShaderNodeOutputMaterial.Surface` accepts the Principled and other listed BSDFs, `Emission`, `Mix Shader`, `Add Shader` and shader node groups, flattened into one OpenPBR surface. `Volume` is rejected and `Thickness` is ignored.
- **Dynamic updates & GPU stages:** Terminal `SetPosition` offsets can lower to `GpuVertex`; up to 4 driven shape targets fit in the material uniform; `ShaderNodeAmbientOcclusion` requires static baking (plus optional directional sibling visibility for `only_local=false` with a linked constant `Normal`).

---

## 3. Missing nodes by tree and category

### Geometry Nodes


### Shader Nodes


---

## 4. Geometry Nodes Matrix (360 Built-in Nodes)

### Attribute (9/9 applicable: 2 supported, 7 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Attribute Statistic | `GeometryNodeAttributeStatistic` | ✅ Supported | 1/1 | [`node_geo_attribute_statistic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_statistic.cc) |  |
| Blur Attribute | `GeometryNodeBlurAttribute` | 🟡 Partial | 1/1 | [`node_geo_blur_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_blur_attribute.cc) | Face corner domain passes through unblurred; curves blur points only. |
| Capture Attribute | `GeometryNodeCaptureAttribute` | ✅ Supported | 35/47 | [`node_geo_attribute_capture.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_capture.cc) |  |
| Domain Size | `GeometryNodeAttributeDomainSize` | 🟡 Partial | 2/2 | [`node_geo_attribute_domain_size.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_attribute_domain_size.cc) | Supports `MESH`, `POINTCLOUD`, `CURVE`, `INSTANCES`; no `GREASEPENCIL` (`Layer Count`) or `VOLUME`. |
| Get Attribute Names | `GeometryNodeGetAttributeNames` | 🟡 Partial | 0/1 | [`node_geo_get_attribute_names.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_attribute_names.cc) | Only usable as the Transfer Attributes `Attribute Names` source. |
| Remove Named Attribute | `GeometryNodeRemoveAttribute` | 🟡 Partial | 1/1 | [`node_geo_remove_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_remove_attribute.cc) | Constant name and literal pattern mode. Supports exact matching and a single wildcard. |
| Rename Attribute | `GeometryNodeRenameAttribute` | 🟡 Partial | 1/1 | [`node_geo_rename_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_rename_attribute.cc) | `Mode` must be literal; `Old`/`New` must be constant strings. |
| Store Named Attribute | `GeometryNodeStoreNamedAttribute` | 🟡 Partial | 67/96 | [`node_geo_store_named_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_named_attribute.cc) | `BYTE_COLOR` is stored as a float color; `FLOAT2` is stored as Vec3, `INT8`/2D integer types as Float; Grease Pencil `LAYER` domain rejected. |
| Transfer Attributes | `GeometryNodeTransferAttributes` | 🟡 Partial | 1/1 | [`node_geo_transfer_attributes.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_transfer_attributes.cc) | `Transferred Names` output unsupported; menus and filters must be literal; `Attribute Names` must come from a constant string, single-item Field to List or Get Attribute Names. |

### Color (7/7 applicable: 4 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Blackbody | `ShaderNodeBlackbody` | ✅ Supported | — | [`node_shader_blackbody.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_blackbody.cc) |  |
| Color Ramp | `ShaderNodeValToRGB` | 🟡 Partial | 1/2 | [`node_shader_color_ramp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_color_ramp.cc) | `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only. |
| Combine Color | `FunctionNodeCombineColor` | 🟡 Partial | 7/7 | [`node_fn_combine_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_color.cc) | `RGB` mode only (`HSV`/`HSL` rejected). |
| Gamma | `ShaderNodeGamma` | ✅ Supported | — | [`node_shader_gamma.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_gamma.cc) |  |
| Mix | `ShaderNodeMix` | ✅ Supported | 2/2 | [`node_shader_mix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix.cc) |  |
| RGB Curves | `ShaderNodeRGBCurve` | ✅ Supported | 1/1 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Separate Color | `FunctionNodeSeparateColor` | 🟡 Partial | 2/2 | [`node_fn_separate_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_color.cc) | `RGB` mode only (`HSV`/`HSL` rejected). |

### Curve/Operations (9/9 applicable: 6 supported, 3 partial, 0 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve to Mesh | `GeometryNodeCurveToMesh` | 🟡 Partial | 49/67 | [`node_geo_curve_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_to_mesh.cc) | `Fill Caps` must be literal (unlinked). |
| Curve to Points | `GeometryNodeCurveToPoints` | ✅ Supported | 3/4 | [`node_geo_curve_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_to_points.cc) |  |
| Curves to Grease Pencil | `GeometryNodeCurvesToGreasePencil` | ⚪ N/A | 0/2 | [`node_geo_curves_to_grease_pencil.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curves_to_grease_pencil.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |
| Deform Curves on Surface | `GeometryNodeDeformCurvesOnSurface` | ⚪ N/A | — | [`node_geo_deform_curves_on_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_deform_curves_on_surface.cc) | Out of scope for the first version: needs a curves object attached to an exported surface mesh with its UV map and rest positions. |
| Fill Curve | `GeometryNodeFillCurve` | ✅ Supported | 0/3 | [`node_geo_curve_fill.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_fill.cc) |  |
| Fillet Curve | `GeometryNodeFilletCurve` | ✅ Supported | 2/2 | [`node_geo_curve_fillet.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_fillet.cc) |  |
| Interpolate Curves | `GeometryNodeInterpolateCurves` | 🟡 Partial | 3/5 | [`node_geo_interpolate_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_interpolate_curves.cc) | Rotation and matrix guide attributes take the closest guide's value; guide materials are not copied. |
| Resample Curve | `GeometryNodeResampleCurve` | 🟡 Partial | 6/9 | [`node_geo_curve_resample.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_resample.cc) | Count, Length and Evaluated modes with per-spline fields. Mode must be literal. |
| Reverse Curve | `GeometryNodeReverseCurve` | ✅ Supported | — | [`node_geo_curve_reverse.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_reverse.cc) |  |
| Subdivide Curve | `GeometryNodeSubdivideCurve` | ✅ Supported | 2/2 | [`node_geo_curve_subdivide.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_subdivide.cc) |  |
| Trim Curve | `GeometryNodeTrimCurve` | ✅ Supported | 2/2 | [`node_geo_curve_trim.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_trim.cc) |  |

### Curve/Primitives (8/8 applicable: 7 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Arc | `GeometryNodeCurveArc` | ✅ Supported | 2/2 | [`node_geo_curve_primitive_arc.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_arc.cc) |  |
| Bézier Segment | `GeometryNodeCurvePrimitiveBezierSegment` | ✅ Supported | 3/4 | [`node_geo_curve_primitive_bezier_segment.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_bezier_segment.cc) |  |
| Curve Circle | `GeometryNodeCurvePrimitiveCircle` | ✅ Supported | 16/25 | [`node_geo_curve_primitive_circle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_circle.cc) |  |
| Curve Line | `GeometryNodeCurvePrimitiveLine` | ✅ Supported | 13/17 | [`node_geo_curve_primitive_line.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_line.cc) |  |
| Quadratic Bézier | `GeometryNodeCurveQuadraticBezier` | ✅ Supported | 1/1 | [`node_geo_curve_primitive_quadratic_bezier.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_quadratic_bezier.cc) |  |
| Quadrilateral | `GeometryNodeCurvePrimitiveQuadrilateral` | ✅ Supported | 6/8 | [`node_geo_curve_primitive_quadrilateral.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_quadrilateral.cc) |  |
| Spiral | `GeometryNodeCurveSpiral` | 🟡 Partial | 4/6 | [`node_geo_curve_primitive_spiral.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_spiral.cc) | `Reverse` must be literal (unlinked). |
| Star | `GeometryNodeCurveStar` | ✅ Supported | 5/5 | [`node_geo_curve_primitive_star.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_primitive_star.cc) |  |

### Curve/Read (10/10 applicable: 10 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve Handle Positions | `GeometryNodeInputCurveHandlePositions` | ✅ Supported | 1/1 | [`node_geo_input_curve_handles.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_curve_handles.cc) |  |
| Curve Length | `GeometryNodeCurveLength` | ✅ Supported | 1/1 | [`node_geo_curve_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_length.cc) |  |
| Curve Tangent | `GeometryNodeInputTangent` | ✅ Supported | 1/1 | [`node_geo_input_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_tangent.cc) |  |
| Curve Tilt | `GeometryNodeInputCurveTilt` | ✅ Supported | — | [`node_geo_input_curve_tilt.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_curve_tilt.cc) |  |
| Endpoint Selection | `GeometryNodeCurveEndpointSelection` | ✅ Supported | 0/1 | [`node_geo_curve_endpoint_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_endpoint_selection.cc) |  |
| Handle Type Selection | `GeometryNodeCurveHandleTypeSelection` | ✅ Supported | 1/1 | [`node_geo_curve_handle_type_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_handle_type_selection.cc) |  |
| Is Spline Cyclic | `GeometryNodeInputSplineCyclic` | ✅ Supported | — | [`node_geo_input_spline_cyclic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_spline_cyclic.cc) |  |
| Spline Length | `GeometryNodeSplineLength` | ✅ Supported | 0/1 | [`node_geo_input_spline_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_spline_length.cc) |  |
| Spline Parameter | `GeometryNodeSplineParameter` | ✅ Supported | 2/2 | [`node_geo_curve_spline_parameter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_spline_parameter.cc) |  |
| Spline Resolution | `GeometryNodeInputSplineResolution` | ✅ Supported | — | [`node_geo_input_spline_resolution.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_spline_resolution.cc) |  |

### Curve/Sample (1/1 applicable: 0 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Curve | `GeometryNodeSampleCurve` | 🟡 Partial | — | [`node_geo_curve_sample.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_sample.cc) | Rotation and matrix `Value` types rejected; colors drop alpha. |

### Curve/Topology (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Curve of Point | `GeometryNodeCurveOfPoint` | ✅ Supported | 1/1 | [`node_geo_curve_topology_curve_of_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_topology_curve_of_point.cc) |  |
| Offset Point in Curve | `GeometryNodeOffsetPointInCurve` | ✅ Supported | 1/1 | [`node_geo_offset_point_in_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_offset_point_in_curve.cc) |  |
| Points of Curve | `GeometryNodePointsOfCurve` | ✅ Supported | 1/1 | [`node_geo_curve_topology_points_of_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_topology_points_of_curve.cc) |  |

### Curve/Write (10/10 applicable: 9 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Curve Normal | `GeometryNodeSetCurveNormal` | 🟡 Partial | — | [`node_geo_set_curve_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_normal.cc) | `Mode` must be literal (unlinked). |
| Set Curve Radius | `GeometryNodeSetCurveRadius` | ✅ Supported | 0/1 | [`node_geo_set_curve_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_radius.cc) |  |
| Set Curve Tilt | `GeometryNodeSetCurveTilt` | ✅ Supported | — | [`node_geo_set_curve_tilt.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_tilt.cc) |  |
| Set Handle Positions | `GeometryNodeSetCurveHandlePositions` | ✅ Supported | 1/2 | [`node_geo_set_curve_handles.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_curve_handles.cc) |  |
| Set Handle Type | `GeometryNodeCurveSetHandles` | ✅ Supported | 2/2 | [`node_geo_curve_set_handle_type.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_set_handle_type.cc) |  |
| Set NURBS Order | `GeometryNodeSetNURBSOrder` | ✅ Supported | — | [`node_geo_set_nurbs_order.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_nurbs_order.cc) |  |
| Set NURBS Weight | `GeometryNodeSetNURBSWeight` | ✅ Supported | — | [`node_geo_set_nurbs_weight.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_nurbs_weight.cc) |  |
| Set Spline Cyclic | `GeometryNodeSetSplineCyclic` | ✅ Supported | — | [`node_geo_set_spline_cyclic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_spline_cyclic.cc) |  |
| Set Spline Resolution | `GeometryNodeSetSplineResolution` | ✅ Supported | 4/5 | [`node_geo_set_spline_resolution.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_spline_resolution.cc) |  |
| Set Spline Type | `GeometryNodeCurveSplineType` | ✅ Supported | 8/10 | [`node_geo_curve_spline_type.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_curve_spline_type.cc) |  |

### Geometry (2/2 applicable: 2 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Geometry to Instance | `GeometryNodeGeometryToInstance` | ✅ Supported | 8/12 | [`node_geo_geometry_to_instance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_geometry_to_instance.cc) |  |
| Join Geometry | `GeometryNodeJoinGeometry` | ✅ Supported | 44/76 | [`node_geo_join_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_geometry.cc) |  |

### Geometry/Material (5/5 applicable: 2 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Material Index | `GeometryNodeInputMaterialIndex` | ✅ Supported | — | [`node_geo_input_material_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_material_index.cc) |  |
| Material Selection | `GeometryNodeMaterialSelection` | 🟡 Partial | 0/2 | [`node_geo_material_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_material_selection.cc) | `Material` must be an unlinked value or a Material node. |
| Replace Material | `GeometryNodeReplaceMaterial` | 🟡 Partial | — | [`node_geo_material_replace.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_material_replace.cc) | `Old`/`New` must be unlinked material values or Material nodes; an unknown `New` material is rejected. |
| Set Material | `GeometryNodeSetMaterial` | 🟡 Partial | 4/8 | [`node_geo_set_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_material.cc) | `Material` must be an unlinked value or a Material node naming an exported material (or empty). Reaches the meshes inside instances, as Blender's `foreach_real_geometry` does. |
| Set Material Index | `GeometryNodeSetMaterialIndex` | ✅ Supported | — | [`node_geo_set_material_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_material_index.cc) |  |

### Geometry/Operations (13/13 applicable: 3 supported, 10 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bake | `GeometryNodeBake` | 🟡 Partial | 0/3 | [`node_geo_bake.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bake.cc) | Baked data is ignored: inputs pass through. Unlinked geometry and linked non-geometry items are rejected. |
| Bounding Box | `GeometryNodeBoundBox` | 🟡 Partial | 2/4 | [`node_geo_bounding_box.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bounding_box.cc) | Realized geometry and editable instances. Driven packed meshes cannot be converted to boxes. |
| Convex Hull | `GeometryNodeConvexHull` | 🟡 Partial | 0/2 | [`node_geo_convex_hull.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_convex_hull.cc) | Built with Quickhull on Bullet's integer lattice, so the vertices and faces match Blender's, but their order can differ. |
| Delete Geometry | `GeometryNodeDeleteGeometry` | 🟡 Partial | 5/10 | [`node_geo_delete_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_delete_geometry.cc) | No Grease Pencil `LAYER` domain. |
| Duplicate Elements | `GeometryNodeDuplicateElements` | 🟡 Partial | 9/10 | [`node_geo_duplicate_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_duplicate_elements.cc) | Supports `POINT`, `EDGE`, `FACE`, `SPLINE`/`CURVE`, `INSTANCE`; no Grease Pencil `LAYER` domain. |
| Get Geometry Component | `GeometryNodeGetGeometryComponent` | 🟡 Partial | — | [`node_geo_get_geometry_component.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_geometry_component.cc) | `Volume` and `Grease Pencil` rejected; `Exists` is false for an empty component; `Type` must be literal. |
| Merge by Distance | `GeometryNodeMergeByDistance` | ✅ Supported | 1/5 | [`node_geo_merge_by_distance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_by_distance.cc) |  |
| Merge Points | `GeometryNodeMergePoints` | ✅ Supported | 0/2 | [`node_geo_merge_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_points.cc) |  |
| Separate Components | `GeometryNodeSeparateComponents` | 🟡 Partial | 2/5 | [`node_geo_separate_components.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_components.cc) | `Mesh`, `Point Cloud`, `Curve`, `Instances` only; `Grease Pencil` and `Volume` rejected. |
| Separate Geometry | `GeometryNodeSeparateGeometry` | 🟡 Partial | 1/2 | [`node_geo_separate_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_geometry.cc) | No Grease Pencil `LAYER` domain. |
| Sort Elements | `GeometryNodeSortElements` | 🟡 Partial | 2/2 | [`node_geo_sort_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sort_elements.cc) | Point, edge, face, curve and instance domains only. |
| Split to Instances | `GeometryNodeSplitToInstances` | 🟡 Partial | 1/1 | [`node_geo_split_to_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_split_to_instances.cc) | Instances are ordered by ascending `Group ID`; Blender's order can differ for sparse or negative IDs. |
| Transform Geometry | `GeometryNodeTransform` | ✅ Supported | 21/41 | [`node_geo_transform_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_transform_geometry.cc) |  |

### Geometry/Read (7/7 applicable: 5 supported, 2 partial, 0 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Active Element | `GeometryNodeToolActiveElement` | ⚪ N/A | — | [`node_geo_tool_active_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_active_element.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Get Geometry Bundle | `GeometryNodeGetGeometryBundle` | ✅ Supported | 0/1 | [`node_geo_get_geometry_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_geometry_bundle.cc) |  |
| ID | `GeometryNodeInputID` | ✅ Supported | — | [`node_geo_input_id.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_id.cc) |  |
| Index | `GeometryNodeInputIndex` | ✅ Supported | 32/45 | [`node_geo_input_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_index.cc) |  |
| Named Attribute | `GeometryNodeInputNamedAttribute` | 🟡 Partial | 102/121 | [`node_geo_input_named_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_named_attribute.cc) | `Name` must be constant; `INT8` and 2D integer types read as Float. |
| Normal | `GeometryNodeInputNormal` | 🟡 Partial | 8/10 | [`node_geo_input_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_normal.cc) | `Normal` output only (`True Normal` mapped to the same smoothed `FieldNormal`). |
| Position | `GeometryNodeInputPosition` | ✅ Supported | 31/37 | [`node_geo_input_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_position.cc) |  |
| Radius | `GeometryNodeInputRadius` | ✅ Supported | 2/3 | [`node_geo_input_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_radius.cc) |  |
| Selection | `GeometryNodeToolSelection` | ⚪ N/A | — | [`node_geo_tool_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_selection.cc) | Operator/tool-mode node; unavailable in modifiers. |

### Geometry/Sample (5/5 applicable: 3 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Geometry Proximity | `GeometryNodeProximity` | ✅ Supported | 1/1 | [`node_geo_proximity.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_proximity.cc) |  |
| Index of Nearest | `GeometryNodeIndexOfNearest` | ✅ Supported | 1/1 | [`node_geo_index_of_nearest.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_index_of_nearest.cc) |  |
| Raycast | `GeometryNodeRaycast` | 🟡 Partial | 1/3 | [`node_geo_raycast.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_raycast.cc) | Rays hit Blender's face triangles, but a ray through an edge shared by two triangles can report the other triangle's `Hit Normal`: Blender's BVH traversal order is not replicated. |
| Sample Index | `GeometryNodeSampleIndex` | 🟡 Partial | 0/2 | [`node_geo_sample_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_index.cc) | No Grease Pencil `LAYER` domain. |
| Sample Nearest | `GeometryNodeSampleNearest` | ✅ Supported | 0/1 | [`node_geo_sample_nearest.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_nearest.cc) |  |

### Geometry/Write (4/4 applicable: 3 supported, 1 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Geometry Bundle | `GeometryNodeSetGeometryBundle` | ✅ Supported | 0/1 | [`node_geo_set_geometry_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_geometry_bundle.cc) |  |
| Set Geometry Name | `GeometryNodeSetGeometryName` | 🟡 Partial | — | [`node_geo_set_geometry_name.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_geometry_name.cc) | Geometry names are not stored; they do not affect evaluated geometry. |
| Set ID | `GeometryNodeSetID` | ✅ Supported | 2/2 | [`node_geo_set_id.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_id.cc) |  |
| Set Position | `GeometryNodeSetPosition` | ✅ Supported | 48/61 | [`node_geo_set_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_position.cc) |  |
| Set Selection | `GeometryNodeToolSetSelection` | ⚪ N/A | — | [`node_geo_tool_set_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_set_selection.cc) | Operator/tool-mode node; unavailable in modifiers. |

### Grease Pencil/Operations (0/0 applicable: 0 supported, 0 partial, 0 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Grease Pencil to Curves | `GeometryNodeGreasePencilToCurves` | ⚪ N/A | 0/2 | [`node_geo_grease_pencil_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grease_pencil_to_curves.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |
| Merge Layers | `GeometryNodeMergeLayers` | ⚪ N/A | — | [`node_geo_merge_layers.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_merge_layers.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |

### Grease Pencil/Read (0/0 applicable: 0 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Named Layer Selection | `GeometryNodeInputNamedLayerSelection` | ⚪ N/A | — | [`node_geo_input_named_layer_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_named_layer_selection.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |

### Grease Pencil/Write (0/0 applicable: 0 supported, 0 partial, 0 missing, 3 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Grease Pencil Color | `GeometryNodeSetGreasePencilColor` | ⚪ N/A | — | [`node_geo_set_grease_pencil_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grease_pencil_color.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |
| Set Grease Pencil Depth | `GeometryNodeSetGreasePencilDepth` | ⚪ N/A | — | [`node_geo_set_grease_pencil_depth_mode.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grease_pencil_depth_mode.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |
| Set Grease Pencil Softness | `GeometryNodeSetGreasePencilSoftness` | ⚪ N/A | — | [`node_geo_set_grease_pencil_softness.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grease_pencil_softness.cc) | Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry. |

### Group (1/1 applicable: 1 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group | `GeometryNodeGroup` | ✅ Supported | 12/26 | [`node_geo_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_common.cc) |  |

### Input/Constant (14/14 applicable: 11 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Boolean | `FunctionNodeInputBool` | ✅ Supported | 0/1 | [`node_fn_input_bool.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_bool.cc) |  |
| Collection | `GeometryNodeInputCollection` | ✅ Supported | — | [`node_geo_input_collection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_collection.cc) |  |
| Color | `FunctionNodeInputColor` | ✅ Supported | — | [`node_fn_input_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_color.cc) |  |
| Font | `GeometryNodeInputFont` | 🟡 Partial | — | [`node_geo_input_font.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_font.cc) | Only as the `Font` of String to Curves, which exports its glyphs. |
| Image | `GeometryNodeInputImage` | 🟡 Partial | — | [`node_geo_image.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image.cc) | Resolved at compile time: feeds Image Texture, Image Info and Compare only (not Switch, Index Switch, bundles or zones). |
| Integer | `FunctionNodeInputInt` | ✅ Supported | 4/5 | [`node_fn_input_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int.cc) |  |
| Integer Vector | `FunctionNodeInputIntVector` | ✅ Supported | — | [`node_fn_input_int_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int_vector.cc) |  |
| Material | `GeometryNodeInputMaterial` | 🟡 Partial | — | [`node_geo_input_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_material.cc) | Resolved at compile time: feeds Set Material, Replace Material, Material Selection and Compare only (not Switch, Index Switch, bundles or zones). |
| Menu | `FunctionNodeInputMenu` | ✅ Supported | — | [`node_fn_input_menu.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_menu.cc) |  |
| Object | `GeometryNodeInputObject` | ✅ Supported | — | [`node_geo_input_object.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_object.cc) |  |
| Rotation | `FunctionNodeInputRotation` | ✅ Supported | — | [`node_fn_input_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_rotation.cc) |  |
| String | `FunctionNodeInputString` | ✅ Supported | 7/8 | [`node_fn_input_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_string.cc) |  |
| Value | `ShaderNodeValue` | ✅ Supported | 81/84 | [`node_shader_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_value.cc) |  |
| Vector | `FunctionNodeInputVector` | ✅ Supported | 6/9 | [`node_fn_input_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_vector.cc) |  |

### Input/Gizmo (0/0 applicable: 0 supported, 0 partial, 0 missing, 3 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Dial Gizmo | `GeometryNodeGizmoDial` | ⚪ N/A | — | [`node_geo_gizmo_dial.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_dial.cc) | Blender viewport editing gizmo. |
| Linear Gizmo | `GeometryNodeGizmoLinear` | ⚪ N/A | — | [`node_geo_gizmo_linear.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_linear.cc) | Blender viewport editing gizmo. |
| Transform Gizmo | `GeometryNodeGizmoTransform` | ⚪ N/A | — | [`node_geo_gizmo_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_gizmo_transform.cc) | Blender viewport editing gizmo. |

### Input/Group (1/1 applicable: 1 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group Input | `NodeGroupInput` | ✅ Supported | 245/303 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Input/Import (6/6 applicable: 0 supported, 6 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Import CSV | `GeometryNodeImportCSV` | 🟡 Partial | 4/4 | [`node_geo_import_csv.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_csv.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. Columns are Int or Float only. |
| Import OBJ | `GeometryNodeImportOBJ` | 🟡 Partial | 0/1 | [`node_geo_import_obj.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_obj.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. Drops `vn` normals, `l` edges and material definitions (`usemtl` only sets the slot index). |
| Import PLY | `GeometryNodeImportPLY` | 🟡 Partial | 1/1 | [`node_geo_import_ply.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_ply.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. Only positions, faces and vertex UVs are kept. |
| Import STL | `GeometryNodeImportSTL` | 🟡 Partial | 1/1 | [`node_geo_import_stl.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_stl.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. |
| Import Text | `GeometryNodeImportText` | 🟡 Partial | — | [`node_geo_import_text.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_text.cc) | Reads the file at run time; `//` resolves against the exporting .blend directory. |
| Import VDB | `GeometryNodeImportVDB` | 🟡 Partial | — | [`node_geo_import_vdb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_import_vdb.cc) | The exporter reads the file and packs its grids with the asset, so `Path` must be a literal and the file is not read at run time. Float, Int, Bool and Vector grids with linear transforms only; tiles up to 128³ are stored as 8³ blocks, larger ones and duplicate grid names are errors. Re-export after the file changes. |

### Input/Scene (6/6 applicable: 1 supported, 5 partial, 0 missing, 7 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| 3D Cursor | `GeometryNodeTool3DCursor` | ⚪ N/A | — | [`node_geo_tool_3d_cursor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_3d_cursor.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Active Camera | `GeometryNodeInputActiveCamera` | ⚪ N/A | — | [`node_geo_input_active_camera.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_active_camera.cc) | Generated plugins evaluate geometry from parameters and exported data only; the scene camera is not an evaluation input. |
| Bone Info | `GeometryNodeBoneInfo` | ⚪ N/A | 0/1 | [`node_geo_bone_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_bone_info.cc) | Armatures are not exported, and generated plugins do not feed joint entity transforms into evaluation. |
| Camera Info | `GeometryNodeCameraInfo` | ⚪ N/A | — | [`node_geo_camera_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_camera_info.cc) | Generated plugins evaluate geometry from parameters and exported data only; camera components are not evaluation inputs. |
| Collection Children | `GeometryNodeCollectionChildren` | 🟡 Partial | — | [`node_geo_collection_children.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_collection_children.cc) | The `Collection` and `Recursive` must be known at compile time; the exporter writes the hierarchy and exports the child collections and their mesh and curve objects. Items read with Get List Item can feed Collection Info and Object Info (any index, including a runtime one). |
| Collection Info | `GeometryNodeCollectionInfo` | 🟡 Partial | 2/6 | [`node_geo_collection_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_collection_info.cc) | `transform_space=ORIGINAL` and `Reset Children=false` only; `RELATIVE` and `Reset Children=true` rejected. |
| Image Info | `GeometryNodeImageInfo` | 🟡 Partial | — | [`node_geo_image_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image_info.cc) | The image must be constant (a value or Image node); movie and sequence images are rejected, so `Frame Count` is 1 and `FPS` 0. |
| Is Viewport | `GeometryNodeIsViewport` | 🟡 Partial | — | [`node_geo_is_viewport.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_is_viewport.cc) | Always false (final evaluation); Blender's viewport evaluation returns true. |
| Mouse Position | `GeometryNodeToolMousePosition` | ⚪ N/A | — | [`node_geo_mouse_position.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mouse_position.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Object Info | `GeometryNodeObjectInfo` | 🟡 Partial | 25/38 | [`node_geo_object_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_object_info.cc) | `As Instance=false` only; mesh, curve, curves and empty targets only. A curve target's single enabled Geometry Nodes modifier is compiled into the reading tree; a mesh target is read through its modifiers. A curves target exports its geometry after its modifiers, as curves with their point and curve attributes or as the mesh the modifiers output; Free or Z Up normals, custom NURBS knots, or more than one geometry type are rejected. The transform outputs are the matrices exported with the asset and need a fixed object (not switched). |
| Scene Time | `GeometryNodeInputSceneTime` | ✅ Supported | 2/3 | [`node_geo_input_scene_time.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_scene_time.cc) |  |
| Self Object | `GeometryNodeSelfObject` | ⚪ N/A | — | [`node_geo_self_object.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_self_object.cc) | Only useful through Object Info, but Blender refuses the host's own geometry and generated plugins do not feed the entity transform into evaluation. |
| Viewport Transform | `GeometryNodeViewportTransform` | ⚪ N/A | — | [`node_geo_viewport_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_viewport_transform.cc) | Reads Blender's editor viewport; a compiled plugin has no editor viewport. |

### Instances (12/12 applicable: 5 supported, 7 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Instance Bounds | `GeometryNodeInputInstanceBounds` | ✅ Supported | — | [`node_geo_input_instance_bounds.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_bounds.cc) |  |
| Instance on Points | `GeometryNodeInstanceOnPoints` | 🟡 Partial | 18/28 | [`node_geo_instance_on_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_instance_on_points.cc) | `Pick Instance` must be literal (unlinked). Mesh, point cloud and curve control points are instanced, including those nested in inline instances, but collection entries in the `Points` input are not walked. |
| Instance Reference | `GeometryNodeInputInstanceReference` | 🟡 Partial | — | [`node_geo_input_instance_reference.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_reference.cc) | Numbers collection entries in collection order and other sources by first appearance; Blender's reference order can differ. |
| Instance Rotation | `GeometryNodeInputInstanceRotation` | ✅ Supported | 1/1 | [`node_geo_input_instance_rotation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_rotation.cc) |  |
| Instance Scale | `GeometryNodeInputInstanceScale` | ✅ Supported | 1/1 | [`node_geo_input_instance_scale.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_scale.cc) |  |
| Instance Transform | `GeometryNodeInstanceTransform` | ✅ Supported | — | [`node_geo_input_instance_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_instance_transform.cc) |  |
| Instances to Points | `GeometryNodeInstancesToPoints` | ✅ Supported | 1/1 | [`node_geo_instances_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_instances_to_points.cc) |  |
| Realize Instances | `GeometryNodeRealizeInstances` | 🟡 Partial | 35/61 | [`node_geo_realize_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_realize_instances.cc) | Supports `Selection`, `Realize All`, `Depth`; rejects `Preserve Normals=true`, driven meshes, or missing exported source meshes. |
| Rotate Instances | `GeometryNodeRotateInstances` | 🟡 Partial | 2/2 | [`node_geo_rotate_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_rotate_instances.cc) | `Local Space` must be literal (unlinked); `Pivot Point` may be a field. |
| Scale Instances | `GeometryNodeScaleInstances` | 🟡 Partial | 1/2 | [`node_geo_scale_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_scale_instances.cc) | `Local Space` must be literal (unlinked); `Center` may be a field; in global space `Scale` must be a constant uniform vector (instances are stored as TRS, which cannot hold shear). |
| Set Instance Transform | `GeometryNodeSetInstanceTransform` | 🟡 Partial | 0/1 | [`node_geo_set_instance_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_instance_transform.cc) | Shear and projective parts of the matrix are dropped. |
| Translate Instances | `GeometryNodeTranslateInstances` | 🟡 Partial | 2/5 | [`node_geo_translate_instances.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_translate_instances.cc) | `Local Space` must be literal (unlinked). |

### Layout (1/1 applicable: 1 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Frame | `NodeFrame` | ⚪ N/A | 9/13 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Visual layout frame; no semantic effect. |
| Reroute | `NodeReroute` | ✅ Supported | 13/25 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Mesh/Operations (17/17 applicable: 8 supported, 9 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Dual Mesh | `GeometryNodeDualMesh` | ✅ Supported | 7/8 | [`node_geo_dual_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_dual_mesh.cc) |  |
| Edge Paths to Curves | `GeometryNodeEdgePathsToCurves` | ✅ Supported | 1/1 | [`node_geo_edge_paths_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_paths_to_curves.cc) |  |
| Edge Paths to Selection | `GeometryNodeEdgePathsToSelection` | ✅ Supported | 1/1 | [`node_geo_edge_paths_to_selection.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_paths_to_selection.cc) |  |
| Extrude Mesh | `GeometryNodeExtrudeMesh` | ✅ Supported | 29/42 | [`node_geo_extrude_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_extrude_mesh.cc) |  |
| Flip Faces | `GeometryNodeFlipFaces` | ✅ Supported | 2/2 | [`node_geo_flip_faces.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_flip_faces.cc) |  |
| Mesh Bevel | `GeometryNodeMeshBevel` | 🟡 Partial | 77/78 | [`node_geo_mesh_bevel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_bevel.cc) | Port of Blender 5.2.0's mesh-native bevel (`geometry/intern/mesh_bevel.cc`): vertex and edge modes, per-edge offsets, miters, spread, segments and the superellipse shape. A custom `Profile` curve is not ported and is rejected at lowering. Byte colors on new corners mix like float colors. |
| Mesh Boolean | `GeometryNodeMeshBoolean` | 🟡 Partial | 1/3 | [`node_geo_boolean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_boolean.cc) | Uses the pure-Rust `manifold-rust` crate (Apache-2.0); Blender's triangle-to-polygon reassembly is ported. `Manifold` matches Blender's solver; `Exact` and `Float` use its exact-rational robust engine: on the Blender test files the polygons and positions match, but vertex and face order differ from Blender's mesh arrangement, and topology can differ on coplanar cases. Open operands give an empty mesh (with a warning when `Hole Tolerant` is on). Instance meshes in `Mesh 2` must be inline. Per-operand material slots are not remapped. |
| Mesh to Curve | `GeometryNodeMeshToCurve` | ✅ Supported | 4/13 | [`node_geo_mesh_to_curve.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_curve.cc) |  |
| Mesh to Density Grid | `GeometryNodeMeshToDensityGrid` | 🟡 Partial | 0/1 | [`node_geo_mesh_to_density_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_density_grid.cc) | Densities are computed directly from triangle distances, not with `OpenVDB`'s mesh converter; values near the surface can differ. |
| Mesh to Points | `GeometryNodeMeshToPoints` | 🟡 Partial | 4/6 | [`node_geo_mesh_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_points.cc) | All four source domains. Attributes come from the same domain, from Point to any domain, and from Edge, Face or Corner to Point. Other cross-domain attributes, such as Face to Edge, are omitted. As in Blender, builtins, `radius` and the edge and face selection are dropped, and `.select_vert` becomes `.selection`. |
| Mesh to SDF Grid | `GeometryNodeMeshToSDFGrid` | 🟡 Partial | 0/3 | [`node_geo_mesh_to_sdf_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_sdf_grid.cc) | Distances and inside tests are computed directly (triangle distances, scanline sign), not with `OpenVDB`'s mesh converter; band values can differ. |
| Mesh to Volume | `GeometryNodeMeshToVolume` | 🟡 Partial | 0/1 | [`node_geo_mesh_to_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_to_volume.cc) | `Resolution Mode` must not be linked; densities are computed directly, not with `OpenVDB`, so values near the surface can differ. |
| Scale Elements | `GeometryNodeScaleElements` | 🟡 Partial | 2/2 | [`node_geo_scale_elements.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_scale_elements.cc) | `FACE` and `EDGE` domains, Uniform and Single Axis modes, field Scale, Center and Axis; islands of connected elements scale about their mean center as in Blender. A linked `Scale Mode` is rejected. |
| Split Edges | `GeometryNodeSplitEdges` | ✅ Supported | 11/12 | [`node_geo_edge_split.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edge_split.cc) |  |
| Subdivide Mesh | `GeometryNodeSubdivideMesh` | ✅ Supported | 4/5 | [`node_geo_mesh_subdivide.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_subdivide.cc) |  |
| Subdivision Surface | `GeometryNodeSubdivisionSurface` | 🟡 Partial | 6/6 | [`node_geo_subdivision_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_subdivision_surface.cc) | `UV Smooth` modes that smooth island boundaries (`Keep Corners` variants, `All`) keep them linear like `Keep Boundaries`; with `Level` above `Quality`, points inside `OpenSubdiv`'s Gregory end-cap regions use exact limit masks, so they can differ slightly. |
| Triangulate | `GeometryNodeTriangulate` | 🟡 Partial | 9/9 | [`node_geo_triangulate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_triangulate.cc) | `Quad Method` and `N-gon Method` must be literal (unlinked). |

### Mesh/Primitives (8/8 applicable: 7 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cone | `GeometryNodeMeshCone` | ✅ Supported | 3/6 | [`node_geo_mesh_primitive_cone.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cone.cc) |  |
| Cube | `GeometryNodeMeshCube` | ✅ Supported | 17/27 | [`node_geo_mesh_primitive_cube.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cube.cc) |  |
| Cylinder | `GeometryNodeMeshCylinder` | ✅ Supported | 11/19 | [`node_geo_mesh_primitive_cylinder.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_cylinder.cc) |  |
| Grid | `GeometryNodeMeshGrid` | ✅ Supported | 24/33 | [`node_geo_mesh_primitive_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_grid.cc) |  |
| Ico Sphere | `GeometryNodeMeshIcoSphere` | ✅ Supported | 7/11 | [`node_geo_mesh_primitive_ico_sphere.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_ico_sphere.cc) |  |
| Mesh Circle | `GeometryNodeMeshCircle` | ✅ Supported | 5/5 | [`node_geo_mesh_primitive_circle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_circle.cc) |  |
| Mesh Line | `GeometryNodeMeshLine` | 🟡 Partial | 13/15 | [`node_geo_mesh_primitive_line.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_line.cc) | `OFFSET` and `END_POINTS` modes; `END_POINTS` with `count_mode=RESOLUTION` rejected. |
| UV Sphere | `GeometryNodeMeshUVSphere` | ✅ Supported | 5/5 | [`node_geo_mesh_primitive_uv_sphere.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_primitive_uv_sphere.cc) |  |

### Mesh/Read (14/14 applicable: 14 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cluster by Connected | `GeometryNodeClusterByConnected` | ✅ Supported | 0/1 | [`node_geo_cluster_by_connected.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cluster_by_connected.cc) |  |
| Edge Angle | `GeometryNodeInputMeshEdgeAngle` | ✅ Supported | 3/3 | [`node_geo_input_mesh_edge_angle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_angle.cc) |  |
| Edge Neighbors | `GeometryNodeInputMeshEdgeNeighbors` | ✅ Supported | 1/1 | [`node_geo_input_mesh_edge_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_neighbors.cc) |  |
| Edge Vertices | `GeometryNodeInputMeshEdgeVertices` | ✅ Supported | 1/2 | [`node_geo_input_mesh_edge_vertices.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_edge_vertices.cc) |  |
| Edges to Face Groups | `GeometryNodeEdgesToFaceGroups` | ✅ Supported | 0/1 | [`node_geo_edges_to_face_groups.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_edges_to_face_groups.cc) |  |
| Face Area | `GeometryNodeInputMeshFaceArea` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_area.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_area.cc) |  |
| Face Group Boundaries | `GeometryNodeMeshFaceSetBoundaries` | ✅ Supported | 0/1 | [`node_geo_mesh_face_group_boundaries.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_face_group_boundaries.cc) |  |
| Face Neighbors | `GeometryNodeInputMeshFaceNeighbors` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_neighbors.cc) |  |
| Face Set | `GeometryNodeToolFaceSet` | ⚪ N/A | — | [`node_geo_tool_face_set.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_face_set.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Is Edge Smooth | `GeometryNodeInputEdgeSmooth` | ✅ Supported | — | [`node_geo_input_edge_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_edge_smooth.cc) |  |
| Is Face Planar | `GeometryNodeInputMeshFaceIsPlanar` | ✅ Supported | 1/1 | [`node_geo_input_mesh_face_is_planar.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_face_is_planar.cc) |  |
| Is Face Smooth | `GeometryNodeInputShadeSmooth` | ✅ Supported | 6/10 | [`node_geo_input_face_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_face_smooth.cc) |  |
| Mesh Island | `GeometryNodeInputMeshIsland` | ✅ Supported | 1/1 | [`node_geo_input_mesh_island.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_island.cc) |  |
| Shortest Edge Paths | `GeometryNodeInputShortestEdgePaths` | ✅ Supported | 1/1 | [`node_geo_input_shortest_edge_paths.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_shortest_edge_paths.cc) |  |
| Vertex Neighbors | `GeometryNodeInputMeshVertexNeighbors` | ✅ Supported | 1/1 | [`node_geo_input_mesh_vertex_neighbors.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_mesh_vertex_neighbors.cc) |  |

### Mesh/Sample (2/2 applicable: 2 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Nearest Surface | `GeometryNodeSampleNearestSurface` | ✅ Supported | 0/1 | [`node_geo_sample_nearest_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_nearest_surface.cc) |  |
| Sample UV Surface | `GeometryNodeSampleUVSurface` | ✅ Supported | 0/2 | [`node_geo_sample_uv_surface.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_uv_surface.cc) |  |

### Mesh/Topology (8/8 applicable: 8 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Corners of Edge | `GeometryNodeCornersOfEdge` | ✅ Supported | — | [`node_geo_mesh_topology_corners_of_edge.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_edge.cc) |  |
| Corners of Face | `GeometryNodeCornersOfFace` | ✅ Supported | 1/1 | [`node_geo_mesh_topology_corners_of_face.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_face.cc) |  |
| Corners of Vertex | `GeometryNodeCornersOfVertex` | ✅ Supported | 1/1 | [`node_geo_mesh_topology_corners_of_vertex.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_corners_of_vertex.cc) |  |
| Edges of Corner | `GeometryNodeEdgesOfCorner` | ✅ Supported | 1/1 | [`node_geo_mesh_topology_edges_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_edges_of_corner.cc) |  |
| Edges of Vertex | `GeometryNodeEdgesOfVertex` | ✅ Supported | 1/1 | [`node_geo_mesh_topology_edges_of_vertex.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_edges_of_vertex.cc) |  |
| Face of Corner | `GeometryNodeFaceOfCorner` | ✅ Supported | 1/1 | [`node_geo_mesh_topology_face_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_face_of_corner.cc) |  |
| Offset Corner in Face | `GeometryNodeOffsetCornerInFace` | ✅ Supported | 2/2 | [`node_geo_mesh_topology_offset_corner_in_face.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_offset_corner_in_face.cc) |  |
| Vertex of Corner | `GeometryNodeVertexOfCorner` | ✅ Supported | 1/1 | [`node_geo_mesh_topology_vertex_of_corner.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_mesh_topology_vertex_of_corner.cc) |  |

### Mesh/UV (3/3 applicable: 0 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Pack UV Islands | `GeometryNodeUVPackIslands` | 🟡 Partial | — | [`node_geo_uv_pack_islands.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_uv_pack_islands.cc) | `Method` is ignored (always bounding boxes); islands are scaled and placed by a simple shelf packer and `Rotate` tries eight angles up to 90°, so layouts differ from Blender. |
| UV Tangent | `GeometryNodeUVTangent` | 🟡 Partial | 0/1 | [`node_geo_uv_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_uv_tangent.cc) | `Method` must not be linked; `Exact` gives faces with more than four corners `Fast` tangents instead of MikkTSpace ones. |
| UV Unwrap | `GeometryNodeUVUnwrap` | 🟡 Partial | 0/1 | [`node_geo_uv_unwrap.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_uv_unwrap.cc) | Every `Method` uses LSCM with two automatic pins (no ABF++ or SLIM); `Fill Holes`, `Iterations` and `No Flip` are ignored; islands are packed by a simple shelf packer, so layouts differ from Blender. |

### Mesh/Write (2/2 applicable: 0 supported, 2 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Face Set | `GeometryNodeToolSetFaceSet` | ⚪ N/A | — | [`node_geo_tool_set_face_set.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tool_set_face_set.cc) | Operator/tool-mode node; unavailable in modifiers. |
| Set Mesh Normal | `GeometryNodeSetMeshNormal` | 🟡 Partial | 0/1 | [`node_geo_set_mesh_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_mesh_normal.cc) | `Tangent Space` stores plain corner vectors like `Free`: they are not averaged per smooth fan, do not follow later deformation, and also change the face and point `Normal`. |
| Set Shade Smooth | `GeometryNodeSetShadeSmooth` | 🟡 Partial | 8/11 | [`node_geo_set_shade_smooth.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_shade_smooth.cc) | `domain=FACE` only (`EDGE` rejected). |

### Output (2/2 applicable: 1 supported, 1 partial, 0 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Enable Output | `NodeEnableOutput` | 🟡 Partial | 1/1 | [`node_geo_enable_output.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_enable_output.cc) | `Enable` must come from constants or modifier inputs (other single values such as scene time are rejected); `MENU`, `BUNDLE`, `CLOSURE`, `MATERIAL`, `IMAGE` and `FONT` types are rejected. |
| Group Output | `NodeGroupOutput` | ✅ Supported | 308/379 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |
| Viewer | `GeometryNodeViewer` | ⚪ N/A | 5/6 | [`node_geo_viewer.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_viewer.cc) | Blender viewport / spreadsheet inspection node. |
| Warning | `GeometryNodeWarning` | ⚪ N/A | 1/1 | [`node_geo_warning.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_warning.cc) | Blender editor diagnostic node. |

### Point (9/9 applicable: 4 supported, 5 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Distribute Points in Grid | `GeometryNodeDistributePointsInGrid` | 🟡 Partial | — | [`node_geo_distribute_points_in_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_in_grid.cc) | `Mode` must not be linked; `Random` uses its own Poisson sampler, not `OpenVDB`'s point scatter, so point positions and counts differ from Blender. |
| Distribute Points in Volume | `GeometryNodeDistributePointsInVolume` | 🟡 Partial | 0/1 | [`node_geo_distribute_points_in_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_in_volume.cc) | `Mode` must not be linked; `Random` uses its own Poisson sampler, not `OpenVDB`'s point scatter, so point positions and counts differ from Blender. |
| Distribute Points on Faces | `GeometryNodeDistributePointsOnFaces` | 🟡 Partial | 3/11 | [`node_geo_distribute_points_on_faces.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_distribute_points_on_faces.cc) | `RANDOM` and `POISSON` ported from Blender (same counts, positions and `id`); byte-color attributes are interpolated as float colors. |
| Points | `GeometryNodePoints` | ✅ Supported | 14/22 | [`node_geo_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points.cc) |  |
| Points to Curves | `GeometryNodePointsToCurves` | ✅ Supported | 1/1 | [`node_geo_points_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_curves.cc) |  |
| Points to SDF Grid | `GeometryNodePointsToSDFGrid` | 🟡 Partial | 0/1 | [`node_geo_points_to_sdf_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_sdf_grid.cc) | Distances are the exact union of point spheres, not `OpenVDB`'s particle rasterizer; band values near the surface can differ. |
| Points to Vertices | `GeometryNodePointsToVertices` | ✅ Supported | 22/32 | [`node_geo_points_to_vertices.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_vertices.cc) |  |
| Points to Volume | `GeometryNodePointsToVolume` | 🟡 Partial | — | [`node_geo_points_to_volume.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_points_to_volume.cc) | `Resolution Mode` must not be linked; densities come from the exact union of point spheres, not `OpenVDB`'s particle rasterizer, so values near the surface can differ. |
| Set Point Radius | `GeometryNodeSetPointRadius` | ✅ Supported | 1/2 | [`node_geo_set_point_radius.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_point_radius.cc) |  |

### Simulation (2/2 applicable: 0 supported, 2 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Simulation Input | `GeometryNodeSimulationInput` | 🟡 Partial | 6/8 | [`node_geo_simulation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_simulation.cc) | No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps. |
| Simulation Output | `GeometryNodeSimulationOutput` | 🟡 Partial | 6/8 | [`node_geo_simulation.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_simulation.cc) | No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps. |
| XPBD Solver | `GeometryNodeXPBDSolver` | ⚪ N/A | — | [`node_geo_xpbd_solver.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_xpbd_solver.cc) | Out of scope for the first version: a physics solver that steps scene state between frames, outside the plugin's parameter-driven evaluation. |

### Texture (10/10 applicable: 7 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Brick Texture | `ShaderNodeTexBrick` | 🟡 Partial | — | [`node_shader_tex_brick.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_brick.cc) | Geometry colors carry no alpha. |
| Checker Texture | `ShaderNodeTexChecker` | 🟡 Partial | — | [`node_shader_tex_checker.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_checker.cc) | Geometry colors carry no alpha. |
| Gabor Texture | `ShaderNodeTexGabor` | ✅ Supported | — | [`node_shader_tex_gabor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gabor.cc) |  |
| Gradient Texture | `ShaderNodeTexGradient` | ✅ Supported | — | [`node_shader_tex_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gradient.cc) |  |
| Image Texture | `GeometryNodeImageTexture` | 🟡 Partial | 1/1 | [`node_geo_image_texture.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_image_texture.cc) | The image must be constant (a value or Image node) and is embedded as floats; animated, movie and sequence images are rejected; byte images use the analytic sRGB curve, within 2.5e-5 of Blender's (only `sRGB` and data color spaces). |
| Magic Texture | `ShaderNodeTexMagic` | ✅ Supported | — | [`node_shader_tex_magic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_magic.cc) |  |
| Noise Texture | `ShaderNodeTexNoise` | ✅ Supported | 2/8 | [`node_shader_tex_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_noise.cc) |  |
| Voronoi Texture | `ShaderNodeTexVoronoi` | ✅ Supported | 4/5 | [`node_shader_tex_voronoi.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_voronoi.cc) |  |
| Wave Texture | `ShaderNodeTexWave` | ✅ Supported | — | [`node_shader_tex_wave.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_wave.cc) |  |
| White Noise Texture | `ShaderNodeTexWhiteNoise` | ✅ Supported | 0/3 | [`node_shader_tex_white_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_white_noise.cc) |  |

### Utilities (4/4 applicable: 0 supported, 4 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Implicit Conversion | `NodeImplicitConversion` | ⚪ N/A | — | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Internal conversion inserted by Blender for socket links. |
| Index Switch | `GeometryNodeIndexSwitch` | 🟡 Partial | 5/7 | [`node_geo_index_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_index_switch.cc) | `MATERIAL`, `IMAGE` and `FONT` values are unsupported. Grids switch only when every item is a grid. An out-of-range index gives the type's default except for `STRING`, `MATRIX`, `BUNDLE` and `CLOSURE` values, which clamp to the nearest item. |
| Menu Switch | `GeometryNodeMenuSwitch` | 🟡 Partial | 3/7 | [`node_geo_menu_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_menu_switch.cc) | A runtime menu selection does not support `STRING`, `MATERIAL`, `IMAGE`, `FONT`, `BUNDLE` or `CLOSURE` values. |
| Random Value | `FunctionNodeRandomValue` | 🟡 Partial | 37/55 | [`node_fn_random_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_random_value.cc) | `FLOAT`, `INT`, `BOOLEAN`, `FLOAT_VECTOR` only. |
| Switch | `GeometryNodeSwitch` | 🟡 Partial | 21/34 | [`node_geo_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_switch.cc) | `MATERIAL`, `IMAGE` and `FONT` values are unsupported. Grids switch only when both inputs are grids. |

### Utilities/Bundle (6/6 applicable: 5 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Bundle | `NodeCombineBundle` | ✅ Supported | 2/4 | [`node_geo_combine_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_combine_bundle.cc) |  |
| Get Bundle Item | `NodeGetBundleItem` | ✅ Supported | 2/2 | [`node_geo_get_bundle_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_bundle_item.cc) |  |
| Get Nested Bundle Paths | `NodeGetNestedBundlePaths` | 🟡 Partial | — | [`node_geo_get_nested_bundle_paths.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_nested_bundle_paths.cc) | `Bundle Type` mode is rejected. |
| Join Bundle | `NodeJoinBundle` | ✅ Supported | 1/1 | [`node_geo_join_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_bundle.cc) |  |
| Separate Bundle | `NodeSeparateBundle` | ✅ Supported | 2/4 | [`node_geo_separate_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_bundle.cc) |  |
| Store Bundle Item | `NodeStoreBundleItem` | ✅ Supported | 1/1 | [`node_geo_store_bundle_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_bundle_item.cc) |  |

### Utilities/Closure (3/3 applicable: 2 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure Input | `NodeClosureInput` | ✅ Supported | 9/12 | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Closure Output | `NodeClosureOutput` | ✅ Supported | 9/12 | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) |  |
| Evaluate Closure | `NodeEvaluateClosure` | 🟡 Partial | 10/11 | [`node_geo_evaluate_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_closure.cc) | The closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else it is rejected; recursion stops after 3 levels. |

### Utilities/Deprecated (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Align Euler to Vector | `FunctionNodeAlignEulerToVector` | ✅ Supported | 1/2 | [`node_fn_align_euler_to_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_align_euler_to_vector.cc) |  |
| Mix (Legacy) | `ShaderNodeMixRGB` | ✅ Supported | — | [`node_shader_mix_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_rgb.cc) |  |
| Rotate Euler | `FunctionNodeRotateEuler` | ✅ Supported | — | [`node_fn_rotate_euler.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_rotate_euler.cc) |  |

### Utilities/Field (7/7 applicable: 6 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Accumulate Field | `GeometryNodeAccumulateField` | ✅ Supported | 1/1 | [`node_geo_accumulate_field.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_accumulate_field.cc) |  |
| Cluster by Distance | `GeometryNodeClusterByDistance` | ✅ Supported | 0/2 | [`node_geo_cluster_by_distance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cluster_by_distance.cc) |  |
| Evaluate at Index | `GeometryNodeFieldAtIndex` | ✅ Supported | 1/2 | [`node_geo_evaluate_at_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_at_index.cc) |  |
| Evaluate on Domain | `GeometryNodeFieldOnDomain` | 🟡 Partial | 1/2 | [`node_geo_evaluate_on_domain.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_on_domain.cc) | `QUATERNION` data type rejected. |
| Field Average | `GeometryNodeFieldAverage` | ✅ Supported | — | [`node_geo_field_average.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_average.cc) |  |
| Field Min & Max | `GeometryNodeFieldMinAndMax` | ✅ Supported | — | [`node_geo_field_min_and_max.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_min_and_max.cc) |  |
| Field Variance | `GeometryNodeFieldVariance` | ✅ Supported | — | [`node_geo_field_variance.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_variance.cc) |  |

### Utilities/For Each Element Zone (2/2 applicable: 2 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| For Each Geometry Element Input | `GeometryNodeForeachGeometryElementInput` | ✅ Supported | 7/11 | [`node_geo_foreach_geometry_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_foreach_geometry_element.cc) |  |
| For Each Geometry Element Output | `GeometryNodeForeachGeometryElementOutput` | ✅ Supported | 7/11 | [`node_geo_foreach_geometry_element.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_foreach_geometry_element.cc) |  |

### Utilities/List (6/6 applicable: 3 supported, 3 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure to List | `GeometryNodeClosureToList` | 🟡 Partial | 0/2 | [`node_geo_closure_to_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure_to_list.cc) | The closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else it is rejected. |
| Field to List | `GeometryNodeFieldToList` | 🟡 Partial | 6/8 | [`node_geo_field_to_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_to_list.cc) | Math, Vector Math, Integer Math, Boolean Math, Compare, Map Range, Clamp, float Mix, Combine XYZ, Separate XYZ, Float to Integer and Value to String run once per item when an input is a list, repeating shorter lists as Blender does; other nodes reject a list input. A list linked into an input that takes no lists reads the type's default, as in Blender. |
| Filter List | `GeometryNodeFilterList` | ✅ Supported | 0/1 | [`node_geo_filter_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_filter_list.cc) |  |
| Get List Item | `GeometryNodeListGetItem` | 🟡 Partial | 5/9 | [`node_geo_list_get_item.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_list_get_item.cc) | A list `Index` gathers the items of number, vector and boolean lists; for other item types it is rejected. |
| List Length | `GeometryNodeListLength` | ✅ Supported | 1/3 | [`node_geo_list_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_list_length.cc) |  |
| Sort List | `GeometryNodeSortList` | ✅ Supported | 1/1 | [`node_geo_sort_list.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sort_list.cc) |  |

### Utilities/Math (10/10 applicable: 8 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bit Math | `FunctionNodeBitMath` | ✅ Supported | 1/1 | [`node_fn_bit_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_bit_math.cc) |  |
| Boolean Math | `FunctionNodeBooleanMath` | ✅ Supported | 5/7 | [`node_fn_boolean_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_boolean_math.cc) |  |
| Clamp | `ShaderNodeClamp` | ✅ Supported | 2/3 | [`node_shader_clamp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_clamp.cc) |  |
| Compare | `FunctionNodeCompare` | 🟡 Partial | 25/34 | [`node_fn_compare.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_compare.cc) | Runtime strings support `Equal`/`Not Equal` only, with Blender's list broadcasting for string lists; data-block operands must be literal (materials and images may come from their input nodes). |
| Float Curve | `ShaderNodeFloatCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Float to Integer | `FunctionNodeFloatToInt` | ✅ Supported | 1/1 | [`node_fn_float_to_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_float_to_int.cc) |  |
| Hash Value | `FunctionNodeHashValue` | 🟡 Partial | — | [`node_fn_hash_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_hash_value.cc) | `STRING` input must be constant. |
| Integer Math | `FunctionNodeIntegerMath` | ✅ Supported | 7/8 | [`node_fn_integer_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_integer_math.cc) |  |
| Map Range | `ShaderNodeMapRange` | ✅ Supported | 6/7 | [`node_shader_map_range.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_map_range.cc) |  |
| Math | `ShaderNodeMath` | ✅ Supported | 37/50 | [`node_shader_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_math.cc) |  |

### Utilities/Matrix (12/12 applicable: 12 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Matrix | `FunctionNodeCombineMatrix` | ✅ Supported | 1/1 | [`node_fn_combine_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_matrix.cc) |  |
| Combine Transform | `FunctionNodeCombineTransform` | ✅ Supported | 1/6 | [`node_fn_combine_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_combine_transform.cc) |  |
| Invert Matrix | `FunctionNodeInvertMatrix` | ✅ Supported | 0/2 | [`node_fn_invert_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_invert_matrix.cc) |  |
| Matrix Determinant | `FunctionNodeMatrixDeterminant` | ✅ Supported | — | [`node_fn_matrix_determinant.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_determinant.cc) |  |
| Matrix SVD | `FunctionNodeMatrixSVD` | ✅ Supported | 1/1 | [`node_fn_matrix_svd.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_svd.cc) |  |
| Multiply Matrices | `FunctionNodeMatrixMultiply` | ✅ Supported | 1/5 | [`node_fn_matrix_multiply.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_matrix_multiply.cc) |  |
| Project Point | `FunctionNodeProjectPoint` | ✅ Supported | — | [`node_fn_project_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_project_point.cc) |  |
| Separate Matrix | `FunctionNodeSeparateMatrix` | ✅ Supported | 1/1 | [`node_fn_separate_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_matrix.cc) |  |
| Separate Transform | `FunctionNodeSeparateTransform` | ✅ Supported | 0/1 | [`node_fn_separate_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_separate_transform.cc) |  |
| Transform Direction | `FunctionNodeTransformDirection` | ✅ Supported | — | [`node_fn_transform_direction.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transform_direction.cc) |  |
| Transform Point | `FunctionNodeTransformPoint` | ✅ Supported | — | [`node_fn_transform_point.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transform_point.cc) |  |
| Transpose Matrix | `FunctionNodeTransposeMatrix` | ✅ Supported | 1/1 | [`node_fn_transpose_matrix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_transpose_matrix.cc) |  |

### Utilities/Repeat Zone (2/2 applicable: 0 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Repeat Input | `GeometryNodeRepeatInput` | 🟡 Partial | 13/18 | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Iterations are capped at 1024. An item whose initial value is a grid carries that grid. |
| Repeat Output | `GeometryNodeRepeatOutput` | 🟡 Partial | 13/18 | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Iterations are capped at 1024. An item whose initial value is a grid carries that grid. |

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

### Utilities/Sound (0/0 applicable: 0 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Sample Sound Frequencies | `GeometryNodeSampleSoundFrequencies` | ⚪ N/A | — | [`node_geo_sample_sound_frequencies.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_sound_frequencies.cc) | Out of scope for the first version: needs sound data and playback time, which generated plugins do not receive. |

### Utilities/Text (16/16 applicable: 1 supported, 15 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Find in String | `FunctionNodeFindInString` | 🟡 Partial | 2/2 | [`node_fn_find_in_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_find_in_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Format String | `FunctionNodeFormatString` | 🟡 Partial | 1/2 | [`node_fn_format_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_format_string.cc) | Runtime strings only; list items are rejected (no per-item broadcasting); cannot feed constant-string sinks (read/remove attribute names, Compare, string queries). |
| Join Strings | `GeometryNodeStringJoin` | 🟡 Partial | 3/3 | [`node_geo_string_join.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_string_join.cc) | Runtime joins cannot feed constant-string sinks. A list input is rejected. |
| Match String | `FunctionNodeMatchString` | 🟡 Partial | 0/1 | [`node_fn_match_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_match_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Replace String | `FunctionNodeReplaceString` | 🟡 Partial | — | [`node_fn_replace_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_replace_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Reverse String | `FunctionNodeReverseString` | 🟡 Partial | 1/1 | [`node_fn_reverse_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_reverse_string.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Set String Case | `FunctionNodeSetStringCase` | 🟡 Partial | 1/1 | [`node_fn_set_string_case.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_set_string_case.cc) | Runtime strings are supported, but a list operand is rejected (no per-item broadcasting); the `Case` of Set String Case must be literal. |
| Slice String | `FunctionNodeSliceString` | 🟡 Partial | 1/1 | [`node_fn_slice_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_slice_string.cc) | Runtime strings are supported, but a list operand is rejected (no per-item broadcasting); the `Case` of Set String Case must be literal. |
| Special Characters | `FunctionNodeInputSpecialCharacters` | 🟡 Partial | — | [`node_fn_input_special_characters.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_special_characters.cc) | Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value. |
| Split String | `FunctionNodeSplitString` | 🟡 Partial | 1/1 | [`node_fn_split_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_split_string.cc) | Use the list through list nodes or a string Compare: other string nodes reject a list operand (no per-item broadcasting), and items cannot feed constant-string sinks (attribute names, string queries). |
| String Length | `FunctionNodeStringLength` | 🟡 Partial | 1/1 | [`node_fn_string_length.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_string_length.cc) | Runtime strings are supported, but a list operand is rejected (no per-item broadcasting); the `Case` of Set String Case must be literal. |
| String to Curves | `GeometryNodeStringToCurves` | 🟡 Partial | 3/5 | [`node_geo_string_to_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_string_to_curves.cc) | Port of Blender's text layout (`vfont_curve.cc`): wrapping, spacing, alignment, overflow modes and pivots. Glyph outlines and widths are measured with Blender's own node at export time (no font is bundled); only printable ASCII and the characters of the exported string literals are exported, so a runtime string with other characters is warned about and lays them out as missing glyphs. Combining marks are rejected, and so is a list of strings. Menus and the `Font` must be literal or come from a Font node. |
| String to Value | `FunctionNodeStringToValue` | 🟡 Partial | 2/2 | [`node_fn_string_to_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_string_to_value.cc) | Parsing reimplements the `fast_float` and `std::from_chars` rules rather than calling them. |
| Tag Filter | `GeometryNodeTagFilter` | ✅ Supported | — | [`node_geo_tag_filter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_tag_filter.cc) |  |
| Trim String | `FunctionNodeTrimString` | 🟡 Partial | 2/2 | [`node_fn_trim_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_trim_string.cc) | Runtime strings are supported, but a list operand is rejected (no per-item broadcasting); the `Case` of Set String Case must be literal. |
| Value to String | `FunctionNodeValueToString` | 🟡 Partial | 2/3 | [`node_fn_value_to_string.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_value_to_string.cc) | Runtime strings only; a list value gives a list of strings, one per item; cannot feed constant-string sinks (read/remove attribute names, Compare, string queries). |

### Utilities/Vector (6/6 applicable: 6 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine XYZ | `ShaderNodeCombineXYZ` | ✅ Supported | 23/34 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Radial Tiling | `ShaderNodeRadialTiling` | ✅ Supported | 1/1 | [`node_shader_radial_tiling.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_radial_tiling.cc) |  |
| Separate XYZ | `ShaderNodeSeparateXYZ` | ✅ Supported | 19/22 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Vector Curves | `ShaderNodeVectorCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Vector Math | `ShaderNodeVectorMath` | ✅ Supported | 20/31 | [`node_shader_vector_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_math.cc) |  |
| Vector Rotate | `ShaderNodeVectorRotate` | ✅ Supported | 0/1 | [`node_shader_vector_rotate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_rotate.cc) |  |

### Volume/Operations (17/17 applicable: 4 supported, 13 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Clip Grid | `GeometryNodeGridClip` | ✅ Supported | 0/1 | [`node_geo_grid_clip.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_clip.cc) |  |
| Field to Grid | `GeometryNodeFieldToGrid` | 🟡 Partial | 0/4 | [`node_geo_field_to_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_field_to_grid.cc) | Tiles are at most 8³; the background value is evaluated at the index-space origin, not `OpenVDB`'s infinite box centre. |
| Grid Dilate & Erode | `GeometryNodeGridDilateAndErode` | 🟡 Partial | 0/1 | [`node_geo_grid_dilate_erode.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_dilate_erode.cc) | `Connectivity` and `Tiles` must not be linked; with `Preserve`, merged blocks are 8³ tiles, never `OpenVDB`'s larger tiles. |
| Grid Mean | `GeometryNodeGridMean` | ✅ Supported | — | [`node_geo_grid_mean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_mean.cc) |  |
| Grid Median | `GeometryNodeGridMedian` | ✅ Supported | — | [`node_geo_grid_median.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_median.cc) |  |
| Grid to Mesh | `GeometryNodeGridToMesh` | 🟡 Partial | 0/7 | [`node_geo_grid_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_to_mesh.cc) | Grid values connect to grid inputs, reroutes, groups, Switch, Index Switch and Repeat zone items. Math, Vector Math, Integer Math, Boolean Math, Compare, Map Range, Clamp, float Mix, Combine XYZ, Separate XYZ and Float to Integer run on every voxel of their grid inputs' union; other nodes, closures and lists reject grids. |
| Grid to Points | `GeometryNodeGridToPoints` | 🟡 Partial | 0/1 | [`node_geo_grid_to_points.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_to_points.cc) | Tiles are at most 8³, so large constant regions give more tile points than Blender. |
| Prune Grid | `GeometryNodeGridPrune` | 🟡 Partial | 0/1 | [`node_geo_grid_prune.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_prune.cc) | `Mode` must not be linked; merged regions are stored as 8³ tiles, and whole 4096³ nodes are not merged by `Threshold` or filled with inside tiles by `SDF`. |
| SDF Grid Boolean | `GeometryNodeSDFGridBoolean` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_boolean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_boolean.cc) | Follows `OpenVDB`'s CSG merge, with lower and upper nodes inferred from the 8³ blocks present. An operand in another transform is rebuilt through Grid to Mesh and Mesh to SDF Grid (level sets) or box-sampled (other grids), so its band values can differ. |
| SDF Grid Fillet | `GeometryNodeSDFGridFillet` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_fillet.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_fillet.cc) | Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning. |
| SDF Grid Laplacian | `GeometryNodeSDFGridLaplacian` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_laplacian.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_laplacian.cc) | Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning. |
| SDF Grid Mean | `GeometryNodeSDFGridMean` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_mean.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_mean.cc) | Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning. |
| SDF Grid Mean Curvature | `GeometryNodeSDFGridMeanCurvature` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_mean_curvature.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_mean_curvature.cc) | Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning. |
| SDF Grid Median | `GeometryNodeSDFGridMedian` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_median.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_median.cc) | Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning. |
| SDF Grid Offset | `GeometryNodeSDFGridOffset` | 🟡 Partial | 0/1 | [`node_geo_sdf_grid_offset.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sdf_grid_offset.cc) | Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning. |
| Volume to Mesh | `GeometryNodeVolumeToMesh` | 🟡 Partial | 1/2 | [`node_geo_volume_to_mesh.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_volume_to_mesh.cc) | `Resolution Mode` must not be linked; several grids are meshed in name order. |
| Voxelize Grid | `GeometryNodeGridVoxelize` | ✅ Supported | — | [`node_geo_grid_voxelize.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_voxelize.cc) |  |

### Volume/Primitives (2/2 applicable: 0 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Cube Grid Topology | `GeometryNodeCubeGridTopology` | 🟡 Partial | 0/3 | [`node_geo_cube_grid_topology.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_cube_grid_topology.cc) | Filled regions are stored as 8³ tiles, never `OpenVDB`'s larger tiles, so tile counts seen by `Voxel Index` and `Grid to Points` can differ. |
| Volume Cube | `GeometryNodeVolumeCube` | 🟡 Partial | 1/3 | [`node_geo_volume_cube.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_volume_cube.cc) | Volume data only feeds other volume nodes (a volume reaching the output is an error); `OpenVDB` tiles larger than 8³ are stored as 8³ blocks. |

### Volume/Read (3/3 applicable: 1 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Get Named Grid | `GeometryNodeGetNamedGrid` | 🟡 Partial | 0/1 | [`node_geo_get_named_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_get_named_grid.cc) | `Name` must be constant; vector grids convert to scalar grids by component average. |
| Grid Info | `GeometryNodeGridInfo` | ✅ Supported | 0/4 | [`node_geo_grid_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_info.cc) |  |
| Voxel Index | `GeometryNodeInputVoxelIndex` | 🟡 Partial | — | [`node_geo_input_voxel_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_voxel_index.cc) | Tiles are at most 8³ (`Extent` 8), and the background sample reports index 0 instead of `OpenVDB`'s infinite box. |

### Volume/Sample (7/7 applicable: 5 supported, 2 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Advect Grid | `GeometryNodeGridAdvect` | 🟡 Partial | 0/1 | [`node_geo_grid_advect.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_advect.cc) | `Integration Scheme` and `Limiter` must not be linked; a grid without uniform voxels passes through without Blender's error. |
| Grid Curl | `GeometryNodeGridCurl` | ✅ Supported | 0/1 | [`node_geo_grid_curl.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_curl.cc) |  |
| Grid Divergence | `GeometryNodeGridDivergence` | ✅ Supported | 0/1 | [`node_geo_grid_divergence.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_divergence.cc) |  |
| Grid Gradient | `GeometryNodeGridGradient` | ✅ Supported | 0/1 | [`node_geo_grid_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_gradient.cc) |  |
| Grid Laplacian | `GeometryNodeGridLaplacian` | ✅ Supported | 0/1 | [`node_geo_grid_laplacian.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_grid_laplacian.cc) |  |
| Sample Grid | `GeometryNodeSampleGrid` | 🟡 Partial | 0/1 | [`node_geo_sample_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_grid.cc) | `Interpolation` must not be linked. |
| Sample Grid Index | `GeometryNodeSampleGridIndex` | ✅ Supported | — | [`node_geo_sample_grid_index.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_sample_grid_index.cc) |  |

### Volume/Write (3/3 applicable: 2 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Set Grid Background | `GeometryNodeSetGridBackground` | ✅ Supported | 0/1 | [`node_geo_set_grid_background.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grid_background.cc) |  |
| Set Grid Transform | `GeometryNodeSetGridTransform` | ✅ Supported | 0/3 | [`node_geo_set_grid_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_set_grid_transform.cc) |  |
| Store Named Grid | `GeometryNodeStoreNamedGrid` | 🟡 Partial | — | [`node_geo_store_named_grid.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_store_named_grid.cc) | `Name` must be constant. |

---

## 5. Shader Nodes Matrix (118 Built-in Nodes)

### Color (13/13 applicable: 11 supported, 2 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Blackbody | `ShaderNodeBlackbody` | ✅ Supported | 1/1 | [`node_shader_blackbody.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_blackbody.cc) |  |
| Brightness/Contrast | `ShaderNodeBrightContrast` | ✅ Supported | 2/2 | [`node_shader_brightness.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_brightness.cc) |  |
| Color Ramp | `ShaderNodeValToRGB` | 🟡 Partial | 1/1 | [`node_shader_color_ramp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_color_ramp.cc) | `Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only. |
| Combine Color | `ShaderNodeCombineColor` | ✅ Supported | 6/7 | [`node_shader_sepcomb_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_color.cc) |  |
| Gamma | `ShaderNodeGamma` | ✅ Supported | 2/2 | [`node_shader_gamma.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_gamma.cc) |  |
| Hue/Saturation/Value | `ShaderNodeHueSaturation` | ✅ Supported | 1/1 | [`node_shader_hueSatVal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_hueSatVal.cc) |  |
| Invert Color | `ShaderNodeInvert` | ✅ Supported | 2/2 | [`node_shader_invert.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_invert.cc) |  |
| Light Falloff | `ShaderNodeLightFalloff` | 🟡 Partial | — | [`node_shader_light_falloff.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_light_falloff.cc) | Follows Cycles with the camera distance as the ray length (EEVEE returns `Strength` unchanged). |
| Mix | `ShaderNodeMix` | ✅ Supported | 6/8 | [`node_shader_mix.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix.cc) |  |
| RGB Curves | `ShaderNodeRGBCurve` | ✅ Supported | 7/7 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| RGB to BW | `ShaderNodeRGBToBW` | ✅ Supported | — | [`node_shader_rgb_to_bw.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_rgb_to_bw.cc) |  |
| Separate Color | `ShaderNodeSeparateColor` | ✅ Supported | 3/3 | [`node_shader_sepcomb_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_color.cc) |  |
| Shader to RGB | `ShaderNodeShaderToRGB` | ⚪ N/A | — | [`node_shader_shader_to_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_shader_to_rgb.cc) | Out of scope for the first version: needs Bevy's lighting evaluated partway through the graph, while the compiler lights one flattened surface once. |
| Wavelength | `ShaderNodeWavelength` | ✅ Supported | 1/1 | [`node_shader_wavelength.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_wavelength.cc) |  |

### Displacement (4/4 applicable: 0 supported, 4 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Bump | `ShaderNodeBump` | 🟡 Partial | 7/7 | [`node_shader_bump.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bump.cc) | Supports `Strength`, `Distance`, `Height`, `Normal`, `invert`; ignores Blender 5.2 `Filter Width`. |
| Displacement | `ShaderNodeDisplacement` | 🟡 Partial | 13/17 | [`node_shader_displacement.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_displacement.cc) | Supports `Height`, `Midlevel`, `Scale`, and `OBJECT`/`WORLD` space; ignores custom `Normal` input socket. The material's Displacement Method is followed: `Bump Only` bumps unlinked closure normals (a linked one is warned), `Displacement and Bump` only displaces (warned). Displaced vertices keep their undisplaced normals (warned). |
| Normal Map | `ShaderNodeNormalMap` | 🟡 Partial | 3/4 | [`node_shader_normal_map.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_normal_map.cc) | `space=TANGENT` on active UV map only (rejects non-tangent space or named UV map). Strength scales the tangent-space XY as in Blender; `OPENGL` and `DIRECTX` conventions; ignores `base`. |
| Vector Displacement | `ShaderNodeVectorDisplacement` | 🟡 Partial | 2/2 | [`node_shader_vector_displacement.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_displacement.cc) | `TANGENT` space assumes non-mirrored UVs; always displaces the vertices, so `Bump Only` and `Displacement and Bump` are warned. |

### Group (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Group | `ShaderNodeGroup` | ✅ Supported | 38/38 | [`node_shader_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_common.cc) |  |
| Group Input | `NodeGroupInput` | ✅ Supported | 8/8 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |
| Group Output | `NodeGroupOutput` | ✅ Supported | 38/38 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Input (14/14 applicable: 1 supported, 13 partial, 0 missing, 7 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Ambient Occlusion | `ShaderNodeAmbientOcclusion` | 🟡 Partial | 0/2 | [`node_shader_ambient_occlusion.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_ambient_occlusion.cc) | Static-baked only (requires exported `bbn_baked_ao` and undriven `Distance`/`Color`); sibling visibility only with `only_local=false` and a linked constant `Normal`. An export with `--no-ao` renders unoccluded (warned). |
| Attribute | `ShaderNodeAttribute` | 🟡 Partial | 0/4 | [`node_shader_attribute.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_attribute.cc) | `attribute_type=GEOMETRY` only (`OBJECT`, `INSTANCER`, `VIEW_LAYER` rejected); `Alpha` reads the attribute's fourth channel (1.0 when the mesh has none). |
| Bevel | `ShaderNodeBevel` | 🟡 Partial | 2/2 | [`node_shader_bevel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bevel.cc) | No rounding: returns its `Normal` input like EEVEE (warned); `Radius` and `samples` ignored. |
| Camera Data | `ShaderNodeCameraData` | 🟡 Partial | 2/2 | [`node_shader_camera.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_camera.cc) | Camera space follows Cycles (+Z forward). |
| Color Attribute | `ShaderNodeVertexColor` | 🟡 Partial | 1/1 | [`node_shader_vertex_color.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vertex_color.cc) | An empty layer name means `Col`, not the active color attribute. |
| Curves Info | `ShaderNodeHairInfo` | ⚪ N/A | — | [`node_shader_hair_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_hair_info.cc) | Hair/curves shading input; Bevy has no hair or curve shading. |
| Fresnel | `ShaderNodeFresnel` | 🟡 Partial | 1/1 | [`node_shader_fresnel.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_fresnel.cc) | Ignores custom `Normal` input socket. |
| Geometry | `ShaderNodeNewGeometry` | 🟡 Partial | 6/6 | [`node_shader_geometry.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_geometry.cc) | `Position`, `Normal`, `True Normal` (same smoothed normal), radial `Tangent`, `Incoming` and `Backfacing`; `Parametric`, `Pointiness` and `Random Per Island` are errors. |
| Layer Weight | `ShaderNodeLayerWeight` | 🟡 Partial | 1/1 | [`node_shader_layer_weight.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_layer_weight.cc) | Ignores custom `Normal` input socket. |
| Light Path | `ShaderNodeLightPath` | 🟡 Partial | — | [`node_shader_light_path.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_light_path.cc) | Bevy shades camera rays only: `Is Camera Ray` is 1, `Ray Length` is the camera distance, other outputs are 0 (warned). |
| Object Info | `ShaderNodeObjectInfo` | 🟡 Partial | 0/1 | [`node_shader_object_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_object_info.cc) | `Random` is hashed from the object's position (warned); `Color`, `Alpha` and pass indices are not exported and are errors. |
| Particle Info | `ShaderNodeParticleInfo` | ⚪ N/A | — | [`node_shader_particle_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_particle_info.cc) | Legacy particle system input; particle systems are not exported. |
| Point Info | `ShaderNodePointInfo` | ⚪ N/A | — | [`node_shader_point_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_point_info.cc) | Point cloud shading input; Bevy has no point cloud rendering. |
| Raycast | `ShaderNodeRaycast` | ⚪ N/A | — | [`node_shader_raycast.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_raycast.cc) | Needs scene ray queries, which Bevy materials cannot make; rejected with an error. |
| Scene Time | `GeometryNodeInputSceneTime` | ✅ Supported | 1/1 | [`node_geo_input_scene_time.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_input_scene_time.cc) |  |
| Tangent | `ShaderNodeTangent` | 🟡 Partial | — | [`node_shader_tangent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tangent.cc) | Named UV maps are not exported; the primary one is used (warned). |
| Texture Coordinate | `ShaderNodeTexCoord` | 🟡 Partial | 64/66 | [`node_shader_tex_coord.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_coord.cc) | `Generated` spans each mesh's bounds (automatic texture space; a custom texture space is not exported); `Object` reference reads the world matrix exported with the node; `Camera` follows Cycles; `Window` reads zero (warned); `Normal` is world space. |
| UV Along Stroke | `ShaderNodeUVAlongStroke` | ⚪ N/A | — | [`node_shader_uv_along_stroke.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_uv_along_stroke.cc) | Freestyle line-style input; outside surface-material profile. |
| UV Map | `ShaderNodeUVMap` | 🟡 Partial | 2/3 | [`node_shader_uvmap.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_uvmap.cc) | Always reads `Uv0` (ignores `uv_map` name). |
| Volume Info | `ShaderNodeVolumeInfo` | ⚪ N/A | — | [`node_shader_volume_info.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_info.cc) | Volume shading input; Bevy surface materials have no volume rendering. |
| Wireframe | `ShaderNodeWireframe` | ⚪ N/A | 0/4 | [`node_shader_wireframe.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_wireframe.cc) | Needs triangle edge distances, which Bevy meshes do not carry; rejected with an error. |

### Input/Constant (6/6 applicable: 6 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Boolean | `FunctionNodeInputBool` | ✅ Supported | 1/1 | [`node_fn_input_bool.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_bool.cc) |  |
| Color | `ShaderNodeRGB` | ✅ Supported | 2/2 | [`node_shader_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_rgb.cc) |  |
| Integer | `FunctionNodeInputInt` | ✅ Supported | 1/1 | [`node_fn_input_int.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_int.cc) |  |
| Menu | `FunctionNodeInputMenu` | ✅ Supported | 1/1 | [`node_fn_input_menu.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_menu.cc) |  |
| Value | `ShaderNodeValue` | ✅ Supported | 10/11 | [`node_shader_value.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_value.cc) |  |
| Vector | `FunctionNodeInputVector` | ✅ Supported | 2/2 | [`node_fn_input_vector.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/function/nodes/node_fn_input_vector.cc) |  |

### Layout (1/1 applicable: 1 supported, 0 partial, 0 missing, 1 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Frame | `NodeFrame` | ⚪ N/A | 4/4 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Visual layout frame; no semantic effect. |
| Reroute | `NodeReroute` | ✅ Supported | 1/1 | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) |  |

### Legacy / Deprecated (2/2 applicable: 2 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Mix (Legacy) | `ShaderNodeMixRGB` | ✅ Supported | — | [`node_shader_mix_rgb.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_rgb.cc) |  |
| Squeeze Value (Legacy) | `ShaderNodeSqueeze` | ✅ Supported | — | [`node_shader_squeeze.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_squeeze.cc) |  |

### Other (1/1 applicable: 0 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Glossy BSDF | `ShaderNodeBsdfAnisotropic` | 🟡 Partial | 9/9 | [`node_shader_bsdf_glossy.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_glossy.cc) | `distribution` ignored; without a linked `Tangent` anisotropy follows the mesh UV tangent, not Blender's radial one (warned); negative `Anisotropy` is clamped to 0. |

### Output (1/1 applicable: 0 supported, 1 partial, 0 missing, 4 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| AOV Output | `ShaderNodeOutputAOV` | ⚪ N/A | — | [`node_shader_output_aov.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_aov.cc) | Compositor AOV pass output; outside surface-material profile. |
| Light Output | `ShaderNodeOutputLight` | ⚪ N/A | — | [`node_shader_output_light.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_light.cc) | Light shader output; outside surface-material profile. |
| Line Style Output | `ShaderNodeOutputLineStyle` | ⚪ N/A | — | [`node_shader_output_linestyle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_linestyle.cc) | Freestyle line-style output; outside surface-material profile. |
| Material Output | `ShaderNodeOutputMaterial` | 🟡 Partial | 109/126 | [`node_shader_output_material.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_material.cc) | Surface closures are flattened into one OpenPBR surface; `Displacement` must link directly from `ShaderNodeDisplacement`; `Volume` rejected, `Thickness` ignored. |
| World Output | `ShaderNodeOutputWorld` | ⚪ N/A | — | [`node_shader_output_world.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_output_world.cc) | World shader output; outside surface-material profile. |

### Shader (15/15 applicable: 1 supported, 14 partial, 0 missing, 8 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Add Shader | `ShaderNodeAddShader` | 🟡 Partial | — | [`node_shader_add_shader.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_add_shader.cc) | Sums color, lobe weights, emission and opacity; roughness, IOR and normals come from the first shader. |
| Background | `ShaderNodeBackground` | ⚪ N/A | — | [`node_shader_background.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_background.cc) | World background shader; outside surface-material profile. |
| Diffuse BSDF | `ShaderNodeBsdfDiffuse` | 🟡 Partial | 30/38 | [`node_shader_bsdf_diffuse.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_diffuse.cc) | `Roughness` only sets specular roughness at IOR 1; no rough diffuse effect. |
| Emission | `ShaderNodeEmission` | ✅ Supported | 26/30 | [`node_shader_emission.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_emission.cc) |  |
| Glass BSDF | `ShaderNodeBsdfGlass` | 🟡 Partial | 2/3 | [`node_shader_bsdf_glass.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_glass.cc) | `distribution` ignored; `Color` tints `base_color` once; no refraction depth unless `StandardMaterial::thickness` is set (warned). |
| Hair BSDF | `ShaderNodeBsdfHair` | ⚪ N/A | — | [`node_shader_bsdf_hair.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_hair.cc) | Hair BSDF for curve rendering; Bevy has no hair or curve shading. |
| Holdout | `ShaderNodeHoldout` | 🟡 Partial | — | [`node_shader_holdout.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_holdout.cc) | Rendered as zero opacity; no film holdout. |
| Metallic BSDF | `ShaderNodeBsdfMetallic` | 🟡 Partial | — | [`node_shader_bsdf_metallic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_metallic.cc) | `Edge Tint` and `distribution` ignored; `PHYSICAL_CONDUCTOR` is reduced to F0; anisotropy without a linked `Tangent` follows the mesh UV tangent (warned). |
| Mix Shader | `ShaderNodeMixShader` | 🟡 Partial | — | [`node_shader_mix_shader.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mix_shader.cc) | Blends surface parameters rather than closures. |
| Principled BSDF | `ShaderNodeBsdfPrincipled` | 🟡 Partial | 24/25 | [`node_shader_bsdf_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_principled.cc) | Linking `Diffuse Roughness`, `Subsurface IOR` or `Specular IOR Level` is an error (constants and `distribution`/`subsurface_method` are ignored; a `Specular IOR Level` other than 0.5 is warned); `Specular Tint` tints dielectric F0, but not the metallic F82 edge tint (warned); `Subsurface Scale`/`Radius`/`Anisotropy` have no Bevy equivalent (warned); subsurface shades as diffuse reflection with the subsurface color, and transmits only on thin walls. |
| Principled Hair BSDF | `ShaderNodeBsdfHairPrincipled` | ⚪ N/A | — | [`node_shader_bsdf_hair_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_hair_principled.cc) | Hair BSDF for curve rendering; Bevy has no hair or curve shading. |
| Principled Volume | `ShaderNodeVolumePrincipled` | ⚪ N/A | 0/1 | [`node_shader_volume_principled.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_principled.cc) | Volume shader; Bevy surface materials have no volume rendering. |
| Ray Portal BSDF | `ShaderNodeBsdfRayPortal` | ⚪ N/A | — | [`node_shader_bsdf_ray_portal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_ray_portal.cc) | Cycles path-tracing portal; no rasterizer equivalent. |
| Refraction BSDF | `ShaderNodeBsdfRefraction` | 🟡 Partial | — | [`node_shader_bsdf_refraction.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_refraction.cc) | `distribution` ignored; also gets Fresnel reflection, like Glass; no refraction depth unless `StandardMaterial::thickness` is set (warned). |
| Sheen BSDF | `ShaderNodeBsdfSheen` | 🟡 Partial | — | [`node_shader_bsdf_sheen.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_sheen.cc) | Approximated as an edge tint; `distribution` ignored. |
| Specular BSDF | `ShaderNodeEeveeSpecular` | 🟡 Partial | — | [`node_shader_eevee_specular.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_eevee_specular.cc) | `Specular` color ignored. |
| Subsurface Scattering | `ShaderNodeSubsurfaceScattering` | 🟡 Partial | — | [`node_shader_subsurface_scattering.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_subsurface_scattering.cc) | Approximated as diffuse reflection with the authored color, unless the surface is thin-walled, where it transmits; `Scale`, `Radius`, `Anisotropy`, `IOR` and method have no Bevy equivalent (warned). |
| Toon BSDF | `ShaderNodeBsdfToon` | 🟡 Partial | — | [`node_shader_bsdf_toon.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_toon.cc) | `Size` maps to roughness; `Smooth` and `component` ignored (no toon banding). |
| Translucent BSDF | `ShaderNodeBsdfTranslucent` | 🟡 Partial | — | [`node_shader_bsdf_translucent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_translucent.cc) | Approximated as diffuse transmission with the authored color. |
| Transparent BSDF | `ShaderNodeBsdfTransparent` | 🟡 Partial | — | [`node_shader_bsdf_transparent.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_bsdf_transparent.cc) | Rendered as zero opacity; `Color` tints `base_color`, not the background seen through a masked or opaque material. |
| Volume Absorption | `ShaderNodeVolumeAbsorption` | ⚪ N/A | — | [`node_shader_volume_absorption.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_absorption.cc) | Volume shader; Bevy surface materials have no volume rendering. |
| Volume Coefficients | `ShaderNodeVolumeCoefficients` | ⚪ N/A | — | [`node_shader_volume_coefficients.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_coefficients.cc) | Volume shader; Bevy surface materials have no volume rendering. |
| Volume Scatter | `ShaderNodeVolumeScatter` | ⚪ N/A | — | [`node_shader_volume_scatter.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_volume_scatter.cc) | Volume shader; Bevy surface materials have no volume rendering. |

### Texture (10/10 applicable: 6 supported, 4 partial, 0 missing, 3 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Brick Texture | `ShaderNodeTexBrick` | ✅ Supported | 2/2 | [`node_shader_tex_brick.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_brick.cc) |  |
| Checker Texture | `ShaderNodeTexChecker` | 🟡 Partial | 27/29 | [`node_shader_tex_checker.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_checker.cc) | An unlinked `Vector` uses object position, not Generated coordinates. |
| Environment Texture | `ShaderNodeTexEnvironment` | ⚪ N/A | 0/2 | [`node_shader_tex_environment.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_environment.cc) | World environment texture; image textures can only be sampled by UV in the material model. |
| Gabor Texture | `ShaderNodeTexGabor` | ✅ Supported | 1/1 | [`node_shader_tex_gabor.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gabor.cc) |  |
| Gradient Texture | `ShaderNodeTexGradient` | 🟡 Partial | 5/5 | [`node_shader_tex_gradient.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_gradient.cc) | An unlinked `Vector` uses object position, not Generated coordinates. |
| IES Texture | `ShaderNodeTexIES` | ⚪ N/A | — | [`node_shader_ies_light.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_ies_light.cc) | IES light profile; used by light shaders, outside surface-material profile. |
| Image Texture | `ShaderNodeTexImage` | 🟡 Partial | 6/7 | [`node_shader_tex_image.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_image.cc) | Samples the mesh UV or any computed vector, with `FLAT`, `BOX` (with blend), `SPHERE` and `TUBE` projection and `Linear` or `Closest` interpolation, as Cycles does. `Cubic` and `Smart` are sampled as `Linear` with a warning; the GPU filters sRGB texels after decoding them, where Cycles decodes after interpolating. |
| Magic Texture | `ShaderNodeTexMagic` | ✅ Supported | 3/3 | [`node_shader_tex_magic.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_magic.cc) |  |
| Noise Texture | `ShaderNodeTexNoise` | 🟡 Partial | 26/30 | [`node_shader_tex_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_noise.cc) | CPU evaluation rounds like Cycles' AVX2 CPU kernel, so high `Detail` matches Cycles; the GPU shader may differ there by about 0.02. |
| Sky Texture | `ShaderNodeTexSky` | ⚪ N/A | 0/2 | [`node_shader_tex_sky.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_sky.cc) | World sky texture; outside surface-material profile. |
| Voronoi Texture | `ShaderNodeTexVoronoi` | ✅ Supported | 12/12 | [`node_shader_tex_voronoi.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_voronoi.cc) |  |
| Wave Texture | `ShaderNodeTexWave` | ✅ Supported | 10/10 | [`node_shader_tex_wave.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_wave.cc) |  |
| White Noise Texture | `ShaderNodeTexWhiteNoise` | ✅ Supported | 2/2 | [`node_shader_tex_white_noise.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_tex_white_noise.cc) |  |

### Utilities (5/5 applicable: 1 supported, 4 partial, 0 missing, 2 N/A)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine Bundle | `NodeCombineBundle` | 🟡 Partial | — | [`node_geo_combine_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_combine_bundle.cc) | Resolved at compile time: the bundle must come from a `Combine Bundle` in the same node tree, else it is an error. |
| Evaluate Closure | `NodeEvaluateClosure` | 🟡 Partial | — | [`node_geo_evaluate_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_evaluate_closure.cc) | Resolved at compile time: the closure must be defined in the same node tree, else it is an error. |
| Implicit Conversion | `NodeImplicitConversion` | ⚪ N/A | — | [`node_common.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/intern/node_common.cc) | Internal conversion inserted by Blender for socket links. |
| Join Bundle | `NodeJoinBundle` | 🟡 Partial | — | [`node_geo_join_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_join_bundle.cc) | Resolved at compile time: every joined bundle must come from a `Combine Bundle` in the same node tree, else it is an error. |
| Menu Switch | `GeometryNodeMenuSwitch` | ✅ Supported | 2/2 | [`node_geo_menu_switch.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_menu_switch.cc) |  |
| Script | `ShaderNodeScript` | ⚪ N/A | — | [`node_shader_script.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_script.cc) | OSL script; requires an OSL runtime that Bevy does not have. |
| Separate Bundle | `NodeSeparateBundle` | 🟡 Partial | — | [`node_geo_separate_bundle.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_separate_bundle.cc) | Resolved at compile time: the bundle must come from a `Combine Bundle` in the same node tree, else it is an error. |

### Utilities/Math (3/3 applicable: 3 supported, 0 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Clamp | `ShaderNodeClamp` | ✅ Supported | — | [`node_shader_clamp.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_clamp.cc) |  |
| Float Curve | `ShaderNodeFloatCurve` | ✅ Supported | — | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Math | `ShaderNodeMath` | ✅ Supported | 25/29 | [`node_shader_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_math.cc) |  |

### Utilities/Vector (10/10 applicable: 9 supported, 1 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Combine XYZ | `ShaderNodeCombineXYZ` | ✅ Supported | 12/12 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Map Range | `ShaderNodeMapRange` | ✅ Supported | 12/12 | [`node_shader_map_range.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_map_range.cc) |  |
| Mapping | `ShaderNodeMapping` | ✅ Supported | 2/2 | [`node_shader_mapping.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_mapping.cc) |  |
| Normal | `ShaderNodeNormal` | ✅ Supported | 1/1 | [`node_shader_normal.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_normal.cc) |  |
| Radial Tiling | `ShaderNodeRadialTiling` | 🟡 Partial | — | [`node_shader_radial_tiling.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_radial_tiling.cc) | Only a constant zero `Roundness`; rounded tiles are an error. |
| Separate XYZ | `ShaderNodeSeparateXYZ` | ✅ Supported | 39/39 | [`node_shader_sepcomb_xyz.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_sepcomb_xyz.cc) |  |
| Vector Curves | `ShaderNodeVectorCurve` | ✅ Supported | 1/1 | [`node_shader_curves.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_curves.cc) |  |
| Vector Math | `ShaderNodeVectorMath` | ✅ Supported | 8/9 | [`node_shader_vector_math.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_math.cc) |  |
| Vector Rotate | `ShaderNodeVectorRotate` | ✅ Supported | — | [`node_shader_vector_rotate.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_rotate.cc) |  |
| Vector Transform | `ShaderNodeVectorTransform` | ✅ Supported | 1/1 | [`node_shader_vector_transform.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/shader/nodes/node_shader_vector_transform.cc) |  |

### Utilities/Zones (4/4 applicable: 0 supported, 4 partial, 0 missing)

| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |
| --- | --- | --- | ---: | --- | --- |
| Closure Input | `NodeClosureInput` | 🟡 Partial | — | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) | Resolved at compile time: the closure must be defined in the same node tree, else it is an error. |
| Closure Output | `NodeClosureOutput` | 🟡 Partial | — | [`node_geo_closure.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_closure.cc) | Resolved at compile time: the closure must be defined in the same node tree, else it is an error. |
| Repeat Input | `GeometryNodeRepeatInput` | 🟡 Partial | — | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Unrolled at compile time: `Iterations` must be a constant no larger than 64, else it is an error. |
| Repeat Output | `GeometryNodeRepeatOutput` | 🟡 Partial | — | [`node_geo_repeat.cc`](https://projects.blender.org/blender/blender/src/tag/v5.2.0/source/blender/nodes/geometry/nodes/node_geo_repeat.cc) | Unrolled at compile time: `Iterations` must be a constant no larger than 64, else it is an error. |
