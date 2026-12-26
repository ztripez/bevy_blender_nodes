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

Separate Components exposes Mesh, Point Cloud, Curve and Instances independently. A mesh with loose vertices still counts as a mesh. When a mesh and cloud coexist, `GeoData::mesh_points()` and `cloud_points()` identify their tables. Join Geometry appends like components in input order. A geometry stores an attribute name once. When the inputs disagree, the attribute ends on the domain with the highest priority (corner, point, edge, face, then spline) and in the most complex type of all inputs, and each input's values are read there. An input that is alone keeps its attributes as they are. Field indices restart at zero for each component. Points to Vertices converts selected cloud points in order and carries their named attributes onto a mesh of loose vertices. [Component operations](../crates/bevy_blender_nodes_core/src/domain/components.rs)

Duplicate Elements evaluates Selection and Amount on the input. Each selected source emits its copies together, with Duplicate Index starting at zero. Zero or negative amounts produce no copies. The compiler gives each use of the node a private attribute for its Duplicate Index output. Points, edges, faces, splines and instances have separate copy rules. Integer IDs follow Blender's duplication rules and supply the default ID for Random Value. [Duplication](../crates/bevy_blender_nodes_core/src/domain/duplicate.rs)

Reading an edge’s Duplicate Index on its two endpoints yields the same index on both. When a point touches several edges, numeric fields average their values and integer fields round to the nearest integer with half ties away from zero. A boolean on an edge selects both of its endpoints. A point selection selects an edge only when both endpoints are selected. Mesh to Points uses the same conversion when copying edge attributes to vertices. [Field conversion](../crates/bevy_blender_nodes_core/src/domain/adaptation.rs)

A generated field is a closure that calls the closures of its inputs. Operations hand fields a `FieldCtx`, which borrows the geometry, so nothing can change it while fields are being read. A field with several uses keeps its last value for that context in a `FieldMemo`, and a node that needs the whole domain, such as Blur Attribute, keeps its column in a `ColumnMemo`. Without them, repeated inputs multiply with the depth of the graph. [Field context](../crates/bevy_blender_nodes_core/src/domain/field_ctx.rs) · [Sharing pass](../crates/bevy_blender_nodes_compiler/src/codegen/field_sharing.rs)

Each geometry register in generated code is an `Arc<GeoData>`. An edit evaluates its fields first and then takes its input. If this is the register's last use, the input moves into the operation and is edited in place, unless another owner, such as the creation cache or a static mesh, still holds it. Only then is it copied. Join Geometry borrows its inputs, and Realize Instances writes placed points and faces straight into the joined buffers. [Last-use pass](../crates/bevy_blender_nodes_compiler/src/codegen/last_use.rs) · [Realization](../crates/bevy_blender_nodes_core/src/domain/realize.rs)

Sort Elements evaluates Group ID and Sort Weight before reordering. Selected slots receive a stable ascending ordering by group and then weight. Unselected elements keep their indices. Sorting mesh points remaps edge and face references. Sorting faces carries corner attributes, UVs and material assignments with their polygons. Instance and spline order changes carry their fields with them. [Ordering](../crates/bevy_blender_nodes_core/src/domain/sort.rs)

Non-instance edits visit shared inline prototypes once in their own coordinate systems. For Sort Elements, Duplicate Elements and Mesh to Points on static collection children, the compiler first makes their indexed source geometry available as shared inline prototypes. This step preserves the instance hierarchy, pivots, local edits and placement attributes. It consumes no Realize Instances depth. A missing original mesh or a driven mesh that would need conversion produces a diagnostic on the editing node. Editing the instance list can use the normal pack alone.

## Guide curves and time

Object Info resolves mesh and curve geometry through literal, modifier and group bindings, reroutes and object switches. Original space uses local coordinates. Relative space uses the exported object-to-host matrix, including nonuniform scale. Re-export older bundles for this matrix. Blender reads the target's evaluated geometry, so the exporter stores the target's Geometry Nodes modifier in `referenced_modifiers` (its tree and input values) and the compiler runs that tree on the exported data, in local space, before any relative transform. Other modifier types and driven modifier inputs are rejected at export. As Instance must be disabled. Spline Length provides arc length and control-point count for Sample Index on the spline domain. Sample Curve interpolates evaluated tangents and can sample a Radius field through Value. Other linked Value expressions require separate support.

