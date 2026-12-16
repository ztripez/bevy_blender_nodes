# bevy_blender_nodes

Compile Blender Geometry Nodes and Shader Nodes into native Bevy plugins. An artist exposes inputs on a Blender object. The compiler generates a Rust crate with a Bevy plugin and components for those inputs. A game can change the components to regenerate geometry or update materials without launching Blender.

The 0.1.1 workspace targets Bevy 0.20.x and is tested with 0.20.1. Graph support is partial. Start with a small graph and check its evaluated output before bringing it into a game. The generic exporter and compiler use version 2 of the project format. Re-export assets created with the earlier prototype from their original Blender files.

**Upgrading from 0.1.0.** Recompile your schema 2 exports with the new CLI. Regeneration fixes drivers on nodes with repeated socket labels and enables per-material tangent generation. Updating the runtime alone leaves the old generated expressions in place. Re-export the Blender file if an existing bundle contains ambiguous driver names or missing socket identifiers.

## Try the full path

You need Python 3.11 or later, Blender 5.x, Rust 1.97.1 or later and Cargo. From this checkout, choose an external directory with space for a Bevy build and the generated asset. For example, after checking the available space on your home filesystem, run the following in a shell.

```sh
df -h "$HOME" "${TMPDIR:-/tmp}"
export WORK="$HOME/.cache/bevy-blender-nodes-dev"
export CARGO_TARGET_DIR="$WORK/target"
export PYTHONDONTWRITEBYTECODE=1
mkdir -p "$WORK"
python3 tools/check_blender_plugin.py --work-dir "$WORK/example"
```

The check creates two objects in Blender. It compares a panel’s vertex positions and polygon indices through three changes to its column count, then loads a textured tile and changes its driven shape key in the same Bevy app. Give it a fresh empty work directory. Use `--blender /path/to/blender` for a standalone installation or `--flatpak` for the Blender Flatpak. The Flatpak check runs Blender inside its sandbox and Cargo on the host. The [TransferDeck conveyor test](tools/fixtures/transfer_deck/README.md) also exercises **Save as Bevy 0.20 Plugin** inside Blender.

## Linux x86-64 and Blender Flatpak

The Linux archive contains a static CLI. Extract it to a location Blender can read. Install the matching exporter ZIP with **Edit → Preferences → Get Extensions → Install from Disk**. The following example starts Blender with the CLI on its search path for this session. Replace `$RELEASE` with the directory containing the release files.

```sh
tar -xzf "$RELEASE/bevy-blender-nodes-0.1.1-linux-x86_64.tar.gz" -C "$WORK"
CLI_DIR="$WORK/bevy-blender-nodes-linux-x86_64"
"$CLI_DIR/bevy-blender-nodes" --version
flatpak run --filesystem="${CLI_DIR}:ro" --env=PATH="${CLI_DIR}:/app/bin:/usr/bin" org.blender.Blender
```

Open the source file, select the object with the Geometry Nodes modifier, and use the node editor’s **Bevy** panel. Choose a plugin output directory writable by the sandbox. The resulting Rust crate can be built on the host without Blender. For a standalone Blender installation, add `$CLI_DIR` to the process’s `PATH`. To build the same archive locally, see the [CLI packaging instructions](crates/bevy_blender_nodes_cli/README.md).

## Compile your own object

Save a Blender file containing an object with a Geometry Nodes modifier. The example uses an object named `Cable`. Keep the exported JSON and its sidecars together. From the repository root, with the variables above set, run the following.

```sh
mkdir -p "$WORK/cable"
cargo install --locked --path crates/bevy_blender_nodes_cli --root "$WORK/cli"
export PATH="$WORK/cli/bin:$PATH"

blender -b cable.blend --python-exit-code 1 \
    -P blender/bevy_blender_nodes_exporter/cli_extract.py -- \
    --object Cable --out "$WORK/cable/cable.bbn.json"

bevy-blender-nodes validate "$WORK/cable/cable.bbn.json"
bevy-blender-nodes inspect "$WORK/cable/cable.bbn.json"
bevy-blender-nodes compile "$WORK/cable/cable.bbn.json" \
    --out "$WORK/cable-plugin" --workspace-root "$PWD"
cargo check --manifest-path "$WORK/cable-plugin/Cargo.toml"
```

