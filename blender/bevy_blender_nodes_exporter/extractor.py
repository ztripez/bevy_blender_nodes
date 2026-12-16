"""Export a Geometry Nodes modifier, referenced datablocks and shader graphs to schema 2 IR."""

import json
from pathlib import Path
import struct

import bpy
from mathutils import Matrix

from . import drivers, graphs, mesh, occlusion


def get_modifier(root):
    """Select the Geometry Nodes modifier defining the asset to export."""
    modifiers = [m for m in root.modifiers if m.type == "NODES" and m.node_group]
    if len(modifiers) != 1:
        raise ValueError(f"{root.name}: expected one Geometry Nodes modifier, found {len(modifiers)}")
    if any(m.show_viewport for m in root.modifiers if m != modifiers[0]):
        raise ValueError(f"{root.name}: additional enabled modifiers are outside the export profile")
    return modifiers[0]


def interface(root, modifier):
    """Build the exposed parameter table and map Blender driver paths to sockets."""
    inputs = graphs.tree_inputs(modifier.node_group, modifier)
    names = {i["name"] for i in inputs}
    if len(names) != len(inputs):
        raise ValueError(f"{modifier.node_group.name}: exposed input names must be distinct")
    for name in sorted(root.keys()):
        value = root[name]
        if name.startswith("_") or not isinstance(value, (bool, float, int)):
            continue
        if name in names:
            # The compiler identifies parameters by name. Distinguish the custom
            # property from the identically named node group socket in driver bindings.
            display_name = f"Object[{name}]"
        else:
            display_name = name
        ui = root.id_properties_ui(name).as_dict()
        inputs.append({"name": display_name, "rust_ident": graphs.rust_ident(display_name), "panel": None,
                       "value_type": {bool: "Bool", float: "Float", int: "Int"}[type(value)],
                       "default_value": value, "min_value": ui.get("min"), "max_value": ui.get("max"),
                       "description": ui.get("description", ""), "hidden": False, "source": "CustomProperty"})
    used = set()
    for item in inputs:
        base = item["rust_ident"]
        index = 2
        while item["rust_ident"] in used:
            item["rust_ident"] = f"{base}_{index}"
            index += 1
        used.add(item["rust_ident"])

    targets = {}
    for item in modifier.node_group.interface.items_tree:
        if item.item_type != "SOCKET" or item.in_out != "INPUT" or item.socket_type == "NodeSocketGeometry":
            continue
        prop = graphs.modifier_property(modifier, item)
        if prop is not None:
            targets[prop.path_from_id("value")] = item
        targets[modifier.path_from_id() + "[" + json.dumps(item.identifier) + "]"] = item
    return inputs, targets


def collect_references(geo_trees, root, modifier):
    """Find referenced datablocks in node sockets, modifier overrides and material slots."""
    references = {bpy.types.Object: set(), bpy.types.Collection: set(), bpy.types.Material: set()}

    def add(value):
        for kind, group in references.items():
            if isinstance(value, kind):
                group.add(value)
    for tree in geo_trees:
        for node in tree.nodes:
            for socket in node.inputs:
                if socket.enabled and not socket.is_linked:
                    add(getattr(socket, "default_value", None))
        for item in tree.interface.items_tree:
            if item.item_type == "SOCKET" and item.in_out == "INPUT":
                prop = graphs.modifier_property(modifier, item) if tree == modifier.node_group else None
                add(getattr(prop, "value", getattr(item, "default_value", None)))
    for obj in [root, *references[bpy.types.Object]]:
        references[bpy.types.Material].update(slot.material for slot in obj.material_slots if slot.material)
    collection_excluded = references[bpy.types.Material].copy()
    for collection in references[bpy.types.Collection]:
        for obj in collection.all_objects:
            references[bpy.types.Material].update(slot.material for slot in obj.material_slots if slot.material)
    return (*references.values(), collection_excluded)


