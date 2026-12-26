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

## Socket identity

A link identifies an endpoint by node, direction and Blender socket identifier. The compiler validates both endpoints, keeps group input bindings in identifier-only maps and uses the same resolved driver for validation and expression lowering. Blender’s Math node can label both operands `Value` while giving the second operand the identifier `Value_001`. Changing either operand must leave its sibling independent.

An explicit driver identifier has to resolve, even if a different socket has a matching display name. Legacy drivers with empty identifiers can use a unique label. Legacy `driven_inputs` keys match the complete node and identifier first, including dots in either component. Missing, ambiguous and duplicate bindings are compilation errors. The exporter still requires unique names on the public modifier interface because these are application parameter names. [Socket resolution](../crates/bevy_blender_nodes_compiler/src/sockets.rs)

Shader socket drivers may also carry `array_index`. RGB and XYZ components 0–2 are separate targets on the same socket. Each component keeps its exported default unless a driver replaces it. The compiler rejects duplicate targets, out-of-range indices and driven colour alpha. Scalar drivers omit this field. Code constructing `ShaderSocketDriverIr` directly in Rust should set `array_index: None` on scalar inputs.

## Where computation runs

A group interface input supplies both a declared type and an exported default. The analyzer follows its use through the graph and reports the stages it affects. For example, an input controlling the number of copies can require new topology. A scalar wired to surface roughness can update a material parameter.

- **CompileTime** covers resources prepared while building the crate, including static payload data and eligible UV expression bakes.
- **CpuCreation** runs geometry instructions when a creation component is added or changed. Values needed by later instructions cross the stage boundary in a creation cache.
- **Simulation** represents external dynamic inputs. The host updates generated component fields. Dynamic CPU instructions can reuse cached geometry to assemble the current pose.
- **GpuVertex** and **GpuFragment** are shader stages. Eligible terminal position offsets and material height feed the vertex stage. Supported material expressions provide surface inputs to Bevy's PBR pipeline in the fragment stage.

The analysis report and the CPU interpreter are available independently of native code generation. Use the interpreter for compiler diagnostics and differential tests. Test generated Rust and shaders separately because each backend implements its own lowering.

Domain Size uses Blender's `GeometryNodeAttributeDomainSize` identifier. The compiler also accepts the earlier spelling `GeometryNodeDomainSize`. The component and output socket identify the count. In particular, a curve's Point Count is the number of control points across its splines. Subdivision samples and the repeated endpoint used to close a cyclic spline do not add control points.

## Components and fields

Separate Components exposes Mesh, Point Cloud, Curve and Instances independently. A mesh with loose vertices still counts as a mesh. When a mesh and cloud coexist, `GeoData::mesh_points()` and `cloud_points()` identify their tables. Join Geometry appends like components in input order. Field indices restart at zero for each component. Points to Vertices converts selected cloud points in order and carries their named attributes onto a mesh of loose vertices. [Component operations](../crates/bevy_blender_nodes_core/src/domain/components.rs)

Duplicate Elements evaluates Selection and Amount on the input. Each selected source emits its copies together, with Duplicate Index starting at zero. Zero or negative amounts produce no copies. The compiler gives each use of the node a private attribute for its Duplicate Index output. Points, edges, faces, splines and instances have separate copy rules. Integer IDs follow Blender's duplication rules and supply the default ID for Random Value. [Duplication](../crates/bevy_blender_nodes_core/src/domain/duplicate.rs)

Reading an edge’s Duplicate Index on its two endpoints yields the same index on both. When a point touches several edges, numeric fields average their values and integer fields round to the nearest integer with half ties away from zero. A boolean on an edge selects both of its endpoints. A point selection selects an edge only when both endpoints are selected. Mesh to Points uses the same conversion when copying edge attributes to vertices. [Field conversion](../crates/bevy_blender_nodes_core/src/domain/adaptation.rs)

