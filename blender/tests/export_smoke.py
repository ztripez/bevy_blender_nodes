"""Author and export test scenes using headless Blender. Pass an external directory after --."""

from pathlib import Path
import json
import math
import sys

import bpy
from mathutils import Vector

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from bevy_blender_nodes_exporter import extractor, graphs
from bevy_blender_nodes_exporter import mesh as mesh_export


def check_curve_mappings():
    """Compare exported channel tables against Blender inside and outside the mapping range."""
    tree = bpy.data.node_groups.new("Curve lookups", "GeometryNodeTree")
    for kind, count in (("ShaderNodeFloatCurve", 1), ("ShaderNodeVectorCurve", 3),
                        ("ShaderNodeRGBCurve", 4)):
        node = tree.nodes.new(kind)
        mapping = node.mapping
        mapping.initialize()
        mapping.curves[0].points.new(0.35, 0.65)
        mapping.update()
        record = graphs.node_record(node)["curve_map"]
        assert len(record["tables"]) == count
        for curve, table in zip(mapping.curves, record["tables"]):
            lo, hi = table["range"]
            ys = table["samples"]
            assert len(ys) == 257
            assert bool(table["clip"]) == (count == 1 and mapping.use_clip)
            for x in (-1.25, 0.257, 0.491, 0.85, 1.27):
                u = (x - lo) * 256 / (hi - lo)
                i = min(max(int(u), 0), 255)
                if x < lo:
                    y = ys[0] + (x - lo) * table["slopes"][0]
                elif x > hi:
                    y = ys[-1] + (x - hi) * table["slopes"][1]
                else:
                    y = ys[i] + (u - i) * (ys[i+1] - ys[i])
                assert abs(y - mapping.evaluate(curve, x)) < 2e-6, (kind, x, y)
    bpy.data.node_groups.remove(tree)


def check_dynamic_sockets():
    """A capture item can share its label with the built-in Geometry input."""
    tree = bpy.data.node_groups.new("Dynamic ports", "GeometryNodeTree")
    capture = tree.nodes.new("GeometryNodeCaptureAttribute")
    capture.capture_items.new("FLOAT", "Geometry")
    record = graphs.node_record(capture)
    assert record["dynamic_items"][0]["identifier"] == "Value"
    switch = tree.nodes.new("GeometryNodeIndexSwitch")
    switch.index_switch_items.remove(switch.index_switch_items[0])
    switch.index_switch_items.new()
    record = graphs.node_record(switch)
    assert [item["identifier"] for item in record["dynamic_items"]] == ["Item_1", "Item_2"]
    bpy.data.node_groups.remove(tree)


def check_evaluated_meshes():
    """Referenced objects contribute their modifier-evaluated mesh; temporary meshes are removed."""
    data = bpy.data.meshes.new("Arrayed")
    data.from_pydata([(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)], [], [(0, 1, 2, 3)])
    obj = bpy.data.objects.new("Arrayed", data)
    bpy.context.scene.collection.objects.link(obj)
    array = obj.modifiers.new("Array", "ARRAY")
    array.count = 3
    array.use_merge_vertices = False
    meshes_before = len(bpy.data.meshes)
    evaluated = extractor.object_mesh(obj)
    assert len(evaluated.vertices) == 12 and len(evaluated.polygons) == 3, len(evaluated.vertices)
    assert extractor.object_mesh(obj) is evaluated
    extractor.release_evaluated_meshes()
    assert len(bpy.data.meshes) == meshes_before
    array.show_viewport = False
    assert extractor.object_mesh(obj) is data
    bpy.data.objects.remove(obj)
    bpy.data.meshes.remove(data)


def curves_object(name, sizes, positions):
    """Link a `CURVES` object whose curves have `sizes` points at `positions`."""
    data = bpy.data.hair_curves.new(name)
    data.add_curves(sizes=sizes)
    data.position_data.foreach_set("vector", [c for p in positions for c in p])
    obj = bpy.data.objects.new(name, data)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def set_layer(data, name, kind, domain, values):
    """Store `values` in a new attribute of `data`."""
    attr = data.attributes.new(name, kind, domain)
    attr.data.foreach_set("value", values)


def mesh_line_modifier(obj, join_input=False):
    """Give `obj` a modifier that outputs a Mesh Line, joined with its curves if `join_input`."""
    tree = bpy.data.node_groups.new(obj.name + " Mesh", "GeometryNodeTree")
    tree.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    line, output = tree.nodes.new("GeometryNodeMeshLine"), tree.nodes.new("NodeGroupOutput")
    if join_input:
        join = tree.nodes.new("GeometryNodeJoinGeometry")
        tree.links.new(tree.nodes.new("NodeGroupInput").outputs[0], join.inputs[0])
        tree.links.new(line.outputs[0], join.inputs[0])
        tree.links.new(join.outputs[0], output.inputs[0])
    else:
        tree.links.new(line.outputs[0], output.inputs[0])
    obj.modifiers.new("Mesh", "NODES").node_group = tree


def export_object_info(directory, target):
    """Export a graph whose output is Object Info of `target`."""
    obj, _, tree, output = make_graph("Reads " + target.name)
    info = tree.nodes.new("GeometryNodeObjectInfo")
    info.inputs["Object"].default_value = target
    tree.links.new(info.outputs["Geometry"], output.inputs[0])
    return extractor.extract_project(obj, directory / f"{obj.name}.bbn.json", export_pack=False)


def check_curves_targets(directory):
    """`CURVES` Object Info targets export their curves, or the mesh their modifiers output."""
    strands = curves_object("Strands", [3, 2], [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 0, 1), (0, 0, 2)])
    data = strands.data
    set_layer(data, "curve_type", "INT8", "CURVE", [1, 0])
    set_layer(data, "cyclic", "BOOLEAN", "CURVE", [False, True])
    set_layer(data, "radius", "FLOAT", "POINT", [0.5, 1.0, 1.5, 2.0, 2.5])
    set_layer(data, "weight", "FLOAT", "POINT", [0.1, 0.2, 0.3, 0.4, 0.5])
    set_layer(data, "group", "INT", "CURVE", [7, 9])
    project = export_object_info(directory, strands)
    record = project["referenced_curves"]["Strands"]
    splines = record["splines"]
    assert [s["spline_type"] for s in splines] == ["POLY", "CATMULL_ROM"], splines
    assert [s["cyclic"] for s in splines] == [False, True]
    assert [s["resolution_u"] for s in splines] == [12, 12]
    assert [p["radius"] for s in splines for p in s["points"]] == [0.5, 1.0, 1.5, 2.0, 2.5]
    assert splines[1]["points"][1]["co"] == [0.0, 0.0, 2.0]
    attributes = {a["name"]: (a["domain"], a["values"]) for a in record["attributes"]}
    assert attributes["group"] == ("Curve", {"Int": [7, 9]}), attributes
    assert attributes["weight"][0] == "Point" and len(attributes["weight"][1]["Float"]) == 5
    assert set(attributes) == {"weight", "group"}, attributes
    assert "Strands" in project["object_world_transforms"]

    meshed = curves_object("Meshed", [2], [(0, 0, 0), (1, 0, 0)])
    mesh_line_modifier(meshed)
    project = export_object_info(directory, meshed)
    assert "Meshed" in project["referenced_meshes"] and "Meshed" not in project["referenced_curves"]

    mixed = curves_object("Mixed", [2], [(0, 0, 0), (1, 0, 0)])
    mesh_line_modifier(mixed, join_input=True)
    try:
        export_object_info(directory, mixed)
    except ValueError as error:
        assert "a mesh and curves" in str(error), error
    else:
        raise AssertionError("a CURVES target with a mesh and curves must be rejected")


