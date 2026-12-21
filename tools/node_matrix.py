#!/usr/bin/env python3
"""Generate and verify docs/NODE_MATRIX.md against upstream Blender C++ source code.

Reads built-in node registrations, Add-Node UI menu categories, RNA enum tables, and
Principled BSDF socket declarations directly from a Blender source checkout, compares them
against geo-bevy's Geometry Nodes and Shader Nodes compiler crates, and writes a complete
node coverage matrix.
"""

from __future__ import annotations

import argparse
import ast
from collections import defaultdict
from dataclasses import dataclass
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]

# ---------------------------------------------------------------------------
# Audited per-tree metadata for handled, N/A, and mismatched nodes.
# Any node handled by geo_lower / shader_lower that is NOT in *_PARTIAL is
# verified as "Supported" (full primary semantics). Every Partial entry MUST
# carry a concrete limitation note audited against compiler source.
# ---------------------------------------------------------------------------

GEO_NA: dict[str, str] = {
    "NodeFrame": "Visual layout frame; no semantic effect.",
    "NodeImplicitConversion": "Internal conversion inserted by Blender for socket links.",
    "GeometryNodeViewer": "Blender viewport / spreadsheet inspection node.",
    "GeometryNodeWarning": "Blender editor diagnostic node.",
    "GeometryNodeGizmoDial": "Blender viewport editing gizmo.",
    "GeometryNodeGizmoLinear": "Blender viewport editing gizmo.",
    "GeometryNodeGizmoTransform": "Blender viewport editing gizmo.",
    "GeometryNodeTool3DCursor": "Operator/tool-mode node; unavailable in modifiers.",
    "GeometryNodeToolActiveElement": "Operator/tool-mode node; unavailable in modifiers.",
    "GeometryNodeToolFaceSet": "Operator/tool-mode node; unavailable in modifiers.",
    "GeometryNodeToolMousePosition": "Operator/tool-mode node; unavailable in modifiers.",
    "GeometryNodeToolSelection": "Operator/tool-mode node; unavailable in modifiers.",
    "GeometryNodeToolSetFaceSet": "Operator/tool-mode node; unavailable in modifiers.",
    "GeometryNodeToolSetSelection": "Operator/tool-mode node; unavailable in modifiers.",
}

SHADER_NA: dict[str, str] = {
    "NodeFrame": "Visual layout frame; no semantic effect.",
    "NodeImplicitConversion": "Internal conversion inserted by Blender for socket links.",
    "ShaderNodeOutputWorld": "World shader output; outside surface-material profile.",
    "ShaderNodeBackground": "World background shader; outside surface-material profile.",
    "ShaderNodeOutputLight": "Light shader output; outside surface-material profile.",
    "ShaderNodeOutputLineStyle": "Freestyle line-style output; outside surface-material profile.",
    "ShaderNodeUVAlongStroke": "Freestyle line-style input; outside surface-material profile.",
    "ShaderNodeWireframe": "Needs triangle edge distances, which Bevy meshes do not carry; rejected with an error.",
    "ShaderNodeOutputAOV": "Compositor AOV pass output; outside surface-material profile.",
}

# Known mismatches or legacy aliases handled in compiler code that do not match
# a Blender registered bl_idname in that tree.
GEO_COMPILER_ALIASES: dict[str, str] = {
    "GeometryNodeDomainSize": "Legacy alias for `GeometryNodeAttributeDomainSize`.",
    "GeometryNodeBoundingBox": "Legacy alias for `GeometryNodeBoundBox`.",
    "GeometryNodeRemoveNamedAttribute": "Legacy alias for `GeometryNodeRemoveAttribute`.",
}

SHADER_COMPILER_ALIASES: dict[str, str] = {
    "ShaderNodeBsdfGlossy": "Alias Blender registers for `ShaderNodeBsdfAnisotropic` (Glossy BSDF).",
    "ShaderNodeCombineRGB": "Removed in Blender 5.0 (replaced by `ShaderNodeCombineColor`); kept for legacy IR.",
    "ShaderNodeSeparateRGB": "Removed in Blender 5.0 (replaced by `ShaderNodeSeparateColor`); kept for legacy IR.",
}

GEO_MISSING_NOTES: dict[str, str] = {
GEO_MISSING_NOTES: dict[str, str] = {
    "GeometryNodeDeformCurvesOnSurface": "Needs a curves host object attached to a deforming surface mesh (surface_uv_map / rest_position), which is outside the export profile.",
    "GeometryNodeImportVDB": "Requires binary OpenVDB `.vdb` decoding (`zlib`/Blosc compression codecs are not bundled in locked dependencies and no `.vdb` fixtures exist in Blender 5.2 tests).",
    "GeometryNodeSampleSoundFrequencies": "Requires audio strips and FFmpeg decoding, outside the static geometry export profile.",
    "GeometryNodeViewportTransform": "Viewport/tool-context node unavailable in offline modifier evaluation.",
    "GeometryNodeXPBDSolver": "Stateful multi-constraint XPBD physics solver bundle is outside the supported runtime evaluation profile.",
}
}

SHADER_MISSING_NOTES: dict[str, str] = {
    "ShaderNodeParticleInfo": "Legacy Blender particle-system instance state (`Index`, `Age`, `Lifetime`, `Location`, `Size`, `Velocity`, `Angular Velocity`) is not exported.",
    "ShaderNodePointInfo": "Point-cloud primitive shading (`Position`, `Radius`, `Random` per point primitive) is outside Bevy's triangle-mesh surface pipeline.",
    "ShaderNodeRaycast": "Requires dynamic per-fragment BVH scene raytracing, unavailable in Bevy's rasterized PBR surface pass.",
    "ShaderNodeScript": "Requires an Open Shading Language (OSL) compiler and Cycles OSL runtime.",
    "ShaderNodeTexIES": "Photometric `.ies` light-profile datablocks and files are not exported to surface materials.",
    "ShaderNodeVolumeInfo": "Reads 3D volume voxel grids (`Color`, `Density`, `Flame`, `Temperature`), which are not exported to surface materials.",
}