def image_slot(node, image, out_dir, image_paths, export_pack):
    """Describe an authored image binding and write each unique image once."""
    if image.source not in {"FILE", "GENERATED"}:
        raise ValueError(f"{node.id_data.name}.{node.name}: unsupported image source {image.source}")
    if image not in image_paths:
        path = f"textures/{len(image_paths)}_{graphs.rust_ident(image.name)}.png"
        image_paths[image] = path
        if export_pack:
            output = out_dir / path
            output.parent.mkdir(exist_ok=True, parents=True)
            # Blender's Image.copy() does not copy unsaved pixel changes from generated images.
            # Save the original buffer as a copy, preserving its filepath and source settings.
            original_format = image.file_format
            try:
                image.file_format = "PNG"
                image.save(filepath=str(output), save_copy=True)
            finally:
                image.file_format = original_format
    wrap_modes = {"REPEAT": "Periodic", "EXTEND": "Clamp", "MIRROR": "Mirror"}
    if node.extension not in wrap_modes:
        raise ValueError(f"{node.id_data.name}.{node.name}: unsupported texture extension {node.extension}")
    return {"node_name": node.name, "image_name": image.name, "relative_path": image_paths[image],
            "is_srgb": image.colorspace_settings.name == "sRGB", "wrap": wrap_modes[node.extension]}


def material_record(mat, root, targets, out_dir, export_pack, shader_groups, image_paths):
    """Capture a material graph and its nested groups and external texture bindings."""
    tree = mat.node_tree
    raw, textures = None, []
    if tree:
        for subtree in graphs.walk_trees(tree):
            record = graphs.shader_tree(subtree, root, targets)
            # A node name is unique only within its tree. Qualify texture nodes so
            # material slots remain unambiguous when different groups use default names.
            rename = {}
            for node in subtree.nodes:
                if node.bl_idname == "ShaderNodeTexImage" and node.image:
                    slot = image_slot(node, node.image, out_dir, image_paths, export_pack)
                    rename[node.name] = f"{subtree.name}::{node.name}"
                    slot["node_name"] = rename[node.name]
                    textures.append(slot)
            for node in record["nodes"]:
                node["name"] = rename.get(node["name"], node["name"])
            for link in record["links"]:
                for key in ("from_node", "to_node"):
                    link[key] = rename.get(link[key], link[key])
            if subtree == tree:
                raw = record
            else:
                shader_groups[subtree.name] = record
    if not tree:
        raise ValueError(f"{mat.name}: a node-based surface material is required")
    alpha_mode = "Blend" if getattr(mat, "surface_render_method", None) == "BLENDED" else "Opaque"
    return {"name": mat.name, "double_sided": not mat.use_backface_culling,
            "alpha_mode": alpha_mode, "textures": textures, "raw_blender_tree": raw,
            "openpbr": None, "expressions": None}


def collection_record(col, root, targets, material_index, mesh_ids, blobs, export_pack, ao_bakes, baked_materials):
    """Build instance entries and pack the material primitives they reference."""
    entries = []
    # Blender's Collection Info sorts child objects and child collections together by name.
    children = sorted([*col.children, *col.objects], key=lambda item: item.name)
    for entry_index, entry in enumerate(children):
        entry_is_collection = isinstance(entry, bpy.types.Collection)
        objects = sorted(entry.all_objects, key=lambda o: o.name) if entry_is_collection else [entry]
        parts = []
        for obj in objects:
            if obj.type != "MESH":
                raise ValueError(f"{col.name}.{obj.name}: unsupported collection object type {obj.type}")
            if any(m.show_viewport for m in obj.modifiers):
                raise ValueError(f"{col.name}.{obj.name}: mesh prototypes with modifiers are unsupported")
            source = obj.data
            transform = obj.matrix_world
            if entry_is_collection:
                transform = Matrix.Translation(-entry.instance_offset) @ transform
            loc, rot, scale = transform.decompose()
            transforms, _ = drivers.object_drivers(obj, root, targets)
            morphs = drivers.morph_drivers(source.shape_keys, root, targets)
            for slot in sorted({p.material_index for p in source.polygons} or {0}):
                mat = obj.material_slots[slot].material if slot < len(obj.material_slots) else None
                ao_bake = ao_bakes.get(mat)
                key = (source, slot, ao_bake)
                if key not in mesh_ids:
                    mesh_ids[key] = len(mesh_ids)
                    if export_pack:
                        blobs.append(mesh.packed_mesh(mesh_ids[key], source, slot, ao_bake))
                if ao_bake is not None and export_pack and source.polygons:
                    baked_materials.add(mat)
                parts.append({"name": obj.name, "mesh_id": mesh_ids[key], "material_index": material_index.get(mat, 0),
                              "local_translation": list(loc), "local_rotation_euler": list(rot.to_euler("XYZ")),
                              "local_scale": list(scale), "transform_drivers": transforms, "shape_key_drivers": morphs})
        entries.append({"index": entry_index, "name": entry.name, "parts": parts})
    return {"collection_name": col.name, "entries": entries,
            "binary_pack_file": "prototypes.pack" if export_pack and any(e["parts"] for e in entries) else None}