def check_repeated_input_names(directory):
    """Two exposed inputs with one name stop the export, and the error names them."""
    obj, _, tree, _ = make_graph("Repeated")
    for _ in range(2):
        tree.interface.new_socket(name="Mode", in_out="INPUT", socket_type="NodeSocketFloat")
    try:
        extractor.extract_project(obj, directory / "Repeated.bbn.json", export_pack=False)
    except ValueError as error:
        assert "'Mode'" in str(error), error
    else:
        raise AssertionError("repeated input names must be rejected")


def check_fonts(directory):
    """`String to Curves` exports the glyphs Blender lays out, with the font metrics."""
    obj, _, tree, output = make_graph("Lettering")
    text = tree.nodes.new("GeometryNodeStringToCurves")
    text.inputs["String"].default_value = "Café"
    tree.links.new(text.outputs["Curve Instances"], output.inputs[0])
    project = extractor.extract_project(obj, directory / "Lettering.bbn.json", export_pack=False)
    (name, font), = project["fonts"].items()
    assert font["builtin"] and name == text.inputs["Font"].default_value.name, (name, font["builtin"])
    assert abs(font["ascent"] - 0.8) < 1e-4 and abs(font["descent"] - 0.2) < 1e-4, font
    glyphs = font["glyphs"]
    assert str(ord("é")) in glyphs and str(ord("~")) in glyphs and str(ord("\n")) not in glyphs
    assert not glyphs[str(ord(" "))]["outline"]["splines"] and glyphs[str(ord(" "))]["width"] > 0
    splines = glyphs[str(ord("A"))]["outline"]["splines"]
    assert splines and all(s["normal_mode"] == "Z_UP" and s["cyclic"] for s in splines), splines[:1]
    assert ".bbn_glyph_probe" not in bpy.data.objects and ".bbn_glyph_probe" not in bpy.data.node_groups

    # Graphs without the node export no fonts.
    plain, _, tree, output = make_graph("Unlettered")
    tree.links.new(tree.nodes.new("GeometryNodeMeshCube").outputs[0], output.inputs[0])
    assert not extractor.extract_project(plain, directory / "Unlettered.bbn.json", export_pack=False)["fonts"]


def check_curve_normals(directory):
    """A curve object exports the normals of its twist mode; Blender treats Tangent as Z-Up."""
    for twist, expected in (("MINIMUM", None), ("Z_UP", "Z_UP"), ("TANGENT", "Z_UP")):
        data = bpy.data.curves.new(f"Rail{twist}", "CURVE")
        data.dimensions, data.twist_mode = "3D", twist
        data.splines.new("POLY").points.add(2)
        rail = bpy.data.objects.new(data.name, data)
        bpy.context.scene.collection.objects.link(rail)
        obj, _, tree, output = make_graph(f"Rails{twist}")
        info = tree.nodes.new("GeometryNodeObjectInfo")
        info.inputs["Object"].default_value = rail
        tree.links.new(info.outputs["Geometry"], output.inputs[0])
        project = extractor.extract_project(obj, directory / f"{twist}.bbn.json", export_pack=False)
        (spline,) = project["referenced_curves"][rail.name]["splines"]
        assert spline.get("normal_mode") == expected, (twist, spline.get("normal_mode"))


def check_material_slots(directory):
    """Meshes export the slots of their own data and the slot numbers as they are stored."""
    paints = [bpy.data.materials.new(name) for name in ("Slate", "Ochre", "Fern")]
    data = bpy.data.meshes.new("Slotted")
    data.from_pydata([(x, y, 0) for x in range(4) for y in range(2)], [],
                     [(2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1) for i in range(3)])
    for paint in (paints[0], None, paints[1]):
        data.materials.append(paint)
    data.attributes.new("material_index", "INT", "FACE").data.foreach_set("value", [2, 0, 7])
    slotted = bpy.data.objects.new("Slotted", data)
    bpy.context.scene.collection.objects.link(slotted)
    # A material that is linked to the object covers the one of the mesh.
    slotted.material_slots[1].link = "OBJECT"
    slotted.material_slots[1].material = paints[2]
    obj, _, tree, output = make_graph("Tiled")
    info = tree.nodes.new("GeometryNodeObjectInfo")
    info.inputs["Object"].default_value = slotted
    tree.links.new(info.outputs["Geometry"], output.inputs[0])
    project = extractor.extract_project(obj, directory / "Tiled.bbn.json", export_pack=False)
    record = project["referenced_meshes"]["Slotted"]
    names = [project["materials"][slot]["name"] for slot in record["material_slots"]]
    assert names == ["Slate", "Fern", "Ochre"], names
    assert record["face_materials"] == [2, 0, 7], record["face_materials"]

    curve = bpy.data.curves.new("Trim", "CURVE")
    curve.splines.new("POLY").points.add(1)
    curve.materials.append(paints[2])
    trim = bpy.data.objects.new("Trim", curve)
    bpy.context.scene.collection.objects.link(trim)
    info.inputs["Object"].default_value = trim
    project = extractor.extract_project(obj, directory / "Trimmed.bbn.json", export_pack=False)
    (slot,) = project["referenced_curves"]["Trim"]["material_slots"]
    assert project["materials"][slot]["name"] == "Fern"


def check_collection_children(directory):
    """Collection Children exports the hierarchy, the child collections and their objects."""
    shelf = bpy.data.collections.new("Shelf")
    bpy.context.scene.collection.children.link(shelf)
    upper, lower = bpy.data.collections.new("b10"), bpy.data.collections.new("B2")
    shelf.children.link(upper)
    shelf.children.link(lower)
    for collection, name in ((shelf, "Lid"), (upper, "Jar"), (lower, "Pot")):
        obj = bpy.data.objects.new(name, bpy.data.meshes.new(name))
        collection.objects.link(obj)
    obj, _, tree, output = make_graph("Shelving")
    children = tree.nodes.new("GeometryNodeCollectionChildren")
    children.inputs["Collection"].default_value = shelf
    item = tree.nodes.new("GeometryNodeListGetItem")
    item.socket_type = "COLLECTION"
    info = tree.nodes.new("GeometryNodeCollectionInfo")
    tree.links.new(children.outputs["Collections"], item.inputs["List"])
    tree.links.new(item.outputs[0], info.inputs["Collection"])
    tree.links.new(info.outputs[0], output.inputs[0])
    project = extractor.extract_project(obj, directory / "Shelving.bbn.json", export_pack=False)
    hierarchy = project["collection_children"]
    assert hierarchy["Shelf"] == {"collections": ["b10", "B2"], "objects": ["Lid"]}, hierarchy
    assert hierarchy["b10"] == {"collections": [], "objects": ["Jar"]}, hierarchy
    assert {"Shelf", "b10", "B2"} <= set(project["collections"]), project["collections"].keys()
    assert {"Lid", "Jar", "Pot"} <= set(project["referenced_meshes"]), project["referenced_meshes"].keys()
    assert not export_object_info(directory, upper.objects[0]).get("collection_children")


