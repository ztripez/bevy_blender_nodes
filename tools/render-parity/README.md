# GPU render parity

Shader parity (`tools/check_blender_parity.py --suite shader`) compares the material channels that the compiler evaluates on the CPU with Cycles bakes. It does not check the generated WGSL or the way Bevy lights it. The render pass does that. It renders each evaluated shader fixture twice, with the generated plugin in headless Bevy and with Blender EEVEE, and compares the two images.

## Run it

The pass needs a Vulkan GPU for Bevy and an OpenGL or Vulkan GPU for EEVEE. Add `--render` to a shader parity run. As always, keep the work, cache and Cargo target directories outside the repository:

```sh
PYTHONDONTWRITEBYTECODE=1 CARGO_TARGET_DIR=/path/to/target \
python3 tools/check_blender_parity.py --blender-src /path/to/blender \
    --cache-dir /path/to/cache --work-dir /path/to/work --flatpak \
    --suite shader --render
```

The `--filter` option works as usual, for example `--filter 'texture/*'`. The pass adds a section to the report preview, `PARITY_REPORT.md`, with mean, 95th percentile and maximum CIEDE2000 per fixture. The renders are written to `<work>/render/`:

- `bevy/<test id>.png` and `eevee/<test id>.png`, the two renders;
- `delta_e/<test id>.png`, a ΔE heatmap, where white means a ΔE of 10 or more;
- `harness_ws/`, the generated workspace with one plugin crate per fixture.

The result is not part of the ratchet: a fixture's status stays its channel-parity status.

On a Linux machine with an AMD RX 6800 driven by RADV, over ssh with no display, both renderers run headless. The Flatpak Blender needs GPU access for EEVEE. The pass drops the `--nodevice` and software-GL options that the export and bake steps use.

## What the pass does

1. `render_pass.py` compiles each evaluated fixture (`PASS` or `XFAIL_COMPARE`) into a plugin crate. It then builds one release binary, `render_harness`, which links all of them through this crate's `harness_main`.
2. `render-parity mesh` writes the UV sphere and the plane of [`scene.json`](scene.json) to JSON, in Blender's axes. Blender builds its objects from that file, with the same vertices, UVs, triangles and smooth normals, so the two renderers draw the same triangles.
3. `blender_render_worker.py` opens each fixture, hides its objects and assigns the fixture's first material to the two meshes. It adds the camera and sun from `scene.json` and renders with EEVEE.
4. `render_harness <test id>` renders the same material, also the first one, with Bevy. It reads the base `StandardMaterial` and extension that the plugin builds, as the runtime does, and applies them to the same meshes.
5. `render-parity compare` converts both PNGs from sRGB to CIE L\*a\*b\* (D65) and computes CIEDE2000 for each pixel that both renders cover and whose eight neighbours they also cover. This leaves antialiased silhouettes out. It also reports the share of pixels that only one render covers.

## The scene

[`scene.json`](scene.json) is the only description of the scene. Both sides read it.

| | |
| --- | --- |
| Image | 256 × 256, sRGB 8-bit, transparent background |
| Camera | Perspective, 40° vertical field of view, at (0, −4.8, 1.7) looking at (0, 0, −0.3) |
| Light | One sun of strength 3 (W/m² in Blender, lux in Bevy), from (−0.45, −0.8, 1), no shadow |
| Ambient | None: black world in Blender; `GlobalAmbientLight` 0 and no environment map in Bevy |
| Meshes | UV sphere of radius 1 at the origin (64 × 32), and a 5 m plane at z = −1 (16 × 16 cells) |
| Bevy view | Exposure `ev100 = −log2(1.2)`, which makes the exposure factor 1; no tonemapping; no deband dithering; no MSAA |
| Blender view | Standard view transform, no look, exposure 0, gamma 1, no dithering; EEVEE with 16 samples, no ray tracing, no shadows |

With unit exposure in Bevy, the lux value of the light equals Blender's sun strength. A white Lambertian surface facing the sun then has the same radiance, E/π, in both renderers.

## Tolerance

A fixture is within tolerance when its mean ΔE₀₀ is at most 3 and its 95th percentile at most 10. The report marks the others with ⚠️. The thresholds come from the full run, where the values fall into three groups:

- Shading that both renderers implement alike, such as diffuse surfaces, emission, the texture coordinates, math and color nodes, and smooth textures: mean below 2, often 0, and p95 below 4. A ΔE₀₀ of about 2.3 is the smallest difference most people notice.
- Fine procedural textures, such as Voronoi, Musgrave and noise with high detail: mean from 1 to 7, p95 from 5 to 25. The differences sit on the edges of the pattern. EEVEE renders 16 jittered samples per pixel and Bevy renders one, so the edges alias differently. The two renderers evaluate the same pattern: channel parity checks it against Cycles to 1e-3.
- Shading that the renderers implement differently, and compiler bugs: mean above 3.