A reachable Scene Time adds one per-asset float input shared by all uses in nested groups. Its default is the saved Blender frame including subframes. Seconds divides that input by the scene's effective `fps / fps_base`. Earlier schema 2 records without this metadata default to frame 1 at 24 fps. Existing input names take precedence, so a collision with `scene_frame` yields `scene_frame_2` or the next available suffix. The dependency analysis places the clock in the stage required by its consumers. Simulation code can advance, pause or rewind each asset separately.

A driver expression can use its variables and Blender's `frame`. The compiler binds `frame` to the same Scene Frame input before it lowers anything, so geometry, materials, transforms and shape keys agree on the time. A project states its saved frame in `scene_frame`. Any other name without a value is an error. [Driver names](../crates/bevy_blender_nodes_compiler/src/driver_names.rs)

## Runtime contract

A generated crate provides a plugin, two component types, a creation cache and a material extension. The creation component implements `CompiledNodeAsset`. Adding the plugin registers the components and runtime systems. Spawning that component creates the managed children and the dynamic component. After a rebuild, `ComputedNodeOutput` describes the result and `ProceduralAssetRebuilt` signals the update. Applications supply their own simulation and can drive many instances using ordinary ECS systems. [Runtime API](../crates/bevy_blender_nodes/src/lib.rs)

An evaluation reads only the parameters, the static asset and the entity's input geometry, so it can run on any thread. The runtime packs it as a job that owns its inputs and also builds the Bevy meshes. `RebuildMode` decides whether `Update` runs that job itself or hands it to `AsyncComputeTaskPool`. Both take the same path to show the result. In the background an asset has one job at a time. Inputs that change meanwhile are evaluated with their latest values when the job is done. Evaluation caches belong to the thread. [Rebuilds](../crates/bevy_blender_nodes/src/rebuild.rs)

The input geometry is the exported object's mesh unless the entity carries a `ProceduralInputGeometry`. `StaticAssetContext` pairs the shared static asset with that geometry, and generated code reads it through `input_geo` in either stage, so both stages of an evaluation get the same context. The compiled program must not depend on the exported mesh: it is a value that the program receives, like a parameter. A test evaluates every fixture with another mesh and compares it with an export of that mesh. The compiler does assume that the input holds no instances, which the component enforces. Its last value is part of what the runtime remembers for each entity, and another one makes the creation stage stale. [Input geometry](../crates/bevy_blender_nodes/src/input_geometry.rs)

Generated code and runtime must match. Each plugin states the `CODEGEN_VERSION` it was generated for and does not compile against a runtime with another one. Raise the constant with every change to the generated code or to a function that code calls. [Version](../crates/bevy_blender_nodes_core/src/lib.rs)

Blender geometry stays in its authoring coordinate system during CPU evaluation. Conversion to Bevy's Y-up convention takes place when preparing render meshes and transforms. Static prototype entries can share a mesh handle. Generated geometry is triangulated for Bevy with material slices, normals and UVs. As in Blender, mesh primitives have no UV map: their UVs exist only through the `UV Map` output, so they join with zero UVs. Material index 0 is an unnamed "no material" entry, which generated geometry starts with. It renders as the object's first material slot, or as Blender's default surface when the object has none. The named materials follow it, so a join of generated and material-carrying meshes keeps Blender's distinction between no material and the first material. Faces that Set Material leaves unselected then keep the default material, as Blender's empty slot does. [Mesh conversion](../crates/bevy_blender_nodes/src/mesh.rs) · [Exporter](../blender/bevy_blender_nodes_exporter/extractor.py)

## Collection inputs and realization

The compiler binds each collection socket by its identifier at the call site. A modifier's collection value selects an exported datablock at compile time. Switches can select among those datablocks in the generated plugin. The compiler specializes each branch into geometry and retains the selector. An unassigned socket emits no geometry. An assigned empty collection with Separate Children off still produces one group instance. [Collection lowering](../crates/bevy_blender_nodes_compiler/src/geo_lower/collections.rs)

Collection Info in Original space stores each part's translation relative to the referenced collection's instance offset. For a nested collection, the child's origin is `child_offset − parent_offset` and the part is at `world_position − child_offset` within it. Those translations add to `world_position − parent_offset`. Location drivers use that same frame when replacing individual axes.

The optional schema 2 entry field `pivot` preserves the origin for local edits to separated children. A child collection shares a fixed pivot across its parts. A direct object uses its current driven transform. The runtime keeps local edits separate from placement on a point and applies them when assembling the pose. Missing pivot metadata retains the old library-origin behavior. Recover an omitted pivot by exporting from Blender again. [Exporter](../blender/bevy_blender_nodes_exporter/extractor.py) · [Pose assembly](../crates/bevy_blender_nodes/src/pack.rs)