def check_import_vdb(directory):
    """Import VDB exports every stored voxel and tile of its file, and rejects what it cannot."""
    import openvdb
    directory.mkdir(parents=True, exist_ok=True)
    density = openvdb.FloatGrid(background=0.5)
    density.name = "density"
    density.gridClass = openvdb.GridClass.FOG_VOLUME
    access = density.getAccessor()
    access.setValueOn((1, 2, 3), 2.0)
    access.setValueOff((4, 2, 3), 7.0)
    density.fill((16, 16, 16), (23, 23, 23), 3.0, True)
    density.transform = openvdb.createLinearTransform(voxelSize=0.25)
    velocity = openvdb.Vec3SGrid((0.0, 0.0, 0.0))
    velocity.name = "velocity"
    velocity.getAccessor().setValueOn((0, -1, 0), (1.0, 2.0, 3.0))
    path = directory / "cloud.vdb"
    openvdb.write(str(path), grids=[density, velocity])
    obj, _, tree, output = make_graph("Cloud")
    node = tree.nodes.new("GeometryNodeImportVDB")
    node.inputs["Path"].default_value = str(path)
    tree.links.new(node.outputs[0], output.inputs[0])
    project = extractor.extract_project(obj, directory / "Cloud.bbn.json", export_pack=False)
    grids = {g["name"]: g for g in project["volume_files"][str(path)]}
    record = grids["density"]
    assert record["class"] == "FOG_VOLUME" and record["background"] == [0.5], record["class"]
    stored = sorted(zip(map(tuple, record["blocks"]), record["active"], record["values"]))
    assert stored == [((1, 2, 3, 1), True, 2.0), ((4, 2, 3, 1), False, 7.0), ((16, 16, 16, 8), True, 3.0)], stored
    assert record["transform"][0] == 0.25 and record["transform"][15] == 1.0, record["transform"]
    assert grids["velocity"]["values"] == [1.0, 2.0, 3.0] and grids["velocity"]["value_type"] == "VECTOR"

    doubled = openvdb.DoubleGrid()
    doubled.name = "precise"
    openvdb.write(str(path), grids=[doubled])
    try:
        extractor.extract_project(obj, directory / "Cloud.bbn.json", export_pack=False)
    except ValueError as error:
        assert "DoubleGrid grids are unsupported" in str(error), error
    else:
        raise AssertionError("a double grid must be rejected")


