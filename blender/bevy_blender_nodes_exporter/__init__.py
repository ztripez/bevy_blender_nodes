"""Blender 5.x add-on for compiling Blender Geometry and Shader Nodes into native Bevy plugins."""

bl_info = {
    "name": "Bevy Blender Nodes",
    "author": "bevy_blender_nodes",
    "version": (0, 1, 0),
    "blender": (5, 0, 0),
    "location": "Geometry / Shader Node Editor > Sidebar > Bevy",
    "description": "Compile Blender Geometry and Shader Nodes into native Bevy 0.20.1 plugins",
    "category": "Import-Export",
}


def register():
    """Install the export operators before exposing the node editor panel."""
    from . import operators, ui

    operators.register()
    ui.register()


def unregister():
    """Remove the node editor panel and its operators."""
    from . import operators, ui

    ui.unregister()
    operators.unregister()