Realize Instances samples Selection, Realize All and Depth once per incoming instance. Unselected instances and depths of zero or less keep their references and appear first. Each selected level composes the parent transform into its children. Named attributes follow surviving children and realized points and splines, with existing child values taking precedence. All realized levels are joined at once, so instance attributes count towards the one domain and type of a join: as points for meshes and point clouds, as splines for curves. Picking a child uses its reference directly. Placing the entire prototype adds a level. [Realization kernel](../crates/bevy_blender_nodes_core/src/domain/realize.rs)

The exporter retains source meshes in `referenced_meshes` and child collection records in `collections` when realization may reach them. Opening only the wrapper of an unpicked placement needs neither extra copy. This preserves polygon and material boundaries that the triangulated render pack cannot reconstruct. The compiler reports missing source data, realization through a driven mesh, and Preserve Normals enabled. Keep such drivers on surviving instances.

## Mesh assembly

Generated plugins pass a per-material mask to mesh assembly for direct geometry and inline instances. They keep UV tangents for normal maps, nontrivial tangent-space base or coat normals, explicit tangents, anisotropy and nested tangent-map expressions. Other procedural parts omit the tangent buffer. Unknown slots and the public `triangulate_by_material` method still build full MikkTSpace tangents. Packed meshes retain their authored streams. Applications that substitute their own tangent-dependent materials can request the complete mesh via the eager method. [Material analysis](../crates/bevy_blender_nodes_compiler/src/analysis.rs) · [Triangulation](../crates/bevy_blender_nodes_core/src/primitives.rs)

## Material interchange

The independent `openpbr-core` crate contains the surface and expression types, the MaterialX importer, the Cycles socket mapping and a compositor for Substansiate-style layer stacks. Geometry and material compilation share parameter identities. A shader-only input can update material uniforms while a parameter that also controls topology participates in mesh regeneration. A host such as a weather simulation writes ordinary Bevy components. [OpenPBR library and example](../crates/openpbr-core/README.md)

The Principled Normal and Coat Normal sockets feed separate Bevy shading normals. A live Bump uses signed height derivatives, the authored distance, strength and incoming normal. A tangent-space Normal Map uses the active UV tangent frame. The static UV bump baker approximates spatial scale as one authoring unit per UV unit. Bevy samples a baked base normal once through its standard material. Coat Weight controls clearcoat lighting independently of either normal. [Normal lowering and baking](../crates/bevy_blender_nodes_compiler/src/shader_lower.rs)

### Ambient occlusion and displacement

The exporter bakes self-occlusion on prototype corners. A supported Ambient Occlusion node with **Only Local** disabled and a fixed normal linked from **Combine XYZ** also requests visibility against other parts of the same procedural root. The compiler records the world direction, distance and sample count per material. **Inside** reverses the direction. An unlinked normal or **Only Local** keeps the prototype bake alone. One corner channel cannot represent conflicting queries on a material. [Exporter](../blender/bevy_blender_nodes_exporter/occlusion.py) · [Shader lowering](../crates/bevy_blender_nodes_compiler/src/shader_lower.rs) An export with `--no-ao` marks each of these nodes, and the compiler then uses full visibility and warns. A node with neither a bake nor that mark is an error.

The runtime builds a triangle hierarchy per shared mesh. After transform propagation it samples a cosine-weighted hemisphere at four points on each receiving packed part. A second hierarchy bounds the visible placements. Packed and procedural siblings can block a ray. The runtime reserves the managed children's `MeshTag` for four 8-bit blocked fractions. The vertex shader interpolates these values and multiplies the local bake by the remaining visibility. Mesh and material handles stay shared. [Visibility sampling](../crates/bevy_blender_nodes/src/occlusion.rs) · [Vertex shader generation](../crates/bevy_blender_nodes_compiler/src/codegen/wesl_vertex.rs)

This approximation uses bind-pose triangles at their evaluated placements. It excludes other roots, alpha cutouts and vertex shader deformation. The `PostUpdate` pass runs for assets requesting this feature and refreshes samples when evaluated geometry changes or the root's world rotation, scale or shear changes. Pure translation and material-only updates reuse them.

