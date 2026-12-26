# `bevy_blender_nodes_cli`

Command-line compiler, validator, and MaterialX inspector for [`bevy_blender_nodes`](https://github.com/Ztripez/bevy_blender_nodes) (`0.2.3`) targeting **Bevy `0.20.1`**.

## Subcommands

```text
bevy-blender-nodes inspect     <asset.bbn.json>
bevy-blender-nodes validate    <asset.bbn.json>
bevy-blender-nodes compile     <asset.bbn.json> --out <crate_dir> [--crate-name <pkg>] [--workspace-root <checkout>]
bevy-blender-nodes eval        <asset.bbn.json> --out <geometry.json> [--realize-instances] [--set "<input>=<value>"]... [--input-mesh <mesh.json>]
bevy-blender-nodes import-mtlx <material.mtlx>  [--material <name>]
```

- **`inspect`** — Prints the 4-stage execution partition (`CompileTime`, `CpuCreation`, `Simulation`, `GpuVertex`, `GpuFragment`), baked static UV textures, the regions of the geometry graph with the inputs that make each evaluate again, and diagnostics.
- **`validate`** — Analyzes the reachable geometry and surface graphs and reports node, driver and interface diagnostics. A compiler error returns a failing exit status.
- **`compile`** — Generates a standalone, publishable Bevy `0.20.1` plugin crate containing native Rust SSA evaluation, WESL vertex and OpenPBR `1.1.2` fragment shaders, and compile-time baked textures.
- **`eval`** — Evaluates the geometry on the CPU and writes it as JSON, in Blender's Z-up axes. In a mesh, `face_materials` gives the material slot of each face and `material_slots` the material in each slot, as its place in the `materials` of the export. A failure writes no file and returns a failing exit status.
  - `--realize-instances` turns every instance into mesh geometry. Parts of a packed collection come from the `.pack` file next to the export, posed by their drivers. They are triangles with one vertex for each face corner, not the artist's polygons.
  - `--set "Leaf loss=0.4"` replaces the exported value of an input. Repeat it for more inputs. Names are the ones in Blender, and `Scene Frame` sets the timeline. Booleans are `true` or `false`, menus take the item name, and vectors, rotations (XYZ, in radians) and colors are numbers separated by commas. An unknown input, a value of the wrong type or an input that a driver computes is an error.
  - `--input-mesh mesh.json` evaluates another mesh in place of the exported object's own. The file has the form of `input_mesh` in the export, with `edges` for every side of a face. An incomplete or inconsistent mesh is an error.
- **`import-mtlx`** — Imports a MaterialX `1.39` (`open_pbr_surface`) XML document into `openpbr-core` and summarizes its surface inputs and expression graph.

## Linux x86-64 archive

The archive ships a stripped static executable. Extract it and add the directory containing `bevy-blender-nodes` to Blender’s `PATH`. The Flatpak sandbox also needs read access to that directory. The CLI works inside the Freedesktop 25.08 Blender 5.2 sandbox with glibc 2.42.

To build from the workspace source on Linux x86-64, install the Rust GNU target, GNU binutils, static libc development libraries and Python 3.11 or later. Choose an external build directory with enough free space.

```sh
df -h "$HOME"
export WORK="$HOME/.cache/bevy-blender-nodes-release"
export CARGO_TARGET_DIR="$WORK/target"
export PYTHONDONTWRITEBYTECODE=1
python3 tools/package_linux.py --output-dir "$WORK/archives"
```

The packaging script compiles for `x86_64-unknown-linux-gnu` with `crt-static`, checks for an ELF interpreter and shared library dependencies, and runs the stripped binary’s version command. The TransferDeck acceptance test runs the archived binary through Blender’s plugin export operator.

To build both release artifacts, the CLI archive and the Blender extension ZIP, run `tools/build_dist.py`. It also writes a `SHA256SUMS` file. Use `--flatpak` for the Blender Flatpak, or `--blender /path/to/blender`.

```sh
python3 tools/build_dist.py --output-dir "$WORK/dist" --flatpak
```

Both artifacts are reproducible: building the same commit again with the same Rust toolchain and Blender gives byte-identical files, also from another checkout path or Cargo target directory. The CLI build remaps source paths, and the archive has fixed owners, modes and timestamps. The extension is built by Blender’s `extension build` from a copy whose files all carry the same timestamp, and its entries are then sorted by name. The [end-to-end test](../../tools/e2e/README.md) installs both artifacts and uses them as an artist would.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
