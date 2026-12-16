"""Exercise the two real extension operators inside a clean Blender process."""

import importlib
import os
import shutil
import sys
from pathlib import Path

import bpy

unpacked, output = (Path(s).resolve() for s in sys.argv[sys.argv.index("--") + 1 :])
sys.path.insert(0, str(unpacked))
os.environ["PATH"] = (
    str(unpacked / "bevy-blender-nodes-linux-x86_64") + os.pathsep + os.environ["PATH"]
)
cli = unpacked / "bevy-blender-nodes-linux-x86_64" / "bevy-blender-nodes"
if shutil.which(cli.name) != str(cli):
    raise RuntimeError(f"expected packaged executable at {cli}")
extension = importlib.import_module("bevy_blender_nodes_exporter")

if Path(extension.__file__).resolve().parent != unpacked / "bevy_blender_nodes_exporter":
    raise RuntimeError("another copy of the exporter is installed")
if bpy.context.active_object != bpy.data.objects["TransferDeck"]:
    raise RuntimeError("unexpected active Blender object")
output.mkdir(exist_ok=False, parents=True)
extension.register()
try:
    if bpy.ops.bevy_blender_nodes.export_ir(filepath=str(output / "deck.bbn.json")) != {"FINISHED"}:
        raise RuntimeError("export operator failed")
    if bpy.ops.bevy_blender_nodes.save_bevy_plugin(directory=str(output / "plugin")) != {
        "FINISHED"
    }:
        raise RuntimeError("save operator failed")
finally:
    extension.unregister()