def check_attribute_inputs():
    """A modifier input set to an attribute becomes a Named Attribute read and leaves the parameter table."""
    tree = bpy.data.node_groups.new("Attribute offset", "GeometryNodeTree")
    tree.interface.new_socket("Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    offset = tree.interface.new_socket("Offset", in_out="INPUT", socket_type="NodeSocketVector")
    tree.interface.new_socket("Scale", in_out="INPUT", socket_type="NodeSocketFloat")
    tree.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    group_in = tree.nodes.new("NodeGroupInput")
    position = tree.nodes.new("GeometryNodeSetPosition")
    group_out = tree.nodes.new("NodeGroupOutput")
    tree.links.new(group_in.outputs[0], position.inputs["Geometry"])
    tree.links.new(group_in.outputs[offset.identifier], position.inputs["Offset"])
    tree.links.new(position.outputs[0], group_out.inputs[0])
    obj = bpy.data.objects.new("Attribute offset", bpy.data.meshes.new("Attribute offset"))
    modifier = obj.modifiers.new("Nodes", "NODES")
    modifier.node_group = tree
    prop = getattr(modifier.properties.inputs, offset.identifier)
    prop.type = "ATTRIBUTE"
    prop.attribute_name = "drift"
    record = graphs.tree_record(tree)
    graphs.bind_attribute_inputs(record, tree, modifier)
    reads = [n for n in record["nodes"] if n["bl_idname"] == "GeometryNodeInputNamedAttribute"]
    assert len(reads) == 1 and reads[0]["properties"]["data_type"] == "FLOAT_VECTOR", reads
    assert [s["default_value"] for s in reads[0]["inputs"] if s["name"] == "Name"] == ["drift"]
    offset_links = [l for l in record["links"] if l["to_socket"] == "Offset"]
    assert [(l["from_node"], l["from_socket"]) for l in offset_links] == [(reads[0]["name"], "Attribute")]
    assert [i["name"] for i in graphs.tree_inputs(tree, modifier)] == ["Scale"]
    bpy.data.objects.remove(obj)
    bpy.data.node_groups.remove(tree)


def check_muted_bypass():
    """Muted nodes are rewired through their internal links, or rejected when Blender's value cannot be linked."""
    tree = bpy.data.node_groups.new("Muted chain", "GeometryNodeTree")
    tree.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    cube = tree.nodes.new("GeometryNodeMeshCube")
    first = tree.nodes.new("GeometryNodeTriangulate")
    second = tree.nodes.new("GeometryNodeSubdivideMesh")
    out = tree.nodes.new("NodeGroupOutput")
    tree.links.new(cube.outputs["Mesh"], first.inputs["Mesh"])
    tree.links.new(first.outputs["Mesh"], second.inputs["Mesh"])
    tree.links.new(second.outputs["Mesh"], out.inputs[0])
    first.mute = second.mute = True
    record = graphs.tree_record(tree)
    assert {n["name"] for n in record["nodes"]} == {cube.name, out.name}
    assert [(l["from_node"], l["from_socket"], l["to_node"]) for l in record["links"]] == [
        (cube.name, "Mesh", out.name)
    ]
    math_node = tree.nodes.new("ShaderNodeMath")
    position = tree.nodes.new("GeometryNodeSetPosition")
    tree.links.new(math_node.outputs[0], position.inputs["Offset"])
    math_node.mute = True
    try:
        graphs.tree_record(tree)
    except ValueError as error:
        assert "unlinked input" in str(error), error
    else:
        raise AssertionError("a muted node passing an unlinked input must be rejected")
    bpy.data.node_groups.remove(tree)


def check_invalid_list_links():
    """A list linked into a single-value input reads the type's default, as Blender evaluates it."""
    tree = bpy.data.node_groups.new("List into single value", "GeometryNodeTree")
    to_list = tree.nodes.new("GeometryNodeFieldToList")
    to_list.list_items.new("FLOAT", "Float")
    repeat_in = tree.nodes.new("GeometryNodeRepeatInput")
    repeat_out = tree.nodes.new("GeometryNodeRepeatOutput")
    repeat_in.pair_with_output(repeat_out)
    repeat_in.inputs["Iterations"].default_value = 3
    link = tree.links.new(to_list.outputs[0], repeat_in.inputs["Iterations"])
    tree.update_tag()
    bpy.context.view_layer.update()
    assert not link.is_valid, "a list into Iterations must be an invalid link"
    record = graphs.tree_record(tree)
    node = next(n for n in record["nodes"] if n["name"] == repeat_in.name)
    iterations = next(s for s in node["inputs"] if s["identifier"] == "Iterations")
    assert iterations["default_value"] == 0, iterations
    assert not any(l["to_node"] == repeat_in.name and l["to_socket"] == "Iterations"
                   for l in record["links"])
    bpy.data.node_groups.remove(tree)


def check_evaluation_mesh_attributes():
    """Vertex groups and internal layers reach node evaluation; the UV selection layer does not."""
    data = bpy.data.meshes.new("Carried attributes")
    data.from_pydata([(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)], [], [(0, 1, 2, 3)])
    obj = bpy.data.objects.new("Carried attributes", data)
    group = obj.vertex_groups.new(name="Weights")
    group.add([1, 3], 0.25, "REPLACE")
    mask = data.attributes.new(".sculpt_mask", "FLOAT", "POINT")
    mask.data.foreach_set("value", [0.0, 0.5, 1.0, 0.5])
    data.attributes.new(".sculpt_face_set", "INT", "FACE")
    data.attributes.new(".uv_select_vert", "BOOLEAN", "CORNER")
    record = mesh_export.geometry_mesh(data, [], [vg.name for vg in obj.vertex_groups])
    by_name = {a["name"]: a for a in record["attributes"]}
    assert by_name["Weights"] == {"name": "Weights", "domain": "Point", "values": {"Float": [0, 0.25, 0, 0.25]}}
    assert by_name[".sculpt_mask"]["values"] == {"Float": [0.0, 0.5, 1.0, 0.5]}
    assert by_name[".sculpt_face_set"]["domain"] == "Face"
    assert ".uv_select_vert" not in by_name and ".edge_verts" not in by_name and "position" not in by_name
    bpy.data.objects.remove(obj)
    bpy.data.meshes.remove(data)


def check_shader_channels():
    """Keep distinct F-curves sharing one node socket and reject an unsupported alpha channel."""
    root = bpy.data.objects.new("Pigment controls", None)
    root["Season"] = 0.25
    tree = bpy.data.node_groups.new("Seasonal finish", "ShaderNodeTree")
    group = bpy.data.node_groups.new("Pigment", "ShaderNodeTree")
    group.interface.new_socket(name="Tint", in_out="INPUT", socket_type="NodeSocketColor")
    group.interface.new_socket(name="Offset", in_out="INPUT", socket_type="NodeSocketVector")
    group.interface.new_socket(name="Weight", in_out="INPUT", socket_type="NodeSocketFloat")
    node = tree.nodes.new("ShaderNodeGroup")
    node.node_tree = group

    def drive(socket, channel, expression):
        driver = socket.driver_add("default_value", channel).driver
        variable = driver.variables.new()
        variable.name = "s"
        variable.targets[0].id = root
        variable.targets[0].data_path = '["Season"]'
        driver.expression = expression

    tint, offset, weight = node.inputs
    drive(tint, 2, "1 - s")
    drive(tint, 0, "s * 0.5")
    drive(tint, 1, "s")
    drive(offset, 1, "s * 2")
    drive(weight, -1, "s")
    drivers = graphs.shader_tree(tree, root, {})["drivers"]
    assert all(d["variables"] == {"s": "Season"} for d in drivers)
    assert {(d["socket_identifier"], d.get("array_index")): d["expr"] for d in drivers} == {
        (tint.identifier, 0): "s * 0.5",
        (tint.identifier, 1): "s",
        (tint.identifier, 2): "1 - s",
        (offset.identifier, 1): "s * 2",
        (weight.identifier, None): "s",
    }
    drive(tint, 3, "s")
    try:
        graphs.shader_tree(tree, root, {})
    except ValueError as exc:
        assert "channel 3" in str(exc)
    else:
        raise AssertionError("alpha driver was ignored")
    bpy.data.node_groups.remove(tree)
    bpy.data.node_groups.remove(group)
    bpy.data.objects.remove(root)


def sample_image_texture(image, xs):
    """Colors Blender's geometry Image Texture (Closest, Extend) gives at `(x, 0.5)` for each x."""
    mesh = bpy.data.meshes.new("Image samples")
    mesh.from_pydata([(x, 0.5, 0.0) for x in xs], [], [])
    obj = bpy.data.objects.new("Image samples", mesh)
    bpy.context.scene.collection.objects.link(obj)
    tree = bpy.data.node_groups.new("Image samples", "GeometryNodeTree")
    for in_out in ("INPUT", "OUTPUT"):
        tree.interface.new_socket(name="Geometry", in_out=in_out, socket_type="NodeSocketGeometry")
    group_in, group_out = tree.nodes.new("NodeGroupInput"), tree.nodes.new("NodeGroupOutput")
    position = tree.nodes.new("GeometryNodeInputPosition")
    texture = tree.nodes.new("GeometryNodeImageTexture")
    texture.inputs["Image"].default_value = image
    texture.interpolation, texture.extension = "Closest", "EXTEND"
    store = tree.nodes.new("GeometryNodeStoreNamedAttribute")
    store.data_type, store.domain = "FLOAT_COLOR", "POINT"
    store.inputs["Name"].default_value = "color"
    tree.links.new(position.outputs[0], texture.inputs["Vector"])
    tree.links.new(group_in.outputs[0], store.inputs["Geometry"])
    tree.links.new(texture.outputs["Color"], store.inputs["Value"])
    tree.links.new(store.outputs[0], group_out.inputs[0])
    obj.modifiers.new("Nodes", "NODES").node_group = tree
    evaluated = obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
    result = evaluated.to_mesh()
    colors = [tuple(item.color) for item in result.attributes["color"].data]
    evaluated.to_mesh_clear()
    bpy.data.objects.remove(obj)
    bpy.data.node_groups.remove(tree)
    return colors


def check_byte_images():
    """Exported 8-bit texels, after the node's alpha mode, equal what Blender samples."""
    texels = [(0, 64, 128, 255), (255, 191, 32, 128), (100, 200, 50, 0), (10, 20, 30, 64)]
    xs = [(i + 0.5) / len(texels) for i in range(len(texels))]
    for colorspace in ("sRGB", "Non-Color"):
        for alpha_mode in ("STRAIGHT", "PREMUL", "NONE", "CHANNEL_PACKED"):
            image = bpy.data.images.new("Bytes", len(texels), 1, alpha=True)
            image.colorspace_settings.name, image.alpha_mode = colorspace, alpha_mode
            image.pixels = [c / 255 for texel in texels for c in texel]
            record = extractor.geo_image_record(image)
            for i, got in enumerate(sample_image_texture(image, xs)):
                r, g, b, a = record["pixels"][i * 4:i * 4 + 4]
                if record["alpha_mode"] == "STRAIGHT":
                    r, g, b = r * a, g * a, b * a
                elif record["alpha_mode"] == "NONE":
                    a = 1.0
                for want, value in zip((r, g, b, a), got):
                    assert abs(want - value) < 3e-5, (colorspace, alpha_mode, i, (r, g, b, a), got)
            bpy.data.images.remove(image)


def make_graph(name):
    """Make an empty mesh object with an independently editable node tree."""
    obj = bpy.data.objects.new(name, bpy.data.meshes.new(name))
    bpy.context.scene.collection.objects.link(obj)
    tree = bpy.data.node_groups.new(name + " Geometry", "GeometryNodeTree")
    tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    mod = obj.modifiers.new("Procedural", "NODES")
    mod.node_group = tree
    output = tree.nodes.new("NodeGroupOutput")
    return obj, mod, tree, output


def grid_fixture(directory):
    obj, mod, tree, output = make_graph("Panel")
    columns = tree.interface.new_socket(name="Columns", in_out="INPUT", socket_type="NodeSocketInt")
    columns.default_value, columns.min_value, columns.max_value = 3, 2, 100
    grid = tree.nodes.new("GeometryNodeMeshGrid")
    grid.inputs["Size X"].default_value = 2
    grid.inputs["Vertices Y"].default_value = 2
    group = tree.nodes.new("NodeGroupInput")
    line = tree.nodes.new("GeometryNodeMeshLine")
    size = tree.nodes.new("GeometryNodeAttributeDomainSize")
    size.component = "MESH"
    tree.links.new(group.outputs["Columns"], line.inputs["Count"])
    tree.links.new(line.outputs["Mesh"], size.inputs["Geometry"])
    tree.links.new(size.outputs["Point Count"], grid.inputs["Vertices X"])
    # A Bézier segment has two control points even when sampled more finely.
    segment = tree.nodes.new("GeometryNodeCurvePrimitiveBezierSegment")
    segment.inputs["Resolution"].default_value = 7
    curve_size = tree.nodes.new("GeometryNodeAttributeDomainSize")
    curve_size.component = "CURVE"
    tree.links.new(segment.outputs["Curve"], curve_size.inputs["Geometry"])
    # Measure the extent so a zero count cannot pass via the grid's two-row minimum.
    tree.links.new(curve_size.outputs["Point Count"], grid.inputs["Size Y"])
    mat = bpy.data.materials.new("Enamel")
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = (0.6, 0.05, 0.03, 1)
    bsdf.inputs["Roughness"].default_value = 0.7
    assign = tree.nodes.new("GeometryNodeSetMaterial")
    assign.inputs["Material"].default_value = mat
    tree.links.new(grid.outputs["Mesh"], assign.inputs["Geometry"])
    tree.links.new(assign.outputs["Geometry"], output.inputs["Geometry"])

    snapshots = []
    for value in (3, 5, 3):
        getattr(mod.properties.inputs, columns.identifier).value = value
        obj.update_tag()
        bpy.context.view_layer.update()
        evaluated = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
        snapshots.append({"columns": value, "positions": [list(v.co) for v in evaluated.vertices],
                          "faces": [list(f.vertices) for f in evaluated.polygons]})
    assert [len(s["faces"]) for s in snapshots] == [2, 4, 2]
    assert {v[1] for v in snapshots[0]["positions"]} == {-1, 1}
    assert snapshots[0] == snapshots[2]
    (directory / "grid-reference.json").write_text(json.dumps(snapshots))
    ir = extractor.extract_project(obj, directory / "grid.bbn.json")
    assert ir["inputs"][0]["default_value"] == 3
    # Index zero is always the "no material" entry; the panel has no slot to copy.
    assert [m["name"] for m in ir["materials"]] == ["", "Enamel"]
    return obj


def tile_binding():
    """Unwrap only the placement, then scale each promoted child at its own pivot."""
    tree = bpy.data.node_groups.new("Bind tiles", "GeometryNodeTree")
    tree.interface.new_socket(name="Parts", in_out="INPUT", socket_type="NodeSocketCollection")
    tree.interface.new_socket(name="Instances", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    new, link = tree.nodes.new, tree.links.new
    info = new("GeometryNodeCollectionInfo")
    info.inputs["Separate Children"].default_value = True
    reroute = new("NodeReroute")
    link(new("NodeGroupInput").outputs["Parts"], reroute.inputs[0])
    link(reroute.outputs[0], info.inputs["Collection"])
    line = new("GeometryNodeMeshLine")
    line.inputs["Count"].default_value = 2
    line.inputs["Start Location"].default_value = (12, -3, 0)
    line.inputs["Offset"].default_value = (4, 0, 0)
    factor = new("ShaderNodeMath")
    factor.operation = "ADD"
    link(new("GeometryNodeInputIndex").outputs[0], factor.inputs[0])
    factor.inputs[1].default_value = 0.25
    store = new("GeometryNodeStoreNamedAttribute")
    store.domain, store.data_type = "POINT", "FLOAT"
    store.inputs["Name"].default_value = "size"
    link(line.outputs[0], store.inputs["Geometry"])
    link(factor.outputs[0], store.inputs["Value"])
    place = new("GeometryNodeInstanceOnPoints")
    place.inputs["Rotation"].default_value = (0.25, 0.5, 0)
    place.inputs["Scale"].default_value = (2, 1, 0.75)
    link(store.outputs[0], place.inputs["Points"])
    link(info.outputs[0], place.inputs["Instance"])
    realize = new("GeometryNodeRealizeInstances")
    realize.inputs["Realize All"].default_value = False
    realize.inputs["Depth"].default_value = 1
    link(place.outputs[0], realize.inputs["Geometry"])
    size = new("GeometryNodeInputNamedAttribute")
    size.data_type = "FLOAT"
    size.inputs["Name"].default_value = "size"
    scale = new("GeometryNodeScaleInstances")
    scale.inputs["Local Space"].default_value = True
    link(realize.outputs[0], scale.inputs["Instances"])
    link(size.outputs["Attribute"], scale.inputs["Scale"])
    link(scale.outputs[0], new("NodeGroupOutput").inputs["Instances"])
    return tree


def tile_instances(obj, tree, output, tile):
    """Use one library both as a group and as individually picked children."""
    collection = bpy.data.collections.new("Tile Library")
    collection.instance_offset = (1.25, -0.75, 0.5)
    collection.objects.link(tile)
    tile.location = (1.75, -0.25, 0.125)
    tile.rotation_euler.z = math.pi / 2
    tile.scale = (0.75, 1, 1.25)
    driver = tile.driver_add("location", 1).driver
    variable = driver.variables.new()
    variable.name, variable.type = "v", "SINGLE_PROP"
    variable.targets[0].id = obj
    variable.targets[0].data_path = '["Lift"]'
    driver.expression = "-v"

    nested = bpy.data.collections.new("Tile Subassembly")
    nested.instance_offset = (0.25, 1.75, -0.5)
    collection.children.link(nested)
    other = bpy.data.objects.new("Second Tile", tile.data)
    other.location = (0.5, 0.25, 1.75)
    nested.objects.link(other)

    join = tree.nodes.new("GeometryNodeJoinGeometry")
    library = tree.nodes.new("GeometryNodeInputCollection")
    library.collection = collection
    grouped = tree.nodes.new("GeometryNodeCollectionInfo")
    tree.links.new(library.outputs[0], grouped.inputs["Collection"])
    tree.links.new(grouped.outputs["Instances"], join.inputs["Geometry"])
    separate = tree.nodes.new("GeometryNodeCollectionInfo")
    tree.links.new(library.outputs[0], separate.inputs["Collection"])
    separate.inputs["Separate Children"].default_value = True
    # Quarter turns keep the basis orthogonal under nonuniform scales.
    turn = tree.nodes.new("GeometryNodeRotateInstances")
    turn.inputs["Rotation"].default_value = (0, 0, math.pi / 2)
    tree.links.new(separate.outputs["Instances"], turn.inputs["Instances"])
    resize = tree.nodes.new("GeometryNodeScaleInstances")
    resize.inputs["Scale"].default_value = (0.5, 1.25, 0.75)
    tree.links.new(turn.outputs["Instances"], resize.inputs["Instances"])
    shift = tree.nodes.new("GeometryNodeTranslateInstances")
    shift.inputs["Local Space"].default_value = True
    shift.inputs["Translation"].default_value = (0.5, -0.25, 0.125)
    tree.links.new(resize.outputs["Instances"], shift.inputs["Instances"])
    size = tree.nodes.new("GeometryNodeAttributeDomainSize")
    size.component = "INSTANCES"
    tree.links.new(separate.outputs["Instances"], size.inputs["Geometry"])
    line = tree.nodes.new("GeometryNodeMeshLine")
    line.inputs["Start Location"].default_value = (4, 1, 0)
    line.inputs["Offset"].default_value = (3, 0, 0)
    tree.links.new(size.outputs["Instance Count"], line.inputs["Count"])
    place = tree.nodes.new("GeometryNodeInstanceOnPoints")
    place.inputs["Pick Instance"].default_value = True
    place.inputs["Rotation"].default_value = (0.3, -0.6, 0.2)
    place.inputs["Scale"].default_value = (1.5, 0.75, 2)
    tree.links.new(line.outputs["Mesh"], place.inputs["Points"])
    tree.links.new(shift.outputs["Instances"], place.inputs["Instance"])
    tree.links.new(tree.nodes.new("GeometryNodeInputIndex").outputs["Index"], place.inputs["Instance Index"])
    tree.links.new(place.outputs["Instances"], join.inputs["Geometry"])
    # Reuse the same group with a linked collection and an unassigned optional slot.
    binding = tile_binding()
    for bound in (True, False):
        call = tree.nodes.new("GeometryNodeGroup")
        call.node_tree = binding
        if bound:
            tree.links.new(library.outputs[0], call.inputs["Parts"])
        tree.links.new(call.outputs[0], join.inputs["Geometry"])
    tree.links.new(join.outputs["Geometry"], output.inputs["Geometry"])
    # A disconnected conversion branch must not force duplication of the library.
    preview = tree.nodes.new("GeometryNodeRealizeInstances")
    tree.links.new(join.outputs["Geometry"], preview.inputs["Geometry"])


def tile_reference(obj, lift):
    """Record the evaluated origins and basis points in Bevy Y-up coordinates."""
    obj["Lift"] = lift
    obj.update_tag()
    bpy.context.view_layer.update()
    parts = []
    for inst in bpy.context.evaluated_depsgraph_get().object_instances:
        if inst.is_instance and inst.parent and inst.parent.original == obj:
            points = []
            for p in ((0, 0, 0), (1, 0, 0), (0, 0, 1), (0, -1, 0)):
                x, y, z = inst.matrix_world @ Vector(p)
                points.append([x, z, -y])
            parts.append({"name": inst.object.original.name, "points": points})
    assert len(parts) == 8
    return {"lift": lift, "parts": parts}


def collection_fixture(directory):
    obj, _, tree, output = make_graph("Tiles")
    proto = bpy.data.meshes.new("Tile Mesh")
    proto.from_pydata([(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)], [], [(0, 1, 2, 3)])
    proto.update()
    tile = bpy.data.objects.new("Thin Tile", proto)
    uv = proto.uv_layers.new(name="Tile UV")
    for slot, xy in zip(uv.uv, [(0, 0), (1, 0), (1, 1), (0, 1)]):
        slot.vector = xy
    weights = proto.attributes.new("thickness", "FLOAT", "POINT")
    for i, element in enumerate(weights.data):
        element.value = 0.05 * i
    tile.shape_key_add(name="Basis")
    raised = tile.shape_key_add(name="Raised")
    raised.data[1].co.z = 0.5
    obj["Lift"] = 0.25
    fcurve = raised.driver_add("value")
    driver = fcurve.driver
    variable = driver.variables.new()
    variable.name, variable.type = "v", "SINGLE_PROP"
    target = variable.targets[0]
    target.id, target.data_path = obj, '["Lift"]'
    driver.expression = "v * 2"
    mat = bpy.data.materials.new("Tile Coating")
    image = bpy.data.images.new("Pigment", 4, 4)
    tex = mat.node_tree.nodes.new("ShaderNodeTexImage")
    tex.name, tex.image = "Hand painted", image
    mat.node_tree.links.new(tex.outputs["Color"], mat.node_tree.nodes["Principled BSDF"].inputs["Base Color"])
    proto.materials.append(mat)
    tile_instances(obj, tree, output, tile)
    snapshots = [tile_reference(obj, lift) for lift in (0.25, 0.375, 0.25)]
    assert snapshots[0] == snapshots[-1]
    (directory / "tiles-reference.json").write_text(json.dumps(snapshots))
    ir = extractor.extract_project(obj, directory / "tiles.bbn.json")
    assert not ir["referenced_meshes"], "Unwrapping the placement must not duplicate packed meshes"
    part = ir["collections"]["Tile Library"]["entries"][0]["parts"][0]
    assert part["shape_key_drivers"][0]["expr"] == "v * 2"
    assert (directory / "prototypes.pack").read_bytes()[:8] == b"BBNDPK02"
    assert [m["name"] for m in ir["materials"]] == ["", "Tile Coating"]
    assert (directory / ir["materials"][1]["textures"][0]["relative_path"]).is_file()


def rack_fixture(directory):
    """Compare partial realization of mixed mesh and subcollection entries with Blender."""
    directory.mkdir()
    obj, modifier, tree, output = make_graph("Racks")
    library = bpy.data.collections.new("Rack Parts")
    library.instance_offset = (1, 0.5, 0)
    shelf = bpy.data.collections.new("A Shelf")
    shelf.instance_offset = (-0.5, 0.25, 2)
    library.children.link(shelf)
    mesh = bpy.data.meshes.new("Two panels")
    mesh.from_pydata([(x, y, 0) for y in range(2) for x in range(3)], [],
                     [(0, 1, 4, 3), (1, 2, 5, 4)])
    mesh.update()
    mesh.materials.append(bpy.data.materials.new("Coating"))
    for name, pos, parent in (("Back", (2, -1, 1), library), ("Top", (0.25, 0.5, 4), shelf)):
        piece = bpy.data.objects.new(name, mesh)
        piece.location = pos
        parent.objects.link(piece)

    def port(name, kind):
        socket = tree.interface.new_socket(name=name, in_out="INPUT", socket_type="NodeSocket" + kind)
        return socket.identifier

    port("Geometry", "Geometry")
    parts = port("Parts", "Collection")
    levels = port("Levels", "Int")
    full = port("Full", "Bool")
    reorder = port("Reorder", "Bool")
    getattr(modifier.properties.inputs, parts).value = library
    new, link = tree.nodes.new, tree.links.new
    inputs = new("NodeGroupInput")
    info = new("GeometryNodeCollectionInfo")
    info.inputs["Separate Children"].default_value = True
    link(inputs.outputs["Parts"], info.inputs["Collection"])
    line = new("GeometryNodeMeshLine")
    line.inputs["Count"].default_value = 3
    line.inputs["Offset"].default_value = (10, 0, 0)
    store = new("GeometryNodeStoreNamedAttribute")
    store.domain, store.data_type = "POINT", "INT"
    store.inputs["Name"].default_value = "slot"
    index = new("GeometryNodeInputIndex")
    link(index.outputs[0], store.inputs["Value"])
    link(line.outputs[0], store.inputs["Geometry"])
    place = new("GeometryNodeInstanceOnPoints")
    place.inputs["Scale"].default_value = (2, 1, 0.5)
    link(store.outputs[0], place.inputs["Points"])
    link(info.outputs[0], place.inputs["Instance"])
    middle = new("FunctionNodeCompare")
    middle.data_type, middle.operation = "INT", "EQUAL"
    a, b = [s for s in middle.inputs if s.enabled]
    b.default_value = 1
    link(index.outputs[0], a)
    realize = new("GeometryNodeRealizeInstances")
    realize.inputs["Realize All"].default_value = False
    # Sort inside the referenced objects before realization. The unsorted
    # branch still exercises packed references at every depth.
    reverse = new("ShaderNodeMath")
    reverse.operation = "MULTIPLY"
    reverse.inputs[1].default_value = -1
    link(index.outputs[0], reverse.inputs[0])
    sort = new("GeometryNodeSortElements")
    sort.domain = "POINT"
    link(place.outputs[0], sort.inputs["Geometry"])
    link(reverse.outputs[0], sort.inputs["Sort Weight"])
    choose = new("GeometryNodeSwitch")
    choose.input_type = "GEOMETRY"
    link(inputs.outputs["Reorder"], choose.inputs["Switch"])
    link(place.outputs[0], choose.inputs["False"])
    link(sort.outputs[0], choose.inputs["True"])
    link(choose.outputs[0], realize.inputs["Geometry"])
    link(middle.outputs[0], realize.inputs["Selection"])
    link(inputs.outputs["Levels"], realize.inputs["Depth"])
    link(inputs.outputs["Full"], realize.inputs["Realize All"])

    # Read the instance domain as points in a temporary observation branch.
    to_points = new("GeometryNodeInstancesToPoints")
    to_mesh = new("GeometryNodePointsToVertices")
    link(realize.outputs[0], to_points.inputs[0])
    link(to_points.outputs[0], to_mesh.inputs[0])

    def sample(source):
        link(source, output.inputs[0])
        obj.update_tag()
        bpy.context.view_layer.update()
        data = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
        slots = [p.value for p in data.attributes["slot"].data] if data.vertices else []
        return {"positions": [list(v.co) for v in data.vertices], "slots": slots,
                "faces": [list(f.vertices) for f in data.polygons]}

    snapshots = []
    cases = [(depth, False, False) for depth in range(4)]
    cases.extend([(0, True, False), (2, False, True), (3, False, True), (0, False, False)])
    for depth, all_levels, editing in cases:
        getattr(modifier.properties.inputs, levels).value = depth
        getattr(modifier.properties.inputs, full).value = all_levels
        getattr(modifier.properties.inputs, reorder).value = editing
        snapshots.append({"depth": depth, "full": all_levels, "reorder": editing,
                          "children": sample(to_mesh.outputs[0]), "mesh": sample(realize.outputs[0])})
    assert [len(s["children"]["slots"]) for s in snapshots] == [3, 4, 3, 2, 2, 3, 2, 3]
    assert [len(s["mesh"]["faces"]) for s in snapshots] == [0, 0, 2, 4, 4, 2, 4, 0]
    assert snapshots[5]["mesh"]["positions"] == snapshots[2]["mesh"]["positions"][::-1]
    assert snapshots[5]["children"] == snapshots[2]["children"]
    assert snapshots[0] == snapshots[-1]
    tree.nodes.remove(to_mesh)
    tree.nodes.remove(to_points)
    (directory / "racks-reference.json").write_text(json.dumps(snapshots))
    ir = extractor.extract_project(obj, directory / "racks.bbn.json")
    assert set(ir["referenced_meshes"]) == {"Back", "Top"}
    assert "A Shelf" in ir["collections"]


def points_fixture(directory):
    """Combine independent point domains and retain each duplicate's index through sorting."""
    directory.mkdir()
    obj, _, tree, output = make_graph("Sites")
    new, link = tree.nodes.new, tree.links.new
    index = new("GeometryNodeInputIndex").outputs["Index"]

    def store(source, name, field, kind="INT"):
        node = new("GeometryNodeStoreNamedAttribute")
        node.domain, node.data_type = "POINT", kind
        node.inputs["Name"].default_value = name
        link(source, node.inputs["Geometry"])
        link(field, node.inputs["Value"])
        return node.outputs["Geometry"]

    def join(*sources):
        node = new("GeometryNodeJoinGeometry")
        for source in reversed(sources):
            link(source, node.inputs["Geometry"])
        return node.outputs["Geometry"]

    line = new("GeometryNodeMeshLine")
    line.inputs["Count"].default_value = 3
    line.inputs["Offset"].default_value = (0, 0, 1)
    copy = new("GeometryNodeMeshToPoints")
    link(line.outputs["Mesh"], copy.inputs["Mesh"])
    link(index, copy.inputs["Selection"])
    move = new("GeometryNodeSetPosition")
    move.inputs["Offset"].default_value = (0, 4, 0)
    link(copy.outputs["Points"], move.inputs["Geometry"])
    cloud = new("GeometryNodePoints")
    cloud.inputs["Count"].default_value = 2
    position = new("ShaderNodeCombineXYZ")
    position.inputs["Y"].default_value = 10
    link(index, position.inputs["X"])
    link(position.outputs[0], cloud.inputs["Position"])
    mixed = join(move.outputs[0], line.outputs[0], cloud.outputs[0])
    mixed = store(mixed, "local_index", index)
    split = new("GeometryNodeSeparateComponents")
    link(mixed, split.inputs["Geometry"])
    convert = new("GeometryNodePointsToVertices")
    link(split.outputs["Point Cloud"], convert.inputs["Points"])
    link(index, convert.inputs["Selection"])
    sites = store(join(split.outputs["Mesh"], convert.outputs["Mesh"]), "site", index)
    for component in ("MESH", "POINTCLOUD"):
        size = new("GeometryNodeAttributeDomainSize")
        size.component = component
        link(mixed, size.inputs["Geometry"])
        sites = store(sites, component.lower(), size.outputs["Point Count"])

    clock = new("GeometryNodeInputSceneTime")
    amount = new("FunctionNodeIntegerMath")
    amount.operation = "ADD"
    link(index, amount.inputs[0])
    link(clock.outputs["Frame"], amount.inputs[1])
    duplicate = new("GeometryNodeDuplicateElements")
    duplicate.domain = "POINT"
    link(sites, duplicate.inputs["Geometry"])
    link(amount.outputs[0], duplicate.inputs["Amount"])
    descending = new("ShaderNodeMath")
    descending.operation = "MULTIPLY"
    descending.inputs[1].default_value = -1
    link(index, descending.inputs[0])
    sort = new("GeometryNodeSortElements")
    sort.domain = "POINT"
    link(duplicate.outputs["Geometry"], sort.inputs["Geometry"])
    link(duplicate.outputs["Duplicate Index"], sort.inputs["Group ID"])
    link(descending.outputs[0], sort.inputs["Sort Weight"])
    ordered = store(sort.outputs["Geometry"], "member", duplicate.outputs["Duplicate Index"])
    ordered = store(ordered, "elapsed", clock.outputs["Seconds"], "FLOAT")
    link(ordered, output.inputs[0])

    scene = bpy.context.scene
    scene.render.fps = 30
    snapshots = []
    for frame in (1, 3, 1):
        scene.frame_set(frame)
        obj.update_tag()
        bpy.context.view_layer.update()
        mesh = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
        values = {name: [v.value for v in mesh.attributes[name].data]
                  for name in ("local_index", "site", "member", "mesh", "pointcloud", "elapsed")}
        assert set(values["mesh"]) == {3} and set(values["pointcloud"]) == {4}
        assert set(values["local_index"]) == {0, 1, 2, 3}
        snapshots.append({"frame": frame, "positions": [list(v.co) for v in mesh.vertices], **values})
    assert [len(row["site"]) for row in snapshots] == [21, 33, 21]
    assert snapshots[0] == snapshots[-1]
    (directory / "sites-reference.json").write_text(json.dumps(snapshots))
    extractor.extract_project(obj, directory / "sites.bbn.json")


def check_object_info_modifiers(directory):
    """A curve target's Geometry Nodes modifier is compiled with its input values; a mesh
    target's modifiers are evaluated at export instead, so it adds no modifier record."""
    curve_data = bpy.data.curves.new("Lifted", "CURVE")
    spline = curve_data.splines.new("POLY")
    spline.points.add(1)
    spline.points[1].co = (1.0, 0.0, 0.0, 1.0)
    source = bpy.data.objects.new("Lifted", curve_data)
    bpy.context.scene.collection.objects.link(source)
    lift = bpy.data.node_groups.new("Lift", "GeometryNodeTree")
    lift.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    offset = lift.interface.new_socket(name="Offset", in_out="INPUT", socket_type="NodeSocketVector")
    lift.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    group_in, group_out = lift.nodes.new("NodeGroupInput"), lift.nodes.new("NodeGroupOutput")
    move = lift.nodes.new("GeometryNodeSetPosition")
    lift.links.new(group_in.outputs[0], move.inputs["Geometry"])
    lift.links.new(group_in.outputs[1], move.inputs["Offset"])
    lift.links.new(move.outputs["Geometry"], group_out.inputs[0])

    def add_lift(target):
        target_mod = target.modifiers.new("Lift", "NODES")
        target_mod.node_group = lift
        getattr(target_mod.properties.inputs, offset.identifier).value = (0.0, 0.0, 2.0)
        return target_mod

    add_lift(source)
    obj, _mod, tree, output = make_graph("Reader")
    info = tree.nodes.new("GeometryNodeObjectInfo")
    info.inputs["Object"].default_value = source
    tree.links.new(info.outputs["Geometry"], output.inputs[0])
    project = extractor.extract_project(obj, directory / "reader.bbn.json", export_pack=False)
    assert project["referenced_modifiers"]["Lifted"]["tree"] == "Lift"
    [lift_input] = project["referenced_modifiers"]["Lifted"]["inputs"]
    assert lift_input["default_value"] == [0.0, 0.0, 2.0], lift_input
    assert "Lift" in project["geo_trees"] and "Lifted" in project["referenced_curves"]

    second = add_lift(source)
    try:
        extractor.extract_project(obj, directory / "reader.bbn.json", export_pack=False)
    except ValueError as error:
        assert "one enabled Geometry Nodes modifier" in str(error), error
    else:
        raise AssertionError("a curve target with two modifiers must not export")
    source.modifiers.remove(second)

    flat = bpy.data.objects.new("Flat", bpy.data.meshes.new("Flat"))
    flat.data.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0)], [], [(0, 1, 2)])
    bpy.context.scene.collection.objects.link(flat)
    add_lift(flat)
    info.inputs["Object"].default_value = flat
    project = extractor.extract_project(obj, directory / "reader.bbn.json", export_pack=False)
    assert "Flat" not in project.get("referenced_modifiers", {}), project.get("referenced_modifiers")
    assert "Flat" in project["referenced_meshes"]
    for item in (obj, source, flat):
        bpy.data.objects.remove(item)


