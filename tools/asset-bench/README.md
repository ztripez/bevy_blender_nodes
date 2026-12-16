# Lingonberry acceptance test

The development harness evaluates the generated plugin on one headless Bevy entity. It compares all socket positions, joint and template IDs, cohorts, wood IDs, orientations, stretch, travel, birth and full-growth values with the source asset in Blender. It also checks the 29, 33 and 29 leaf counts and exact restoration of the first frame's sockets. On a second entity it compares every visible mesh instance with Blender at rest and at Bend 0.3 and Wilt 0.6. For each pose it checks eight world-space bounding-box corners per instance, each driven shape key weight, Blender’s evaluated triangle count and the generation count during the update.

Start with an external work directory and a Cargo target directory as described in the workspace README. From the repository root, export the unchanged Blender master twice. The second command reads Blender's evaluated geometry directly.

```sh
blender -b "$MASTER_BLEND" --python-exit-code 1 \
    -P blender/bevy_blender_nodes_exporter/cli_extract.py -- \
    --object Lingonberry --out "$WORK/reference/lingonberry.bbn.json"
blender -b "$MASTER_BLEND" --python-exit-code 1 \
    -P tools/asset-bench/blender_reference.py -- \
    --object Lingonberry --out "$WORK/reference/sockets.json"
cargo run -p asset-bench -- "$WORK/reference/lingonberry.bbn.json" \
    "$WORK/reference/sockets.json" --out "$WORK/lingonberry-parity" --release
```

The parent of the output directory must already exist. The harness creates a new directory for the candidate plugin and a separate Cargo consumer. It stops on a compiler diagnostic, a failed build or a mismatch. Each sample changes the generated parameters and runs the Bevy update schedule. The report shows the plugin's measured creation and dynamic evaluation times for that frame. Use a fresh output directory for each candidate.

For assets using directional ambient occlusion, the pose test also translates and rotates the root, checks that only rotation changes visibility and verifies exact restoration without replacing the child meshes. The creation and dynamic evaluation timers exclude the separate visibility pass in `PostUpdate`.

The Blender comparison allows 0.00001 m of anchor or travel error, 0.00001 of growth error and 0.001 radians of orientation error. Stretch is dimensionless and varies by axis. On each axis the allowed error is 0.00001 times the greater of one and the Blender scale magnitude. A second bound applies the scale difference to the corresponding prototype's measured extents and limits physical displacement to 0.00001 m. Raw scale error is printed as well. The final seed must restore the generated values exactly, in Blender point order. The pose test allows 0.00001 m of world-space instance error and 0.00001 of shape weight error. Image fidelity, shading and wetness response require separate render comparisons.

Pass `--glb "$REFERENCE_GLB"` to also report the existing GLB’s bytes, meshes, all-LOD triangles and embedded PNG count. Separate CPU timings measure in-memory GLB parsing, materializing position/index/normal/tangent/UV arrays, and decoding its embedded PNGs to RGBA. The plugin initialization timer includes registration, material preparation and CPU mesh/image construction. The two paths load different representations and omit GPU uploads, drawing and file I/O. Use timing as a workload measurement.

## Weather material

The wetness oracle loads the original master and places its **Wetness** shader group on a swatch. Blender Cycles evaluates the swatch on the CPU. Emission bakes record linear base color, roughness, metallic and droplets at three positions for dry, dew, rain and thaw. The swatch connects droplets to Coat Weight so the checker can read the value. Run from the repository root with the same external `WORK`, `MASTER_BLEND` and `CARGO_TARGET_DIR` as above.

```sh
blender -b "$MASTER_BLEND" --python-exit-code 1 \
    -P tools/asset-bench/blender_wetness.py -- --out "$WORK/wetness"
cargo run --release -p asset-bench --bin check-wetness -- \
    "$WORK/wetness/wetness.bbn.json" "$WORK/wetness/wetness-reference.json"
```

