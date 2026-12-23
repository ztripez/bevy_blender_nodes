"""Author the Picket Fence end-to-end asset in a fresh, headless Blender 5.2 process.

Run with --factory-startup --python author_fence.py -- /external/path/Fence.blend.

The `Fence` object carries one Geometry Nodes modifier with six inputs: Length (float),
Posts and Pickets (int), Top Rail (bool), Paint (color) and Post Shape (object). Posts are
instances of the Post Shape object, which has its own Bevel modifier. Pickets are cube
instances with a random lean. The result is realized, gets a `paint` color attribute and the
`Fence Paint` material: a Principled BSDF whose base color mixes two wood tones by a noise
texture.
"""

import sys
from pathlib import Path

import bpy

dest = Path(sys.argv[sys.argv.index("--") + 1]).resolve()
if dest.exists():
    raise FileExistsError(dest)
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def socket(sockets, identifier):
    """The socket with this identifier; names change with node modes, identifiers do not."""
    for s in sockets:
        if s.identifier == identifier:
            return s
    raise KeyError(identifier)


def node(tree, kind, name, x, y, **props):
    """Create one named node with the given RNA properties."""
    n = tree.nodes.new(kind)
    n.name = n.label = name
    n.location = x, y
    for key, value in props.items():
        setattr(n, key, value)
    return n


def link(tree, source, target):
    tree.links.new(source, target)


def post_shape():
    """A 0.1 m square post, 1.1 m tall, standing on its origin, with a Bevel modifier."""
    w, h = 0.05, 1.1
    verts = [(x, y, z) for z in (0.0, h) for y in (-w, w) for x in (-w, w)]
    faces = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
    mesh = bpy.data.meshes.new("Post")
    mesh.from_pydata(verts, [], faces)
    mesh.update()
    post = bpy.data.objects.new("Post", mesh)
    scene.collection.objects.link(post)
    post.location = (0.0, 3.0, 0.0)
    bevel = post.modifiers.new("Chamfer", "BEVEL")
    bevel.width = 0.01
    bevel.segments = 1
    bevel.limit_method = "NONE"
    return post


def paint_material():
    """Principled BSDF with a noise-mixed wood base color."""
    mat = bpy.data.materials.new("Fence Paint")
    tree = mat.node_tree
    tree.nodes.clear()
    out = node(tree, "ShaderNodeOutputMaterial", "Output", 600, 0)
    bsdf = node(tree, "ShaderNodeBsdfPrincipled", "Paint", 300, 0)
    noise = node(tree, "ShaderNodeTexNoise", "Grain", -300, 0)
    noise.inputs["Scale"].default_value = 6.0
    noise.inputs["Detail"].default_value = 4.0
    mix = node(tree, "ShaderNodeMix", "Wood", 0, 0, data_type="RGBA")
    socket(mix.inputs, "A_Color").default_value = (0.22, 0.13, 0.07, 1.0)
    socket(mix.inputs, "B_Color").default_value = (0.62, 0.43, 0.26, 1.0)
    link(tree, noise.outputs["Fac"], socket(mix.inputs, "Factor_Float"))
    link(tree, socket(mix.outputs, "Result_Color"), bsdf.inputs["Base Color"])
    bsdf.inputs["Roughness"].default_value = 0.65
    link(tree, bsdf.outputs["BSDF"], out.inputs["Surface"])
    return mat


SPECS = (
    ("Length", "NodeSocketFloat", 4.0, 1.0, 20.0, "Fence length in meters"),
    ("Posts", "NodeSocketInt", 5, 2, 40, "Number of posts, at both ends and between"),
    ("Pickets", "NodeSocketInt", 12, 0, 200, "Number of pickets along the fence"),
    ("Top Rail", "NodeSocketBool", True, None, None, "Add a rail across the top"),
    ("Paint", "NodeSocketColor", (0.8, 0.75, 0.62, 1.0), None, None, "Stored as `paint`"),
    ("Post Shape", "NodeSocketObject", None, None, None, "Object instanced as each post"),
)


def interface(group, mod, post):
    """Declare the modifier inputs and set their values on the modifier."""
    group.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    group.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    for name, kind, default, low, high, description in SPECS:
        s = group.interface.new_socket(name=name, in_out="INPUT", socket_type=kind)
        s.description = description
        if default is not None:
            s.default_value = default
        if low is not None:
            s.min_value, s.max_value = low, high
        value = post if kind == "NodeSocketObject" else default
        getattr(mod.properties.inputs, s.identifier).value = value


