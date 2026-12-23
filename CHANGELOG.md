# Changelog

## Unreleased

- Expanded node coverage. 202 of Blender 5.2's own Geometry and Shader Nodes test files now match Blender, up from 37: 102 geometry, 100 shader. [`docs/NODE_MATRIX.md`](docs/NODE_MATRIX.md) lists every built-in node with its status and limitations. [`docs/PARITY_REPORT.md`](docs/PARITY_REPORT.md) lists each test file's result. New nodes include Mesh Boolean, volume grids, strings, images and most remaining shader textures. Grease Pencil, volume and hair shading, Shader to RGB, Deform Curves on Surface, Sample Sound Frequencies and XPBD Solver are out of scope for this release, and any graph that uses them is rejected with an error.
- Added Mesh Bevel for vertices and edges, with any segment count, superellipse profiles, miters and spread. A custom Profile curve is rejected with an error.
- Muted nodes now pass their inputs through like in Blender, instead of stopping the export. The exporter rejects a muted node only where Blender's value cannot be expressed as a link: a muted zone, an output with no pass-through, or a pass-through from an unlinked or multi-input socket.
- Modifier inputs set to read an attribute now read that attribute as a field. They no longer appear as plugin parameters.
- Color and Rotation modifier inputs are now plugin parameters. A Color becomes a `Vec4` field with alpha. A Rotation becomes a `Vec3` field of XYZ Euler angles in radians, as Blender shows them.
- Menu and Matrix modifier inputs are now plugin parameters. A Menu becomes an `i32` field holding the item's tag, with an associated constant per item, such as `MODE_UP`. A Matrix becomes a `Mat4` field in Blender's Z-up axes. A String input keeps its exported value, because string nodes are folded at compile time. The plugin has no field for it, and the compiler warns. When two exposed inputs share a name, the export error now names them.
- Rotate Instances now supports any Pivot Point, and Scale Instances any Center, in local and global space. This includes packed collection entries, whose edits stay deferred. Instances are stored as translation, rotation and scale, so a global Scale Instances needs a constant uniform Scale. Any other Scale is an error, because it would shear rotated instances.
- Math, Vector Math, Compare and the other basic function nodes now run on grids, voxel by voxel over the union of their grid inputs, as in Blender. Switch and Index Switch can pick between grids, and Repeat zones can carry a grid. Before, a grid reaching any of these nodes stopped the export.
- Scale Elements now supports the Edge domain, the Single Axis mode, and any Center and Axis field. Each island of connected elements scales about its mean center, as in Blender. Before, only uniform face scaling about each island's center worked, and other settings stopped the export.
- Fixed Mesh Line in End Points mode, which placed every point at the start location.
- Object Info now reads a referenced mesh through its modifiers, as Blender does. Previously the exporter took the unmodified mesh. Collection prototypes with modifiers no longer stop the export. Re-export assets whose referenced objects have modifiers.
- Object Info can now read `CURVES` objects, such as hair curves. The exporter takes their geometry after their modifiers. Curves keep their type, positions, radius, tilt, handles, cyclic state, resolution, NURBS settings and point and curve attributes. When the modifiers output a mesh, that mesh is exported instead. Free normals, custom NURBS knots, and geometry with more than one component stop the export with an error.
- Added String to Curves and the Font node. The text layout is a port of Blender's: word wrap, character, word and line spacing, every Align X and Align Y mode, the Overflow, Scale To Fit and Truncate modes, and Pivot Point. The Remainder, Line and Pivot Point outputs are supported. The exporter measures each glyph with Blender's own String to Curves node, so outlines, widths and fallback fonts match Blender, and it also works for fonts you load. Only printable ASCII and the characters of the exported string literals are exported. A string computed at run time gets a warning, and any other character it contains lays out as a missing glyph. Combining marks, a linked menu, and a Font that does not come from the socket or a Font node are errors. Re-export assets that use String to Curves.
- Set String Case, Slice String, Trim String and String Length now run on strings computed at run time, such as the item an Index Switch picks. Before, they only worked on constant strings. Set String Case now maps each character the way Blender does, so `ß` stays `ß` in upper case. Trim String now works on bytes like Blender, and leaves a string unchanged when every character would be trimmed. A string Compare on a list, such as the output of Split String, now gives a list of results, cycling the shorter list as Blender does. Value to String and Format String now report an error for a list operand. Before, they gave a wrong result.
- Added Collection Children. Its lists are sorted by name like Blender's, and Recursive is supported. Items read with Get List Item can feed Collection Info and Object Info, at any index. The exporter writes the collection hierarchy and also exports the child collections, with their mesh and curve objects. The collection and Recursive must be known at compile time. Re-export assets that use the node.
- Imported curves keep a Z Up normal mode. Before, the exporter rejected it.
- Added the Object Info `Transform`, `Location`, `Rotation` and `Scale` outputs, read from the transforms exported with the asset. Empties can be Object Info targets.
- A material whose Material Output has no Surface link now shades black, as in Cycles and EEVEE, instead of failing.
- Principled BSDF `Specular Tint` now tints dielectric reflection, constant or linked. Before, a constant tint was dropped and a linked one stopped the export. OpenPBR surfaces gain a `specular_color` input. Bevy has no metallic edge tint, so a tinted metal gets a warning, as does a `Specular IOR Level` other than 0.5, which is still ignored.
- Added a dependency on `manifold-rust` (Apache-2.0) for Mesh Boolean. Its dependencies are under MIT OR Apache-2.0, Apache-2.0 and BSL-1.0 licences.
- Added the Magic, Brick and Gabor textures, and White Noise in shader trees. Noise, Voronoi, Wave and Mapping now support every dimension, type and setting in both shader and Geometry Nodes, evaluated like Blender `5.2`. Geometry Noise and Wave values change, because the previous ones did not match Blender. Image Texture now reports an error for a Mapping it cannot apply.
- Added Duplicate Elements with field-driven Selection, Amount and Duplicate Index. Copies carry named attributes. ID and Random Value use the geometry's integer ID when one exists.
- Added Separate Components, Points to Vertices and component-aware field evaluation. A mesh of loose vertices and a point cloud can travel through one graph without losing their identities.
- Added Sort Elements and a per-asset Scene Time input with subframe precision and exported frame rate.
- Added linked Object Info geometry in Original and Relative space, Spline Length and spline-domain Sample Index. Corrected sampled curve tangents and radius values.
- Added independent RGB and XYZ channel drivers on shader inputs. Undriven components keep their authored values.