def check_no_first_material(directory):
    """Material index zero is the unnamed "no material" entry of generated geometry.

    It has Blender's default surface, or the object's first material's when there is one.
    """
    red = bpy.data.materials.new("Smoke Red")
    red.use_nodes = True
    obj, _mod, tree, output = make_graph("Unpainted")
    grid = tree.nodes.new("GeometryNodeMeshGrid")
    paint = tree.nodes.new("GeometryNodeSetMaterial")
    paint.inputs["Material"].default_value = red
    tree.links.new(grid.outputs["Mesh"], paint.inputs["Geometry"])
    tree.links.new(paint.outputs["Geometry"], output.inputs[0])
    project = extractor.extract_project(obj, directory / "unpainted.bbn.json", export_pack=False)
    names = [record["name"] for record in project["materials"]]
    assert names == ["", "Smoke Red"], names
    assert project["materials"][0]["raw_blender_tree"] is None
    obj.data.materials.append(red)
    project = extractor.extract_project(obj, directory / "unpainted.bbn.json", export_pack=False)
    none, painted = project["materials"]
    assert (none["name"], painted["name"]) == ("", "Smoke Red")
    assert none["raw_blender_tree"] == painted["raw_blender_tree"] is not None
    bpy.data.objects.remove(obj)
    bpy.data.materials.remove(red)


