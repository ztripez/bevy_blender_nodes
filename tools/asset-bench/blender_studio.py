"""Render matched-framing CPU Cycles plates for the studio in render_reference.rs.

    blender -b lingonberry.blend --python-exit-code 1 \
        -P tools/asset-bench/blender_studio.py -- --out /external/plates
"""

import argparse
from pathlib import Path
import sys
import bpy
from mathutils import Quaternion, Vector

# Same scene and display dimensions as the Bevy integration executable.
SIZE = (900, 600)
PRESETS = [
    ("dry", 0.0, 0.0, 0.0, 0.0),
    ("dew", 0.2, 0.75, 0.0, 0.0),
    ("rain", 1.0, 0.35, 0.0, 0.0),
    ("thaw", 0.58, 0.35, 0.43, 0.38),
]
EXPOSURE = 2 ** -9.7 / 1.2


def studio(root):
    """Isolate the original modifier object while preserving its library dependencies."""
    scene = bpy.data.scenes.new("Bevy comparison")
    scene.collection.objects.link(root)
    bpy.context.window.scene = scene
    cam = bpy.data.cameras.new("Whole shoot reference")
    cam.lens, cam.sensor_fit, cam.sensor_height, cam.clip_start = 90, "VERTICAL", 24, 0.001
    camera = bpy.data.objects.new(cam.name, cam)
    scene.collection.objects.link(camera)
    camera.location = (-0.101561, -0.493795, 0.278518)
    camera.rotation_mode = "QUATERNION"
    camera.rotation_quaternion = Quaternion((0.82275, 0.560662, -0.052647, -0.077257)).normalized()
    scene.camera = camera

    target = Vector((0, 0, 0.1))
    for label, (x, y, z), lux in [("Key", (-0.26, 0.47, 0.083), 9500),
                                  ("Fill", (0.2, 0.3, 0.25), 3000)]:
        light = bpy.data.lights.new(label, "SUN")
        # Scale the studio lights by Bevy's implicit camera exposure. Cycles
        # and raster PBR use different BRDF and light transport implementations.
        light.energy = lux * EXPOSURE
        light.angle = 0.0
        light.use_shadow = False
        obj = bpy.data.objects.new(label, light)
        scene.collection.objects.link(obj)
        obj.location = (x, -z, y)
        obj.rotation_euler = (target - obj.location).to_track_quat("-Z", "Y").to_euler()

    scene.world = bpy.data.worlds.new("Clear color")
    tree = scene.world.node_tree
    bg = tree.nodes.get("Background")
    bg.inputs["Strength"].default_value = 1
    mix = tree.nodes.new("ShaderNodeMixRGB")
    # Use a neutral fill for indirect rays; the camera sees the Bevy sRGB clear color.
    mix.inputs[1].default_value = (80 * EXPOSURE,) * 3 + (1,)
    mix.inputs[2].default_value = tuple(((c + 0.055) / 1.055) ** 2.4 for c in (0.13, 0.14, 0.14)) + (1,)
    tree.links.new(tree.nodes.new("ShaderNodeLightPath").outputs["Is Camera Ray"], mix.inputs[0])
    tree.links.new(mix.outputs[0], bg.inputs["Color"])
    return scene


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=32)
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("--seed", type=int, help="Override the master's Geometry Nodes seed")
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    args.out.mkdir(parents=True, exist_ok=True)
    root = bpy.data.objects["Lingonberry"]
    mod = next(m for m in root.modifiers if m.type == "NODES" and m.node_group)
    export = mod.node_group.interface.items_tree["Export sockets"].identifier
    getattr(mod.properties.inputs, export).value = False
    if args.seed is not None:
        seed = mod.node_group.interface.items_tree["Seed"].identifier
        getattr(mod.properties.inputs, seed).value = args.seed
    scene = studio(root)
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = args.samples
    scene.cycles.use_denoising = False
    scene.cycles.use_adaptive_sampling = False
    scene.render.threads_mode = "FIXED"
    scene.render.threads = args.threads
    scene.render.resolution_x, scene.render.resolution_y = SIZE
    scene.render.resolution_percentage = 100
    scene.view_settings.view_transform = "Standard"
    scene.view_settings.look = "None"
    scene.view_settings.exposure, scene.view_settings.gamma = 0, 1
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGB"
    scene.render.dither_intensity = 0
    for name, *values in PRESETS:
        for key, value in zip(("Water", "Beads", "Ice", "Snow"), values):
            root[key] = value
        root.update_tag()
        bpy.context.view_layer.update()
        scene.render.filepath = str((args.out / f"{name}.png").resolve())
        bpy.ops.render.render(write_still=True)


if __name__ == "__main__":
    main()
