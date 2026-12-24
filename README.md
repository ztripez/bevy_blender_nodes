# bevy_blender_nodes

Compile Blender Geometry Nodes and Shader Nodes into native Bevy plugins. An artist exposes inputs on a Blender object. The compiler generates a Rust crate with a Bevy plugin and components for those inputs. A game can change the components to regenerate geometry or update materials without launching Blender.

**[Documentation](https://ztripez.github.io/bevy_blender_nodes/)** · **[Releases](https://github.com/ztripez/bevy_blender_nodes/releases)**: the static Linux CLI archive and the Blender extension ZIP.

The 0.2.0 workspace targets Bevy 0.20.x and is tested with 0.20.1. Every Blender 5.2 Geometry and Shader node is either supported, partly supported or out of scope, and the [node matrix](docs/NODE_MATRIX.md) lists each node's limits. On Blender's own test files, 305 of the 355 geometry tests that compile and all 109 shader tests that compile match Blender's output. Rendered in Bevy, 78 of those 109 shader fixtures stay within a CIEDE2000 tolerance of Blender's EEVEE render; [`tools/render-parity/README.md`](tools/render-parity/README.md) explains the rest, which are mostly renderer differences. The [parity report](docs/PARITY_REPORT.md) lists each result. A graph that uses something outside the supported profile is rejected with an error that names the node, rather than compiled to different output. Start with a small graph and check its evaluated output before bringing it into a game.

The exporter and compiler use version 3 of the project format and the `BBNDPK02` prototype pack.

**For artists.** The [artist guide](docs/ARTIST_GUIDE.md) covers what to expose on the modifier, what stays adjustable in the game, how to export and check an asset, and the common export errors.

**Upgrading from 0.1.x.** Re-export every asset from Blender with the 0.2.0 extension, then regenerate its plugin with the 0.2.0 CLI and update the runtime with it. The compiler rejects schema 2 exports, because they lack data the new compiler needs to match Blender: modifier-evaluated meshes for Object Info, the "no material" slot, collection hierarchies, fonts, VDB grids and Blender's reading of invalid list links. Generated plugins require the runtime of the same release.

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

The check compares a panel at three, five and three columns with Blender's evaluated vertices and faces. It also checks grouped, picked and locally scaled tiles with driven locations and shape keys. A rack fixture opens only the middle of three racks at depths zero through three and with Realize All enabled. The test compares child origins and order, site attributes and indexed polygons.

The Sites fixture joins a mesh and two point clouds. It separates the components, converts selected points into vertices, duplicates them with a field-driven count and sorts the results. Stepping Scene Time through frames 1 → 3 → 1 reproduces Blender's 21 → 33 → 21 rows, including positions, named attributes and Duplicate Index.

Give it a fresh empty work directory. Use `--blender /path/to/blender` for a standalone installation or `--flatpak` for the Blender Flatpak. The Flatpak check runs Blender inside its sandbox and Cargo on the host. The [TransferDeck conveyor test](tools/fixtures/transfer_deck/README.md) also exercises **Save as Bevy 0.20 Plugin** inside Blender.

## Linux x86-64 and Blender Flatpak

The Linux archive contains a static CLI. Extract it to a location Blender can read. Install the matching exporter ZIP with **Edit → Preferences → Get Extensions → Install from Disk**. The following example starts Blender with the CLI on its search path for this session. Download both from the [releases page](https://github.com/ztripez/bevy_blender_nodes/releases), and replace `$RELEASE` with the directory containing them.

```sh
tar -xzf "$RELEASE/bevy-blender-nodes-0.2.0-linux-x86_64.tar.gz" -C "$WORK"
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

`--workspace-root` points the generated crate at the local runtime source during development. The source checkout works before registry publication. Omitting `--workspace-root` generates a dependency on `bevy_blender_nodes = "0.2.0"` and requires that crate to be available in the consumer’s Cargo registry. To install the extension in Blender, build its archive from this checkout.

```sh
blender --command extension build \
    --source-dir blender/bevy_blender_nodes_exporter --output-dir "$WORK"
```

Open **Edit → Preferences → Get Extensions**, choose **Install from Disk** in the top-right menu and select the generated ZIP. The extension's **Bevy** panel in the node editor also offers **Export Bevy Blender Nodes IR** and **Save as Bevy 0.20 Plugin**. Make the CLI available on Blender's process search path for the latter operation.

For a plugin shared between artists and game developers before registry publication, export with the versioned dependency and add the following to the **game workspace’s** `Cargo.toml`. Adjust the relative path to the release source. All generated assets in the game then use the same runtime and ECS types.

```toml
[patch.crates-io]
bevy_blender_nodes = { path = "../bevy_blender_nodes-0.2.0/crates/bevy_blender_nodes" }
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

**Rebuilding without holding up the frame.** By default an asset rebuilds inside `Update`, and the new geometry is there in the same frame. A large asset can take longer than a frame. Give it `RebuildMode::Background` to evaluate it on Bevy's async compute threads instead. It keeps its current geometry until the new one is ready, and carries a `RebuildPending` component meanwhile. `ProceduralAssetRebuilt` is triggered when a creation rebuild is on show.

```rust
use bevy_blender_nodes::RebuildMode;

commands.spawn((CableCreationParams::default(), RebuildMode::Background));

// Or for every cable, after adding the plugin:
app.register_required_components_with::<CableCreationParams, _>(|| RebuildMode::Background);
```

You can also evaluate an asset yourself, on any thread and without an app. `evaluate` returns the meshes and placed parts:

```rust
use bevy_blender_nodes::CompiledNodeAsset;

let scene = CableCreationParams::default().evaluate(&CableDynamicParams::default());
```

`RebuildMode` and `CompiledNodeAsset` come from the `bevy_blender_nodes` crate, so add the runtime to your game's dependencies as well. Background rebuilds need Bevy's `multi_threaded` feature, which is on by default.

**Driving a timeline.** If the output uses Scene Time, the plugin exposes a floating-point `scene_frame` input. Set it on each asset to drive growth or replay a saved frame. Fractional frames work. Seconds uses the Blender scene's effective frame rate. A graph that changes copy counts or element order with time places the frame on the creation component, so advancing it rebuilds geometry. The host application controls when it advances.

## Scope and verification

The [Blender 5.2 node matrix](docs/NODE_MATRIX.md) lists each Geometry and Shader node, its Blender source, known compiler limits and the number of passing fixtures that contain it. The [parity report](docs/PARITY_REPORT.md) lists individual passes and comparison failures.

The CPU geometry kernel includes primitives, curves, field evaluation, mesh edits and instancing. Shader lowering produces expressions for supported Principled BSDF inputs, targeting Bevy's native PBR lighting. Triangulate supports graphs whose upstream geometry is known to contain only triangles and quads and whose quad mode selects a supported diagonal. The CLI's `validate` command reports diagnosed node and mode errors with their graph location.

**Drawing placement sites.** Separate Components keeps loose mesh vertices distinct from cloud points. Connect its Point Cloud output to Points to Vertices, join the result with Mesh, then use Duplicate Elements with a linked Amount. Store Duplicate Index on the output to identify each copy. Sort Elements orders the selected slots by Group ID and Sort Weight. [Component and field semantics](docs/ARCHITECTURE.md#components-and-fields)

**Guide curves.** Object Info accepts a mesh or curve through a linked group input. In Relative space, the exporter captures the guide's transform in the host object's coordinates. Use Sample Index on the spline domain with Spline Length to read the length or control-point count for each guide.

**Collection Info** accepts collections passed through modifier and group sockets, reroutes and collection switches. Bind the library in Blender. An empty optional input emits no instances. Use Original space with Reset Children off.

**Realize Instances** evaluates Selection, Realize All and Depth on the incoming instances. To scale each child around its own pivot, enable Separate Children, place the collection with Pick Instance off, then turn Realize All off and set Depth to 1. Scale Instances can now read the placement attributes on each child. Keep driven objects instanced. Opening a static mesh requires the original polygon data from the exporter. See [collection handling](docs/ARCHITECTURE.md#collection-inputs-and-realization) for the supported boundaries.

The [TransferDeck regression](tools/fixtures/transfer_deck/README.md) checks an industrial roller conveyor with 13 geometry and weather configurations. Six surface finishes use both operand orders of a driven Multiply node. The test compares 30 material samples against Cycles, including three intermediate rain levels. It checks mesh reuse during weather updates and independence between two ECS roots.

The compiler tests exercise extruded meshes, curve arrays and repeated scatter using Rust-constructed graphs. The Blender-to-Bevy check above exercises file extraction and a native consumer. The separate Lingonberry harness checks deterministic socket generation, pose transforms and shape key weights against an independently evaluated master asset. Its reference data and GLBs are supplied by the asset owner. [Compiler tests](crates/bevy_blender_nodes_compiler/tests/compiler_suite.rs) · [Lingonberry parity instructions](tools/asset-bench/README.md)

With the Blender 5.3 master, seeds 47 → 703 → 47 produced 29 → 33 → 29 leaves and restored the original socket data exactly. The generated plugin matched all 147 visible instances and 45 shape weights at rest and in the tested bent pose. Across 12 Cycles wetness probes, linear RGB differed by at most 1.49 × 10⁻⁸ and the roughness, metallic and droplets channels matched at every probe. The harness also includes matched-camera Cycles and Bevy renders for comparing the lit appearance.

The [studio comparison](tools/asset-bench/README.md#compare-studio-captures) checks snow coverage and its distribution during thaw. With the updated compiler and runtime, seed 47 produced 1,885 bright foreground pixels on a Radeon RX 6800 and 1,864 in Cycles. The 0.1.1 release produced 6,313 on the same GPU. To use the fix, regenerate the plugin with this checkout's CLI and `--workspace-root` as shown above.

For a map of the crates and the execution stages, see the [architecture guide](docs/ARCHITECTURE.md). Release history belongs in the [changelog](CHANGELOG.md). The Rust workspace is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). No font is bundled. Blender's built-in font (`bfont.pfb`) has no licence of its own, so it falls under Blender's GPL and cannot ship in these crates. String to Curves instead reads glyph outlines and widths from Blender when you export. Those outlines are then part of your exported asset, under the licence of the font they came from.