# Audited partial support notes for Geometry Nodes (geo_lower.rs + geo_lower/options.rs)
GEO_PARTIAL: dict[str, str] = {
    "GeometryNodeInterpolateCurves": "Rotation and matrix guide attributes take the closest guide's value; guide materials are not copied.",
    "GeometryNodeSetCurveNormal": "`Mode` must be literal (unlinked).",
    "GeometryNodeSetInstanceTransform": "Shear and projective parts of the matrix are dropped.",
    "GeometryNodeInputInstanceReference": "Numbers collection entries in collection order and other sources by first appearance; Blender's reference order can differ.",
    "GeometryNodeSplitToInstances": "Instances are ordered by ascending `Group ID`; Blender's order can differ for sparse or negative IDs.",
    "GeometryNodeGetGeometryComponent": "`Volume` rejected; `Exists` is false for an empty component; `Type` must be literal.",
    "GeometryNodeSetGeometryName": "Geometry names are not stored; they do not affect evaluated geometry.",
    "GeometryNodeIsViewport": "Always false (final evaluation); Blender's viewport evaluation returns true.",
    "GeometryNodeBake": "Baked data is ignored: inputs pass through. Unlinked geometry and linked non-geometry items are rejected.",
    "GeometryNodeVolumeCube": "Volume data only feeds other volume nodes (a volume reaching the output is an error); `OpenVDB` tiles larger than 8³ are stored as 8³ blocks.",
    "GeometryNodeVolumeToMesh": "`Resolution Mode` must not be linked; several grids are meshed in name order.",
    "GeometryNodeGridToMesh": "Grid values only connect to grid inputs, reroutes, groups, switches, repeat zones, and math nodes.",
    "GeometryNodeStoreNamedGrid": "`Name` must be constant.",
    "GeometryNodeGetNamedGrid": "`Name` must be constant; vector grids convert to scalar grids by component average.",
    "GeometryNodeBoneInfo": "Requires a static exported armature (`referenced_armatures`).",
    "GeometryNodeCameraInfo": "Requires a static exported camera (`referenced_cameras`).",
    "GeometryNodeCollectionChildren": "Requires a static exported collection (`collections`).",
    "GeometryNodeImageInfo": "Requires a static exported image (`referenced_images`); `Frame` input is ignored (`Frame Count` is 1, `FPS` is 0).",
    "GeometryNodeImageTexture": "Requires a static exported image (`referenced_images`); Nearest/Linear/Cubic interpolation with Repeat/Clip/Extend (`Frame` animation input ignored).",
    "GeometryNodeInputActiveCamera": "Returns the scene active camera exported at build time (`active_camera`).",
    "GeometryNodeInputFont": "Produces a constant font datablock reference for `String to Curves`.",
    "GeometryNodeInputImage": "Produces a constant image datablock reference for `Image Texture` and `Image Info`.",
    "GeometryNodeInputMaterial": "Produces a constant material datablock reference; `Set Material` still requires an unlinked material input.",
    "GeometryNodeSelfObject": "Returns the exported root object reference (`asset_name`).",
    "GeometryNodeStringToCurves": "Uses exporter-extracted glyph outlines (`referenced_fonts`); `Font`, `Align X`, `Align Y`, `Pivot Point`, and `Overflow` must be literal.",
    **dict.fromkeys((
        "FunctionNodeInputSpecialCharacters", "FunctionNodeReverseString", "FunctionNodeReplaceString",
        "FunctionNodeSetStringCase", "FunctionNodeSliceString", "FunctionNodeTrimString",
        "FunctionNodeFindInString", "FunctionNodeStringLength", "FunctionNodeMatchString",
    ), "Runtime strings cannot feed constant-string datablock sinks; `Find in String` assumes non-overlapping matches."),
    "GeometryNodeAttributeDomainSize": "Supports `MESH`, `POINTCLOUD`, `CURVE`, `INSTANCES`, `GREASEPENCIL` (`Layer Count`); no `VOLUME` datablock domain.",
    "GeometryNodeBlurAttribute": "Face corner domain passes through unblurred; curves blur points only; colors drop alpha.",
    "GeometryNodeBoundBox": "Realized geometry and editable instances. Driven packed meshes cannot be converted to boxes.",
    "GeometryNodeCaptureAttribute": "Colors drop alpha for geometry storage.",
    "GeometryNodeClosureToList": "The closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else it is rejected.",
    "GeometryNodeCollectionInfo": "`transform_space=ORIGINAL` and `Reset Children=false` only; `RELATIVE` and `Reset Children=true` rejected.",
    "GeometryNodeCurveSpiral": "`Reverse` must be literal (unlinked).",
    "GeometryNodeCurveToMesh": "`Fill Caps` must be literal (unlinked).",
    "GeometryNodeDistributePointsOnFaces": "`RANDOM` and `POISSON` supported, but `POISSON` requires literal `Density Factor = 1.0`.",
    "GeometryNodeFieldAtIndex": "Colors drop alpha.",
    "GeometryNodeFieldOnDomain": "`QUATERNION` data type rejected.",
    "GeometryNodeGetAttributeNames": "Returns a `List<String>`; filter `Data Type` and `Domain` menus must be literal (unlinked).",
    "GeometryNodeImportCSV": "Reads the file at run time; `//` resolves against the exporting .blend directory. Columns are Int or Float only.",
    "GeometryNodeImportOBJ": "Reads the file at run time; `//` resolves against the exporting .blend directory. Drops `vn` normals, `l` edges and material definitions (`usemtl` only sets the slot index).",
    "GeometryNodeImportPLY": "Reads the file at run time; `//` resolves against the exporting .blend directory. Only positions, faces and vertex UVs are kept.",
    "GeometryNodeImportSTL": "Reads the file at run time; `//` resolves against the exporting .blend directory.",
    "GeometryNodeImportText": "Reads the file at run time; `//` resolves against the exporting .blend directory.",
    "GeometryNodeIndexSwitch": "`MATERIAL`, `IMAGE` and `FONT` values are unsupported.",
    "GeometryNodeInputNamedAttribute": "`Name` must be constant; colors drop alpha; `INT8` and 2D integer types read as Float.",
    "GeometryNodeInputNormal": "`Normal` output only (`True Normal` mapped to the same smoothed `FieldNormal`).",
    "GeometryNodeInstanceOnPoints": "`Pick Instance` must be literal (unlinked).",
    "GeometryNodeMaterialSelection": "`Material` must be an unlinked value.",
    "GeometryNodeMenuSwitch": "A runtime menu selection does not support `STRING`, `MATERIAL`, `IMAGE`, `FONT`, `BUNDLE` or `CLOSURE` values.",
    "GeometryNodeMeshLine": "`OFFSET` and `END_POINTS` modes; `END_POINTS` with `count_mode=RESOLUTION` rejected.",
    "GeometryNodeMeshToPoints": "All four source domains (`VERTICES`, `EDGES`, `FACES`, `CORNERS`), adapting attributes onto points.",
    "GeometryNodeObjectInfo": "Supports `Geometry`, `Transform`, `Location`, `Rotation`, `Scale`, `ORIGINAL`/`RELATIVE`, `As Instance`, and exported datablock/object transforms (mesh, curve, Grease Pencil, empty, camera, armature); dynamic switches supported.",
    "GeometryNodeRealizeInstances": "Supports `Selection`, `Realize All`, `Depth`; rejects `Preserve Normals=true`, driven meshes, or missing exported source meshes.",
    "GeometryNodeRemoveAttribute": "Constant name and literal pattern mode. Supports exact matching and a single wildcard.",
    "GeometryNodeRenameAttribute": "`Mode` must be literal; `Old`/`New` must be constant strings.",
    "GeometryNodeRepeatInput": "Iterations are capped at 1024.",
    "GeometryNodeRepeatOutput": "Iterations are capped at 1024.",
    "GeometryNodeReplaceMaterial": "`Old`/`New` must be unlinked material values; an unknown `New` material is rejected.",
    "GeometryNodeResampleCurve": "Count, Length and Evaluated modes with per-spline fields. Mode must be literal.",
    "GeometryNodeSampleCurve": "Rotation and matrix `Value` types rejected; colors drop alpha.",
    "GeometryNodeSampleIndex": "Colors drop alpha.",
    "GeometryNodeMeshBevel": "Blender 5.2 `Edges` and `Vertices` modes with per-edge 4 offsets, `Segments`, superellipse `Shape`, custom `Profile` curve sampling, `Point`/`Edge`/`Face`/`Corner` attribute propagation, and selection outputs (`Vertex Face`, `Edge Face`, `Outer Edge`, `Mid Edge`). Per-corner `Miter`/`Spread` arc overrides are not yet modeled.",
    "GeometryNodeMeshBoolean": "Pure-Rust polygon-preserving CSG for `INTERSECT`, `UNION`, and `DIFFERENCE` (including multi-input `Mesh 2` and `Intersecting Edges`). `Self Intersection`, `Hole Tolerant`, and non-manifold solver errors are accepted as parameters without specialized handling.",
    "GeometryNodeScaleElements": "Supports `FACE` and `EDGE` domains, `UNIFORM` and `SINGLE_AXIS` modes, and arbitrary `Center`/`Axis` fields (defaulting unlinked `Center` to element `Position`).",
    "GeometryNodeSeparateComponents": "`Mesh`, `Point Cloud`, `Curve`, `Instances`, `Grease Pencil` supported; `Volume` rejected.",
    "GeometryNodeSetGreasePencilColor": "Color field carries RGB only (alpha set to 1.0); `Opacity` sets the separate opacity attribute.",
    "GeometryNodeSetMaterial": "`Material` must be an unlinked value naming an exported material (or empty).",
    "GeometryNodeSetShadeSmooth": "`domain=FACE` only (`EDGE` rejected).",
    "GeometryNodeSimulationInput": "No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps.",
    "GeometryNodeSimulationOutput": "No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps.",
    "GeometryNodeStoreNamedAttribute": "Colors drop alpha; `FLOAT2` is stored as Vec3, `INT8`/2D integer types as Float.",
    "GeometryNodeStringJoin": "Runtime joins cannot feed constant-string sinks.",
    "GeometryNodeSwitch": "`MATERIAL`, `IMAGE` and `FONT` values are unsupported.",
    "GeometryNodeTransferAttributes": "`Transferred Names` output unsupported; menus and filters must be literal; `Attribute Names` must come from a constant string, single-item Field to List or Get Attribute Names.",
    "GeometryNodeTranslateInstances": "`Local Space` must be literal (unlinked).",
    "GeometryNodeTriangulate": "`Quad Method` and `N-gon Method` must be literal (unlinked).",
    "FunctionNodeCompare": "Strings and data-block operands are supported; geometry colors omit alpha.",
    "FunctionNodeFormatString": "Supports scalar and list-lifted runtime formatting; cannot feed constant-string sinks.",
    "FunctionNodeHashValue": "`STRING` input must be constant.",
    "FunctionNodeInputColor": "RGB only. Alpha is not represented in geometry fields.",
    "FunctionNodeRandomValue": "`FLOAT`, `INT`, `BOOLEAN`, `FLOAT_VECTOR` only.",
    "FunctionNodeValueToString": "Supports scalar and list-lifted runtime formatting; cannot feed constant-string sinks.",
    "NodeEvaluateClosure": "The closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else it is rejected; recursion stops after 98 nested calls (Blender default stack limit 100).",
    "NodeGetNestedBundlePaths": "`Bundle Type` mode is rejected.",
    "ShaderNodeGamma": "RGB channels only.",
    "ShaderNodeMix": "All 19 RGB blend modes. Geometry colors do not carry alpha.",
    "ShaderNodeMixRGB": "All 19 RGB modes. Geometry colors do not carry alpha.",
    "ShaderNodeTexBrick": "Geometry colors carry no alpha.",
    "ShaderNodeTexChecker": "Geometry colors carry no alpha.",
    "ShaderNodeValToRGB": "`Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only.",
}

