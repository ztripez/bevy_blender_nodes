"""Save the open asset with the installed extension's Save as Bevy 0.20 Plugin operator.

Run in Blender without --factory-startup, with the user resources the extension was installed
into: `blender -b Fence.blend -P save_plugin.py -- <cli dir> <plugin dir> <reference.json>`.

Also writes Blender's own evaluated mesh, for the default inputs and for each case the game
sets at run time, so the game can check its meshes against Blender.
"""

import json
import os
import sys
from pathlib import Path

import addon_utils
import bpy

MODULE = "bl_ext.user_default.bevy_blender_nodes_exporter"
# Modifier input values the game applies at run time, after the defaults.
CASES = {"more_posts": {"Posts": 8}, "no_rail": {"Top Rail": False}}

cli_dir, plugin_dir, reference = (Path(s).resolve() for s in sys.argv[sys.argv.index("--") + 1 :])


def installed_extension():
    """The exporter must come from the installed extension, not from the source tree."""
    loaded, enabled = addon_utils.check(MODULE)
    if not (loaded and enabled):
        raise RuntimeError(f"{MODULE} is not installed and enabled in this Blender")
    module = sys.modules[MODULE]
    if "extensions" not in Path(module.__file__).parts:
        raise RuntimeError(f"the exporter was loaded from {module.__file__}")
    if not hasattr(bpy.ops.bevy_blender_nodes, "save_bevy_plugin"):
        raise RuntimeError("the Save as Bevy 0.20 Plugin operator is not registered")
    return module


def evaluated(obj):
    """Point, corner and triangle counts, materials and the paint color of `obj` as Blender evaluates it."""
    bpy.context.view_layer.update()
    data = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
    data.calc_loop_triangles()
    paint = data.attributes.get("paint")
    return {
        "points": len(data.vertices),
        "corners": len(data.loops),
        "triangles": len(data.loop_triangles),
        "materials": sorted({data.materials[p.material_index].name for p in data.polygons}),
        "paint": list(paint.data[0].color) if paint is not None else None,
    }


def set_inputs(obj, mod, values):
    for item in mod.node_group.interface.items_tree:
        if item.item_type == "SOCKET" and item.in_out == "INPUT" and item.name in values:
            getattr(mod.properties.inputs, item.identifier).value = values[item.name]
    obj.update_tag()


def main():
    module = installed_extension()
    os.environ["PATH"] = str(cli_dir) + os.pathsep + os.environ["PATH"]
    fence = bpy.data.objects["Fence"]
    bpy.context.view_layer.objects.active = fence
    result = bpy.ops.bevy_blender_nodes.save_bevy_plugin(directory=str(plugin_dir))
    if result != {"FINISHED"}:
        raise RuntimeError(f"Save as Bevy 0.20 Plugin returned {result}")
    mod = fence.modifiers["Fence"]
    defaults = {
        item.name: getattr(mod.properties.inputs, item.identifier).value
        for item in mod.node_group.interface.items_tree
        if item.item_type == "SOCKET" and item.in_out == "INPUT" and item.name in ("Posts", "Top Rail")
    }
    cases = {"default": evaluated(fence)}
    for name, values in CASES.items():
        set_inputs(fence, mod, values)
        cases[name] = evaluated(fence)
        set_inputs(fence, mod, defaults)
    if evaluated(fence) != cases["default"] or len({c["points"] for c in cases.values()}) != len(cases):
        raise RuntimeError(f"the input changes did not change Blender's mesh as expected: {cases}")
    reference.write_text(json.dumps({"extension": module.__file__, "cases": cases}, indent=2))
    print(f"Saved the plugin to {plugin_dir}; Blender reference in {reference}")


main()