def build(group, material):
    """Posts and pickets along X, an optional top rail, realized and painted."""
    t = group
    gin = node(t, "NodeGroupInput", "Inputs", -1400, 0)
    gout = node(t, "NodeGroupOutput", "Output", 1200, 0)
    end = node(t, "ShaderNodeCombineXYZ", "End", -1100, 300)
    link(t, gin.outputs["Length"], end.inputs["X"])
    posts_line = node(t, "GeometryNodeMeshLine", "Post Line", -850, 300, mode="END_POINTS")
    link(t, gin.outputs["Posts"], socket(posts_line.inputs, "Count"))
    link(t, end.outputs["Vector"], socket(posts_line.inputs, "Offset"))
    info = node(t, "GeometryNodeObjectInfo", "Post Info", -850, 100, transform_space="ORIGINAL")
    link(t, gin.outputs["Post Shape"], info.inputs["Object"])
    posts = node(t, "GeometryNodeInstanceOnPoints", "Posts", -550, 250)
    link(t, posts_line.outputs["Mesh"], posts.inputs["Points"])
    link(t, info.outputs["Geometry"], posts.inputs["Instance"])

    picket_end = node(t, "ShaderNodeCombineXYZ", "Picket End", -1100, -150)
    picket_end.inputs["Y"].default_value = 0.07
    link(t, gin.outputs["Length"], picket_end.inputs["X"])
    picket_line = node(t, "GeometryNodeMeshLine", "Picket Line", -850, -150, mode="END_POINTS")
    socket(picket_line.inputs, "Start Location").default_value = (0.0, 0.07, 0.0)
    link(t, gin.outputs["Pickets"], socket(picket_line.inputs, "Count"))
    link(t, picket_end.outputs["Vector"], socket(picket_line.inputs, "Offset"))
    board = node(t, "GeometryNodeMeshCube", "Board", -850, -400)
    board.inputs["Size"].default_value = (0.07, 0.02, 0.9)
    lift = node(t, "GeometryNodeTransform", "Lift", -650, -400)
    lift.inputs["Translation"].default_value = (0.0, 0.0, 0.45)
    link(t, board.outputs["Mesh"], lift.inputs["Geometry"])
    lean = node(t, "FunctionNodeRandomValue", "Lean", -850, -650, data_type="FLOAT")
    socket(lean.inputs, "Min").default_value = -0.06
    socket(lean.inputs, "Max").default_value = 0.06
    socket(lean.inputs, "Seed").default_value = 7
    tilt = node(t, "ShaderNodeCombineXYZ", "Tilt", -650, -650)
    link(t, socket(lean.outputs, "Value"), tilt.inputs["Y"])
    pickets = node(t, "GeometryNodeInstanceOnPoints", "Pickets", -400, -250)
    link(t, picket_line.outputs["Mesh"], pickets.inputs["Points"])
    link(t, lift.outputs["Geometry"], pickets.inputs["Instance"])
    link(t, tilt.outputs["Vector"], pickets.inputs["Rotation"])

    rail_size = node(t, "ShaderNodeCombineXYZ", "Rail Size", -850, 650)
    rail_size.inputs["Y"].default_value = 0.04
    rail_size.inputs["Z"].default_value = 0.08
    link(t, gin.outputs["Length"], rail_size.inputs["X"])
    half = node(t, "ShaderNodeMath", "Half", -850, 850, operation="MULTIPLY")
    half.inputs[1].default_value = 0.5
    link(t, gin.outputs["Length"], half.inputs[0])
    rail_at = node(t, "ShaderNodeCombineXYZ", "Rail At", -650, 850)
    rail_at.inputs["Y"].default_value = 0.07
    rail_at.inputs["Z"].default_value = 0.8
    link(t, half.outputs["Value"], rail_at.inputs["X"])
    rail = node(t, "GeometryNodeMeshCube", "Rail", -650, 650)
    link(t, rail_size.outputs["Vector"], rail.inputs["Size"])
    place = node(t, "GeometryNodeTransform", "Place Rail", -450, 650)
    link(t, rail.outputs["Mesh"], place.inputs["Geometry"])
    link(t, rail_at.outputs["Vector"], place.inputs["Translation"])
    keep = node(t, "GeometryNodeSwitch", "Keep Rail", -250, 650, input_type="GEOMETRY")
    link(t, gin.outputs["Top Rail"], keep.inputs["Switch"])
    link(t, place.outputs["Geometry"], keep.inputs["True"])

    join = node(t, "GeometryNodeJoinGeometry", "Join", 0, 0)
    for part in (keep.outputs["Output"], pickets.outputs["Instances"], posts.outputs["Instances"]):
        link(t, part, join.inputs["Geometry"])
    realize = node(t, "GeometryNodeRealizeInstances", "Realize", 250, 0)
    link(t, join.outputs["Geometry"], realize.inputs["Geometry"])
    store = node(t, "GeometryNodeStoreNamedAttribute", "Store Paint", 500, 0,
                 data_type="FLOAT_COLOR", domain="POINT")
    store.inputs["Name"].default_value = "paint"
    link(t, realize.outputs["Geometry"], store.inputs["Geometry"])
    link(t, gin.outputs["Paint"], socket(store.inputs, "Value"))
    paint = node(t, "GeometryNodeSetMaterial", "Set Paint", 800, 0)
    paint.inputs["Material"].default_value = material
    link(t, store.outputs["Geometry"], paint.inputs["Geometry"])
    link(t, paint.outputs["Geometry"], gout.inputs["Geometry"])


def main():
    post = post_shape()
    material = paint_material()
    fence = bpy.data.objects.new("Fence", bpy.data.meshes.new("Fence Base"))
    scene.collection.objects.link(fence)
    fence.data.materials.append(material)
    group = bpy.data.node_groups.new("Picket Fence", "GeometryNodeTree")
    group.is_modifier = True
    mod = fence.modifiers.new("Fence", "NODES")
    mod.node_group = group
    interface(group, mod, post)
    build(group, material)
    for obj in scene.objects:
        obj.select_set(obj == fence)
    bpy.context.view_layer.objects.active = fence
    bpy.context.view_layer.update()
    evaluated = fence.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
    if not evaluated.vertices:
        raise RuntimeError("the fence graph evaluates to an empty mesh")
    if bpy.ops.wm.save_as_mainfile(filepath=str(dest)) != {"FINISHED"}:
        raise RuntimeError(f"could not save {dest}")
    print(f"Saved {dest}: {len(evaluated.vertices)} vertices")


main()