# Audited partial support notes for Shader Nodes (shader_lower.rs + openpbr-core)
SHADER_PARTIAL: dict[str, str] = {
    "GeometryNodeRepeatInput": "Unrolled at compile time: `Iterations` must be a constant no larger than 64, else it is an error.",
    "GeometryNodeRepeatOutput": "Unrolled at compile time: `Iterations` must be a constant no larger than 64, else it is an error.",
    "NodeClosureInput": "Resolved at compile time: the closure must be defined in the same node tree, else it is an error.",
    "NodeClosureOutput": "Resolved at compile time: the closure must be defined in the same node tree, else it is an error.",
    "NodeCombineBundle": "Resolved at compile time: the bundle must come from a `Combine Bundle` in the same node tree, else it is an error.",
    "NodeJoinBundle": "Resolved at compile time: every joined bundle must come from a `Combine Bundle` in the same node tree, else it is an error.",
    "NodeEvaluateClosure": "Resolved at compile time: the closure must be defined in the same node tree, else it is an error.",
    "NodeSeparateBundle": "Resolved at compile time: the bundle must come from a `Combine Bundle` in the same node tree, else it is an error.",
    "ShaderNodeAddShader": "Sums color, lobe weights, emission and opacity; roughness, IOR and normals come from the first shader.",
    "ShaderNodeAmbientOcclusion": "Static-baked only (requires exported `bbn_baked_ao` and undriven `Distance`/`Color`); sibling visibility only with `only_local=false` and a linked constant `Normal`.",
    "ShaderNodeAttribute": "`attribute_type=GEOMETRY` only (`OBJECT`, `INSTANCER`, `VIEW_LAYER` rejected); `Alpha` reads the attribute's fourth channel (1.0 when the mesh has none).",
    "ShaderNodeBevel": "Passes through `Normal` (or `WorldNormal` when unlinked) with a warning, matching Blender EEVEE; corner-rounding raytracing is Cycles-only.",
    "ShaderNodeBsdfAnisotropic": "`distribution` ignored; without a linked `Tangent` anisotropy follows the mesh UV tangent, not Blender's radial one (warned); negative `Anisotropy` is clamped to 0.",
    "ShaderNodeBsdfDiffuse": "`Roughness` only sets specular roughness at IOR 1; no rough diffuse effect.",
    "ShaderNodeBsdfGlass": "`distribution` ignored; `Color` tints `base_color` once; no refraction depth unless `StandardMaterial::thickness` is set (warned).",
    "ShaderNodeBsdfHair": "Approximated as an anisotropic OpenPBR surface (`Transmission` component enables diffuse subsurface transmission; warned).",
    "ShaderNodeBsdfHairPrincipled": "Supports `COLOR`, `MELANIN` (Chiang eumelanin/pheomelanin absorption), and `ABSORPTION` modes plus `Roughness`, `Radial Roughness`, `Coat`, `IOR`, and `Offset`, approximated as an anisotropic OpenPBR surface (warned).",
    "ShaderNodeBsdfMetallic": "`Edge Tint` and `distribution` ignored; `PHYSICAL_CONDUCTOR` is reduced to F0; anisotropy without a linked `Tangent` follows the mesh UV tangent (warned).",
    "ShaderNodeBsdfPrincipled": "Linking `Diffuse Roughness`, `Subsurface IOR`, `Specular IOR Level` or `Specular Tint` is an error (constants and `distribution`/`subsurface_method` are ignored); `Subsurface Scale`/`Radius`/`Anisotropy` have no Bevy equivalent (warned).",
    "ShaderNodeBsdfRayPortal": "Approximated as tinted transparency matching Blender EEVEE (warned; `Position`/`Direction` ray teleportation requires path tracing).",
    "ShaderNodeBsdfRefraction": "`distribution` ignored; also gets Fresnel reflection, like Glass; no refraction depth unless `StandardMaterial::thickness` is set (warned).",
    "ShaderNodeBsdfSheen": "Approximated as an edge tint; `distribution` ignored.",
    "ShaderNodeBsdfToon": "`Size` maps to roughness; `Smooth` and `component` ignored (no toon banding).",
    "ShaderNodeBsdfTranslucent": "Approximated as diffuse transmission with the authored color.",
    "ShaderNodeBsdfTransparent": "Rendered as zero opacity; `Color` tints `base_color`, not the background seen through a masked or opaque material.",
    "ShaderNodeBump": "Supports `Strength`, `Distance`, `Height`, `Normal`, `invert`; ignores Blender 5.2 `Filter Width`.",
    "ShaderNodeCameraData": "Camera space follows Cycles (+Z forward).",
    "ShaderNodeDisplacement": "Supports `Height`, `Midlevel`, `Scale`, and `OBJECT`/`WORLD` space; ignores custom `Normal` input socket.",
    "ShaderNodeEeveeSpecular": "`Specular` color ignored.",
    "ShaderNodeFresnel": "Ignores custom `Normal` input socket.",
    "ShaderNodeHairInfo": "Triangle-mesh fallback matching Cycles on non-curve geometry (warned): `Is Strand`/`Intercept`/`Length`/`Thickness` read 0, `Tangent Normal` reads `WorldNormal`, `Random` reads `ObjectRandom`.",
    "ShaderNodeHoldout": "Rendered as zero opacity; no film holdout.",
    "ShaderNodeLayerWeight": "Ignores custom `Normal` input socket.",
    "ShaderNodeLightFalloff": "Evaluates `Quadratic`, `Linear`, and `Constant` with `Smooth` using camera ray distance (warned; per-light ray distance is unavailable in pre-lighting surface evaluation).",
    "ShaderNodeLightPath": "Bevy shades camera rays only: `Is Camera Ray` is 1, `Ray Length` is the camera distance, other outputs are 0 (warned).",
    "ShaderNodeMixShader": "Blends surface parameters rather than closures.",
    "ShaderNodeNewGeometry": "`Position`, `Normal`, `True Normal` (same smoothed normal), radial `Tangent`, `Incoming` and `Backfacing`; `Parametric`, `Pointiness` and `Random Per Island` are errors.",
    "ShaderNodeNormalMap": "Supports `TANGENT`, `OBJECT`, `WORLD`, `BLENDER_OBJECT`, and `BLENDER_WORLD` spaces plus `OPENGL`/`DIRECTX` conventions; secondary named UV maps use primary `Uv0` tangents (warned); `base` displaced-normal toggle ignored.",
    "ShaderNodeObjectInfo": "`Random` is hashed from the object's position (warned); `Color`, `Alpha` and pass indices are not exported and are errors.",
    "ShaderNodeOutputMaterial": "Surface closures are flattened into one OpenPBR surface; `Displacement` supports `ShaderNodeDisplacement` and `ShaderNodeVectorDisplacement`; `Volume` paired with `Surface` approximates homogeneous interior attenuation via `transmission_depth` (volume-only materials without `Surface` are rejected); `Thickness` ignored.",
    "ShaderNodeRadialTiling": "Only a constant zero `Roundness`; rounded tiles are an error.",
    "ShaderNodeShaderToRGB": "Approximates `Color` and `Alpha` from the upstream closure's unlit albedo, transmission, emission, and opacity (warned; dynamic scene lighting cannot run pre-BSDF in OpenPBR).",
    "ShaderNodeSubsurfaceScattering": "Approximated as diffuse transmission with the authored color; `Scale`, `Radius`, `Anisotropy`, `IOR` and method have no Bevy equivalent (warned).",
    "ShaderNodeTangent": "Named UV maps are not exported; the primary one is used (warned).",
    "ShaderNodeTexChecker": "An unlinked `Vector` uses object position, not Generated coordinates.",
    "ShaderNodeTexCoord": "Supports `Generated`, `Normal` (object space), `UV`, `Object` (including reference `object` inverse transform), `Camera`, and `Reflection`; `Window` reads zero (warned).",
    "ShaderNodeTexEnvironment": "Supports `EQUIRECTANGULAR` and `MIRROR_BALL` projections, arbitrary `Vector` expressions (defaulting to `WorldPosition`), and `texture_mapping`; GPU WGSL uses hardware sampler filtering.",
    "ShaderNodeTexGradient": "An unlinked `Vector` uses object position, not Generated coordinates.",
    "ShaderNodeTexImage": "Supports `FLAT`, `TUBE`, `SPHERE`, and `BOX` projections, arbitrary `Vector` expressions and `texture_mapping`, `Linear`/`Closest`/`Cubic` CPU sampling, and `REPEAT`/`EXTEND`/`CLIP`/`MIRROR`; GPU WGSL uses hardware sampler filtering/wrap and ignores `CLIP` border zeroing.",
    "ShaderNodeTexSky": "Supports `PREETHAM`, `HOSEK_WILKIE`, `SINGLE_SCATTERING`, and `MULTIPLE_SCATTERING` across CPU and WGSL; Nishita uses a 16-step (CPU) / 12-step (WGSL) analytic 4-wavelength atmospheric integral rather than Cycles' precomputed 512x128 LUT.",
    "ShaderNodeUVMap": "Always reads `Uv0` (ignores `uv_map` name).",
    "ShaderNodeValToRGB": "`Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only.",
    "ShaderNodeVectorDisplacement": "`TANGENT` space assumes non-mirrored UVs.",
    "ShaderNodeVertexColor": "An empty layer name means `Col`, not the active color attribute.",
    "ShaderNodeVolumeAbsorption": "Supported on `Material Output.Volume` alongside a `Surface` closure as homogeneous OpenPBR interior `transmission_depth` attenuation (warned); volume-only materials are rejected.",
    "ShaderNodeVolumeCoefficients": "Supported on `Material Output.Volume` alongside a `Surface` closure by mapping combined scatter/absorption extinction to OpenPBR `transmission_depth` (warned); volume-only materials are rejected.",
    "ShaderNodeVolumePrincipled": "Supported on `Material Output.Volume` alongside a `Surface` closure as homogeneous OpenPBR interior `transmission_depth` attenuation (warned); volume-only materials and heterogeneous grids are unsupported.",
    "ShaderNodeVolumeScatter": "Supported on `Material Output.Volume` alongside a `Surface` closure as homogeneous OpenPBR interior `transmission_depth` attenuation (warned); multiple-scattering phase and volume-only materials are unsupported.",
}