Sort Elements evaluates Group ID and Sort Weight before reordering. Selected slots receive a stable ascending ordering by group and then weight. Unselected elements keep their indices. Sorting mesh points remaps edge and face references. Sorting faces carries corner attributes, UVs and material assignments with their polygons. Instance and spline order changes carry their fields with them. [Ordering](../crates/bevy_blender_nodes_core/src/domain/sort.rs)

Non-instance edits visit shared inline prototypes once in their own coordinate systems. For Sort Elements, Duplicate Elements and Mesh to Points on static collection children, the compiler first makes their indexed source geometry available as shared inline prototypes. This step preserves the instance hierarchy, pivots, local edits and placement attributes. It consumes no Realize Instances depth. A missing original mesh or a driven mesh that would need conversion produces a diagnostic on the editing node. Editing the instance list can use the normal pack alone.

## Guide curves and time

Object Info resolves mesh and curve geometry through literal, modifier and group bindings, reroutes and object switches. Original space uses local coordinates. Relative space uses the exported object-to-host matrix, including nonuniform scale. Re-export older bundles for this matrix. As Instance must be disabled. Spline Length provides arc length and control-point count for Sample Index on the spline domain. Sample Curve interpolates evaluated tangents and can sample a Radius field through Value. Other linked Value expressions require separate support.

A reachable Scene Time adds one per-asset float input shared by all uses in nested groups. Its default is the saved Blender frame including subframes. Seconds divides that input by the scene's effective `fps / fps_base`. Earlier schema 2 records without this metadata default to frame 1 at 24 fps. Existing input names take precedence, so a collision with `scene_frame` yields `scene_frame_2` or the next available suffix. The dependency analysis places the clock in the stage required by its consumers. Simulation code can advance, pause or rewind each asset separately.

## Runtime contract

A generated crate provides a plugin, two component types, a creation cache and a material extension. The creation component implements `CompiledNodeAsset`. Adding the plugin registers the components and runtime systems. Spawning that component creates the managed children and the dynamic component. After a rebuild, `ComputedNodeOutput` describes the result and `ProceduralAssetRebuilt` signals the update. Applications supply their own simulation and can drive many instances using ordinary ECS systems. [Runtime API](../crates/bevy_blender_nodes/src/lib.rs)

Within each CPU stage the compiler groups geometry instructions by the inputs they depend on. A group can reuse its previous geometry when those inputs compare equal. Fields stay local to the group and loop bodies remain inside their zones. Each group has a generated Bevy system and a component containing its output registers. The system reads the components produced by its dependencies. Explicit scheduling edges order those reads, so independent groups can run concurrently even on one root. Each system can process multiple roots in parallel. Direct calls use the same Rust kernels without the ECS cache. [Region generation](../crates/bevy_blender_nodes_compiler/src/codegen/rust_ssa/regions.rs)

