# Changelog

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