FALLBACK_GEO_CATEGORIES: dict[str, str] = {
    "NodeFrame": "Layout",
    "NodeReroute": "Layout",
    "NodeGroupInput": "Group",
    "NodeGroupOutput": "Group",
    "GeometryNodeGroup": "Group",
    "GeometryNodeRepeatInput": "Utilities/Repeat Zone",
    "GeometryNodeRepeatOutput": "Utilities/Repeat Zone",
    "GeometryNodeSimulationInput": "Simulation",
    "GeometryNodeSimulationOutput": "Simulation",
    "GeometryNodeForeachGeometryElementInput": "Utilities/For Each Element Zone",
    "GeometryNodeForeachGeometryElementOutput": "Utilities/For Each Element Zone",
    "NodeClosureInput": "Utilities/Closure",
    "NodeClosureOutput": "Utilities/Closure",
    "FunctionNodeInputIntVector": "Input/Constant",
    "ShaderNodeMixRGB": "Utilities/Deprecated",
}

FALLBACK_SHADER_CATEGORIES: dict[str, str] = {
    "NodeFrame": "Layout",
    "NodeReroute": "Layout",
    "NodeGroupInput": "Group",
    "NodeGroupOutput": "Group",
    "ShaderNodeGroup": "Group",
    "GeometryNodeRepeatInput": "Utilities/Zones",
    "GeometryNodeRepeatOutput": "Utilities/Zones",
    "NodeClosureInput": "Utilities/Zones",
    "NodeClosureOutput": "Utilities/Zones",
    "ShaderNodeMixRGB": "Legacy / Deprecated",
    "ShaderNodeSqueeze": "Legacy / Deprecated",
}


@dataclass(frozen=True)
class BlenderNode:
    bl_idname: str
    ui_name: str
    source_path: str
    in_geo: bool
    in_shader: bool
    deprecated: bool


def git_version_info(blender_src: Path) -> tuple[str, str]:
    """Read tag/describe and short commit hash from the Blender git checkout."""
    def run_git(*args: str) -> str:
        res = subprocess.run(
            ["git", "-C", str(blender_src), *args],
            capture_output=True,
            text=True,
            check=False,
        )
        return res.stdout.strip()

    desc = run_git("describe", "--tags", "--exact-match") or run_git("describe", "--tags", "--always")
    sha = run_git("rev-parse", "--short=12", "HEAD")
    return desc or "unknown", sha or "unknown"


def parse_blender_nodes(blender_src: Path) -> dict[str, BlenderNode]:
    """Parse built-in node registrations from Blender's C++ source tree."""
    dirs = [
        blender_src / "source/blender/nodes/geometry",
        blender_src / "source/blender/nodes/function",
        blender_src / "source/blender/nodes/shader",
        blender_src / "source/blender/nodes/intern",
    ]
    base_re = re.compile(
        r"(geo_node_type_base|geo_cmp_node_type_base|fn_node_type_base|fn_cmp_node_type_base|"
        r"sh_node_type_base|sh_geo_node_type_base|common_node_type_base|"
        r"bke::node_type_base_custom|bke::node_type_base)\s*\(([^;]*?)\);",
        re.S,
    )
    id_re = re.compile(r"\"((?:GeometryNode|ShaderNode|FunctionNode|Node)[A-Za-z0-9_]*)\"")

    nodes: dict[str, BlenderNode] = {}
    for directory in dirs:
        for path in sorted(directory.rglob("*.cc")):
            text = path.read_text(errors="replace")
            for match in base_re.finditer(text):
                fn_name, args = match.group(1), match.group(2)
                id_match = id_re.search(args)
                if not id_match:
                    continue
                bl_idname = id_match.group(1)
                if bl_idname == "NodeUndefined":
                    continue

                tail = text[match.end():match.end() + 2500]
                end_reg = tail.find("node_register_type")
                block = tail[:end_reg + 80] if end_reg != -1 else tail[:1200]

                ui_name = bl_idname
                ui_match = re.search(
                    r"ntype(?:\.|->)ui_name\s*=\s*((?:(?:N_|CTX_N_|IFACE_)?\([^)]*\)|\"[^\"]*\")\s*)+;",
                    block,
                )
                if ui_match:
                    raw = ui_match.group(0).split("=", 1)[1]
                    # For CTX_N_(ctx, "Label"), take the last string literal inside the macro.
                    if "CTX_N_" in raw:
                        lits = re.findall(r"\"([^\"]*)\"", raw)
                        ui_name = lits[-1] if lits else bl_idname
                    else:
                        ui_name = "".join(re.findall(r"\"([^\"]*)\"", raw))
                elif fn_name == "bke::node_type_base_custom":
                    strs = re.findall(r"\"([^\"]*)\"", args)
                    if len(strs) >= 2:
                        ui_name = strs[1]

                in_geo = fn_name in {
                    "geo_node_type_base",
                    "geo_cmp_node_type_base",
                    "fn_node_type_base",
                    "fn_cmp_node_type_base",
                    "sh_geo_node_type_base",
                    "common_node_type_base",
                    "bke::node_type_base",
                }
                in_shader = fn_name in {
                    "sh_node_type_base",
                    "sh_geo_node_type_base",
                    "common_node_type_base",
                    "bke::node_type_base",
                }
                if fn_name == "bke::node_type_base_custom":
                    in_geo = bl_idname.startswith("GeometryNode")
                    in_shader = bl_idname.startswith("ShaderNode")

                deprecated = "deprecation_message" in block
                rel_path = str(path.relative_to(blender_src))
                nodes[bl_idname] = BlenderNode(
                    bl_idname=bl_idname,
                    ui_name=ui_name,
                    source_path=rel_path,
                    in_geo=in_geo,
                    in_shader=in_shader,
                    deprecated=deprecated,
                )
    return nodes