The graph runs only when a root needs scene evaluation. `PreviousInputs` remains read-only until every region and scene assembly system has finished. The `Prepare` set then commits the inputs and compares triangulated slices with their previous CPU buffers before preparing uploads. This retains a copy of the previous slices per root to avoid replacing unchanged meshes. Material slots track shader inputs separately. Child entities retain host components while their generated identity survives. [Scheduling and gameplay](../crates/bevy_blender_nodes/README.md#scheduling-and-gameplay)

Blender geometry stays in its authoring coordinate system during CPU evaluation. Conversion to Bevy's Y-up convention takes place when preparing render meshes and transforms. Static prototype entries can share a mesh handle. Generated geometry is triangulated for Bevy with material slices, normals and UVs. [Mesh conversion](../crates/bevy_blender_nodes/src/mesh.rs)

## Collection inputs and realization

The compiler binds each collection socket by its identifier at the call site. A modifier's collection value selects an exported datablock at compile time. Switches can select among those datablocks in the generated plugin. The compiler specializes each branch into geometry and retains the selector. An unassigned socket emits no geometry. An assigned empty collection with Separate Children off still produces one group instance. [Collection lowering](../crates/bevy_blender_nodes_compiler/src/geo_lower/collections.rs)

Collection Info in Original space stores each part's translation relative to the referenced collection's instance offset. For a nested collection, the child's origin is `child_offset − parent_offset` and the part is at `world_position − child_offset` within it. Those translations add to `world_position − parent_offset`. Location drivers use that same frame when replacing individual axes.

The optional schema 2 entry field `pivot` preserves the origin for local edits to separated children. A child collection shares a fixed pivot across its parts. A direct object uses its current driven transform. The runtime keeps local edits separate from placement on a point and applies them when assembling the pose. Missing pivot metadata retains the old library-origin behavior. Recover an omitted pivot by exporting from Blender again. [Exporter](../blender/bevy_blender_nodes_exporter/extractor.py) · [Pose assembly](../crates/bevy_blender_nodes/src/pack.rs)

Realize Instances samples Selection, Realize All and Depth once per incoming instance. Unselected instances and depths of zero or less keep their references and appear first. Each selected level composes the parent transform into its children. Named attributes follow surviving children and realized points, with existing child values taking precedence. Picking a child uses its reference directly. Placing the entire prototype adds a level. [Realization kernel](../crates/bevy_blender_nodes_core/src/domain/realize.rs)

The exporter retains source meshes in `referenced_meshes` and child collection records in `collections` when realization may reach them. Opening only the wrapper of an unpicked placement needs neither extra copy. This preserves polygon and material boundaries that the triangulated render pack cannot reconstruct. The compiler reports missing source data, realization through a driven mesh, and Preserve Normals enabled. Keep such drivers on surviving instances.

## Mesh assembly

Generated plugins pass a per-material mask to mesh assembly for direct geometry and inline instances. They keep UV tangents for normal maps, nontrivial tangent-space base or coat normals, explicit tangents, anisotropy and nested tangent-map expressions. Other procedural parts omit the tangent buffer. Unknown slots and the public `triangulate_by_material` method still build full MikkTSpace tangents. Packed meshes retain their authored streams. Applications that substitute their own tangent-dependent materials can request the complete mesh via the eager method. [Material analysis](../crates/bevy_blender_nodes_compiler/src/analysis.rs) · [Triangulation](../crates/bevy_blender_nodes_core/src/primitives.rs)

## Material interchange

The independent `openpbr-core` crate contains the surface and expression types, the MaterialX importer, the Cycles socket mapping and a compositor for Substansiate-style layer stacks. Geometry and material compilation share parameter identities. A shader-only input can update material uniforms while a parameter that also controls topology participates in mesh regeneration. A host such as a weather simulation writes ordinary Bevy components. [OpenPBR library and example](../crates/openpbr-core/README.md)

The Principled Normal and Coat Normal sockets feed separate Bevy shading normals. A live Bump uses signed height derivatives, the authored distance, strength and incoming normal. A tangent-space Normal Map uses the active UV tangent frame. The static UV bump baker approximates spatial scale as one authoring unit per UV unit. Bevy samples a baked base normal once through its standard material. Coat Weight controls clearcoat lighting independently of either normal. [Normal lowering and baking](../crates/bevy_blender_nodes_compiler/src/shader_lower.rs)

### Ambient occlusion and displacement

The exporter bakes self-occlusion on prototype corners. A supported Ambient Occlusion node with **Only Local** disabled and a fixed normal linked from **Combine XYZ** also requests visibility against other parts of the same procedural root. The compiler records the world direction, distance and sample count per material. **Inside** reverses the direction. An unlinked normal or **Only Local** keeps the prototype bake alone. One corner channel cannot represent conflicting queries on a material. [Exporter](../blender/bevy_blender_nodes_exporter/occlusion.py) · [Shader lowering](../crates/bevy_blender_nodes_compiler/src/shader_lower.rs)

The runtime builds a triangle hierarchy per shared mesh. After transform propagation it samples a cosine-weighted hemisphere at four points on each receiving packed part. A second hierarchy bounds the visible placements. Packed and procedural siblings can block a ray. The runtime reserves the managed children's `MeshTag` for four 8-bit blocked fractions. The vertex shader interpolates these values and multiplies the local bake by the remaining visibility. Mesh and material handles stay shared. [Visibility sampling](../crates/bevy_blender_nodes/src/occlusion.rs) · [Vertex shader generation](../crates/bevy_blender_nodes_compiler/src/codegen/wesl_vertex.rs)

This approximation uses bind-pose triangles at their evaluated placements. It excludes other roots, alpha cutouts and vertex shader deformation. The `PostUpdate` pass runs for assets requesting this feature and refreshes samples when evaluated geometry changes or the root's world rotation, scale or shear changes. Pure translation and material-only updates reuse them.

Cycles evaluates true displacement before scene ray queries are available. When an AO node feeds both branches, the compiler lowers them separately. Displacement receives an AO factor of one and passes through the node's input color. Object-space displacement follows the local normal through the object's linear transform. World-space displacement uses the normalized world normal.

## Graph profile in this checkout

For the full node-by-node inventory against upstream Blender source code, see the [Blender node coverage matrix](NODE_MATRIX.md).

| Area | Supported path or boundary |
| --- | --- |
| Asset interface | Float, integer, boolean and three-component vector parameters. The root mesh supplies geometry. Object and collection references bind to exported datablocks. |
| Meshes and fields | Primitives, mesh edits, mesh and cloud separation, point conversion, duplication and sorting. Mesh to Points supports vertices and faces. Capture Attribute supports one captured item. Repeat Zone supports one geometry item. |
| Curves and instancing | Spline length and sampling, curve-to-mesh, object geometry and collection prototypes. Collection instances preserve shared mesh references. |
| Dynamic updates | Supported driver expressions change transforms and shape weights. Short terminal position expressions can run in the vertex shader. Four driven shape targets fit in the material uniform. |
| Surfaces | Principled surface inputs, attribute and texture sampling, supported procedural expressions and UV-based bakes. The runtime binds base material data, generated shader parameters and deformation inputs to Bevy PBR. |
| Diagnostics | Use `validate` before compilation. Errors identify the tree and affected node or interface input. Node support depends on its selected mode, inputs and outputs. |

## Compatibility and conformance

The JSON schema and binary prototype format are versioned separately. Schema 2 and `BBNDPK02` are breaking changes from the pre-release asset-specific formats. Re-export a source object with the matching Blender extension. The CLI reports a diagnostic when it encounters a recognized unsupported construct. Collection Info accepts original-space transforms with Reset Children disabled and supports Separate Children in either state. Triangulate accepts provable triangle/quad topology and four deterministic diagonal choices. Unknown topology, n-gons, and the Beauty quad method produce diagnostics.

The acceptance checks cover four levels.

1. Kernel and expression tests check numeric operations. Compiler tests assemble small IR graphs and inspect their lowering and evaluation. [Geometry tests](../crates/bevy_blender_nodes_core/tests/core_suite.rs) · [Material tests](../crates/openpbr-core/tests/openpbr_suite.rs) · [Compiler tests](../crates/bevy_blender_nodes_compiler/tests/compiler_suite.rs)
2. A public-path check authors a procedural graph in Blender and exercises extraction, CLI compilation and the generated consumer. [Blender-to-Bevy check](../tools/check_blender_plugin.py)
3. [TransferDeck](../tools/fixtures/transfer_deck/README.md) runs the packaged Linux CLI through the Blender extension, compares world-space geometry and Cycles inputs, and checks independent ECS roots through a resize and weather sequence.
4. The Lingonberry acceptance harness compares a supplied master asset's Blender-evaluated socket records against ECS output for repeated seeds. It also checks world-space transforms, triangle counts and shape key weights against the Blender dependency graph at rest and under two simultaneous control changes. The harness holds the specimen-specific names and comparison rules. Material and rendering parity require comparison of shader outputs and rendered frames under matching conditions. [Asset harness](../tools/asset-bench/README.md)
