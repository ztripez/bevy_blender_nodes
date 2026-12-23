"""Export the glyphs `String to Curves` reads from Blender fonts.

The glyph outlines, advance widths and font metrics come from Blender itself: a temporary
`String to Curves` node lays out short probe strings and the result is read back. That gives
the same outlines, outline-to-Bézier conversion and fallback fonts as Blender, without
shipping any font file. Only the glyphs of printable ASCII and of the characters in the
exported node trees are written; the compiler reports strings that may need others.
"""

import bpy

from . import mesh

# Printable ASCII is always exported, so runtime strings built from it lay out exactly.
BASE_CHARACTERS = "".join(chr(c) for c in range(0x20, 0x7F))
# Never looked up as glyphs: `\n` and the terminator end a line.
SKIPPED = {"\n", "\0"}


def used_fonts(trees):
    """Fonts that `String to Curves` nodes in `trees` read, or an empty set without one."""
    if not any(n.bl_idname == "GeometryNodeStringToCurves" for t in trees for n in t.nodes):
        return set()
    fonts = set()
    for tree in trees:
        for node in tree.nodes:
            if isinstance(getattr(node, "font", None), bpy.types.VectorFont):
                fonts.add(node.font)
            for socket in node.inputs:
                value = getattr(socket, "default_value", None)
                if socket.enabled and isinstance(value, bpy.types.VectorFont):
                    fonts.add(value)
    return fonts


def string_values(records, inputs):
    """Every string literal of the exported node records and modifier inputs."""
    def walk(value):
        if isinstance(value, str):
            yield value
        elif isinstance(value, dict):
            for v in value.values():
                yield from walk(v)
        elif isinstance(value, list):
            for v in value:
                yield from walk(v)
    for record in records.values():
        for node in record["nodes"]:
            yield from walk(node["properties"])
            for socket in node["inputs"]:
                yield from walk(socket["default_value"])
    for item in inputs:
        yield from walk(item.get("default_value"))


class GlyphProbe:
    """A temporary object whose modifier evaluates one `String to Curves` node."""

    def __init__(self):
        self.tree = bpy.data.node_groups.new(".bbn_glyph_probe", "GeometryNodeTree")
        self.tree.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
        output = self.tree.nodes.new("NodeGroupOutput")
        self.node = self.tree.nodes.new("GeometryNodeStringToCurves")
        self.tree.links.new(self.node.outputs["Curve Instances"], output.inputs[0])
        self.mesh = bpy.data.meshes.new(".bbn_glyph_probe")
        self.obj = bpy.data.objects.new(".bbn_glyph_probe", self.mesh)
        bpy.context.scene.collection.objects.link(self.obj)
        self.obj.modifiers.new("Glyphs", "NODES").node_group = self.tree

    def close(self):
        bpy.data.objects.remove(self.obj)
        bpy.data.meshes.remove(self.mesh)
        bpy.data.node_groups.remove(self.tree)

    def layout(self, text, font, align_y="Top Baseline"):
        """Instance translations and per-instance reference geometry of `text`."""
        self.node.inputs["String"].default_value = text
        self.node.inputs["Font"].default_value = font
        self.node.inputs["Align Y"].default_value = align_y
        depsgraph = bpy.context.evaluated_depsgraph_get()
        geometry = self.obj.evaluated_get(depsgraph).evaluated_geometry()
        cloud = geometry.instances_pointcloud()
        if cloud is None:
            return [], [], []
        transforms = cloud.attributes["instance_transform"].data
        offsets = [(float(t.value[0][3]), float(t.value[1][3])) for t in transforms]
        handles = [d.value for d in cloud.attributes[".reference_index"].data]
        return offsets, handles, geometry.instance_references()


def glyph_record(probe, font, char):
    """Advance width and unit-size outline of `char`, as Blender lays it out."""
    offsets, handles, refs = probe.layout(char + char, font)
    if len(offsets) != 2:
        raise ValueError(f"{font.name}: cannot measure the glyph {char!r}")
    reference = refs[handles[0]] if handles[0] < len(refs) else None
    curves = getattr(reference, "curves", None)
    outline = {"name": char, "splines": [], "attributes": []}
    if curves is not None:
        outline = mesh.curves_geometry(f"{font.name} {char!r}", curves)
    width = offsets[1][0] - offsets[0][0]
    if char == "\t":
        # A tab advances to the next tab stop, so its width cannot be read from the layout.
        # Blender only uses it for wrapping: the placeholder width of a glyph the font lacks.
        if outline["splines"]:
            raise ValueError(f"{font.name}: a tab character with an outline is unsupported")
        width = None
    return {"width": width, "outline": outline}


def font_record(probe, font, characters):
    """Metrics and glyphs of `font` for `characters`."""
    top, _, _ = probe.layout("A", font, "Top")
    bottom, _, _ = probe.layout("A", font, "Bottom")
    if not top or not bottom:
        raise ValueError(f"{font.name}: cannot measure the font metrics")
    glyphs = {}
    for char in sorted(characters):
        glyphs[str(ord(char))] = glyph_record(probe, font, char)
    return {"builtin": font.filepath == "<builtin>", "ascent": -top[0][1], "descent": bottom[0][1],
            "glyphs": glyphs}


def export_fonts(trees, records, inputs):
    """Font records keyed by font name for the `String to Curves` nodes in `trees`."""
    fonts = used_fonts(trees)
    if not fonts:
        return {}
    characters = set(BASE_CHARACTERS)
    for text in string_values(records, inputs):
        characters.update(text)
    characters -= SKIPPED
    probe = GlyphProbe()
    try:
        return {font.name: font_record(probe, font, characters)
                for font in sorted(fonts, key=lambda f: f.name)}
    finally:
        probe.close()