Cycles evaluates true displacement before scene ray queries are available. When an AO node feeds both branches, the compiler lowers them separately. Displacement receives an AO factor of one and passes through the node's input color. Object-space displacement follows the local normal through the object's linear transform. World-space displacement uses the normalized world normal.

## Graph profile in this checkout

For the full node-by-node inventory against upstream Blender source code, see the [Blender node coverage matrix](NODE_MATRIX.md). Many nodes in each area are partly supported; the matrix lists the modes and inputs each one accepts.

| Area | Supported path or boundary |
| --- | --- |
| Asset interface | Float, Integer, Boolean, Vector, Color (`Vec4` with alpha), Rotation (`Vec3` XYZ Euler, radians), Menu (`i32` tag with one constant per item) and Matrix (`Mat4`) modifier inputs become plugin component fields. A String input keeps its exported value. An input set to read an attribute reads that attribute as a field. Object and collection references bind to exported datablocks. The root mesh supplies the input geometry, unless the game supplies its own. |
| Meshes and fields | Primitives, mesh edits, Mesh Bevel, Mesh Boolean (through `manifold-rust`), Triangulate, Subdivision Surface, Convex Hull, separation, point conversion, duplication and sorting. Attributes propagate the way Blender's nodes carry them. Function nodes run element-wise on fields, on grids voxel by voxel, and on lists item by item. |
| Zones and graph structure | Repeat, Simulation and For Each Element zones, closures and bundles resolved at compile time, and node groups. Muted nodes pass their inputs through Blender's internal links. |
| Curves, text and instancing | Curve primitives, sampling, resampling, fillet, trim, Curve to Mesh, String to Curves with exported font glyphs, Object Info on mesh, curve, `CURVES` and empty targets (geometry and transform), Collection Info and Collection Children. Collection instances keep shared mesh references. |
| Volumes | Grids from Mesh to Volume, Points to Volume, primitives and Import VDB (grids packed at export), with grid math, sampling, Grid to Points and Grid to Mesh. |
| Dynamic updates | Supported driver expressions change transforms and shape weights. Short terminal position expressions can run in the vertex shader. Four driven shape targets fit in the material uniform. |
| Surfaces | Principled BSDF inputs (including Specular Tint), attribute and texture sampling, the procedural textures in the node matrix, and UV-based bakes. The runtime binds base material data, generated shader parameters and deformation inputs to Bevy PBR. An unconnected Surface shades black. |
| Out of scope | Grease Pencil; volume, hair, OSL, ray portal, IES, sky and environment shading; Shader to RGB; Deform Curves on Surface; Sample Sound Frequencies; XPBD Solver. A graph that uses them is rejected with an error. |
| Diagnostics | Use `validate` before compilation. Errors identify the tree and the affected node or interface input. Node support depends on the selected mode, inputs and outputs. An unsupported case is always an error, never silently different output. |

## Compatibility and conformance

The JSON schema and binary prototype format are versioned separately. Schema 2 and `BBNDPK02` are breaking changes from the pre-release asset-specific formats. Re-export a source object with the matching Blender extension. The CLI reports a diagnostic when it encounters a recognized unsupported construct. Collection Info accepts original-space transforms with Reset Children disabled and supports Separate Children in either state.

The acceptance checks cover four levels.

1. Kernel and expression tests check numeric operations. Compiler tests assemble small IR graphs and inspect their lowering and evaluation. [Geometry tests](../crates/bevy_blender_nodes_core/tests/core_suite.rs) · [Material tests](../crates/openpbr-core/tests/openpbr_suite.rs) · [Compiler tests](../crates/bevy_blender_nodes_compiler/tests/compiler_suite.rs)
2. A public-path check authors a procedural graph in Blender and exercises extraction, CLI compilation and the generated consumer. [Blender-to-Bevy check](../tools/check_blender_plugin.py)
3. [TransferDeck](../tools/fixtures/transfer_deck/README.md) runs the packaged Linux CLI through the Blender extension, compares world-space geometry and Cycles inputs, and checks independent ECS roots through a resize and weather sequence.
4. The Lingonberry acceptance harness compares a supplied master asset's Blender-evaluated socket records against ECS output for repeated seeds. It also checks world-space transforms, triangle counts and shape key weights against the Blender dependency graph at rest and under two simultaneous control changes. The harness holds the specimen-specific names and comparison rules. Material and rendering parity require comparison of shader outputs and rendered frames under matching conditions. [Asset harness](../tools/asset-bench/README.md)
