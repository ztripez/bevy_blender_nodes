# `bevy_blender_nodes_cli`

Command-line compiler, validator, and MaterialX inspector for [`bevy_blender_nodes`](https://github.com/Ztripez/bevy_blender_nodes) (`0.1.0`) targeting **Bevy `0.20.1`**.

## Subcommands

```text
bevy-blender-nodes inspect     <asset.bbn.json>
bevy-blender-nodes validate    <asset.bbn.json>
bevy-blender-nodes compile     <asset.bbn.json> --out <crate_dir> [--crate-name <pkg>] [--workspace-root <checkout>]
bevy-blender-nodes import-mtlx <material.mtlx>  [--material <name>]
```

- **`inspect`** — Prints the 4-stage execution partition (`CompileTime`, `CpuCreation`, `Simulation`, `GpuVertex`, `GpuFragment`), baked static UV textures, SSA cut statistics, and diagnostics.
- **`validate`** — Analyzes the reachable geometry and surface graphs and reports node, driver and interface diagnostics. A compiler error returns a failing exit status.
- **`compile`** — Generates a standalone, publishable Bevy `0.20.1` plugin crate containing native Rust SSA evaluation, WESL vertex and OpenPBR `1.1.2` fragment shaders, and compile-time baked textures.
- **`import-mtlx`** — Imports a MaterialX `1.39` (`open_pbr_surface`) XML document into `openpbr-core` and summarizes its surface inputs and expression graph.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