- Added linked Collection Info inputs through group calls, reroutes, modifier bindings and collection switches. Unassigned slots produce no geometry. Separate Children can follow a linked value.
- Added per-instance Selection, Realize All and Depth. Opening a placement preserves child pivots, attributes and live drivers. Deeper realization can convert static packed objects to indexed meshes.
- Fixed Collection Info placement for nonzero instance offsets. Grouped and picked parts keep the referenced collection's origin. Local transforms on separated children use the child collection's pivot or the object's driven transform.
- Added Blender's `GeometryNodeAttributeDomainSize` identifier and retained `GeometryNodeDomainSize` for older graphs. Curve Point Count counts control points. Unsupported count outputs now produce an error.
- Fixed excessive snow on sheltered leaves during Lingonberry thaw. For a non-local Ambient Occlusion node with a fixed, linked normal, packed instances now account for nearby parts in the same asset.
- Corrected object-space displacement under scaled transforms. The displacement pass evaluates ambient occlusion as fully exposed, matching the Cycles displacement stage.
- Added seeded studio captures and a comparison tool for foreground color, silhouettes and the amount and location of thaw highlights.

Re-export from Blender for relative object transforms, saved timeline settings, indexed shader drivers, nonzero collection offsets, local edits on separated children or realization that opens packed objects or subcollections. Recompile existing schema 2 bundles for linked collections, Domain Size or thaw fixes alone. Use the matching runtime and pass `--workspace-root` to point generated plugins at this checkout. The prototype pack format is unchanged.

Rust callers constructing records directly need to supply `PrototypeEntryIr::pivot`, `local_edits` on `InstanceSource::CollectionEntry` and `EvaluatedSpline::control_point_count`. Use `None` for legacy pivots and empty edits. The spline constructors set the count automatically. For the previous full realization behavior, set `selection`, `realize_all` and `depth` on `GeoInstr::RealizeInstances` to `None`.

## 0.1.1 · 2026-12-16

- Fixed driver aliasing on sockets with repeated labels. A driven Multiply now preserves its other operand in either order. Links, groups, modifier drivers and dynamic Blender items keep their identifiers. The compiler reports missing or ambiguous bindings.
- Added a static Linux x86-64 CLI archive and verified **Save as Bevy 0.20 Plugin** in Blender 5.2 Flatpak on glibc 2.42.
- Generated plugins skip unused UV tangents per material on direct and inline geometry. Materials that need a tangent frame keep MikkTSpace generation. The original full-mesh API remains available.
- Added the [TransferDeck conveyor](tools/fixtures/transfer_deck/README.md) and a CI test against Blender geometry, Cycles surface inputs and two independent ECS instances.

Recompile schema 2 exports to pick up the shader fix and mesh optimization. The prototype pack format remains `BBNDPK02`. Generated 0.1.1 plugins require the 0.1.1 runtime or a compatible later release.

## 0.1.0 · 2026-12-16

- Added a graph intermediate representation for Blender geometry, shader expressions, mesh topology, referenced objects and driver inputs. Schema version 2 and the `BBNDPK02` prototype format replace the asset-specific prototype. Existing source assets require a fresh export.
- Added CPU geometry evaluation, native Rust plugin generation and material expression lowering targeting Bevy 0.20.1.
- Added CLI commands to validate and inspect an exported graph, compile a plugin and inspect a MaterialX document.
- Added Blender-to-Bevy acceptance checks for a procedural panel and textured tile collection. The separate Lingonberry harness verifies the original master’s seed round trips, evaluated instance transforms, triangle counts and driven shape key weights.
