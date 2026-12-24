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
    "GeometryNodeCurvesToGreasePencil": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeGreasePencilToCurves": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeMergeLayers": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeInputNamedLayerSelection": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeSetGreasePencilColor": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeSetGreasePencilDepth": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeSetGreasePencilSoftness": "Grease Pencil is out of scope for the first version; Bevy has no Grease Pencil geometry.",
    "GeometryNodeViewportTransform": "Reads Blender's editor viewport; a compiled plugin has no editor viewport.",
    "GeometryNodeInputActiveCamera": "Generated plugins evaluate geometry from parameters and exported data only; the scene camera is not an evaluation input.",
    "GeometryNodeCameraInfo": "Generated plugins evaluate geometry from parameters and exported data only; camera components are not evaluation inputs.",
    "GeometryNodeSelfObject": "Only useful through Object Info, but Blender refuses the host's own geometry and generated plugins do not feed the entity transform into evaluation.",
    "GeometryNodeDeformCurvesOnSurface": "Out of scope for the first version: needs a curves object attached to an exported surface mesh with its UV map and rest positions.",
    "GeometryNodeSampleSoundFrequencies": "Out of scope for the first version: needs sound data and playback time, which generated plugins do not receive.",
    "GeometryNodeXPBDSolver": "Out of scope for the first version: a physics solver that steps scene state between frames, outside the plugin's parameter-driven evaluation.",
    "GeometryNodeBoneInfo": "Armatures are not exported, and generated plugins do not feed joint entity transforms into evaluation.",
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
    "ShaderNodeVolumeAbsorption": "Volume shader; Bevy surface materials have no volume rendering.",
    "ShaderNodeVolumeScatter": "Volume shader; Bevy surface materials have no volume rendering.",
    "ShaderNodeVolumePrincipled": "Volume shader; Bevy surface materials have no volume rendering.",
    "ShaderNodeVolumeCoefficients": "Volume shader; Bevy surface materials have no volume rendering.",
    "ShaderNodeBsdfHair": "Hair BSDF for curve rendering; Bevy has no hair or curve shading.",
    "ShaderNodeBsdfHairPrincipled": "Hair BSDF for curve rendering; Bevy has no hair or curve shading.",
    "ShaderNodeBsdfRayPortal": "Cycles path-tracing portal; no rasterizer equivalent.",
    "ShaderNodeScript": "OSL script; requires an OSL runtime that Bevy does not have.",
    "ShaderNodeTexIES": "IES light profile; used by light shaders, outside surface-material profile.",
    "ShaderNodeTexSky": "World sky texture; outside surface-material profile.",
    "ShaderNodeTexEnvironment": "World environment texture; image textures can only be sampled by UV in the material model.",
    "ShaderNodeRaycast": "Needs scene ray queries, which Bevy materials cannot make; rejected with an error.",
    "ShaderNodePointInfo": "Point cloud shading input; Bevy has no point cloud rendering.",
    "ShaderNodeParticleInfo": "Legacy particle system input; particle systems are not exported.",
    "ShaderNodeHairInfo": "Hair/curves shading input; Bevy has no hair or curve shading.",
    "ShaderNodeShaderToRGB": "Out of scope for the first version: needs Bevy's lighting evaluated partway through the graph, while the compiler lights one flattened surface once.",
    "ShaderNodeVolumeInfo": "Volume shading input; Bevy surface materials have no volume rendering.",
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
}

SHADER_MISSING_NOTES: dict[str, str] = {
}