def parse_menu_categories(menu_path: Path) -> dict[str, str]:
    """Map bl_idname -> canonical Blender Add-Node menu category path."""
    tree = ast.parse(menu_path.read_text())
    cat_of: dict[str, str] = {}
    for item in tree.body:
        if not isinstance(item, ast.ClassDef):
            continue
        label = None
        mpath = None
        for stmt in item.body:
            if isinstance(stmt, ast.Assign):
                for target in stmt.targets:
                    if isinstance(target, ast.Name) and isinstance(stmt.value, ast.Constant):
                        if target.id == "bl_label":
                            label = str(stmt.value.value)
                        elif target.id == "menu_path":
                            mpath = str(stmt.value.value)
        category = mpath or label or item.name
        for sub in ast.walk(item):
            if not isinstance(sub, ast.Call):
                continue
            # Also detect helper methods like self.color_mix_node(...)
            if isinstance(sub.func, ast.Attribute) and sub.func.attr == "color_mix_node":
                cat_of.setdefault("ShaderNodeMix", category)
            for arg in sub.args:
                if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                    if re.match(r"^(GeometryNode|ShaderNode|FunctionNode|Node)[A-Z]", arg.value):
                        cat_of.setdefault(arg.value, category)
            for kw in sub.keywords:
                if isinstance(kw.value, ast.Constant) and isinstance(kw.value.value, str):
                    if re.match(r"^(GeometryNode|ShaderNode|FunctionNode|Node)[A-Z]", kw.value.value):
                        cat_of.setdefault(kw.value.value, category)
    return cat_of


def parse_cpp_enum_items(path: Path, symbol: str) -> list[str]:
    """Extract RNA enum identifier strings from a Blender C++ EnumPropertyItem[] table."""
    text = path.read_text(errors="replace")
    start = text.find(f"EnumPropertyItem {symbol}[]")
    if start == -1:
        raise ValueError(f"Could not locate {symbol} in {path}")
    end = text.find("};", start)
    block = text[start:end]
    # Match both single-line and multi-line `{ENUM_CONST, "IDENT", ...}` entries,
    # skipping `{0, ...}` sentinels and `RNA_ENUM_ITEM_HEADING(...)`.
    return re.findall(r'\{\s*[A-Za-z_][A-Za-z0-9_:]*\s*,\s*"([A-Z0-9_]+)"', block)


def parse_principled_bsdf_sockets(blender_src: Path) -> list[str]:
    """Extract user-facing Principled BSDF input socket names from Blender C++."""
    path = blender_src / "source/blender/nodes/shader/nodes/node_shader_bsdf_principled.cc"
    text = path.read_text(errors="replace")
    sockets: list[str] = []
    for match in re.finditer(r'add_input<[^>]+>\("([^"]+)"_ustr\)([^;]*)', text):
        name, chain = match.group(1), match.group(2)
        if "is_gpu_internal" in chain:
            continue
        sockets.append(name)
    return sockets


def extract_compiler_handlers() -> tuple[set[str], set[str]]:
    """Scan geo-bevy compiler Rust sources for handled Geometry and Shader bl_idnames."""
    comp_src = ROOT / "crates/bevy_blender_nodes_compiler/src"
    pat = re.compile(r'"((?:GeometryNode|ShaderNode|FunctionNode|Node)[A-Za-z0-9_]*)"')
    ignore = {"GeometryNodeTree", "NodeLink", "NodeTreeInterface"}

    def scan(paths: list[Path]) -> set[str]:
        found: set[str] = set()
        for p in paths:
            # Prefix tests select socket names for a family, not a node handler.
            code = re.sub(r'\.starts_with\(\s*"[^"]*"\s*\)', "", p.read_text())
            code = re.sub(r"//[^\n]*", "", code)
            for m in pat.findall(code):
                if m.startswith("NodeSocket") or m in ignore:
                    continue
                found.add(m)
        return found

    # Validation guards alone do not implement a node.
    modules = [p for p in (comp_src / "geo_lower").rglob("*.rs") if p.name != "options.rs"]
    # Texture nodes are recognised by the shared settings parser used by both lowerings.
    textures = comp_src / "textures.rs"
    geo = scan([comp_src / "geo_lower.rs", textures, *modules])
    shader = scan([comp_src / "shader_lower.rs", textures, *(comp_src / "shader_lower").rglob("*.rs")])
    return geo, shader


def extract_rust_enum_strings(path: Path, impl_type: str) -> list[str]:
    """Extract Blender enum strings accepted by `<impl_type>::from_blender_str`."""
    text = path.read_text()
    start = text.find(f"impl {impl_type}")
    if start == -1:
        raise ValueError(f"Could not find impl {impl_type} in {path}")
    end = text.find("\n}", start)
    block = text[start:end]
    return re.findall(r'"([A-Z0-9_]+)"\s*=>', block)


def extract_openpbr_principled_ports() -> list[str]:
    """Extract mapped Cycles Principled BSDF socket names from openpbr-core."""
    path = ROOT / "crates/openpbr-core/src/cycles.rs"
    text = path.read_text()
    start = text.find("const PRINCIPLED_PORTS")
    end = text.find("];", start)
    return re.findall(r'\("[^"]+",\s*"([^"]+)"\)', text[start:end])


def extract_shader_mix_modes() -> list[str]:
    """Read the shared Geometry and Shader Mix mode mapping."""
    return extract_rust_enum_strings(ROOT / "crates/openpbr-core/src/expr.rs", "ColorBlendMode")