`--workspace-root` points the generated crate at the local runtime source during development. The source checkout works before registry publication. Omitting `--workspace-root` generates a dependency on `bevy_blender_nodes = "0.1.1"` and requires that crate to be available in the consumer’s Cargo registry. To install the extension in Blender, build its archive from this checkout.

```sh
blender --command extension build \
    --source-dir blender/bevy_blender_nodes_exporter --output-dir "$WORK"
```

Open **Edit → Preferences → Get Extensions**, choose **Install from Disk** in the top-right menu and select the generated ZIP. The extension's **Bevy** panel in the node editor also offers **Export Bevy Blender Nodes IR** and **Save as Bevy 0.20 Plugin**. Make the CLI available on Blender's process search path for the latter operation.

For a plugin shared between artists and game developers before registry publication, export with the versioned dependency and add the following to the **game workspace’s** `Cargo.toml`. Adjust the relative path to the release source. All generated assets in the game then use the same runtime and ECS types.

```toml
[patch.crates-io]
bevy_blender_nodes = { path = "../bevy_blender_nodes-0.1.1/crates/bevy_blender_nodes" }
```

Add the output directory as a path dependency of your game. For `Cable` the default crate name is `bevy_cable_plugin`. The plugin registers the generated component types and Bevy systems. An application can create the asset like this.

```rust
use bevy::prelude::*;
use bevy_cable_plugin::{CableCreationParams, CablePlugin};

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, CablePlugin::default()))
        .add_systems(Startup, |mut commands: Commands| {
            commands.spawn(CableCreationParams::default());
        })
        .run();
}
```

Provide a camera and lighting in your host scene. The generated crate's `src/lib.rs` lists the exact fields on the creation and dynamic components. Changing creation parameters rebuilds the asset. The dynamic component supplies inputs used by the downstream pose and material stages.

## Scope and verification

The CPU geometry kernel includes primitives, curves, field evaluation, mesh edits and instancing. Shader lowering produces expressions for supported Principled BSDF inputs, targeting Bevy's native PBR lighting. For example, Collection Info supports original-space transforms, with Reset Children disabled. Triangulate supports graphs whose upstream geometry is known to contain only triangles and quads and whose quad mode selects a supported diagonal. The CLI's `validate` command reports diagnosed node and mode errors with their graph location. Numerical equivalence, shader behavior and support for a particular input mode require an independent Blender comparison.

The [TransferDeck regression](tools/fixtures/transfer_deck/README.md) checks an industrial roller conveyor with 13 geometry and weather configurations. Six surface finishes use both operand orders of a driven Multiply node. The test compares 30 material samples against Cycles, including three intermediate rain levels. It checks mesh reuse during weather updates and independence between two ECS roots.

The compiler tests exercise extruded meshes, curve arrays and repeated scatter using Rust-constructed graphs. The Blender-to-Bevy check above exercises file extraction and a native consumer. The separate Lingonberry harness checks deterministic socket generation, pose transforms and shape key weights against an independently evaluated master asset. Its reference data and GLBs are supplied by the asset owner. [Compiler tests](crates/bevy_blender_nodes_compiler/tests/compiler_suite.rs) · [Lingonberry parity instructions](tools/asset-bench/README.md)

With the Blender 5.3 master, seeds 47 → 703 → 47 produced 29 → 33 → 29 leaves and restored the original socket data exactly. The generated plugin matched all 147 visible instances and 45 shape weights at rest and in the tested bent pose. Across 12 Cycles wetness probes, linear RGB differed by at most 1.49 × 10⁻⁸ and the roughness, metallic and droplets channels matched at every probe. The harness also includes matched-camera Cycles and Bevy renders for comparing the lit appearance.

For a map of the crates and the execution stages, see the [architecture guide](docs/ARCHITECTURE.md). Release history belongs in the [changelog](CHANGELOG.md). The Rust workspace is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
