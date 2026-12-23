# End-to-end artist test: Picket Fence

This test takes a new asset through the same path an artist and a game developer use. It does
not use a parity fixture.

1. [`author_fence.py`](author_fence.py) builds the **Fence** object in a fresh Blender 5.2. Its
   Geometry Nodes modifier has six inputs: Length (float), Posts and Pickets (int), Top Rail
   (bool), Paint (color) and Post Shape (object). Posts are instances of the **Post** object,
   which has its own Bevel modifier. Pickets are cube instances with a random lean. Everything
   is realized, stores a `paint` color attribute and gets the **Fence Paint** material: a
   Principled BSDF whose base color mixes two wood tones by a Noise Texture.
2. [`run.py`](run.py) builds the static CLI archive and the extension ZIP, installs the ZIP
   into an isolated Blender user directory with `blender --command extension install-file`,
   and puts the archived CLI on Blender's `PATH`.
3. [`save_plugin.py`](save_plugin.py) checks that the exporter is the installed extension and
   runs its **Save as Bevy 0.20 Plugin** operator headless. It also records Blender's evaluated
   mesh for the default inputs, for `Posts = 8` and for `Top Rail` off.
4. `run.py` creates a game crate with [`game.rs`](game.rs) that depends on the generated
   plugin. The game spawns the fence and checks its meshes against Blender: the triangle
   count, the number of distinct vertex positions, the vertex buffer size, the material and
   the `paint` color. It then changes `posts` and `top_rail` on the running entity and checks
   each result. The last case returns to the defaults.
5. With `--render`, the game also runs Bevy's full renderer offscreen: the camera draws into
   an image on the GPU, with no window or display. The game saves the frame as `fence.png`
   and checks that the fence covers more than 2% of the frame and is not drawn with the
   error shader. A shader that fails to compile draws nothing, so only this step catches it.

## Run it

Run from the repository root on Linux x86-64 with Blender 5.2, Rust with the GNU target, static
libc libraries, GNU binutils and Python 3.11 or later. `--render` also needs a Vulkan GPU. Keep
the work and Cargo target directories outside the checkout.

```sh
df -h "$HOME"
export WORK="$HOME/.cache/bevy-blender-nodes-e2e"
export CARGO_TARGET_DIR="$WORK/target"
export PYTHONDONTWRITEBYTECODE=1
python3 tools/e2e/run.py --work-dir "$WORK/run" --flatpak --render
```

Use `--blender /path/to/blender` in place of `--flatpak` for a standalone Blender. Add
`--packages <dir>` to test an existing CLI archive and extension ZIP, such as the output of
[`tools/build_dist.py`](../build_dist.py). The test needs an empty `--work-dir` each time.
The Flatpak runs with `--nodevice=all`, so Blender itself needs no GPU; only the game's
`render` step uses one.