def extract_project(root_obj, out_json_path, export_pack=True):
    """Write the selected modifier and its referenced geometry and materials as a schema 2 project."""
    out_json_path = Path(out_json_path).resolve()
    out_dir = out_json_path.parent
    out_dir.mkdir(parents=True, exist_ok=True)
    modifier = get_modifier(root_obj)
    root_tree = modifier.node_group
    trees = list(graphs.walk_trees(root_tree))
    inputs, targets = interface(root_obj, modifier)
    geo_trees = {}
    for tree in trees:
        if drivers.all_drivers(tree):
            raise ValueError(f"{tree.name}: geometry-node socket drivers are unsupported; expose a modifier input")
        record = graphs.tree_record(tree)
        record["interface_inputs"] = graphs.tree_inputs(tree)
        geo_trees[tree.name] = record

    objects, collections, material_set, collection_excluded = collect_references(trees, root_obj, modifier)
    # Material index zero is the default for generated primitives. Give the
    # object's first material slot that index when one is assigned.
    materials = sorted(material_set, key=lambda m: m.name)
    first = root_obj.material_slots[0].material if root_obj.material_slots else None
    if first in materials:
        materials.remove(first)
        materials.insert(0, first)
    material_index = {mat: idx for idx, mat in enumerate(materials)}
    shader_groups, image_paths = {}, {}
    material_records = [material_record(mat, root_obj, targets, out_dir, export_pack, shader_groups, image_paths)
                        for mat in materials]

    def read_mesh(obj):
        slots = [material_index.get(s.material, 0) for s in obj.material_slots]
        return mesh.geometry_mesh(obj.data, slots)

    curves, meshes = {}, {}
    for obj in sorted(objects, key=lambda o: o.name):
        if obj.type == "CURVE":
            curves[obj.name] = mesh.curve_object(obj)
        elif obj.type == "MESH":
            meshes[obj.name] = read_mesh(obj)
        else:
            raise ValueError(f"{obj.name}: unsupported Object Info target type {obj.type}")

    mesh_ids, blobs = {}, []
    ao_bakes = {mat: occlusion.material_bake(mat) for mat in material_set - collection_excluded}
    baked_materials = set()
    collection_records = {
        col.name: collection_record(col, root_obj, targets, material_index, mesh_ids, blobs, export_pack,
                                    ao_bakes, baked_materials)
        for col in sorted(collections, key=lambda c: c.name)
    }
    for mat in baked_materials:
        for node in material_records[material_index[mat]]["raw_blender_tree"]["nodes"]:
            if node["bl_idname"] == "ShaderNodeAmbientOcclusion":
                node["properties"]["bbn_baked_ao"] = True
    if blobs:
        with (out_dir / "prototypes.pack").open("wb") as stream:
            stream.write(b"BBNDPK02" + struct.pack("<I", len(blobs)))
            for blob in blobs:
                stream.write(blob)
    transforms, modifier_drivers = drivers.object_drivers(root_obj, root_obj, targets)
    project = {
        "schema_version": 2, "asset_name": root_obj.name, "blender_version": bpy.app.version_string,
        "inputs": inputs, "root_geo_tree": root_tree.name, "geo_trees": geo_trees,
        "shader_groups": shader_groups, "materials": material_records,
        "input_mesh": read_mesh(root_obj) if root_obj.type == "MESH" else None,
        "referenced_curves": curves, "referenced_meshes": meshes,
        "collections": collection_records, "root_drivers": transforms, "modifier_drivers": modifier_drivers,
    }
    out_json_path.write_text(json.dumps(project, indent=2, allow_nan=False), encoding="utf-8")
    return project
