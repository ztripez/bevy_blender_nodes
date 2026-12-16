"""Author the TransferDeck regression asset in a fresh, headless Blender process.

Run with --factory-startup --python author.py -- /external/path/TransferDeck.blend.
The graph has four geometry controls and a Rain input shared by six materials.
"""

import math
import sys
from pathlib import Path

import bpy

dest = Path(sys.argv[sys.argv.index("--") + 1]).resolve()
if dest.exists():
    raise FileExistsError(dest)
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.unit_settings.system = "METRIC"
scene.render.engine = "CYCLES"
scene.cycles.device = "CPU"
obj = bpy.data.objects.new("TransferDeck", bpy.data.meshes.new("Mount"))
scene.collection.objects.link(obj)
obj.select_set(True)
bpy.context.view_layer.objects.active = obj
group = bpy.data.node_groups.new("TransferDeck", "GeometryNodeTree")
group.is_modifier = True
mod = obj.modifiers.new("Conveyor", "NODES")
mod.node_group = group
group.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
group.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
specs = [
    ("Roller Count", 32, 12, 72, "Number of idler rollers"),
    ("Pitch", 0.128, 0.112, 0.170, "Distance between roller centers in meters"),
    ("Deck Width", 1.0, 0.55, 1.65, "Clear bed width in meters"),
    ("Height", 0.92, 0.68, 1.35, "Floor to top of roller in meters"),
    ("Rain", 0.0, 0.0, 1.0, "Dry to soaked"),
]
keys = {}
for name, default, low, high, desc in specs:
    s = group.interface.new_socket(
        name=name,
        in_out="INPUT",
        socket_type="NodeSocketInt" if isinstance(default, int) else "NodeSocketFloat",
    )
    s.default_value, s.min_value, s.max_value, s.description = default, low, high, desc
    keys[name] = s.identifier
    getattr(mod.properties.inputs, s.identifier).value = default


def node(tree, typ, label, x, y):
    """Create and label one node in the editable graph."""
    n = tree.nodes.new(typ)
    n.name = n.label = label
    n.location = x, y
    return n


def feed(n, key, value):
    """Connect a socket or set a literal on a Blender node input."""
    if isinstance(value, bpy.types.NodeSocket):
        n.id_data.links.new(value, n.inputs[key])
    else:
        n.inputs[key].default_value = value


def finish(name, rgb, wet, metallic, dry_roughness):
    """Build one rain-responsive Principled material and its modifier driver."""
    mat = bpy.data.materials.new(name)
    mat.diffuse_color = (*rgb, 1)
    tree = mat.node_tree
    tree.nodes.clear()
    out = node(tree, "ShaderNodeOutputMaterial", "Surface", 640, 250)
    bsdf = node(tree, "ShaderNodeBsdfPrincipled", name, 310, 250)
    feed(out, "Surface", bsdf.outputs[0])
    feed(bsdf, "Metallic", metallic)
    rain = node(tree, "ShaderNodeMath", "Rain", -600, 140)
    rain.operation = "MULTIPLY"
    # Alternate Rain × 1 and 1 × Rain. Both Blender inputs have the label "Value".
    driven = len(obj.data.materials) % 2
    rain.inputs[1 - driven].default_value = 1.0
    rain.inputs[driven].default_value = 0.0
    fcurve = rain.inputs[driven].driver_add("default_value")
    driver = fcurve.driver
    driver.type = "AVERAGE"
    var = driver.variables.new()
    var.name = "rain"
    var.type = "SINGLE_PROP"
    var.targets[0].id = obj
    var.targets[0].data_path = mod.path_from_id() + ".properties.inputs." + keys["Rain"] + ".value"
    mix = node(tree, "ShaderNodeMixRGB", "Wet paint", 0, 350)
    feed(mix, 0, rain.outputs[0])
    feed(mix, 1, (*rgb, 1))
    feed(mix, 2, (*wet, 1))
    feed(bsdf, "Base Color", mix.outputs[0])
    scale = node(tree, "ShaderNodeMath", "Gloss increase", -300, -20)
    scale.operation = "MULTIPLY"
    feed(scale, 0, rain.outputs[0])
    feed(scale, 1, dry_roughness - 0.105)
    rough = node(tree, "ShaderNodeMath", "Wet roughness", 0, -20)
    rough.operation = "SUBTRACT"
    feed(rough, 0, dry_roughness)
    feed(rough, 1, scale.outputs[0])
    feed(bsdf, "Roughness", rough.outputs[0])
    feed(bsdf, "Coat Weight", rain.outputs[0])
    feed(bsdf, "Coat Roughness", 0.075)
    obj.data.materials.append(mat)
    return mat