# Audited partial support notes for Geometry Nodes (geo_lower.rs + geo_lower/options.rs)
GEO_PARTIAL: dict[str, str] = {
    "GeometryNodeStringToCurves": "Port of Blender's text layout (`vfont_curve.cc`): wrapping, spacing, alignment, overflow modes and pivots. Glyph outlines and widths are measured with Blender's own node at export time (no font is bundled); only printable ASCII and the characters of the exported string literals are exported, so a runtime string with other characters is warned about and lays them out as missing glyphs. Combining marks are rejected, and so is a list of strings. Menus and the `Font` must be literal or come from a Font node.",
    "GeometryNodeCollectionChildren": "The `Collection` and `Recursive` must be known at compile time; the exporter writes the hierarchy and exports the child collections and their mesh and curve objects. Items read with Get List Item can feed Collection Info and Object Info (any index, including a runtime one).",
    "GeometryNodeInputFont": "Only as the `Font` of String to Curves, which exports its glyphs.",
    "GeometryNodeMeshBevel": "Port of Blender 5.2.0's mesh-native bevel (`geometry/intern/mesh_bevel.cc`): vertex and edge modes, per-edge offsets, miters, spread, segments and the superellipse shape. A custom `Profile` curve is not ported and is rejected at lowering. Byte colors on new corners mix like float colors.",
    "GeometryNodeMeshBoolean": "Uses the pure-Rust `manifold-rust` crate (Apache-2.0); Blender's triangle-to-polygon reassembly is ported. `Manifold` matches Blender's solver; `Exact` and `Float` use its exact-rational robust engine: on the Blender test files the polygons and positions match, but vertex and face order differ from Blender's mesh arrangement, and topology can differ on coplanar cases. Open operands give an empty mesh (with a warning when `Hole Tolerant` is on). Instance meshes in `Mesh 2` must be inline. Per-operand material slots are not remapped.",
    "GeometryNodeInterpolateCurves": "Rotation and matrix guide attributes take the closest guide's value; guide materials are not copied.",
    "GeometryNodeSetCurveNormal": "`Mode` must be literal (unlinked).",
    "GeometryNodeSetInstanceTransform": "Shear and projective parts of the matrix are dropped.",
    "GeometryNodeInputInstanceReference": "Numbers collection entries in collection order and other sources by first appearance; Blender's reference order can differ.",
    "GeometryNodeSplitToInstances": "Instances are ordered by ascending `Group ID`; Blender's order can differ for sparse or negative IDs.",
    "GeometryNodeGetGeometryComponent": "`Volume` and `Grease Pencil` rejected; `Exists` is false for an empty component; `Type` must be literal.",
    "GeometryNodeSetGeometryName": "Geometry names are not stored; they do not affect evaluated geometry.",
    "GeometryNodeIsViewport": "Always false (final evaluation); Blender's viewport evaluation returns true.",
    "GeometryNodeBake": "Baked data is ignored: inputs pass through. Unlinked geometry and linked non-geometry items are rejected.",
    "GeometryNodeVolumeCube": "Volume data only feeds other volume nodes (a volume reaching the output is an error); `OpenVDB` tiles larger than 8³ are stored as 8³ blocks.",
    "GeometryNodeVolumeToMesh": "`Resolution Mode` must not be linked; several grids are meshed in name order.",
    "GeometryNodeGridToMesh": "Grid values connect to grid inputs, reroutes, groups, Switch, Index Switch and Repeat zone items. Math, Vector Math, Integer Math, Boolean Math, Compare, Map Range, Clamp, float Mix, Combine XYZ, Separate XYZ and Float to Integer run on every voxel of their grid inputs' union; other nodes, closures and lists reject grids.",
    "GeometryNodeFieldToList": "Math, Vector Math, Integer Math, Boolean Math, Compare, Map Range, Clamp, float Mix, Combine XYZ, Separate XYZ, Float to Integer and Value to String run once per item when an input is a list, repeating shorter lists as Blender does; other nodes reject a list input. A list linked into an input that takes no lists reads the type's default, as in Blender.",
    "GeometryNodeListGetItem": "A list `Index` gathers the items of number, vector and boolean lists; for other item types it is rejected.",
    "GeometryNodeStoreNamedGrid": "`Name` must be constant.",
    "GeometryNodeGetNamedGrid": "`Name` must be constant; vector grids convert to scalar grids by component average.",
    "GeometryNodeUVTangent": "`Method` must not be linked; `Exact` gives faces with more than four corners `Fast` tangents instead of MikkTSpace ones.",
    "GeometryNodeUVUnwrap": "Every `Method` uses LSCM with two automatic pins (no ABF++ or SLIM); `Fill Holes`, `Iterations` and `No Flip` are ignored; islands are packed by a simple shelf packer, so layouts differ from Blender.",
    "GeometryNodeUVPackIslands": "`Method` is ignored (always bounding boxes); islands are scaled and placed by a simple shelf packer and `Rotate` tries eight angles up to 90°, so layouts differ from Blender.",
    "GeometryNodeCubeGridTopology": "Filled regions are stored as 8³ tiles, never `OpenVDB`'s larger tiles, so tile counts seen by `Voxel Index` and `Grid to Points` can differ.",
    "GeometryNodeInputVoxelIndex": "Tiles are at most 8³ (`Extent` 8), and the background sample reports index 0 instead of `OpenVDB`'s infinite box.",
    "GeometryNodeFieldToGrid": "Tiles are at most 8³; the background value is evaluated at the index-space origin, not `OpenVDB`'s infinite box centre.",
    "GeometryNodeGridToPoints": "Tiles are at most 8³, so large constant regions give more tile points than Blender.",
    "GeometryNodeSampleGrid": "`Interpolation` must not be linked.",
    "GeometryNodeGridDilateAndErode": "`Connectivity` and `Tiles` must not be linked; with `Preserve`, merged blocks are 8³ tiles, never `OpenVDB`'s larger tiles.",
    "GeometryNodeGridAdvect": "`Integration Scheme` and `Limiter` must not be linked; a grid without uniform voxels passes through without Blender's error.",
    "GeometryNodeSDFGridBoolean": "Follows `OpenVDB`'s CSG merge, with lower and upper nodes inferred from the 8³ blocks present. An operand in another transform is rebuilt through Grid to Mesh and Mesh to SDF Grid (level sets) or box-sampled (other grids), so its band values can differ.",
    "GeometryNodeSDFGridOffset": "Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning.",
    "GeometryNodeSDFGridMean": "Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning.",
    "GeometryNodeSDFGridMedian": "Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning.",
    "GeometryNodeSDFGridLaplacian": "Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning.",
    "GeometryNodeSDFGridMeanCurvature": "Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning.",
    "GeometryNodeSDFGridFillet": "Follows `LevelSetFilter` and `LevelSetTracker` (`HJWENO5`, `TVD_RK1`); pruned regions are stored as 8³ tiles, and a grid that is not a level set gives a null grid without Blender's warning.",
    "GeometryNodeGridPrune": "`Mode` must not be linked; merged regions are stored as 8³ tiles, and whole 4096³ nodes are not merged by `Threshold` or filled with inside tiles by `SDF`.",
    "GeometryNodeDistributePointsInVolume": "`Mode` must not be linked; `Random` uses its own Poisson sampler, not `OpenVDB`'s point scatter, so point positions and counts differ from Blender.",
    "GeometryNodeDistributePointsInGrid": "`Mode` must not be linked; `Random` uses its own Poisson sampler, not `OpenVDB`'s point scatter, so point positions and counts differ from Blender.",
    "GeometryNodePointsToSDFGrid": "Distances are the exact union of point spheres, not `OpenVDB`'s particle rasterizer; band values near the surface can differ.",
    "GeometryNodePointsToVolume": "`Resolution Mode` must not be linked; densities come from the exact union of point spheres, not `OpenVDB`'s particle rasterizer, so values near the surface can differ.",
    "GeometryNodeMeshToSDFGrid": "Distances and inside tests are computed directly (triangle distances, scanline sign), not with `OpenVDB`'s mesh converter; band values can differ.",
    "GeometryNodeMeshToDensityGrid": "Densities are computed directly from triangle distances, not with `OpenVDB`'s mesh converter; values near the surface can differ.",
    "GeometryNodeMeshToVolume": "`Resolution Mode` must not be linked; densities are computed directly, not with `OpenVDB`, so values near the surface can differ.",
    "GeometryNodeSetMeshNormal": "`Tangent Space` stores plain corner vectors like `Free`: they are not averaged per smooth fan, do not follow later deformation, and also change the face and point `Normal`.",
    "GeometryNodeConvexHull": "Built with Quickhull on Bullet's integer lattice, so the vertices and faces match Blender's, but their order can differ.",
    "GeometryNodeSubdivisionSurface": "`UV Smooth` modes that smooth island boundaries (`Keep Corners` variants, `All`) keep them linear like `Keep Boundaries`; with `Level` above `Quality`, points inside `OpenSubdiv`'s Gregory end-cap regions use exact limit masks, so they can differ slightly.",
    **dict.fromkeys((
        "FunctionNodeInputSpecialCharacters", "FunctionNodeReverseString", "FunctionNodeReplaceString",
        "FunctionNodeFindInString", "FunctionNodeMatchString",
    ), "Constant folding only (attribute names, comparisons, string queries); not usable as a runtime string value."),
    **dict.fromkeys((
        "FunctionNodeSetStringCase", "FunctionNodeSliceString", "FunctionNodeTrimString",
        "FunctionNodeStringLength",
    ), "Runtime strings are supported, but a list operand is rejected (no per-item broadcasting); the `Case` of Set String Case must be literal."),
    "GeometryNodeAttributeDomainSize": "Supports `MESH`, `POINTCLOUD`, `CURVE`, `INSTANCES`; no `GREASEPENCIL` (`Layer Count`) or `VOLUME`.",
    "GeometryNodeBlurAttribute": "Face corner domain passes through unblurred; curves blur points only.",
    "GeometryNodeBoundBox": "Realized geometry and editable instances. Driven packed meshes cannot be converted to boxes.",
    "GeometryNodeClosureToList": "The closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else it is rejected.",
    "GeometryNodeCollectionInfo": "`transform_space=ORIGINAL` and `Reset Children=false` only; `RELATIVE` and `Reset Children=true` rejected.",
    "GeometryNodeCurveSpiral": "`Reverse` must be literal (unlinked).",
    "GeometryNodeCurveToMesh": "`Fill Caps` must be literal (unlinked).",
    "GeometryNodeDeleteGeometry": "No Grease Pencil `LAYER` domain.",
    "GeometryNodeDistributePointsOnFaces": "`RANDOM` and `POISSON` ported from Blender (same counts, positions and `id`); byte-color attributes are interpolated as float colors.",
    "GeometryNodeDuplicateElements": "Supports `POINT`, `EDGE`, `FACE`, `SPLINE`/`CURVE`, `INSTANCE`; no Grease Pencil `LAYER` domain.",
    "GeometryNodeFieldOnDomain": "`QUATERNION` data type rejected.",
    "GeometryNodeGetAttributeNames": "Only usable as the Transfer Attributes `Attribute Names` source.",
    "GeometryNodeImportCSV": "Reads the file at run time; `//` resolves against the exporting .blend directory. Columns are Int or Float only.",
    "GeometryNodeImportVDB": "The exporter reads the file and packs its grids with the asset, so `Path` must be a literal and the file is not read at run time. Float, Int, Bool and Vector grids with linear transforms only; tiles up to 128³ are stored as 8³ blocks, larger ones and duplicate grid names are errors. Re-export after the file changes.",
    "GeometryNodeImportOBJ": "Reads the file at run time; `//` resolves against the exporting .blend directory. Drops `vn` normals, `l` edges and material definitions (`usemtl` only sets the slot index).",
    "GeometryNodeImportPLY": "Reads the file at run time; `//` resolves against the exporting .blend directory. Only positions, faces and vertex UVs are kept.",
    "GeometryNodeImportSTL": "Reads the file at run time; `//` resolves against the exporting .blend directory.",
    "GeometryNodeImportText": "Reads the file at run time; `//` resolves against the exporting .blend directory.",
    "GeometryNodeIndexSwitch": "`MATERIAL`, `IMAGE` and `FONT` values are unsupported. Grids switch only when every item is a grid. An out-of-range index gives the type's default except for `STRING`, `MATRIX`, `BUNDLE` and `CLOSURE` values, which clamp to the nearest item.",
    "GeometryNodeInputNamedAttribute": "`Name` must be constant; `INT8` and 2D integer types read as Float.",
    "GeometryNodeInputNormal": "`Normal` output only (`True Normal` mapped to the same smoothed `FieldNormal`).",
    "GeometryNodeInstanceOnPoints": "`Pick Instance` must be literal (unlinked). Mesh, point cloud and curve control points are instanced, including those nested in inline instances, but collection entries in the `Points` input are not walked.",
    "GeometryNodeMaterialSelection": "`Material` must be an unlinked value or a Material node.",
    "GeometryNodeInputMaterial": "Resolved at compile time: feeds Set Material, Replace Material, Material Selection and Compare only (not Switch, Index Switch, bundles or zones).",
    "GeometryNodeImageTexture": "The image must be constant (a value or Image node) and is embedded as floats; animated, movie and sequence images are rejected; byte images use the analytic sRGB curve, within 2.5e-5 of Blender's (only `sRGB` and data color spaces).",
    "GeometryNodeImageInfo": "The image must be constant (a value or Image node); movie and sequence images are rejected, so `Frame Count` is 1 and `FPS` 0.",
    "GeometryNodeInputImage": "Resolved at compile time: feeds Image Texture, Image Info and Compare only (not Switch, Index Switch, bundles or zones).",
    "NodeEnableOutput": "`Enable` must come from constants or modifier inputs (other single values such as scene time are rejected); `MENU`, `BUNDLE`, `CLOSURE`, `MATERIAL`, `IMAGE` and `FONT` types are rejected.",
    "GeometryNodeMenuSwitch": "A runtime menu selection does not support `STRING`, `MATERIAL`, `IMAGE`, `FONT`, `BUNDLE` or `CLOSURE` values.",
    "GeometryNodeMeshLine": "`OFFSET` and `END_POINTS` modes; `END_POINTS` with `count_mode=RESOLUTION` rejected.",
    "GeometryNodeMeshToPoints": "All four source domains. Attributes come from the same domain, from Point to any domain, and from Edge, Face or Corner to Point. Other cross-domain attributes, such as Face to Edge, are omitted. As in Blender, builtins, `radius` and the edge and face selection are dropped, and `.select_vert` becomes `.selection`.",
    "GeometryNodeObjectInfo": "`As Instance=false` only; mesh, curve, curves and empty targets only. A curve target's single enabled Geometry Nodes modifier is compiled into the reading tree; a mesh target is read through its modifiers. A curves target exports its geometry after its modifiers, as curves with their point and curve attributes or as the mesh the modifiers output; Free or Z Up normals, custom NURBS knots, or more than one geometry type are rejected. The transform outputs are the matrices exported with the asset and need a fixed object (not switched).",
    "GeometryNodeRaycast": "Rays hit Blender's face triangles, but a ray through an edge shared by two triangles can report the other triangle's `Hit Normal`: Blender's BVH traversal order is not replicated.",
    "GeometryNodeRealizeInstances": "Supports `Selection`, `Realize All`, `Depth`; rejects `Preserve Normals=true`, driven meshes, or missing exported source meshes.",
    "GeometryNodeRemoveAttribute": "Constant name and literal pattern mode. Supports exact matching and a single wildcard.",
    "GeometryNodeRenameAttribute": "`Mode` must be literal; `Old`/`New` must be constant strings.",
    "GeometryNodeRepeatInput": "Iterations are capped at 1024. An item whose initial value is a grid carries that grid.",
    "GeometryNodeRepeatOutput": "Iterations are capped at 1024. An item whose initial value is a grid carries that grid.",
    "GeometryNodeReplaceMaterial": "`Old`/`New` must be unlinked material values or Material nodes; an unknown `New` material is rejected.",
    "GeometryNodeResampleCurve": "Count, Length and Evaluated modes with per-spline fields. Mode must be literal.",
    "GeometryNodeRotateInstances": "`Local Space` must be literal (unlinked); `Pivot Point` may be a field.",
    "GeometryNodeSampleCurve": "Rotation and matrix `Value` types rejected; colors drop alpha.",
    "GeometryNodeSampleIndex": "No Grease Pencil `LAYER` domain.",
    "GeometryNodeScaleElements": "`FACE` and `EDGE` domains, Uniform and Single Axis modes, field Scale, Center and Axis; islands of connected elements scale about their mean center as in Blender. A linked `Scale Mode` is rejected.",
    "GeometryNodeScaleInstances": "`Local Space` must be literal (unlinked); `Center` may be a field; in global space `Scale` must be a constant uniform vector (instances are stored as TRS, which cannot hold shear).",
    "GeometryNodeSeparateComponents": "`Mesh`, `Point Cloud`, `Curve`, `Instances` only; `Grease Pencil` and `Volume` rejected.",
    "GeometryNodeSeparateGeometry": "No Grease Pencil `LAYER` domain.",
    "GeometryNodeSetMaterial": "`Material` must be an unlinked value or a Material node naming an exported material (or empty). Reaches the meshes inside instances, as Blender's `foreach_real_geometry` does.",
    "GeometryNodeSetShadeSmooth": "`domain=FACE` only (`EDGE` rejected).",
    "GeometryNodeSimulationInput": "No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps.",
    "GeometryNodeSimulationOutput": "No baking or cache: re-simulates from the start frame on each evaluation, up to 1024 steps.",
    "GeometryNodeSortElements": "Point, edge, face, curve and instance domains only.",
    "GeometryNodeStoreNamedAttribute": "`BYTE_COLOR` is stored as a float color; `FLOAT2` is stored as Vec3, `INT8`/2D integer types as Float; Grease Pencil `LAYER` domain rejected.",
    "GeometryNodeStringJoin": "Runtime joins cannot feed constant-string sinks. A list input is rejected.",
    "GeometryNodeSwitch": "`MATERIAL`, `IMAGE` and `FONT` values are unsupported. Grids switch only when both inputs are grids.",
    "GeometryNodeTransferAttributes": "`Transferred Names` output unsupported; menus and filters must be literal; `Attribute Names` must come from a constant string, single-item Field to List or Get Attribute Names.",
    "GeometryNodeTranslateInstances": "`Local Space` must be literal (unlinked).",
    "GeometryNodeTriangulate": "`Quad Method` and `N-gon Method` must be literal (unlinked).",
    "FunctionNodeCombineColor": "`RGB` mode only (`HSV`/`HSL` rejected).",
    "FunctionNodeCompare": "Runtime strings support `Equal`/`Not Equal` only, with Blender's list broadcasting for string lists; data-block operands must be literal (materials and images may come from their input nodes).",
    "FunctionNodeFormatString": "Runtime strings only; list items are rejected (no per-item broadcasting); cannot feed constant-string sinks (read/remove attribute names, Compare, string queries).",
    "FunctionNodeHashValue": "`STRING` input must be constant.",
    "FunctionNodeRandomValue": "`FLOAT`, `INT`, `BOOLEAN`, `FLOAT_VECTOR` only.",
    "FunctionNodeSeparateColor": "`RGB` mode only (`HSV`/`HSL` rejected).",
    "FunctionNodeSplitString": "Use the list through list nodes or a string Compare: other string nodes reject a list operand (no per-item broadcasting), and items cannot feed constant-string sinks (attribute names, string queries).",
    "FunctionNodeStringToValue": "Parsing reimplements the `fast_float` and `std::from_chars` rules rather than calling them.",
    "FunctionNodeValueToString": "Runtime strings only; a list value gives a list of strings, one per item; cannot feed constant-string sinks (read/remove attribute names, Compare, string queries).",
    "NodeEvaluateClosure": "The closure must resolve at compile time (not picked by Switch or read from a bundle, list or zone item), else it is rejected; recursion stops after 3 levels.",
    "NodeGetNestedBundlePaths": "`Bundle Type` mode is rejected.",
    "ShaderNodeTexBrick": "Geometry colors carry no alpha.",
    "ShaderNodeTexChecker": "Geometry colors carry no alpha.",
    "ShaderNodeValToRGB": "`B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only.",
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
    "ShaderNodeAmbientOcclusion": "Static-baked only (requires exported `bbn_baked_ao` and undriven `Distance`/`Color`); sibling visibility only with `only_local=false` and a linked constant `Normal`. An export with `--no-ao` renders unoccluded (warned).",
    "ShaderNodeAttribute": "`attribute_type=GEOMETRY` only (`OBJECT`, `INSTANCER`, `VIEW_LAYER` rejected); `Alpha` reads the attribute's fourth channel (1.0 when the mesh has none).",
    "ShaderNodeBsdfAnisotropic": "`distribution` ignored; without a linked `Tangent` anisotropy follows the mesh UV tangent, not Blender's radial one (warned); negative `Anisotropy` is clamped to 0.",
    "ShaderNodeBsdfDiffuse": "`Roughness` only sets specular roughness at IOR 1; no rough diffuse effect.",
    "ShaderNodeBsdfGlass": "`distribution` ignored; `Color` tints `base_color` once; no refraction depth unless `StandardMaterial::thickness` is set (warned).",
    "ShaderNodeBsdfMetallic": "`Edge Tint` and `distribution` ignored; `PHYSICAL_CONDUCTOR` is reduced to F0; anisotropy without a linked `Tangent` follows the mesh UV tangent (warned).",
    "ShaderNodeBsdfPrincipled": "Linking `Diffuse Roughness`, `Subsurface IOR` or `Specular IOR Level` is an error (constants and `distribution`/`subsurface_method` are ignored; a `Specular IOR Level` other than 0.5 is warned); `Specular Tint` tints dielectric F0, but not the metallic F82 edge tint (warned); `Subsurface Scale`/`Radius`/`Anisotropy` have no Bevy equivalent (warned); subsurface shades as diffuse reflection with the subsurface color, and transmits only on thin walls.",
    "ShaderNodeBsdfRefraction": "`distribution` ignored; also gets Fresnel reflection, like Glass; no refraction depth unless `StandardMaterial::thickness` is set (warned).",
    "ShaderNodeBsdfSheen": "Approximated as an edge tint; `distribution` ignored.",
    "ShaderNodeBsdfToon": "`Size` maps to roughness; `Smooth` and `component` ignored (no toon banding).",
    "ShaderNodeBsdfTranslucent": "Approximated as diffuse transmission with the authored color.",
    "ShaderNodeBsdfTransparent": "Rendered as zero opacity; `Color` tints `base_color`, not the background seen through a masked or opaque material.",
    "ShaderNodeBevel": "No rounding: returns its `Normal` input like EEVEE (warned); `Radius` and `samples` ignored.",
    "ShaderNodeBump": "Supports `Strength`, `Distance`, `Height`, `Normal`, `invert`; ignores Blender 5.2 `Filter Width`.",
    "ShaderNodeCameraData": "Camera space follows Cycles (+Z forward).",
    "ShaderNodeDisplacement": "Supports `Height`, `Midlevel`, `Scale`, and `OBJECT`/`WORLD` space; ignores custom `Normal` input socket. The material's Displacement Method is followed: `Bump Only` bumps unlinked closure normals (a linked one is warned), `Displacement and Bump` only displaces (warned). Displaced vertices keep their undisplaced normals (warned).",
    "ShaderNodeEeveeSpecular": "`Specular` color ignored.",
    "ShaderNodeFresnel": "Ignores custom `Normal` input socket.",
    "ShaderNodeHoldout": "Rendered as zero opacity; no film holdout.",
    "ShaderNodeLayerWeight": "Ignores custom `Normal` input socket.",
    "ShaderNodeLightFalloff": "Follows Cycles with the camera distance as the ray length (EEVEE returns `Strength` unchanged).",
    "ShaderNodeLightPath": "Bevy shades camera rays only: `Is Camera Ray` is 1, `Ray Length` is the camera distance, other outputs are 0 (warned).",
    "ShaderNodeMixShader": "Blends surface parameters rather than closures.",
    "ShaderNodeNewGeometry": "`Position`, `Normal`, `True Normal` (same smoothed normal), radial `Tangent`, `Incoming` and `Backfacing`; `Parametric`, `Pointiness` and `Random Per Island` are errors.",
    "ShaderNodeNormalMap": "`space=TANGENT` on active UV map only (rejects non-tangent space or named UV map). Strength scales the tangent-space XY as in Blender; `OPENGL` and `DIRECTX` conventions; ignores `base`.",
    "ShaderNodeObjectInfo": "`Random` is hashed from the object's position (warned); `Color`, `Alpha` and pass indices are not exported and are errors.",
    "ShaderNodeOutputMaterial": "Surface closures are flattened into one OpenPBR surface; `Displacement` must link directly from `ShaderNodeDisplacement`; `Volume` rejected, `Thickness` ignored.",
    "ShaderNodeRadialTiling": "Only a constant zero `Roundness`; rounded tiles are an error.",
    "ShaderNodeSubsurfaceScattering": "Approximated as diffuse reflection with the authored color, unless the surface is thin-walled, where it transmits; `Scale`, `Radius`, `Anisotropy`, `IOR` and method have no Bevy equivalent (warned).",
    "ShaderNodeTangent": "Named UV maps are not exported; the primary one is used (warned).",
    "ShaderNodeTexChecker": "An unlinked `Vector` uses object position, not Generated coordinates.",
    "ShaderNodeTexCoord": "`Generated` spans each mesh's bounds (automatic texture space; a custom texture space is not exported); `Object` reference reads the world matrix exported with the node; `Camera` follows Cycles; `Window` reads zero (warned); `Normal` is world space.",
    "ShaderNodeTexGradient": "An unlinked `Vector` uses object position, not Generated coordinates.",
    "ShaderNodeTexImage": "Samples the mesh UV or any computed vector, with `FLAT`, `BOX` (with blend), `SPHERE` and `TUBE` projection and `Linear` or `Closest` interpolation, as Cycles does. `Cubic` and `Smart` are sampled as `Linear` with a warning; the GPU filters sRGB texels after decoding them, where Cycles decodes after interpolating.",
    "ShaderNodeTexNoise": "CPU evaluation rounds like Cycles' AVX2 CPU kernel, so high `Detail` matches Cycles; the GPU shader may differ there by about 0.02.",
    "ShaderNodeUVMap": "Always reads `Uv0` (ignores `uv_map` name).",
    "ShaderNodeValToRGB": "`Color` output only (`Alpha` ignored); `B_SPLINE`/`CARDINAL` approximated as `Ease`; RGB interpolation only.",
    "ShaderNodeVectorDisplacement": "`TANGENT` space assumes non-mirrored UVs; always displaces the vertices, so `Bump Only` and `Displacement and Bump` are warned.",
    "ShaderNodeVertexColor": "An empty layer name means `Col`, not the active color attribute.",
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
        help="Path to a Blender source checkout, outside this repository.",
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