def check_omitted_occlusion(directory):
    """`--no-ao` skips the bake and says so on each AO node, also inside a node group."""
    directory.mkdir(exist_ok=True)
    mat = bpy.data.materials.new("Shaded")
    mat.use_nodes = True
    ao = mat.node_tree.nodes.new("ShaderNodeAmbientOcclusion")
    mat.node_tree.links.new(ao.outputs["Color"], mat.node_tree.nodes["Principled BSDF"].inputs["Base Color"])
    leaf_mesh = bpy.data.meshes.new("Leaf")
    leaf_mesh.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0)], [], [(0, 1, 2)])
    leaf_mesh.materials.append(mat)
    library = bpy.data.collections.new("Leaves")
    library.objects.link(bpy.data.objects.new("Leaf", leaf_mesh))
    obj, _mod, tree, output = make_graph("Bush")
    info = tree.nodes.new("GeometryNodeCollectionInfo")
    info.inputs["Collection"].default_value = library
    tree.links.new(info.outputs[0], output.inputs[0])

    def export(bake):
        project = extractor.extract_project(obj, directory / "bush.bbn.json", bake_ao=bake)
        trees = [r["raw_blender_tree"] for r in project["materials"] if r["raw_blender_tree"]]
        nodes = [n for t in [*trees, *project["shader_groups"].values()] for n in t["nodes"]]
        properties = [n["properties"] for n in nodes if n["bl_idname"] == "ShaderNodeAmbientOcclusion"]
        packed = b"_bbn_baked_ao" in (directory / "prototypes.pack").read_bytes()
        return packed, [(p.get("bbn_baked_ao"), p.get("bbn_omitted_ao")) for p in properties]

    # The first record is the copy that generated geometry without a material uses.
    for bake, marks in ((True, (True, None)), (False, (None, True))):
        packed, found = export(bake)
        assert packed == bake and marks in found and len(set(found) - {marks, (None, None)}) == 0, found
    group = bpy.data.node_groups.new("Shading", "ShaderNodeTree")
    group.nodes.new("ShaderNodeAmbientOcclusion")
    mat.node_tree.nodes.new("ShaderNodeGroup").node_tree = group
    assert export(False) == (False, [(None, True)] * 2)


