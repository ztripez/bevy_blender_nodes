"""Evaluate the saved source with Blender alone. Never save changes to the .blend."""

import argparse
import json
import sys
from pathlib import Path

import bpy

FIELDS = {
    "roller_count": "Roller Count",
    "pitch": "Pitch",
    "deck_width": "Deck Width",
    "height": "Height",
    "rain": "Rain",
}
TILE = 12


def set_case(root, case):
    """Update the public modifier inputs in the loaded Blender scene."""
    modifier = root.modifiers["Conveyor"]
    for field, label in FIELDS.items():
        if field in case:
            key = modifier.node_group.interface.items_tree[label].identifier
            getattr(modifier.properties.inputs, key).value = case[field]
    root.update_tag()
    bpy.context.view_layer.update()


def realize_for_inspection(root):
    """Materialize instances in a downstream modifier for world-space inspection."""
    tree = bpy.data.node_groups.new("Reference output", "GeometryNodeTree")
    tree.is_modifier = True
    for direction in ("INPUT", "OUTPUT"):
        tree.interface.new_socket(
            name="Geometry", in_out=direction, socket_type="NodeSocketGeometry"
        )
    realize = tree.nodes.new("GeometryNodeRealizeInstances")
    tree.links.new(tree.nodes.new("NodeGroupInput").outputs[0], realize.inputs["Geometry"])
    tree.links.new(realize.outputs[0], tree.nodes.new("NodeGroupOutput").inputs[0])
    root.modifiers.new("Inspect only", "NODES").node_group = tree


def save_geometry(root, case, directory):
    """Record actual mesh vertices, winding, and triangle material assignments."""
    set_case(root, case)
    evaluated = root.evaluated_get(bpy.context.evaluated_depsgraph_get())
    mesh = evaluated.to_mesh()
    try:
        mesh.calc_loop_triangles()
        names = [m.name if m else "(unassigned)" for m in mesh.materials]
        positions = [list(evaluated.matrix_world @ v.co) for v in mesh.vertices]
        triangles = [[t.material_index, *t.vertices] for t in mesh.loop_triangles]
        record = {"materials": names, "positions": positions, "triangles": triangles}
        (directory / (case["name"] + ".json")).write_text(
            json.dumps(record, separators=(",", ":"), allow_nan=False)
        )
        print(case["name"], len(positions), "vertices,", len(triangles), "triangles")
        return {names[t[0]] for t in triangles}
    finally:
        evaluated.to_mesh_clear()


def make_swatch(materials):
    """Give each material its own patch in an unlit floating-point bake."""
    n = len(materials)
    image = bpy.data.images.new(
        "TransferDeck channels",
        width=n * TILE,
        height=TILE,
        alpha=False,
        float_buffer=True,
        is_data=True,
    )
    mesh = bpy.data.meshes.new("Surface samples")
    order = [(0, 0), (1, 0), (1, 1), (0, 1)]
    mesh.from_pydata(
        [(i + x, y, 0) for i in range(n) for x, y in order],
        [],
        [list(range(4 * i, 4 * i + 4)) for i in range(n)],
    )
    mesh.update()
    uv = mesh.uv_layers.new(name="UVMap")
    passes = []
    for i, original in enumerate(materials):
        mat = original.copy()
        mesh.materials.append(mat)
        mesh.polygons[i].material_index = i
        for j, (x, y) in enumerate(order):
            uv.uv[4 * i + j].vector = ((i + x) / n, y)
        tree = mat.node_tree
        target = tree.nodes.new("ShaderNodeTexImage")
        target.image = image
        output = next(
            node for node in tree.nodes if node.type == "OUTPUT_MATERIAL" and node.is_active_output
        )
        bsdf = output.inputs["Surface"].links[0].from_node
        assert bsdf.type == "BSDF_PRINCIPLED", original.name
        emission = tree.nodes.new("ShaderNodeEmission")
        combine = tree.nodes.new("ShaderNodeCombineXYZ")
        for idx, field in enumerate(("Roughness", "Metallic", "Coat Weight")):
            connect(tree, bsdf.inputs[field], combine.inputs[idx])
        tree.links.new(emission.outputs[0], output.inputs["Surface"])
        tree.nodes.active = target
        passes.append((tree, emission, bsdf.inputs["Base Color"], combine.outputs[0]))
    obj = bpy.data.objects.new("Read material inputs", mesh)
    bpy.context.scene.collection.objects.link(obj)
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    return image, passes


def connect(tree, source, destination):
    """Copy the upstream expression, or use the authored constant when unlinked."""
    if source.is_linked:
        tree.links.new(source.links[0].from_socket, destination)
    else:
        for link in list(destination.links):
            tree.links.remove(link)
        destination.default_value = source.default_value


def sample_materials(root, names, directory):
    """Bake surface inputs before lighting, never taking data from the released compiler."""
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 1
    scene.render.threads_mode = "FIXED"
    scene.render.threads = 4
    mats = [bpy.data.materials[name] for name in sorted(names) if name != "(unassigned)"]
    image, passes = make_swatch(mats)

    def bake(color):
        for tree, emit, base_color, channels in passes:
            if color:
                connect(tree, base_color, emit.inputs["Color"])
            else:
                tree.links.new(channels, emit.inputs["Color"])
        bpy.context.view_layer.update()
        if bpy.ops.object.bake(type="EMIT", use_clear=True, margin=0) != {"FINISHED"}:
            raise RuntimeError("Cycles failed to bake the surface inputs")
        pixels = list(image.pixels)
        samples = []
        for i in range(len(mats)):
            offset = 4 * (image.size[0] * (TILE // 2) + TILE * i + TILE // 2)
            assert pixels[offset + 3] > 0.9, "empty surface sample"
            samples.append(pixels[offset : offset + 3])
        return samples

    records = []
    for rain in (0.0, 0.25, 0.5, 0.75, 1.0):
        set_case(root, {"rain": rain})
        rgb = bake(True)
        channels = bake(False)
        for mat, color, (rough, metal, coat) in zip(mats, rgb, channels):
            records.append(
                {
                    "material": mat.name,
                    "rain": rain,
                    "rgb": color,
                    "roughness": rough,
                    "metallic": metal,
                    "coat": coat,
                }
            )
    (directory / "cycles.json").write_text(json.dumps(records, indent=2, allow_nan=False))
    print("Baked", len(records), "surface samples from", len(mats), "materials")


def main():
    """Evaluate every case and produce independent Cycles material samples."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :])
    args.out.mkdir(exist_ok=True, parents=True)
    root = bpy.data.objects["TransferDeck"]
    cases = json.loads(Path(__file__).with_name("cases.json").read_text())
    realize_for_inspection(root)
    names = set()
    for case in cases:
        names.update(save_geometry(root, case, args.out))
    sample_materials(root, names, args.out)


if __name__ == "__main__":
    main()