steel = finish("01 Zinc", (0.49, 0.56, 0.61), (0.29, 0.35, 0.40), 0.68, 0.36)
teal = finish("02 Petrol enamel", (0.019, 0.146, 0.177), (0.007, 0.062, 0.083), 0.20, 0.43)
amber = finish("03 Safety amber", (0.985, 0.345, 0.015), (0.57, 0.138, 0.006), 0.10, 0.45)
tire = finish("04 Urethane", (0.023, 0.033, 0.043), (0.006, 0.011, 0.016), 0.04, 0.72)
red = finish("05 Stop red", (0.78, 0.013, 0.008), (0.37, 0.004, 0.002), 0.05, 0.40)
mint = finish("06 Run green", (0.023, 0.716, 0.31), (0.012, 0.34, 0.145), 0.03, 0.32)

# Horizontal stages, one frame per fabrication module.
frame = None
layout = {}


def section(label, color):
    """Start a frame for one conveyor assembly."""
    global frame, layout
    frame = node(group, "NodeFrame", label, 0, 0)
    frame.label_size = 30
    frame.use_custom_color = True
    frame.color = color
    layout = {}


def stage(kind, name, column):
    """Place a node in the next free row of a frame column."""
    row = layout.get(column, 0)
    layout[column] = row + 1
    n = node(group, kind, name, column * 255, -row * 370)
    n.parent = frame
    n.width = 185
    return n


def controls():
    """Expose the five modifier controls in the current frame."""
    n = stage("NodeGroupInput", "Controls", 0)
    return (n.outputs[k] for k in keys)


def scalar(name, op, a, b=None, col=1):
    """Build a scalar math expression with ordered operands."""
    n = stage("ShaderNodeMath", name, col)
    n.operation = op
    feed(n, 0, a)
    if b is not None:
        feed(n, 1, b)
    return n.outputs[0]


def axis(name, value, col):
    """Combine a mixture of scalar sockets and constants into an XYZ vector."""
    if all(isinstance(component, (float, int)) for component in value):
        return value
    n = stage("ShaderNodeCombineXYZ", name, col)
    for i, v in enumerate(value):
        feed(n, i, v)
    return n.outputs[0]


def place(name, geo, pos=(0, 0, 0), rot=(0, 0, 0), col=6):
    """Position one rigid component in Blender coordinates."""
    n = stage("GeometryNodeTransform", name, col)
    feed(n, "Geometry", geo)
    feed(n, "Translation", axis(name, pos, col - 1))
    feed(n, "Rotation", rot)
    return n.outputs[0]


def coat(geo, material, col):
    """Assign a material to the component faces."""
    n = stage("GeometryNodeSetMaterial", material.name, col)
    feed(n, "Geometry", geo)
    feed(n, "Material", material)
    return n.outputs[0]


def box(name, material, size, pos, rot=(0, 0, 0), col=6):
    """Make and finish a rectangular component."""
    n = stage("GeometryNodeMeshCube", name, col)
    feed(n, "Size", axis(name, size, col - 1))
    positioned = place(name, n.outputs[0], pos, rot, col + 2)
    return coat(positioned, material, col + 3)


def round_bar(name, material, radius, length, pos, vertices=24, upright=False, col=6):
    """Make a cylinder along the roller axis or the vertical axis."""
    n = stage("GeometryNodeMeshCylinder", name, col)
    n.fill_type = "NGON"
    feed(n, "Vertices", vertices)
    feed(n, "Radius", radius)
    feed(n, "Depth", length)
    positioned = place(
        name, n.outputs[0], pos, (0, 0, 0) if upright else (math.pi / 2, 0, 0), col + 2
    )
    return coat(positioned, material, col + 3)


def weld(name, pieces, col=10):
    """Join component geometry in the supplied order."""
    n = stage("GeometryNodeJoinGeometry", name, col)
    for geo in reversed(pieces):
        feed(n, 0, geo)
    return n.outputs[0]


def pair(name, side, col=11):
    """Rotate a duplicate around the center of the deck."""
    other = place(name + " R", side, rot=(0, 0, math.pi), col=col)
    return weld(name, [side, other], col + 1)


def array(name, geom, origin, step, count, col=14):
    """Instance a part along a line and realize the resulting mesh."""
    points = stage("GeometryNodeMeshLine", name + " spacing", col)
    feed(points, "Count", count)
    feed(points, "Start Location", axis(name + " start", origin, col - 1))
    feed(points, "Offset", axis(name + " step", step, col - 1))
    n = stage("GeometryNodeInstanceOnPoints", name, col + 1)
    feed(n, "Points", points.outputs[0])
    feed(n, "Instance", geom)
    mesh = stage("GeometryNodeRealizeInstances", "Realize " + name, col + 2)
    feed(mesh, "Geometry", n.outputs[0])
    return mesh.outputs[0]


