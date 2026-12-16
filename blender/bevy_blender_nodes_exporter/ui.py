"""Sidebar panel in Blender's Geometry and Shader Node Editors."""

import bpy


class NODE_PT_bevy_blender_nodes_panel(bpy.types.Panel):
    """Offer export actions for the active Blender object."""
    bl_label = "Bevy Blender Nodes"
    bl_idname = "NODE_PT_bevy_blender_nodes_panel"
    bl_space_type = "NODE_EDITOR"
    bl_region_type = "UI"
    bl_category = "Bevy"

    @classmethod
    def poll(cls, context):
        """Show the panel in Geometry and Shader Node editors."""
        return context.space_data and context.space_data.tree_type in {
            "GeometryNodeTree",
            "ShaderNodeTree",
        }

    def draw(self, context):
        """Show the selected object and its export actions."""
        layout = self.layout
        obj = context.active_object
        if obj is None:
            layout.label(text="No active object selected", icon="INFO")
            return
        layout.label(text=f"Asset: {obj.name}", icon="OUTLINER_OB_MESH")
        col = layout.column(align=True)
        col.operator("bevy_blender_nodes.save_bevy_plugin", icon="EXPORT")
        col.operator("bevy_blender_nodes.export_ir", icon="FILE_TEXT")


def register():
    """Register the Bevy sidebar in Blender."""
    bpy.utils.register_class(NODE_PT_bevy_blender_nodes_panel)


def unregister():
    """Remove the Bevy sidebar from Blender."""
    bpy.utils.unregister_class(NODE_PT_bevy_blender_nodes_panel)
