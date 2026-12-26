# TransferDeck

TransferDeck is an editable industrial roller conveyor. The Blender graph builds the rollers, bearings, rails, supports and operator controls. The generated Bevy plugin exposes four creation parameters and one material parameter.

| Control | Default | Range | Effect |
| --- | ---: | ---: | --- |
| Roller Count | 32 | 12–72 | Changes the number of repeated components |
| Pitch | 0.128 m | 0.112–0.170 m | Sets roller spacing and changes the frame length |
| Deck Width | 1.00 m | 0.55–1.65 m | Changes bed width, supports and roller length |
| Height | 0.92 m | 0.68–1.35 m | Moves the bed and resizes its legs |
| Rain | 0 | 0–1 | Drives color, roughness and coat on six finishes |

## Open the asset in Blender

The maintained source is [author.py](author.py). Run it in a fresh Blender 5.2 process. It saves the complete node graphs in a new file. Pick an external directory first.

```sh
df -h "$HOME"
export WORK="$HOME/.cache/bevy-blender-nodes-transfer-deck"
export CARGO_TARGET_DIR="$WORK/target"
export PYTHONDONTWRITEBYTECODE=1
mkdir -p "$WORK"
blender -b --factory-startup --python-exit-code 1 \
    -P tools/fixtures/transfer_deck/author.py -- "$WORK/TransferDeck.blend"
```

Open the file, select **TransferDeck** and adjust the **Conveyor** modifier. In Material Preview, set **Rain** to 0.5. The **Rain** Math node drives the Principled **Coat Weight** to 0.5. The first three weather states in the [case sequence](cases.json) keep the same geometry.

## Run the regression

From the repository root, use a fresh work directory. The Linux x86-64 check needs Python 3.11 or later, Rust with the GNU target, static libc development libraries, GNU binutils and Blender 5.2 with Cycles. The reference bake uses the CPU. The Bevy consumer runs headless.

```sh
python3 tools/check_transfer_deck.py --work-dir "$WORK/check" --blender blender
```

Use `--flatpak` in place of `--blender blender` for the installed Blender Flatpak. Add `--packages /path/to/release` to test an existing CLI tarball and exporter ZIP. If that directory also contains Cargo packages, the test builds the consumer against those crates. Otherwise it uses the local workspace. Add `--profile` for an optimized build and a `profile.csv` with median and 95th-percentile update times. Timing results depend on the machine, build features and concurrent load.

1. [export.py](export.py) runs the extension’s IR and plugin export operators. The check compares all generated files with standalone compilation of the same bundle. Three materials drive the first Multiply input and three drive the second. Both inputs are labeled `Value`.
2. [reference.py](reference.py) independently evaluates the saved Blender source. It records geometry for 13 configurations and bakes six surface inputs per finish at rain levels 0, 0.25, 0.5, 0.75 and 1. Only checking the endpoints would miss a compiler that squares rain.
3. [consumer.rs](consumer.rs) inspects the actual child meshes and material uniforms in a Bevy world. It verifies exact geometry restoration, stable handles when only rain changes, child entities and materials that survive a resize, a part that the game has placed itself, the rebuild count, omission of unused tangents and an independent second entity.
4. [compare.py](compare.py) matches per-material triangle counts, area, signed volume and both directions of nearest-vertex distance within 10 µm. [materials.rs](materials.rs) compares linear RGB, roughness, metallic and coat with the CPU evaluator of the compiled OpenPBR graph. Each channel must differ by less than 0.00001.

The measured files, generated plugin, editable Blender source, independent references and comparison report stay under the chosen work directory. The material test measures values before lighting. Rendering the generated shader requires a separate renderer check.