# Tubes, grip sleeves, through shafts and external bearings.
section("01    Idler bank    /    104 mm zinc tubes", (0.115, 0.22, 0.295))
count, pitch, width, height, rain = controls()
gaps = scalar("Intervals", "SUBTRACT", count, 1)
run = scalar("Run", "MULTIPLY", gaps, pitch, 2)
first = scalar("First axle", "MULTIPLY", run, -0.5, 3)
axle = scalar("Axle height", "SUBTRACT", height, 0.052)
half = scalar("Bed edge", "MULTIPLY", width, 0.5)
barrel = scalar("Tube length", "SUBTRACT", width, 0.068)
spindle = scalar("Axle length", "ADD", width, 0.112)
sleeve_y = scalar("Grip center", "SUBTRACT", half, 0.021, 2)
hub_y = scalar("Hub face", "ADD", half, 0.061, 2)
hex_y = scalar("Bolt face", "ADD", half, 0.071, 2)
shaft = round_bar("Shaft", steel, 0.014, spindle, (0, 0, 0), 16)
tube = round_bar("Roller", steel, 0.052, barrel, (0, 0, 0), 48)
near = weld(
    "Roller end",
    [
        round_bar("Grip sleeve", tire, 0.052, 0.026, (0, sleeve_y, 0), 32),
        round_bar("Bearing seal", tire, 0.023, 0.010, (0, hub_y, 0), 20),
        round_bar("Hex nut", steel, 0.014, 0.010, (0, hex_y, 0), 6),
    ],
)
roller = weld("Idler", [shaft, tube, pair("Paired hubs", near)], 13)
rollers = array("Idlers", roller, (first, 0, axle), (pitch, 0, 0), count, 15)

# Fabricated long rails with contrasting flanges and end impact blocks.
section("02    Longitudinal channels    /    replaceable end buffers", (0.08, 0.235, 0.22))
count, pitch, width, height, rain = controls()
length = scalar("Length", "MULTIPLY", count, pitch)
half = scalar("Bed edge", "MULTIPLY", width, 0.5)
rail_y = scalar("Rail center", "ADD", half, 0.028, 2)
guard_y = scalar("Buffer center", "ADD", half, 0.031, 2)
half_run = scalar("Half length", "MULTIPLY", length, 0.5, 2)
end = scalar("Overhang", "ADD", half_run, 0.012, 3)
other_end = scalar("Infeed", "MULTIPLY", end, -1, 4)
runner = weld(
    "Channel",
    [
        box("Web", teal, (length, 0.056, 0.158), (0, rail_y, -0.102)),
        box("Top lip", amber, (length, 0.066, 0.015), (0, rail_y, -0.0155)),
        box("Base flange", teal, (length, 0.069, 0.015), (0, rail_y, -0.1885)),
        box("Reflector", amber, (length, 0.058, 0.018), (0, rail_y, -0.15)),
        box("Outfeed cap", amber, (0.024, 0.078, 0.188), (end, guard_y, -0.102)),
        box("Infeed cap", amber, (0.024, 0.078, 0.188), (other_end, guard_y, -0.102)),
    ],
)
rails = place("Rail height", pair("Side channels", runner), (0, 0, height), col=14)