def check_scene_frame(directory):
    """The project states the frame it was saved at. A driver can read it without any node."""
    obj, _mod, tree, output = make_graph("Clockwork")
    tree.links.new(tree.nodes.new("GeometryNodeMeshLine").outputs[0], output.inputs[0])
    obj.driver_add("location", 2).driver.expression = "frame / 10"
    scene = bpy.context.scene
    before = scene.frame_current
    scene.frame_set(42, subframe=0.5)
    project = extractor.extract_project(obj, directory / "clockwork.bbn.json", export_pack=False)
    scene.frame_set(before)
    assert project["scene_frame"] == 42.5
    assert [d["expr"] for d in project["root_drivers"]] == ["frame / 10"]
    assert not project["root_drivers"][0]["variables"]


def main():
    out = Path(sys.argv[sys.argv.index("--") + 1]).resolve()
    out.mkdir(exist_ok=True, parents=True)
    check_dynamic_sockets()
    check_curve_mappings()
    check_shader_channels()
    check_byte_images()
    check_evaluation_mesh_attributes()
    check_muted_bypass()
    check_invalid_list_links()
    check_attribute_inputs()
    check_evaluated_meshes()
    check_curves_targets(out / "curves")
    check_curve_normals(out / "curves")
    check_material_slots(out / "slots")
    check_repeated_input_names(out / "repeated")
    check_fonts(out / "fonts")
    check_collection_children(out / "children")
    check_import_vdb(out / "volumes")
    grid_fixture(out)
    collection_fixture(out)
    rack_fixture(out / "racks")
    points_fixture(out / "sites")
    check_object_info_modifiers(out)
    check_no_first_material(out)
    check_omitted_occlusion(out / "occlusion")
    check_scene_frame(out)
    print(f"Blender export fixtures written to {out}")


if __name__ == "__main__":
    main()
