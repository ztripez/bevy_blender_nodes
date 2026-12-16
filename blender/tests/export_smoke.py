"""Author and export test scenes using headless Blender. Pass an external directory after --."""

from pathlib import Path
import json
import sys

import bpy

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from bevy_blender_nodes_exporter import extractor, graphs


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
    grid.inputs["Vertices Y"].default_value = 2
    grid.inputs["Size X"].default_value = 2
    grid.inputs["Size Y"].default_value = 1
    group = tree.nodes.new("NodeGroupInput")
    tree.links.new(group.outputs["Columns"], grid.inputs["Vertices X"])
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
    assert snapshots[0] == snapshots[2]
    (directory / "grid-reference.json").write_text(json.dumps(snapshots))
    ir = extractor.extract_project(obj, directory / "grid.bbn.json")
    assert ir["inputs"][0]["default_value"] == 3
    assert [m["name"] for m in ir["materials"]] == ["Enamel"]
    return obj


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
    collection = bpy.data.collections.new("Tile Library")
    collection.objects.link(tile)
    node = tree.nodes.new("GeometryNodeCollectionInfo")
    node.inputs["Collection"].default_value = collection
    node.inputs["Separate Children"].default_value = True
    tree.links.new(node.outputs["Instances"], output.inputs["Geometry"])
    ir = extractor.extract_project(obj, directory / "tiles.bbn.json")
    part = ir["collections"]["Tile Library"]["entries"][0]["parts"][0]
    assert part["shape_key_drivers"][0]["expr"] == "v * 2"
    assert (directory / "prototypes.pack").read_bytes()[:8] == b"BBNDPK02"
    assert (directory / ir["materials"][0]["textures"][0]["relative_path"]).is_file()


def main():
    out = Path(sys.argv[sys.argv.index("--") + 1]).resolve()
    out.mkdir(exist_ok=True, parents=True)
    check_dynamic_sockets()
    grid_fixture(out)
    collection_fixture(out)
    print(f"Blender export fixtures written to {out}")


if __name__ == "__main__":
    main()
