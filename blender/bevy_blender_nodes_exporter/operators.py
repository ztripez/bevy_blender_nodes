"""Interactive Blender operators for validating, exporting IR, and compiling Bevy 0.20 plugins."""

import shutil
import subprocess
import tempfile
from pathlib import Path
import bpy
from bpy.props import BoolProperty, StringProperty

from . import extractor


class BLENDERNODES_OT_export_ir(bpy.types.Operator):
    """Export the active object and its reachable graph dependencies."""
    bl_idname = "bevy_blender_nodes.export_ir"
    bl_label = "Export Bevy Blender Nodes IR (.bbn.json)"
    bl_description = "Extract active object's Geometry Nodes, Shader Nodes, and prototype pack"

    filepath: StringProperty(subtype="FILE_PATH", default="asset.bbn.json")
    export_pack: BoolProperty(name="Export Binary Prototype Pack & Textures", default=True)

    def invoke(self, context, _event):
        """Open the destination picker for this export."""
        obj = context.active_object
        if obj:
            self.filepath = f"{bpy.path.clean_name(obj.name).lower()}.bbn.json"
        context.window_manager.fileselect_add(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        """Write the graph bundle and requested mesh and texture sidecars."""
        obj = context.active_object
        if obj is None:
            self.report({"ERROR"}, "Select an object with a Geometry Nodes modifier")
            return {"CANCELLED"}
        try:
            extractor.extract_project(obj, Path(bpy.path.abspath(self.filepath)).resolve(), export_pack=self.export_pack)
            self.report({"INFO"}, f"Exported Bevy Blender Nodes IR to {self.filepath}")
            return {"FINISHED"}
        except Exception as exc:
            self.report({"ERROR"}, str(exc))
            return {"CANCELLED"}


class BLENDERNODES_OT_save_bevy_plugin(bpy.types.Operator):
    """Build a Bevy plugin from the active object using the installed CLI."""
    bl_idname = "bevy_blender_nodes.save_bevy_plugin"
    bl_label = "Save as Bevy 0.20 Plugin..."
    bl_description = "Compile active procedural asset into a native Bevy 0.20.1 Rust plugin crate"

    directory: StringProperty(subtype="DIR_PATH")
    workspace_root: StringProperty(
        name="Development Runtime Workspace", subtype="DIR_PATH",
        description="Optional bevy_blender_nodes source checkout for the generated Cargo dependency",
    )

    def invoke(self, context, _event):
        """Open the destination picker for this export."""
        context.window_manager.fileselect_add(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        """Extract the graph and invoke the compiler for the chosen directory."""
        obj = context.active_object
        if obj is None:
            self.report({"ERROR"}, "Select an object with a Geometry Nodes modifier")
            return {"CANCELLED"}
        try:
            out_dir = Path(bpy.path.abspath(self.directory)).resolve()
            cli = shutil.which("bevy-blender-nodes")
            if cli is None:
                raise RuntimeError("Install the bevy-blender-nodes CLI on Blender's PATH to save a plugin")
            with tempfile.TemporaryDirectory(prefix="bevy-blender-nodes-") as staging:
                ir_path = Path(staging) / "asset.bbn.json"
                extractor.extract_project(obj, ir_path)
                command = [cli, "compile", str(ir_path), "--out", str(out_dir)]
                if self.workspace_root:
                    command.extend(["--workspace-root", bpy.path.abspath(self.workspace_root)])
                result = subprocess.run(
                    command,
                    capture_output=True, text=True, check=False,
                )
                if result.returncode:
                    raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "Compiler failed")
            self.report({"INFO"}, f"Saved Bevy plugin to {out_dir}")
            return {"FINISHED"}
        except Exception as exc:
            self.report({"ERROR"}, str(exc))
            return {"CANCELLED"}


CLASSES = (BLENDERNODES_OT_export_ir, BLENDERNODES_OT_save_bevy_plugin)


def register():
    """Make the IR and plugin exporters available as Blender operators."""
    for cls in CLASSES:
        bpy.utils.register_class(cls)


def unregister():
    """Remove the registered Blender export operators."""
    for cls in reversed(CLASSES):
        bpy.utils.unregister_class(cls)
