# Compiler architecture

An exported Blender object is the compilation unit. Its Geometry Nodes modifier supplies the root graph. Materials, node groups, meshes, curves, collections and parameter sources referenced by the asset travel in the same project bundle. The compiler lowers this description to Rust and shaders. The generated crate runs against the shared Bevy runtime.

## From Blender to Bevy

| Step | Input and output | Implementation |
| --- | --- | --- |
| Extract | Blender object → versioned `.bbn.json` project, prototype pack and textures where required | [Blender extension](../blender/bevy_blender_nodes_exporter) |
| Represent | Named graph trees, socket identifiers, directed links, parameter sources, mesh topology and driver records | [Project and graph IR](../crates/bevy_blender_nodes_ir/src) |
| Lower geometry | Geometry graph → a program of instructions with explicit register dependencies. Fields evaluate on geometry domains such as points or faces | [Geometry lowering](../crates/bevy_blender_nodes_compiler/src/geo_lower.rs) |
| Lower materials | Shader graph → OpenPBR surface inputs and an expression graph. Inputs may hold constants, textures, attributes or expressions | [Shader lowering](../crates/bevy_blender_nodes_compiler/src/shader_lower.rs), [OpenPBR types](../crates/openpbr-core/src/lib.rs) |
| Partition and emit | Analyze parameter dependencies, choose creation and dynamic computations, write plugin source, shaders and static payload | [Analysis](../crates/bevy_blender_nodes_compiler/src/analysis.rs), [code generation](../crates/bevy_blender_nodes_compiler/src/codegen) |
| Run | Bevy components → evaluated geometry, child mesh entities, transforms and material parameters | [Bevy runtime](../crates/bevy_blender_nodes/src/runtime.rs) |

## Where computation runs

A group interface input supplies both a declared type and an exported default. The analyzer follows its use through the graph and reports the stages it affects. For example, an input controlling the number of copies can require new topology. A scalar wired to surface roughness can update a material parameter.

- **CompileTime** covers resources prepared while building the crate, including static payload data and eligible UV expression bakes.
- **CpuCreation** runs geometry instructions when a creation component is added or changed. Values needed by later instructions cross the stage boundary in a creation cache.
- **Simulation** represents external dynamic inputs. The host updates generated component fields. Dynamic CPU instructions can reuse cached geometry to assemble the current pose.
- **GpuVertex** and **GpuFragment** are shader stages. Eligible terminal position offsets and material height feed the vertex stage. Supported material expressions provide surface inputs to Bevy's PBR pipeline in the fragment stage.

The analysis report and the CPU interpreter are available independently of native code generation. Use the interpreter for compiler diagnostics and differential tests. Test generated Rust and shaders separately because each backend implements its own lowering.

## Runtime contract

A generated crate provides a plugin, two component types, a creation cache and a material extension. The creation component implements `CompiledNodeAsset`. Adding the plugin registers the components and runtime systems. Spawning that component creates the managed children and the dynamic component. After a rebuild, `ComputedNodeOutput` describes the result and `ProceduralAssetRebuilt` signals the update. Applications supply their own simulation and can drive many instances using ordinary ECS systems. [Runtime API](../crates/bevy_blender_nodes/src/lib.rs)

Blender geometry stays in its authoring coordinate system during CPU evaluation. Conversion to Bevy's Y-up convention takes place when preparing render meshes and transforms. Static prototype entries can share a mesh handle. Generated geometry is triangulated for Bevy with material slices, normals and UVs. [Mesh conversion](../crates/bevy_blender_nodes/src/mesh.rs)

## Material interchange

The independent `openpbr-core` crate contains the surface and expression types, the MaterialX importer, the Cycles socket mapping and a compositor for Substansiate-style layer stacks. Geometry and material compilation share parameter identities. A shader-only input can update material uniforms while a parameter that also controls topology participates in mesh regeneration. A host such as a weather simulation writes ordinary Bevy components. [OpenPBR library and example](../crates/openpbr-core/README.md)

The Principled Normal and Coat Normal sockets feed separate Bevy shading normals. A live Bump uses signed height derivatives, the authored distance, strength and incoming normal. A tangent-space Normal Map uses the active UV tangent frame. The static UV bump baker approximates spatial scale as one authoring unit per UV unit. Bevy samples a baked base normal once through its standard material. Coat Weight controls clearcoat lighting independently of either normal. [Normal lowering and baking](../crates/bevy_blender_nodes_compiler/src/shader_lower.rs)

## 0.1.0 graph profile

| Area | Supported path or boundary |
| --- | --- |
| Asset interface | Float, integer, boolean and three-component vector parameters. The root mesh supplies geometry. Other exposed parameter types produce a diagnostic. |
| Meshes and fields | Mesh primitives, point and face fields and selected mesh edits. Grid vertex order, coordinates and face indices have a Blender-to-Bevy regression test. |
| Curves and instancing | Curve sampling, curve-to-mesh, object geometry and collection prototypes. Collection instances preserve references to shared meshes. |
| Dynamic updates | Supported driver expressions change transforms and shape weights. Short terminal position expressions can run in the vertex shader. Four driven shape targets fit in the material uniform. |
| Surfaces | Principled surface inputs, attribute and texture sampling, supported procedural expressions and UV-based bakes. The runtime binds base material data, generated shader parameters and deformation inputs to Bevy PBR. |
| Diagnostics | Use `validate` before compilation. Errors identify the tree and affected node or interface input. Node support depends on its selected mode, inputs and outputs. |

## Compatibility and conformance

The JSON schema and binary prototype format are versioned separately. Schema 2 and `BBNDPK02` are breaking changes from the pre-release asset-specific formats. Re-export a source object with the matching Blender extension. The CLI reports a diagnostic when it encounters a recognized unsupported construct. For example, Collection Info accepts original-space transforms with Reset Children disabled and supports Separate Children in either state. Realizing a packed collection instance requires lowering beyond this release profile. Triangulate accepts provable triangle/quad topology and four deterministic diagonal choices. Unknown topology, n-gons, and the Beauty quad method produce diagnostics.

Three kinds of test answer different questions.

1. Kernel and expression tests check numeric operations. Compiler tests assemble small IR graphs and inspect their lowering and evaluation. [Geometry tests](../crates/bevy_blender_nodes_core/tests/core_suite.rs) · [Material tests](../crates/openpbr-core/tests/openpbr_suite.rs) · [Compiler tests](../crates/bevy_blender_nodes_compiler/tests/compiler_suite.rs)
2. A public-path check authors a procedural graph in Blender and exercises extraction, CLI compilation and the generated consumer. [Blender-to-Bevy check](../tools/check_blender_plugin.py)
3. The Lingonberry acceptance harness compares a supplied master asset's Blender-evaluated socket records against ECS output for repeated seeds. It also checks world-space transforms, triangle counts and shape key weights against the Blender dependency graph at rest and under two simultaneous control changes. The harness holds the specimen-specific names and comparison rules. Material and rendering parity require comparison of shader outputs and rendered frames under matching conditions. [Asset harness](../tools/asset-bench/README.md)