The checker evaluates the exported OpenPBR expression graph at those positions. It reports maximum absolute channel errors by preset and requires all four channels within 0.0001 of the Cycles oracle. On the Blender 5.3.0 master tested for 0.1.0, all twelve probes passed. The largest linear color difference was 1.49 × 10⁻⁸ in rain. Roughness, metallic and droplets matched the recorded values in all twelve probes. This test measures material inputs before scene lighting.

## Render the generated asset

The headless renderer uses the generated Lingonberry crate, the master’s whole-shoot camera framing and fixed Bevy lighting to capture four weather states. After running the geometry acceptance test above, create a sibling consumer in the external work directory.

```sh
mkdir -p "$WORK/weather-render/src"
cp tools/asset-bench/render_reference.rs "$WORK/weather-render/src/main.rs"
cp Cargo.lock "$WORK/weather-render/Cargo.lock"
cat > "$WORK/weather-render/Cargo.toml" <<'TOML'
[package]
name = "lingonberry-render-reference"
edition = "2024"
version = "0.0.0"
publish = false

[dependencies]
lingonberry_candidate = { path = "../lingonberry-parity/plugin" }
bevy = { version = "0.20.1", default-features = false, features = ["bevy_core_pipeline", "bevy_light", "bevy_log"] }
TOML
cargo build --release --manifest-path "$WORK/weather-render/Cargo.toml"
```

For a software Vulkan capture, set `LVP_ICD` to an absolute path to the Mesa lavapipe ICD manifest on your system. The following environment restricts Vulkan discovery to that driver. The adapter summary should show one llvmpipe CPU device.

```sh
export VK_DRIVER_FILES="${LVP_ICD:?set LVP_ICD to the software driver manifest}"
export VK_ICD_FILENAMES="$VK_DRIVER_FILES"
export VK_LOADER_LAYERS_DISABLE='~implicit~'
export WGPU_BACKEND=vulkan WGPU_ADAPTER_NAME=llvmpipe
vulkaninfo --summary
"$CARGO_TARGET_DIR/release/lingonberry-render-reference" "$WORK/weather-plates"
```

The renderer writes `dry.png`, `dew.png`, `rain.png` and `thaw.png`. The Cycles material probe and the whole-asset render use distinct sample conditions. Keep the camera, preset values, lights and exposure with any reported image comparison.

For a Cycles comparison with the same camera pose, field of view, output dimensions and weather inputs, run the following against the original master. The script isolates the shoot and uses CPU rendering. The light energies and ambient fill approximate the Bevy scene. Inspect colour, surface response and silhouette under those conditions.

```sh
blender -b "$MASTER_BLEND" --python-exit-code 1 \
    -P tools/asset-bench/blender_studio.py -- --out "$WORK/cycles-studio"
```

## Compare studio captures

Run the checker on the two capture directories. Add `--unchanged "$WORK/baseline"` to require an exact RGB match for dry, dew and rain against an earlier Bevy build on the same adapter and seed.

```sh
cargo run --locked -p asset-bench --bin check-studio -- \
    "$WORK/cycles-studio" "$WORK/weather-plates"
```

Both renderers accept `--seed` and otherwise keep the master's default. The thaw regression covers seeds 47, 703, 104 and 1559. For example, with the software Vulkan environment above, run a second pair as follows.

```sh
blender -b "$MASTER_BLEND" --python-exit-code 1 \
    -P tools/asset-bench/blender_studio.py -- --out "$WORK/cycles-703" --seed 703
"$CARGO_TARGET_DIR/release/lingonberry-render-reference" "$WORK/bevy-703" --seed 703
cargo run --locked -p asset-bench --bin check-studio -- "$WORK/cycles-703" "$WORK/bevy-703"
```

Each 900 × 600 image uses its top-left pixel as background. A foreground pixel differs by more than 8 in any RGB channel. The foreground intersection divided by the union must reach 0.82. Mean absolute RGB error over the union must stay at or below 30 on an 8-bit scale.

For thaw, the checker counts foreground pixels with all three channels above 200. This proxy includes specular highlights. The total must be within 25% of Cycles. To catch snow moving to different leaves, the sum of absolute count differences over 24 × 24 pixel tiles must also stay within 75% of the Cycles total. These tolerances apply to this camera, lighting and weather setup.