A mean of 3 separates the first group from the last. A p95 of 10 lets aliasing reach 5% of the pixels, but not the whole edge network of a fine texture. Some aliasing fixtures fall outside it and are flagged, though no compiler bug causes them. The render pass is a report, not a gate: read a flagged fixture's heatmap before calling it a bug.

## Error sources

These differences between Bevy and EEVEE remain when the compiler is right.

- **Antialiasing.** EEVEE accumulates 16 jittered samples. Bevy renders one, because MSAA and TAA would change the material's own result. High-frequency textures differ on every edge.
- **Specular BRDF.** Bevy's GGX applies multiple-scattering energy compensation, `1 + F0 (1/E − 1)`, on every specular lobe. Blender applies it only with the Multiscatter GGX distribution. On a rough metal with `GGX` or `Beckmann`, Bevy is brighter: at roughness 0.95 and color 0.8, by a factor of 1.86 in linear radiance, as `shader/node_group_float` shows. Bevy has no Beckmann distribution, and EEVEE approximates its BRDFs with lookup tables, so glossy highlights also differ in shape.
- **Anisotropy.** EEVEE ignores `Anisotropic`, and Bevy implements it. Their highlights differ on any anisotropic material.
- **Sheen and coat.** Bevy's sheen and clearcoat lobes differ from Blender's microfiber sheen and coat layer, by a mean ΔE of 3 to 5.
- **Bump.** Bevy computes Bump from the screen-space derivatives of the height, one pixel apart. EEVEE also uses derivatives, but on its own pixel footprint and sample positions. Strong bumps differ where the height changes faster than a pixel.
- **Displacement.** Neither renderer subdivides the mesh. EEVEE shades displaced vertices with normals of the displaced surface. The compiler keeps the undisplaced normals, and warns, so in Bevy only the outline shows the displacement. This is a compiler limitation, and the `displacement/*` fixtures with true displacement differ by a mean ΔE of 3 to 8.
- **Material output target.** EEVEE renders the Material Output whose target is EEVEE. The compiler follows Cycles, as channel parity does. A fixture with separate Cycles and EEVEE outputs renders different shaders: `shader/material_output_selection` is one.
- **Alpha.** The shader parity worker exports every material as opaque, so a blended material renders opaque in Bevy and blended in EEVEE.
- **Shadows and occlusion.** Neither render has shadows, ambient light or ambient occlusion. A fixture whose look depends on them, such as one with an Ambient Occlusion node, compares only its direct lighting.

## Results

On 23 December 2026 the full run compared all 109 evaluated shader fixtures on that machine. 78 were within tolerance. The median fixture had a mean ΔE₀₀ of 0.73 and a p95 of 1.78.

The pass found two compiler bugs, both now fixed:

- **Subsurface was diffuse transmission.** Principled `Subsurface Weight` and Subsurface Scattering mapped to Bevy's diffuse transmission, which sends the light out of the back of the object, so the lit side rendered black. Now only thin walls and Translucent BSDF transmit. `principled_bsdf_subsurface` went from a mean of 59.4 to 1.3, and `principled_bsdf_specular` from 57.3 to 1.9.
- **Displacement Method was ignored.** Every displacement moved the vertices, although Blender's default, `Bump Only`, only bumps the normal. `displacement/compare_bump` went from 22.8 to 4.4.

Earlier runs also found that generated vertex shaders failed to build, and that GPU Generated coordinates were the raw object position. Both are fixed: see `CHANGELOG.md`.

The 31 flagged fixtures, by cause:

| Cause | Fixtures | Kind |
| --- | --- | --- |
| Material Output target: EEVEE renders its own output | `shader/material_output_selection` | Expected: the compiler follows Cycles |
| Energy compensation on rough `GGX`/`Beckmann` glossy | `shader/node_group_float`, `displacement/bump_glossy`, `shader/glossy_normal_map` | Renderer difference |
| Displaced vertices keep their undisplaced normals | `displacement/both_displacement*`, `displacement/true_displacement*`, `displacement/vector_displacement_*`, `displacement/displacement_flat_*`, `displacement/bump_with_displacement`, `shader/normal_map_displaced` | Compiler limitation, warned |
| Edge aliasing of fine textures | `texture/noise_lacunarity`, `texture/musgrave_*_36` (4), `texture/voronoi_f1`, `texture/voronoi_f2`, `texture/voronoi_f2_fractal` | Renderer difference |
| Bump of a fine noise on a coarse plane | `displacement/compare_bump` | Renderer difference |
| Anisotropy, which EEVEE ignores | `principled_bsdf/principled_bsdf_metallic` | Renderer difference; Bevy's highlight is not yet checked against Cycles |
| Sheen and coat lobes | `principled_bsdf/principled_bsdf_sheen`, `principled_bsdf/principled_bsdf_coat` | Renderer difference |
| Worker exports every material opaque | `principled_bsdf/principled_bsdf_emission_alpha` | Test-harness limitation |
| Diffuse about 1.3 times brighter in Bevy when Principled has emission | `principled_bsdf/principled_bsdf_emission` | Not explained yet. Channel parity passes, so the material values match Cycles |
