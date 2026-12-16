# Changelog

## 0.1.0 · 2026-12-16

- Added a graph intermediate representation for Blender geometry, shader expressions, mesh topology, referenced objects and driver inputs. Schema version 2 and the `BBNDPK02` prototype format replace the asset-specific prototype. Existing source assets require a fresh export.
- Added CPU geometry evaluation, native Rust plugin generation and material expression lowering targeting Bevy 0.20.1.
- Added CLI commands to validate and inspect an exported graph, compile a plugin and inspect a MaterialX document.
- Added Blender-to-Bevy acceptance checks for a procedural panel and textured tile collection. The separate Lingonberry harness verifies the original master’s seed round trips, evaluated instance transforms, triangle counts and driven shape key weights.