# Adjustable supports placed so the gap never exceeds 1.65 m.
section("03    Trestles    /    adjustable supports every 1.65 m or less", (0.16, 0.2, 0.27))
count, pitch, width, height, rain = controls()
length = scalar("Length", "MULTIPLY", count, pitch)
span = scalar("Support span", "SUBTRACT", length, 0.54, 2)
first = scalar("First support", "MULTIPLY", span, -0.5, 3)
bays = scalar("Bays", "DIVIDE", span, 1.65, 3)
bays = scalar("Whole bays", "CEIL", bays, col=4)
stands = scalar("Supports", "ADD", bays, 1, 5)
stride = scalar("Support pitch", "DIVIDE", span, bays, 5)
half = scalar("Bed edge", "MULTIPLY", width, 0.5)
post_y = scalar("Tube center", "ADD", half, 0.028, 2)
brace_y = scalar("Knee center", "SUBTRACT", post_y, 0.119, 3)
cap_y = scalar("Plate face", "ADD", post_y, 0.042, 3)
bolt_y = scalar("Mount bolts", "ADD", cap_y, 0.009, 4)
beam_width = scalar("Parallel width", "ADD", width, 0.122)
tie_width = scalar("Clear span", "SUBTRACT", width, 0.012)
beam = scalar("Beam center", "SUBTRACT", height, 0.234)
post = scalar("Tube length", "SUBTRACT", height, 0.374)
mid = scalar("Tube half", "MULTIPLY", post, 0.5, 2)
post_z = scalar("Tube center", "ADD", mid, 0.102, 3)
brace_z = scalar("Brace center", "SUBTRACT", height, 0.391)
side = weld(
    "Adjustable leg",
    [
        round_bar("Anti-slip foot", tire, 0.089, 0.030, (0, post_y, 0.015), 24, True),
        round_bar("Foot cap", steel, 0.072, 0.012, (0, post_y, 0.036), 24, True),
        round_bar("Jack screw", steel, 0.019, 0.060, (0, post_y, 0.072), 16, True),
        round_bar("Lock nut", steel, 0.031, 0.018, (0, post_y, 0.081), 6, True),
        box("Tube shoe", amber, (0.104, 0.088, 0.024), (0, post_y, 0.114)),
        box("Rectangular tube", teal, (0.084, 0.068, post), (0, post_y, post_z)),
        box("Brace", teal, (0.046, 0.048, 0.314), (0, brace_y, brace_z), (math.pi / 4, 0, 0)),
        box("Joint plate", amber, (0.144, 0.016, 0.142), (0, cap_y, beam)),
        round_bar("M12 left", steel, 0.013, 0.015, (-0.045, bolt_y, beam), 6),
        round_bar("M12 right", steel, 0.013, 0.015, (0.045, bolt_y, beam), 6),
    ],
)
trestle = weld(
    "Support frame",
    [
        pair("Splayed knees", side),
        box("Crossmember", teal, (0.119, beam_width, 0.076), (0, 0, beam)),
        box("Tie", teal, (0.056, tie_width, 0.056), (0, 0, 0.292)),
    ],
    13,
)
supports = array("Trestles", trestle, (first, 0, 0), (stride, 0, 0), stands, 15)

# Operator pendant on the infeed side. The fascia faces negative Y.
section("04    Local station    /    stop, reset and run", (0.31, 0.18, 0.087))
count, pitch, width, height, rain = controls()
length = scalar("Length", "MULTIPLY", count, pitch)
infeed = scalar("Left end", "MULTIPLY", length, -0.5, 2)
box_x = scalar("Box center", "ADD", infeed, 0.58, 3)
front = scalar("Front", "MULTIPLY", width, -0.5)
box_y = scalar("Mounting face", "SUBTRACT", front, 0.063, 2)
box_z = scalar("Switch height", "SUBTRACT", height, 0.153)
station = weld(
    "Operator station",
    [
        box("Back plate", tire, (0.318, 0.030, 0.196), (0, -0.015, 0)),
        box("Enclosure", amber, (0.308, 0.086, 0.181), (0, -0.073, 0)),
        box("Fascia", tire, (0.297, 0.011, 0.170), (0, -0.1215, 0)),
        round_bar("Emergency bezel", amber, 0.064, 0.012, (-0.068, -0.133, 0), 32),
        round_bar("Emergency body", tire, 0.031, 0.037, (-0.068, -0.1575, 0)),
        round_bar("Stop", red, 0.049, 0.042, (-0.068, -0.197, 0), 32),
        round_bar("Reset collar", steel, 0.026, 0.008, (0.068, -0.131, -0.036)),
        round_bar("Reset", tire, 0.019, 0.015, (0.068, -0.1425, -0.036)),
        round_bar("Run collar", steel, 0.026, 0.008, (0.068, -0.131, 0.036)),
        round_bar("Run", mint, 0.019, 0.015, (0.068, -0.1425, 0.036)),
    ],
)
panel = place("At infeed", station, (box_x, box_y, box_z), col=13)

# Arrange the editable frames and hide unused sockets in each control block.
rows = 0
for f in [n for n in group.nodes if n.type == "FRAME"]:
    kids = [n for n in group.nodes if n.parent == f]
    f.location = (0, -rows)
    rows += 550 - min(n.location.y for n in kids)
    for n in kids:
        if n.type == "GROUP_INPUT":
            for s in n.outputs:
                s.hide = not s.is_linked
frame = None
assembly = weld("TransferDeck", [rollers, rails, supports, panel], 19)
assembly.node.location.y = -rows / 2
out = node(group, "NodeGroupOutput", "Conveyor", 21 * 255, -rows / 2)
feed(out, "Geometry", assembly)

bpy.context.view_layer.update()
if bpy.ops.wm.save_as_mainfile(filepath=str(dest)) != {"FINISHED"}:
    raise RuntimeError(f"could not save {dest}")
