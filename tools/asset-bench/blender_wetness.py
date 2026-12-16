"""Measure the master Wetness shader group with a CPU Cycles emission bake.

Run inside the open Blender master, passing an external output directory after
"--". The schema 2 bundle and numerical references share one swatch material.
Its Coat Weight socket carries the group's Droplets output for measurement.
"""

import argparse
import json
from pathlib import Path
import sys
import bpy
import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "blender"))
from bevy_blender_nodes_exporter import extractor


PRESETS = [
    ("dry", 0.0, 0.0),
    ("dew", 0.22, 0.82),
    ("rain", 0.95, 0.72),
    ("thaw", 0.52, 0.28),
]
SIZE = 16


def swatch(group):
    scene = bpy.data.scenes.new("Wetness CPU reference")
    bpy.context.window.scene = scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 1
    scene.render.threads_mode = "FIXED"
    scene.render.threads = 4

    mesh = bpy.data.meshes.new("Swatch")
    # Keep every position channel positive so an emission closure preserves it.
    mesh.from_pydata([(0.01, 0.02, 0.03), (0.03, 0.02, 0.03),
                      (0.03, 0.04, 0.03), (0.01, 0.04, 0.03)], [], [(0, 1, 2, 3)])
    mesh.update()
    uv = mesh.uv_layers.new(name="UVMap")
    for corner, point in zip(uv.uv, [(0, 0), (1, 0), (1, 1), (0, 1)]):
        corner.vector = point
    obj = bpy.data.objects.new("Wetness Swatch", mesh)
    scene.collection.objects.link(obj)
    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)
    tree = bpy.data.node_groups.new("Swatch Geometry", "GeometryNodeTree")
    tree.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    tree.links.new(tree.nodes.new("NodeGroupInput").outputs["Geometry"],
                   tree.nodes.new("NodeGroupOutput").inputs["Geometry"])
    obj.modifiers.new("Pass Through", "NODES").node_group = tree

    mat = bpy.data.materials.new("Wetness Probe")
    mesh.materials.append(mat)
    shader = mat.node_tree
    wet = shader.nodes.new("ShaderNodeGroup")
    wet.node_tree = group
    bsdf = shader.nodes["Principled BSDF"]
    for source, target in [("Color", "Base Color"), ("Metallic", "Metallic"),
                           ("Roughness", "Roughness"), ("Droplets", "Coat Weight")]:
        shader.links.new(wet.outputs[source], bsdf.inputs[target])
    for key in ("Water", "Beads"):
        obj[key] = 0.0
        driver = wet.inputs[key].driver_add("default_value").driver
        var = driver.variables.new()
        var.name = "amount"
        var.type = "SINGLE_PROP"
        var.targets[0].id = obj
        var.targets[0].data_path = f'["{key}"]'
        driver.expression = "amount"
    return obj, shader, wet


def bake_images(obj, shader, wet):
    """Read three independent shader channels from the same unlit float-image sample."""
    image = bpy.data.images.new("Wetness measurement", width=SIZE, height=SIZE,
                                alpha=False, float_buffer=True, is_data=True)
    target = shader.nodes.new("ShaderNodeTexImage")
    target.image = image
    shader.nodes.active = target
    emitter = shader.nodes.new("ShaderNodeEmission")
    material_out = next(n for n in shader.nodes if n.type == "OUTPUT_MATERIAL" and n.is_active_output)
    shader.links.new(emitter.outputs[0], material_out.inputs["Surface"])
    data = shader.nodes.new("ShaderNodeCombineXYZ")
    for axis, key in zip("XYZ", ["Roughness", "Metallic", "Droplets"]):
        shader.links.new(wet.outputs[key], data.inputs[axis])
    position = shader.nodes.new("ShaderNodeNewGeometry").outputs["Position"]

    def bake(socket):
        shader.links.new(socket, emitter.inputs["Color"])
        bpy.context.view_layer.update()
        if bpy.ops.object.bake(type="EMIT", use_clear=True, margin=0) != {"FINISHED"}:
            raise RuntimeError(f"Cycles emission bake failed for {socket.name}")
        samples = np.empty((SIZE, SIZE, 4), dtype=np.float32)
        image.pixels.foreach_get(samples.ravel())
        return samples[:, :, :3].copy()

    positions = bake(position)
    cases = []
    for name, water, beads in PRESETS:
        obj["Water"], obj["Beads"] = water, beads
        obj.update_tag()
        bpy.context.view_layer.update()
        cases.append((name, water, beads, bake(wet.outputs["Color"]), bake(data.outputs[0])))
    # Exercise cavities between beads and their peaks using the same spatial samples in every preset.
    drops = cases[2][4][1:-1, 1:-1, 2]
    ranked = np.argsort(drops, axis=None)
    indices = [np.unravel_index(ranked[i], drops.shape) for i in (0, len(ranked) // 2, -1)]
    reference = []
    for preset, water, beads, color, channels in cases:
        for i, j in indices:
            row, col = 1 + i, 1 + j
            roughness, metallic, droplets = channels[row, col].tolist()
            reference.append({"preset": preset, "water": water, "beads": beads,
                              "position": positions[row, col].tolist(), "base_color": color[row, col].tolist(),
                              "roughness": roughness, "metallic": metallic, "droplets": droplets})
    if not drops.max() > drops.min() or not all(np.isfinite(c[4]).all() for c in cases):
        raise RuntimeError("The wetness oracle did not measure spatial droplet variation")
    return reference


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    out = parser.parse_args(sys.argv[sys.argv.index("--") + 1:]).out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    group = bpy.data.node_groups["Wetness"]
    obj, shader, wet = swatch(group)
    extractor.extract_project(obj, out / "wetness.bbn.json")
    reference = bake_images(obj, shader, wet)
    (out / "wetness-reference.json").write_text(json.dumps(reference, indent=2, allow_nan=False))
    print(f"Recorded {len(reference)} CPU Cycles wetness probes in {out}")


if __name__ == "__main__":
    main()
