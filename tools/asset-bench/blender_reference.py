"""Record evaluated Lingonberry attachment attributes for the native plugin parity test."""

import argparse
import json
from pathlib import Path
import sys

import bpy
from mathutils import Matrix, Vector


def modifier_input(modifier, name):
    """Return read and write accessors for a named modifier interface input."""
    identifier = modifier.node_group.interface.items_tree[name].identifier
    if hasattr(modifier, "properties") and hasattr(modifier.properties, "inputs"):
        socket = getattr(modifier.properties.inputs, identifier)
        return lambda: socket.value, lambda value: setattr(socket, "value", value)
    return lambda: modifier[identifier], lambda value: modifier.__setitem__(identifier, value)


def snapshot(root, seed):
    """Read socket attributes directly from Blender's evaluated mesh in authoring space."""
    root.update_tag()
    bpy.context.view_layer.update()
    mesh = root.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
    attrs = mesh.attributes
    sockets = []
    for i, vertex in enumerate(mesh.vertices):
        s = {name: int(attrs[name].data[i].value) for name in ("joint", "template", "cohort", "wood")}
        s.update({name: float(attrs[name].data[i].value) for name in ("birth", "full")})
        s["anchor_zup"] = list(vertex.co)
        for key, name in (("frame_euler_zup", "frame"), ("stretch_zup", "stretch"), ("travel_zup", "travel")):
            s[key] = list(attrs[name].data[i].vector)
        sockets.append(s)
    return {
        "seed": seed,
        "leaf_count": sum(4 <= s["template"] < 14 for s in sockets),
        "socket_count": len(sockets),
        "sockets": sockets,
    }


def visible_pose(root, bend, wilt):
    """Capture evaluated mesh instances in Bevy axes, including authored morph weights."""
    root["Bend"] = bend
    root["Wilt"] = wilt
    root.update_tag()
    bpy.context.view_layer.update()
    depsgraph = bpy.context.evaluated_depsgraph_get()
    basis = Matrix(((1, 0, 0, 0), (0, 0, 1, 0), (0, -1, 0, 0), (0, 0, 0, 1)))
    parts = []
    triangle_counts = {}
    total_triangles = 0
    for instance in depsgraph.object_instances:
        if not instance.is_instance or instance.parent.original != root:
            continue
        obj = instance.object
        if obj.type != "MESH":
            continue
        mesh = obj.data
        if mesh not in triangle_counts:
            mesh.calc_loop_triangles()
            triangle_counts[mesh] = len(mesh.loop_triangles)
        total_triangles += triangle_counts[mesh]
        transform = basis @ instance.matrix_world @ basis.transposed()
        corners = [basis @ Vector(corner) for corner in obj.bound_box]
        keys = obj.data.shape_keys
        parts.append({
            "name": obj.name,
            "origin": list(transform.translation),
            "local_points": [list(corner) for corner in corners],
            "world_points": [list(transform @ corner) for corner in corners],
            "morphs": {k.name: k.value for k in list(keys.key_blocks)[1:]} if keys else {},
        })
    return {"bend": bend, "wilt": wilt, "parts": parts, "triangles": total_triangles}


def template_bounds():
    """Maximum absolute coordinates of the authored geometry attached to each socket."""
    prototypes = bpy.data.collections["Organs · editable sources"]
    result = []
    for group in sorted(prototypes.children, key=lambda group: group.name):
        offset = Matrix.Translation(-group.instance_offset)
        bounds = [0.0, 0.0, 0.0]
        for obj in group.all_objects:
            if obj.type != "MESH":
                continue
            transform = offset @ obj.matrix_world
            for point in obj.bound_box:
                coord = transform @ Vector(point)
                bounds = [max(bound, abs(value)) for bound, value in zip(bounds, coord)]
        result.append(bounds)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--object", default="Lingonberry")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    root = bpy.data.objects[args.object]
    modifier = next(m for m in root.modifiers if m.type == "NODES" and m.node_group)
    read_seed, set_seed = modifier_input(modifier, "Seed")
    read_export, set_export = modifier_input(modifier, "Export sockets")
    old_seed, old_export = read_seed(), read_export()
    records = []
    poses = []
    old_bend, old_wilt = root["Bend"], root["Wilt"]
    try:
        set_export(True)
        for seed in (47, 703, 47):
            set_seed(seed)
            records.append(snapshot(root, seed))
        set_seed(47)
        set_export(False)
        poses.append(visible_pose(root, 0.0, 0.0))
        poses.append(visible_pose(root, 0.3, 0.6))
    finally:
        root["Bend"], root["Wilt"] = old_bend, old_wilt
        set_seed(old_seed)
        set_export(old_export)
        root.update_tag()
        bpy.context.view_layer.update()
    args.out.write_text(json.dumps({"seeds": records, "poses": poses, "template_bounds": template_bounds()}, allow_nan=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