def cross_check_flatpak_blender(blender_nodes: dict[str, BlenderNode]) -> None:
    """Verify 100% agreement between C++-parsed nodes and live Flatpak Blender RNA."""
    probe = """
import bpy, json
geo_tree = bpy.data.node_groups.new("_G", "GeometryNodeTree")
sh_tree = bpy.data.node_groups.new("_S", "ShaderNodeTree")
skip = {"Node", "NodeInternal", "GeometryNode", "ShaderNode", "FunctionNode",
        "CompositorNode", "TextureNode", "NodeCustomGroup", "GeometryNodeCustomGroup",
        "ShaderNodeCustomGroup", "CompositorNodeCustomGroup"}
out = {}
for name in sorted(dir(bpy.types)):
    if name in skip or name.startswith(("CompositorNode", "TextureNode")):
        continue
    cls = getattr(bpy.types, name, None)
    if not isinstance(cls, type) or not issubclass(cls, bpy.types.Node):
        continue
    g = s = False
    try:
        n = geo_tree.nodes.new(name); g = True; geo_tree.nodes.remove(n)
    except Exception:
        pass
    try:
        n = sh_tree.nodes.new(name); s = True; sh_tree.nodes.remove(n)
    except Exception:
        pass
    if g or s:
        out[name] = {"geo": g, "sh": s}
print("MATRIX_JSON:" + json.dumps(out))
"""
    res = subprocess.run(
        [
            "flatpak",
            "run",
            "--command=blender",
            "org.blender.Blender",
            "-b",
            "--factory-startup",
            "--python-exit-code",
            "1",
            "--python-expr",
            probe,
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    payload = [l for l in res.stdout.splitlines() if l.startswith("MATRIX_JSON:")][0][12:]
    live = json.loads(payload)

    cpp_geo = {k for k, v in blender_nodes.items() if v.in_geo}
    cpp_sh = {k for k, v in blender_nodes.items() if v.in_shader}
    live_geo = {k for k, v in live.items() if v["geo"]}
    live_sh = {k for k, v in live.items() if v["sh"]}

    errors = []
    if cpp_geo != live_geo:
        errors.append(f"Geo mismatch: +C++={sorted(cpp_geo - live_geo)} +Live={sorted(live_geo - cpp_geo)}")
    if cpp_sh != live_sh:
        errors.append(f"Shader mismatch: +C++={sorted(cpp_sh - live_sh)} +Live={sorted(live_sh - cpp_sh)}")
    if errors:
        raise SystemExit("Flatpak Blender cross-check failed:\n" + "\n".join(errors))


def classify_tree(
    blender_nodes: dict[str, BlenderNode],
    handled: set[str],
    partial_map: dict[str, str],
    na_map: dict[str, str],
    missing_notes: dict[str, str],
    menu_cats: dict[str, str],
    fallback_cats: dict[str, str],
    tree_attr: str,
) -> list[dict[str, str]]:
    """Classify every Blender node belonging to a tree into Supported/Partial/Missing/N/A."""
    rows: list[dict[str, str]] = []
    for bl_idname, node in sorted(blender_nodes.items()):
        if not getattr(node, tree_attr):
            continue
        category = menu_cats.get(bl_idname) or fallback_cats.get(bl_idname) or (
            "Utilities/Deprecated" if node.deprecated else "Other"
        )
        if bl_idname in na_map:
            status = "N/A"
            note = na_map[bl_idname]
        elif bl_idname in handled:
            if bl_idname in partial_map:
                status = "Partial"
                note = partial_map[bl_idname]
            else:
                status = "Supported"
                note = ""
        else:
            status = "Missing"
            note = missing_notes.get(bl_idname, "Deprecated in Blender." if node.deprecated else "")
        rows.append(
            {
                "category": category,
                "ui_name": node.ui_name,
                "bl_idname": bl_idname,
                "source_path": node.source_path,
                "status": status,
                "note": note,
            }
        )
    return rows


def verify_consistency(
    blender_nodes: dict[str, BlenderNode],
    geo_handled: set[str],
    shader_handled: set[str],
    geo_rows: list[dict[str, str]],
    shader_rows: list[dict[str, str]],
) -> None:
    """Assert zero drift between compiler handlers, metadata tables, and generated rows."""
    blender_geo = {k for k, v in blender_nodes.items() if v.in_geo}
    blender_sh = {k for k, v in blender_nodes.items() if v.in_shader}

    unknown_geo = geo_handled - blender_geo - set(GEO_COMPILER_ALIASES)
    unknown_sh = shader_handled - blender_sh - set(SHADER_COMPILER_ALIASES)
    if unknown_geo:
        raise SystemExit(f"Unaccounted geo_lower bl_idnames not in Blender: {sorted(unknown_geo)}")
    if unknown_sh:
        raise SystemExit(f"Unaccounted shader_lower bl_idnames not in Blender: {sorted(unknown_sh)}")

    stale_geo_partial = set(GEO_PARTIAL) - geo_handled
    stale_sh_partial = set(SHADER_PARTIAL) - shader_handled
    if stale_geo_partial:
        raise SystemExit(f"GEO_PARTIAL entries no longer in geo_lower: {sorted(stale_geo_partial)}")
    if stale_sh_partial:
        raise SystemExit(f"SHADER_PARTIAL entries no longer in shader_lower: {sorted(stale_sh_partial)}")

    for label, rows, registered, handlers, notes, na in (
        ("Geometry", geo_rows, blender_geo, geo_handled, GEO_MISSING_NOTES, GEO_NA),
        ("Shader", shader_rows, blender_sh, shader_handled, SHADER_MISSING_NOTES, SHADER_NA),
    ):
        if {row["bl_idname"] for row in rows} != registered:
            raise SystemExit(f"Incomplete {label} node inventory")
        stale = (set(notes) | set(na)) - registered | (set(notes) & handlers)
        if stale:
            raise SystemExit(f"Stale {label} metadata: {sorted(stale)}")
        seen: set[str] = set()
        for r in rows:
            if r["bl_idname"] in seen:
                raise SystemExit(f"Duplicate {label} row: {r['bl_idname']}")
            seen.add(r["bl_idname"])
            if r["status"] == "Partial" and not r["note"].strip():
                raise SystemExit(f"Partial {label} row missing note: {r['bl_idname']}")


def summarize(rows: list[dict[str, str]]) -> dict[str, int]:
    counts = {"Supported": 0, "Partial": 0, "Missing": 0, "N/A": 0}
    for r in rows:
        counts[r["status"]] += 1
    counts["Total"] = len(rows)
    counts["Applicable"] = counts["Total"] - counts["N/A"]
    counts["Handled"] = counts["Supported"] + counts["Partial"]
    return counts


def pct(num: int, den: int) -> str:
    return f"{(100.0 * num / den):.1f}%" if den else "0.0%"


def render_category_rollup(rows: list[dict[str, str]], top_level: bool) -> list[str]:
    grouped: dict[str, list[dict[str, str]]] = defaultdict(list)
    for r in rows:
        key = r["category"].split("/", 1)[0].strip() if top_level else r["category"]
        grouped[key].append(r)

    lines = [
        "| Category | Total | Supported | Partial | Missing | N/A | Coverage (Handled / Applicable) |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for cat in sorted(grouped):
        c = summarize(grouped[cat])
        cov = pct(c["Handled"], c["Applicable"]) if c["Applicable"] else "—"
        lines.append(
            f"| {cat} | {c['Total']} | {c['Supported']} | {c['Partial']} | {c['Missing']} | {c['N/A']} | {cov} |"
        )
    tot = summarize(rows)
    lines.append(
        f"| **Total** | **{tot['Total']}** | **{tot['Supported']}** | **{tot['Partial']}** | "
        f"**{tot['Missing']}** | **{tot['N/A']}** | **{pct(tot['Handled'], tot['Applicable'])}** |"
    )
    return lines


def add_fixture_counts(rows: list[dict[str, str]], suite: str, tests: dict) -> None:
    """Count fixture membership once per node, separately for each tree."""
    counts: dict[str, list[int]] = defaultdict(lambda: [0, 0])
    for key, result in tests.items():
        if not key.startswith(suite + ":"):
            continue
        if "nodes" not in result:
            raise SystemExit(f"Missing node inventory for {key}. Refresh the parity baseline.")
        for node in set(result["nodes"]):
            counts[node][0] += int(result["status"] == "PASS")
            counts[node][1] += 1
    for row in rows:
        passing, total = counts[row["bl_idname"]]
        row["fixtures"] = f"{passing}/{total}" if total else "—"


def render_node_tables(rows: list[dict[str, str]], tag: str) -> list[str]:
    grouped: dict[str, list[dict[str, str]]] = defaultdict(list)
    for r in rows:
        grouped[r["category"]].append(r)

    lines: list[str] = []
    for cat in sorted(grouped):
        cat_rows = sorted(grouped[cat], key=lambda x: (x["ui_name"].lower(), x["bl_idname"]))
        c = summarize(cat_rows)
        lines.append(
            f"### {cat} ({c['Handled']}/{c['Applicable']} applicable: "
            f"{c['Supported']} supported, {c['Partial']} partial, {c['Missing']} missing"
            + (f", {c['N/A']} N/A" if c["N/A"] else "")
            + ")"
        )
        lines.append("")
        lines.append("| Blender UI Name | `bl_idname` | Status | Fixtures passed / present | Blender Source | Limitations / Notes |")
        lines.append("| --- | --- | --- | ---: | --- | --- |")
        for r in cat_rows:
            status_badge = {
                "Supported": "✅ Supported",
                "Partial": "🟡 Partial",
                "Missing": "❌ Missing",
                "N/A": "⚪ N/A",
            }[r["status"]]
            source = r["source_path"]
            link = f"https://projects.blender.org/blender/blender/src/tag/{tag}/{source}"
            note = r["note"].replace("|", "\\|")
            lines.append(
                f"| {r['ui_name']} | `{r['bl_idname']}` | {status_badge} | {r['fixtures']} | [`{Path(source).name}`]({link}) | {note} |"
            )
        lines.append("")
    return lines


def missing_categories(tree: str, rows: list[dict[str, str]]) -> list[str]:
    groups: dict[str, list[str]] = defaultdict(list)
    for row in rows:
        if row["status"] == "Missing":
            groups[row["category"].split("/")[0]].append(row["ui_name"])
    return [
        f"### {tree} Nodes",
        "",
        *(f"- **{cat} ({len(names)})** — {', '.join(sorted(names))}" for cat, names in sorted(groups.items())),
        "",
    ]


def generate_markdown(
    blender_src: Path,
    blender_nodes: dict[str, BlenderNode],
    geo_handled: set[str],
    shader_handled: set[str],
    geo_rows: list[dict[str, str]],
    shader_rows: list[dict[str, str]],
) -> str:
    tag, sha = git_version_info(blender_src)
    baseline = json.loads((ROOT / "tools/blender_parity/baseline.json").read_text())
    if baseline["blender_version"] != tag:
        raise SystemExit(f"Fixture baseline {baseline['blender_version']} differs from Blender {tag}")
    from blender_parity.fetch_blends import list_blend_entries

    expected = {f"{entry['suite']}:{entry['test_id']}" for entry in list_blend_entries(blender_src, "all", None)}
    if expected != set(baseline["tests"]):
        raise SystemExit("Parity baseline does not cover the upstream fixture set. Refresh both suites.")
    add_fixture_counts(geo_rows, "geo", baseline["tests"])
    add_fixture_counts(shader_rows, "shader", baseline["tests"])
    geo_sum = summarize(geo_rows)
    sh_sum = summarize(shader_rows)

    shared_blender = sorted(k for k, v in blender_nodes.items() if v.in_geo and v.in_shader)
    shared_geo_only = sorted(k for k in shared_blender if k in geo_handled and k not in shader_handled)
    shared_sh_only = sorted(k for k in shared_blender if k in shader_handled and k not in geo_handled)

    # Enum & socket comparisons directly from Blender C++ + geo-bevy Rust
    rna_nt = blender_src / "source/blender/makesrna/intern/rna_nodetree.cc"
    rna_mat = blender_src / "source/blender/makesrna/intern/rna_material.cc"
    math_ops_rs = ROOT / "crates/bevy_blender_nodes_core/src/math_ops.rs"

    b_math = parse_cpp_enum_items(rna_nt, "rna_enum_node_math_items")
    g_math = extract_rust_enum_strings(math_ops_rs, "BlenderMathOp")

    b_vec = parse_cpp_enum_items(rna_nt, "rna_enum_node_vec_math_items")
    g_vec = extract_rust_enum_strings(math_ops_rs, "BlenderVecMathOp")

    b_bool = parse_cpp_enum_items(rna_nt, "rna_enum_node_boolean_math_items")
    g_bool = extract_rust_enum_strings(math_ops_rs, "BooleanMathOp")

    b_int = parse_cpp_enum_items(rna_nt, "rna_enum_node_integer_math_items")
    g_int = extract_rust_enum_strings(math_ops_rs, "IntegerMathOp")
    # Multiply Add lowers into two binary integer instructions.
    if 'if op_str == "MULTIPLY_ADD"' in (ROOT / "crates/bevy_blender_nodes_compiler/src/geo_lower.rs").read_text():
        g_int.append("MULTIPLY_ADD")

    b_cmp = parse_cpp_enum_items(rna_nt, "rna_enum_node_compare_operation_items")
    g_cmp = extract_rust_enum_strings(math_ops_rs, "CompareOp")

    compiler = ROOT / "crates/bevy_blender_nodes_compiler/src"
    compare = (compiler / "geo_lower/compare.rs").read_text()
    g_cmp.extend(re.findall(r'\("RGBA", "(BRIGHTER|DARKER)"\) =>', compare))
    b_round = parse_cpp_enum_items(rna_nt, "rna_enum_node_float_to_int_items")
    g_round = re.findall(r'"([A-Z]+)" => IntegerRounding::', (compiler / "geo_lower.rs").read_text())

    b_blend = parse_cpp_enum_items(rna_mat, "rna_enum_ramp_blend_items")
    s_blend = extract_shader_mix_modes()

    b_principled = parse_principled_bsdf_sockets(blender_src)
    s_principled = extract_openpbr_principled_ports()

    for name, b_items, g_items in (
        ("ShaderNodeMath", b_math, g_math),
        ("ShaderNodeVectorMath", b_vec, g_vec),
        ("FunctionNodeBooleanMath", b_bool, g_bool),
        ("FunctionNodeIntegerMath", b_int, g_int),
        ("FunctionNodeCompare", b_cmp, g_cmp),
        ("FunctionNodeFloatToInt", b_round, g_round),
        ("ShaderNodeMix.blend_type", b_blend, s_blend),
        ("ShaderNodeBsdfPrincipled", b_principled, s_principled),
    ):
        if not b_items or not g_items or len(g_items) != len(set(g_items)):
            raise SystemExit(f"Empty or duplicate operation inventory for {name}")
        extra = set(g_items) - set(b_items)
        if extra:
            raise SystemExit(f"Enum/socket parser mismatch for {name}: geo-bevy items not in Blender: {sorted(extra)}")

    def fmt_diff(all_items: list[str], supported_items: list[str]) -> str:
        missing = [x for x in all_items if x not in supported_items]
        return ", ".join(f"`{x}`" for x in missing) if missing else "*None (all supported)*"

    lines: list[str] = [
        "# Blender Node Coverage Matrix",
        "",
        f"Automated audit comparing upstream **Blender `{tag}`** (commit `{sha}`) C++ node registrations against `geo-bevy`'s Geometry Nodes and Shader Nodes compiler.",
        "",
        "> **Verify without writing** using `python3 -B tools/node_matrix.py --blender-src /path/to/blender --check --check-flatpak-blender`.",
        ">",
        "> **Regenerate:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/node_matrix.py --blender-src /path/to/blender --out docs/NODE_MATRIX.md --verify`",
        ">",
        f"> **Scope:** Covers all **{len(blender_nodes)}** built-in C++ node types usable in `GeometryNodeTree` (**{geo_sum['Total']}**) and `ShaderNodeTree` (**{sh_sum['Total']}**, with **{len(shared_blender)}** shared between both trees). Excludes `CompositorNode*`, legacy `TextureNode*`, and Blender's `.blend`-backed Essential Asset node groups (which decompose into built-in nodes via `GeometryNodeGroup` on export).",
        "",
        "## 1. Executive Summary",
        "",
        "Coverage describes compiler handling. Supported means a handler exists with no recorded limitation. Partial means a known restriction applies. Neither status certifies numerical equivalence. See the [Blender fixture report](PARITY_REPORT.md) for measured results.",
        "",
        "**Fixtures passed / present** counts passing fixtures among those whose inspected trees contain the node. A dash means no recorded occurrence. Disconnected nodes and untested outputs can appear in passing fixtures. Shader tests sample surface inputs. A failure may originate elsewhere in the graph.",
        "",
        "### Overall Coverage",
        "",
        "| Node Tree | Total Built-in | Applicable (excl. N/A) | ✅ Supported | 🟡 Partial | ❌ Missing | ⚪ N/A | Handled / Applicable |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
        f"| **Geometry Nodes** (`GeometryNodeTree`) | {geo_sum['Total']} | {geo_sum['Applicable']} | {geo_sum['Supported']} | {geo_sum['Partial']} | {geo_sum['Missing']} | {geo_sum['N/A']} | **{geo_sum['Handled']}/{geo_sum['Applicable']} ({pct(geo_sum['Handled'], geo_sum['Applicable'])})** |",
        f"| **Shader Nodes** (`ShaderNodeTree`) | {sh_sum['Total']} | {sh_sum['Applicable']} | {sh_sum['Supported']} | {sh_sum['Partial']} | {sh_sum['Missing']} | {sh_sum['N/A']} | **{sh_sum['Handled']}/{sh_sum['Applicable']} ({pct(sh_sum['Handled'], sh_sum['Applicable'])})** |",
        "",
        "### Compiler Legacy Aliases (Not Registered in Blender)",
        "",
        "| Tree | `bl_idname` in Compiler | Status / Explanation |",
        "| --- | --- | --- |",
    ]
    for k, v in sorted(GEO_COMPILER_ALIASES.items()):
        lines.append(f"| Geometry | `{k}` | {v} |")
    for k, v in sorted(SHADER_COMPILER_ALIASES.items()):
        lines.append(f"| Shader | `{k}` | {v} |")

    lines += [
        "",
        "### Cross-Tree Asymmetries (Shared Blender Nodes Handled in Only One Tree)",
        "",
        f"Blender registers **{len(shared_blender)}** node types usable in both `GeometryNodeTree` and `ShaderNodeTree`.",
        "",
        f"- **Handled in Geometry Nodes only ({len(shared_geo_only)}):** "
        + (", ".join(f"`{k}`" for k in shared_geo_only) if shared_geo_only else "*None*"),
        f"- **Handled in Shader Nodes only ({len(shared_sh_only)}):** "
        + (", ".join(f"`{k}`" for k in shared_sh_only) if shared_sh_only else "*None*"),
        "",
        "### Geometry Nodes Rollup by Top-Level Category",
        "",
        *render_category_rollup(geo_rows, top_level=True),
        "",
        "### Shader Nodes Rollup by Top-Level Category",
        "",
        *render_category_rollup(shader_rows, top_level=True),
        "",
        "---",
        "",
        "## 2. Partial Support Deep Dive (Operations, Modes, Sockets & Exporter Boundaries)",
        "",
        "### Multi-Mode Math, Comparison, Blend & Principled BSDF Parity",
        "",
        "| Node / Property | Blender Count | `geo-bevy` Count | Missing in `geo-bevy` |",
        "| --- | ---: | ---: | --- |",
        f"| `ShaderNodeMath.operation` (Geo & Shader) | {len(b_math)} | {len(g_math)} | {fmt_diff(b_math, g_math)} |",
        f"| `ShaderNodeVectorMath.operation` (Geometry) | {len(b_vec)} | {len(g_vec)} | {fmt_diff(b_vec, g_vec)} |",
        f"| `ShaderNodeVectorMath.operation` (Shader) | {len(b_vec)} | {len(g_vec)} | {fmt_diff(b_vec, g_vec)} |",
        f"| `FunctionNodeBooleanMath.operation` | {len(b_bool)} | {len(g_bool)} | {fmt_diff(b_bool, g_bool)} |",
        f"| `FunctionNodeIntegerMath.operation` | {len(b_int)} | {len(g_int)} | {fmt_diff(b_int, g_int)} |",
        f"| `FunctionNodeCompare.operation` | {len(b_cmp)} | {len(g_cmp)} | {fmt_diff(b_cmp, g_cmp)} |",
        f"| `FunctionNodeFloatToInt.rounding_mode` | {len(b_round)} | {len(g_round)} | {fmt_diff(b_round, g_round)} |",
        f"| `ShaderNodeMix.blend_type` (Geo & Shader) | {len(b_blend)} | {len(s_blend)} | {fmt_diff(b_blend, s_blend)} |",
        f"| `ShaderNodeBsdfPrincipled` user inputs | {len(b_principled)} | {len(s_principled)} | {fmt_diff(b_principled, s_principled)} |",
        "",
        "### Exporter & Graph-Level Boundaries (`blender/bevy_blender_nodes_exporter/`)",
        "",
        "- **Muted nodes:** Rejected by `graphs.py` (`muted nodes require bypass wiring`).",
        "- **Modifier interface socket types:** Supports `Float`, `Int`, `Bool`, `Vector`, `Rotation`, `Color`, `Object`, `Collection`, `Material`, `Image`, `Matrix`, `String`, `Menu` (plus `Geometry`); rejects `Texture`, `Bundle`, `Closure`, `Shader`, and modifier attribute-override inputs.",
        "- **Modifiers:** Expects exactly one Geometry Nodes modifier with no other enabled modifiers on the root object.",
        "- **Shader outputs:** Active `ShaderNodeOutputMaterial.Surface` accepts the Principled and other listed BSDFs, `Emission`, `Mix Shader`, `Add Shader` and shader node groups, flattened into one OpenPBR surface. `Volume` is rejected and `Thickness` is ignored.",
        "- **Dynamic updates & GPU stages:** Terminal `SetPosition` offsets can lower to `GpuVertex`; up to 4 driven shape targets fit in the material uniform; `ShaderNodeAmbientOcclusion` requires static baking (plus optional directional sibling visibility for `only_local=false` with a linked constant `Normal`).",
        "",
        "---",
        "",
        "## 3. Missing nodes by tree and category",
        "",
        *missing_categories("Geometry", geo_rows),
        *missing_categories("Shader", shader_rows),
        "---",
        "",
        f"## 4. Geometry Nodes Matrix ({geo_sum['Total']} Built-in Nodes)",
        "",
        *render_node_tables(geo_rows, tag),
        "---",
        "",
        f"## 5. Shader Nodes Matrix ({sh_sum['Total']} Built-in Nodes)",
        "",
        *render_node_tables(shader_rows, tag),
    ]
    return "\n".join(lines).rstrip() + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--blender-src",
        required=True,
        type=Path,
        help="Path to a Blender source checkout (outside /mnt/code).",
    )
    parser.add_argument(
        "--out",
        default=ROOT / "docs/NODE_MATRIX.md",
        type=Path,
        help="Output Markdown file path (default: docs/NODE_MATRIX.md).",
    )
    parser.add_argument(
        "--verify",
        action="store_true",
        help="Run strict drift assertions against compiler handlers and metadata.",
    )
    parser.add_argument(
        "--check-flatpak-blender",
        action="store_true",
        help="Cross-check C++-parsed node set against live Flatpak org.blender.Blender.",
    )
    parser.add_argument("--check", action="store_true", help="Verify the saved matrix without writing it.")
    args = parser.parse_args()

    blender_src = args.blender_src.resolve()
    if not (blender_src / "source/blender/nodes").is_dir():
        parser.error(f"Not a Blender source checkout: {blender_src}")

    blender_nodes = parse_blender_nodes(blender_src)
    if args.check_flatpak_blender:
        cross_check_flatpak_blender(blender_nodes)

    geo_menu = parse_menu_categories(blender_src / "scripts/startup/bl_ui/node_add_menu_geometry.py")
    sh_menu = parse_menu_categories(blender_src / "scripts/startup/bl_ui/node_add_menu_shader.py")
    geo_handled, shader_handled = extract_compiler_handlers()

    geo_rows = classify_tree(
        blender_nodes,
        geo_handled,
        GEO_PARTIAL,
        GEO_NA,
        GEO_MISSING_NOTES,
        geo_menu,
        FALLBACK_GEO_CATEGORIES,
        "in_geo",
    )
    shader_rows = classify_tree(
        blender_nodes,
        shader_handled,
        SHADER_PARTIAL,
        SHADER_NA,
        SHADER_MISSING_NOTES,
        sh_menu,
        FALLBACK_SHADER_CATEGORIES,
        "in_shader",
    )

    if args.verify or args.check:
        verify_consistency(blender_nodes, geo_handled, shader_handled, geo_rows, shader_rows)

    markdown = generate_markdown(
        blender_src,
        blender_nodes,
        geo_handled,
        shader_handled,
        geo_rows,
        shader_rows,
    )
    if args.check:
        if not args.out.is_file() or args.out.read_text() != markdown:
            raise SystemExit(f"Missing or outdated matrix: {args.out}")
        print(f"Verified {args.out}")
        return 0
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(markdown)

    geo_sum = summarize(geo_rows)
    sh_sum = summarize(shader_rows)
    print(
        f"Wrote {args.out}: "
        f"Geo {geo_sum['Handled']}/{geo_sum['Applicable']} "
        f"({geo_sum['Supported']} supported, {geo_sum['Partial']} partial, {geo_sum['Missing']} missing, {geo_sum['N/A']} N/A); "
        f"Shader {sh_sum['Handled']}/{sh_sum['Applicable']} "
        f"({sh_sum['Supported']} supported, {sh_sum['Partial']} partial, {sh_sum['Missing']} missing, {sh_sum['N/A']} N/A)."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
