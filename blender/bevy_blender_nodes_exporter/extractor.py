"""Export a Geometry Nodes modifier, referenced datablocks and shader graphs to schema 4 IR."""

import copy
import json
from pathlib import Path
import struct

import bpy

from . import drivers, fonts, graphs, mesh, occlusion, volumes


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
        repeated = sorted({i["name"] for i in inputs if sum(j["name"] == i["name"] for j in inputs) > 1})
        raise ValueError(f"{modifier.node_group.name}: exposed input names must be distinct; "
                         f"rename the repeated inputs {', '.join(map(repr, repeated))}")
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


def output_attributes(modifier):
    """List the modifier's output attributes: root group output fields stored by name.

    Blender 5.x keeps each name in `modifier.properties.outputs.<identifier>.attribute_name`;
    older files use the `<identifier>_attribute_name` ID property.
    """
    outputs = getattr(getattr(modifier, "properties", None), "outputs", None)
    records = []
    for item in modifier.node_group.interface.items_tree:
        if item.item_type != "SOCKET" or item.in_out != "OUTPUT" or item.socket_type == "NodeSocketGeometry":
            continue
        prop = getattr(outputs, item.identifier, None)
        if prop is not None:
            name = getattr(prop, "attribute_name", "")
        else:
            try:
                name = modifier.get(f"{item.identifier}_attribute_name", "")
            except TypeError:
                name = ""
        if name and item.attribute_domain not in {"POINT", "EDGE", "FACE", "CORNER", "CURVE", "INSTANCE"}:
            raise ValueError(f"{modifier.name}: output attribute `{name}` on the "
                             f"{item.attribute_domain} domain is unsupported")
        if name:
            records.append({"identifier": item.identifier, "attribute_name": name,
                            "domain": item.attribute_domain.title(), "socket_type": item.socket_type})
    return records


def realization_needs_sources(node):
    """Check whether realization may open a packed child's polygon data.

    An unpicked Instance on Points adds a level even for an empty prototype.
    Peeling just that level needs the normal pack and no extra source geometry.
    Unknown depths and intervening groups conservatively retain the source.
    """
    selection = node.inputs.get("Selection")
    geometry = node.inputs["Geometry"]
    if not geometry.is_linked or (selection and not selection.is_linked and not selection.default_value):
        return False
    all_levels = node.inputs.get("Realize All")
    depth = node.inputs.get("Depth")
    if not all_levels or all_levels.is_linked or all_levels.default_value or not depth or depth.is_linked:
        return True
    if depth.default_value <= 0:
        return False
    if depth.default_value == 1:
        source = geometry.links[0].from_node
        if source.bl_idname == "GeometryNodeInstanceOnPoints":
            pick = source.inputs["Pick Instance"]
            if not pick.is_linked and not pick.default_value:
                return False
        if source.bl_idname == "GeometryNodeCollectionInfo":
            separate = source.inputs["Separate Children"]
            if not separate.is_linked and not separate.default_value:
                return False
    return True


def needs_collection_sources(root, modifier=None):
    """Find collections whose indexed meshes are needed by reachable geometry edits.

    Walk back from the active output. An edit starts a second walk confined to
    geometry links, then to collection sockets at Collection Info. The call path
    distinguishes separate invocations of a shared group, so duplicating the
    placement points never pulls in the instances placed on those points.
    """
    sources, seen, pending = set(), set(), []

    def follow(socket, calls, kind):
        if not socket.enabled:
            return
        if not socket.is_linked:
            if kind == "COLLECTION":
                value = getattr(socket, "default_value", None)
                if isinstance(value, bpy.types.Collection):
                    sources.add(value)
            return
        for link in socket.links:
            if link.is_valid and not link.is_muted and link.from_socket.enabled:
                pending.append((link.from_socket, calls, kind))

    def follow_output(tree, calls, kind, identifier=None):
        for node in tree.nodes:
            if node.type == "GROUP_OUTPUT" and node.is_active_output:
                for socket in node.inputs:
                    if identifier is None or socket.identifier == identifier:
                        follow(socket, calls, kind)

    follow_output(root, (), None)
    while pending:
        source, calls, kind = pending.pop()
        key = (source, calls, kind)
        if key in seen:
            continue
        seen.add(key)
        node = source.node
        if node.type == "GROUP" and node.node_tree:
            follow_output(node.node_tree, (*calls, node), kind, source.identifier)
            continue
        if node.type == "GROUP_INPUT":
            if calls:
                for socket in calls[-1].inputs:
                    if socket.identifier == source.identifier:
                        follow(socket, calls[:-1], kind)
            elif kind == "COLLECTION":
                for item in root.interface.items_tree:
                    if item.item_type == "SOCKET" and item.identifier == source.identifier:
                        value = graphs.interface_value(item, modifier)
                        if isinstance(value, bpy.types.Collection):
                            sources.add(value)
            continue
        op = node.bl_idname
        if kind is None:
            if op == "GeometryNodeRealizeInstances" and realization_needs_sources(node):
                follow(node.inputs["Geometry"], calls, "GEOMETRY")
            elif op == "GeometryNodeMeshToPoints":
                follow(node.inputs["Mesh"], calls, "GEOMETRY")
            elif op in {"GeometryNodeSortElements", "GeometryNodeDuplicateElements"} and node.domain != "INSTANCE":
                follow(node.inputs["Geometry"], calls, "GEOMETRY")
        elif kind == "GEOMETRY" and op == "GeometryNodeCollectionInfo":
            follow(node.inputs["Collection"], calls, "COLLECTION")
            continue
        elif kind == "GEOMETRY" and op == "GeometryNodeSeparateComponents" and source.identifier != "Instances":
            continue
        elif kind == "COLLECTION" and op == "GeometryNodeInputCollection" and node.collection:
            sources.add(node.collection)
        for socket in node.inputs:
            if kind is None or socket.type == kind or node.type == "REROUTE":
                follow(socket, calls, kind)
    return sources


def collect_references(geo_trees, root, modifier, object_modifiers=()):
    """Find referenced datablocks in node sockets, modifier overrides and material slots."""
    references = {bpy.types.Object: set(), bpy.types.Collection: set(), bpy.types.Material: set()}

    def add(value):
        for kind, group in references.items():
            if isinstance(value, kind):
                group.add(value)
    for tree in geo_trees:
        for node in tree.nodes:
            if node.bl_idname == "GeometryNodeInputCollection":
                add(node.collection)
            if node.bl_idname == "GeometryNodeInputObject":
                add(node.object)
            for socket in node.inputs:
                if socket.enabled and not socket.is_linked:
                    add(getattr(socket, "default_value", None))
        for item in tree.interface.items_tree:
            if (item.item_type == "SOCKET" and item.in_out == "INPUT"
                    and item.socket_type in {"NodeSocketObject", "NodeSocketCollection", "NodeSocketMaterial"}):
                add(graphs.interface_value(item, tree_modifier(tree, modifier, object_modifiers)))
    references[bpy.types.Material].update(slot.material for slot in root.material_slots if slot.material)
    for obj in references[bpy.types.Object]:
        references[bpy.types.Material].update(mat for mat in slot_materials(obj) if mat)
    collection_excluded = references[bpy.types.Material].copy()
    object_targets = references[bpy.types.Object].copy()
    if references[bpy.types.Collection]:
        # A render pack splits vertices at corners and material boundaries.
        # Editing or realizing a child needs original indexing and hierarchy.
        collections = references[bpy.types.Collection]
        for collection in needs_collection_sources(modifier.node_group, modifier):
            collections.update(collection.children_recursive)
            references[bpy.types.Object].update(collection.all_objects)
    if uses_collection_children(geo_trees):
        # Collection Children can pass any descendant collection to Collection Info, and its
        # mesh or curve objects to Object Info.
        for collection in list(references[bpy.types.Collection]):
            references[bpy.types.Collection].update(collection.children_recursive)
            targets = {o for o in collection.all_objects if o.type in {"MESH", "CURVE"}}
            references[bpy.types.Object].update(targets)
            object_targets.update(targets)
    for collection in references[bpy.types.Collection]:
        for obj in collection.all_objects:
            references[bpy.types.Material].update(mat for mat in slot_materials(obj) if mat)
    return (*references.values(), collection_excluded, object_targets)


def uses_collection_children(geo_trees):
    """Whether a tree in `geo_trees` has a Collection Children node."""
    return any(n.bl_idname == "GeometryNodeCollectionChildren" for t in geo_trees for n in t.nodes)


def collection_children(geo_trees, collections):
    """Direct child collections and objects of `collections`, in Blender's order."""
    if not uses_collection_children(geo_trees):
        return {}
    return {col.name: {"collections": [c.name for c in col.children], "objects": [o.name for o in col.objects]}
            for col in sorted(collections, key=lambda c: c.name)}


def tree_modifier(tree, modifier, object_modifiers):
    """The modifier whose input values `tree`'s interface takes, if `tree` is a modifier's tree."""
    return next((m for m in (modifier, *object_modifiers) if m.node_group == tree), None)


def object_modifier(obj):
    """The Geometry Nodes modifier Object Info evaluates on curve object `obj`, or None.

    Object Info reads an object's evaluated geometry. A mesh target is evaluated through its
    modifiers at export (`object_mesh`), but a curve target is exported as splines, so one
    enabled Geometry Nodes modifier on it is compiled into the reading tree; other modifiers, or driven modifier inputs, are rejected.
    A modifier without a node group passes its geometry through.
    """
    enabled = [m for m in obj.modifiers if m.show_viewport]
    if not enabled:
        return None
    if len(enabled) != 1 or enabled[0].type != "NODES":
        kinds = ", ".join(m.type for m in enabled)
        raise ValueError(f"{obj.name}: Object Info targets support one enabled Geometry Nodes modifier, found {kinds}")
    found = enabled[0]
    anim = obj.animation_data
    if anim and any(d.data_path.startswith(found.path_from_id()) for d in anim.drivers):
        raise ValueError(f"{obj.name}: drivers on an Object Info target's modifier are unsupported")
    return found if found.node_group else None


def with_object_modifiers(trees, root_obj, modifier):
    """Add the modifier trees of referenced curve objects until no new referenced object appears."""
    object_modifiers = {}
    while True:
        refs = collect_references(trees, root_obj, modifier, tuple(object_modifiers.values()))
        added = False
        for obj in sorted(refs[4], key=lambda o: o.name):
            if obj.name in object_modifiers or obj.type != "CURVE":
                continue
            found = object_modifier(obj)
            if found is None:
                continue
            object_modifiers[obj.name] = found
            trees.extend(t for t in graphs.walk_trees(found.node_group) if t not in trees)
            added = True
        if not added:
            return refs, object_modifiers


def collect_geo_images(geo_trees, modifier, object_modifiers=()):
    """Find images read by geometry nodes: socket and node values, and Image modifier inputs."""
    images = set()

    def add(value):
        if isinstance(value, bpy.types.Image):
            images.add(value)
    for tree in geo_trees:
        for node in tree.nodes:
            if node.bl_idname == "GeometryNodeInputImage":
                add(node.image)
            for socket in node.inputs:
                if socket.enabled and not socket.is_linked:
                    add(getattr(socket, "default_value", None))
        for item in tree.interface.items_tree:
            if item.item_type == "SOCKET" and item.in_out == "INPUT" and item.socket_type == "NodeSocketImage":
                add(graphs.interface_value(item, tree_modifier(tree, modifier, object_modifiers)))
    return images


def srgb_to_linear(c):
    """Analytic sRGB transfer function (Blender's OCIO sRGB colorspace).

    Blender converts bytes with a faster approximation that differs by up to 2.5e-5."""
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def geo_image_record(image):
    """Blender's float buffer for an image, as `IMB_float_from_byte` builds it for byte images."""
    if image.source not in {"FILE", "GENERATED"}:
        raise ValueError(f"{image.name}: unsupported geometry image source {image.source}")
    width, height = image.size[:]
    pixels = list(image.pixels[:])
    if width * height * 4 != len(pixels):
        raise ValueError(f"{image.name}: image pixels could not be read")
    colorspace = image.colorspace_settings
    is_data = colorspace.is_data
    alpha_mode = "CHANNEL_PACKED" if is_data else image.alpha_mode
    if not image.is_float:
        if not is_data:
            if colorspace.name != "sRGB":
                raise ValueError(f"{image.name}: unsupported byte image color space {colorspace.name}")
            for i in range(0, len(pixels), 4):
                pixels[i:i + 3] = [srgb_to_linear(c) for c in pixels[i:i + 3]]
        # `IMB_float_from_byte` premultiplies whatever the alpha mode and color space; the node
        # applies the alpha mode to the sampled color afterwards.
        for i in range(0, len(pixels), 4):
            a = pixels[i + 3]
            pixels[i:i + 3] = [c * a for c in pixels[i:i + 3]]
    return {"width": width, "height": height, "pixels": pixels, "alpha_mode": alpha_mode,
            "has_alpha": image.depth in {32, 128}, "frame_count": 1, "fps": 0.0}


def object_relative_transforms(root, objects, trees):
    """Capture full source-to-host matrices without changing shared original-space geometry."""
    if not any(n.bl_idname == "GeometryNodeObjectInfo" and n.transform_space == "RELATIVE"
               for t in trees for n in t.nodes):
        return {}
    try:
        world_to_host = root.matrix_world.inverted()
    except ValueError as error:
        raise ValueError(f"{root.name} has a singular transform for relative Object Info") from error
    result = {}
    for obj in sorted(objects, key=lambda o: o.name):
        transform = world_to_host @ obj.matrix_world
        result[obj.name] = [value for column in transform.col for value in column]
    return result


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


# Material index zero when the object has no first material: Blender's default
# surface, which renders both sides. Its empty name is the name of no material.
NO_MATERIAL = {"name": "", "double_sided": True, "alpha_mode": "Opaque", "textures": [],
               "raw_blender_tree": None, "openpbr": None, "expressions": None}


def no_material_record(records, first_index):
    """The unnamed "no material" entry: the object's first material's surface, or the default."""
    if first_index is None:
        return dict(NO_MATERIAL)
    return {**copy.deepcopy(records[first_index]), "name": ""}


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
            "alpha_mode": alpha_mode, "displacement_method": displacement_method(mat),
            "textures": textures, "raw_blender_tree": raw, "openpbr": None, "expressions": None}


def displacement_method(mat):
    """`Material.displacement_method`: BUMP, DISPLACEMENT or BOTH."""
    method = getattr(mat, "displacement_method", None)
    if method is None:  # Before Blender 4.1 the setting lived in the Cycles add-on.
        method = getattr(getattr(mat, "cycles", None), "displacement_method", "BUMP")
    return method


# Meshes evaluated through an object's modifiers for this export, removed afterwards.
_EVALUATED_MESHES = {}


def has_modifiers(obj):
    """Whether the viewport evaluates any modifier on the object."""
    return any(m.show_viewport for m in obj.modifiers)


def object_mesh(obj):
    """Return the mesh Blender's nodes read from an object: evaluated through its modifiers."""
    if not has_modifiers(obj):
        return obj.data
    if obj.name not in _EVALUATED_MESHES:
        depsgraph = bpy.context.evaluated_depsgraph_get()
        _EVALUATED_MESHES[obj.name] = bpy.data.meshes.new_from_object(
            obj.evaluated_get(depsgraph), preserve_all_data_layers=True, depsgraph=depsgraph)
    return _EVALUATED_MESHES[obj.name]


def slot_materials(obj):
    """The material of each slot of an object; None is an empty slot.

    Modifiers can change the slots of the mesh or curves that nodes read. A material linked to the
    object itself still covers the one in its data.
    """
    if obj.type == "MESH":
        data = object_mesh(obj)
    elif obj.type == "CURVES":
        geometry = evaluated_geometry(obj)
        data = geometry.mesh or geometry.curves or obj.data
    else:
        data = obj.data
    materials = [mat.original if mat else None for mat in getattr(data, "materials", [])]
    for i, slot in enumerate(obj.material_slots):
        if slot.link == "OBJECT" and i < len(materials):
            materials[i] = slot.material
    return materials


def evaluated_geometry(obj):
    """The geometry of an object after its modifiers."""
    return obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).evaluated_geometry()


def release_evaluated_meshes():
    """Remove the temporary evaluated meshes created by `object_mesh`."""
    for evaluated in _EVALUATED_MESHES.values():
        bpy.data.meshes.remove(evaluated)
    _EVALUATED_MESHES.clear()


def collection_record(col, root, targets, material_index, mesh_ids, blobs, export_pack, ao_bakes, baked_materials):
    """Build instance entries and pack the material primitives they reference."""
    entries = []
    # Packed parts flatten one collection level. For a nested collection the
    # child origin (child - parent) and its local part (world - child) sum
    # to world - parent, just like an object linked directly to the parent.
    offset = col.instance_offset
    # Blender's Collection Info sorts child objects and child collections together by name.
    children = sorted([*col.children, *col.objects], key=lambda item: item.name)
    for entry_index, entry in enumerate(children):
        entry_is_collection = isinstance(entry, bpy.types.Collection)
        objects = sorted(entry.all_objects, key=lambda o: o.name) if entry_is_collection else [entry]
        parts = []
        for obj in objects:
            if obj.type != "MESH":
                raise ValueError(f"{col.name}.{obj.name}: unsupported collection object type {obj.type}")
            if has_modifiers(obj) and drivers.morph_drivers(obj.data.shape_keys, root, targets):
                # Shape keys apply before modifiers, so the evaluated mesh cannot carry them.
                raise ValueError(f"{col.name}.{obj.name}: driven shape keys on a prototype with modifiers "
                                 "are unsupported")
            source, slots = object_mesh(obj), slot_materials(obj)
            loc, rot, scale = obj.matrix_world.decompose()
            loc -= offset
            transforms, _ = drivers.object_drivers(obj, root, targets)
            # Location drivers replace individual coordinates at runtime.
            # Keep their results in the same space as the undriven axes.
            for driver in transforms:
                if driver["channel"] == "Location" and (delta := offset[driver["axis"]]):
                    driver["expr"] = f"({driver['expr']}) - ({delta!r})"
            morphs = drivers.morph_drivers(source.shape_keys, root, targets)
            for slot in sorted({p.material_index for p in source.polygons} or {0}):
                # A face past the last slot shows the last material, as in Blender's renderers.
                mat = slots[min(slot, len(slots) - 1)] if slots else None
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
        # A local instance edit rotates or scales a separated child around
        # its own origin. Direct objects can move via drivers after export.
        pivot = {"Collection": list(entry.instance_offset - offset)} if entry_is_collection else "Object"
        entries.append({"index": entry_index, "name": entry.name, "pivot": pivot, "parts": parts})
    return {"collection_name": col.name, "entries": entries,
            "binary_pack_file": "prototypes.pack" if export_pack and any(e["parts"] for e in entries) else None}


def curves_target(obj, read_mesh, read_slots):
    """Export what Object Info reads from a `CURVES` object: its geometry after its modifiers.

    Returns `("curves", record)` or `("mesh", record)`, for a modifier stack that outputs a mesh.
    Geometry with more than one component, or with point clouds, volumes, Grease Pencil or
    instances, raises an error.
    """
    geometry = evaluated_geometry(obj)
    others = {"point cloud": geometry.pointcloud, "volume": geometry.volume,
              "Grease Pencil": geometry.grease_pencil, "instances": geometry.instances_pointcloud()}
    present = [name for name, part in others.items() if part is not None]
    if geometry.mesh is not None and geometry.curves is not None:
        present.append("a mesh and curves")
    if present:
        raise ValueError(f"{obj.name}: Object Info on a CURVES object whose geometry holds "
                         f"{', '.join(present)} is unsupported")
    if geometry.mesh is not None:
        return "mesh", read_mesh(obj, geometry.mesh)
    if geometry.curves is None:
        return "curves", {"name": obj.name, "splines": [], "attributes": []}
    return "curves", {**mesh.curves_geometry(obj.name, geometry.curves), "material_slots": read_slots(obj)}


def extract_project(root_obj, out_json_path, export_pack=True, bake_ao=True):
    """Write the selected modifier and its referenced geometry and materials as a schema 4 project.

    Without `bake_ao`, materials that use ambient occlusion are exported as unoccluded. The bake is
    often the longest step.
    """
    try:
        return write_project(root_obj, out_json_path, export_pack, bake_ao)
    finally:
        release_evaluated_meshes()


def write_project(root_obj, out_json_path, export_pack, bake_ao):
    """Export the project; see `extract_project`."""
    out_json_path = Path(out_json_path).resolve()
    out_dir = out_json_path.parent
    out_dir.mkdir(parents=True, exist_ok=True)
    modifier = get_modifier(root_obj)
    root_tree = modifier.node_group
    trees = list(graphs.walk_trees(root_tree))
    inputs, targets = interface(root_obj, modifier)
    references, object_modifiers = with_object_modifiers(trees, root_obj, modifier)
    geo_trees = {}
    for tree in trees:
        if drivers.all_drivers(tree):
            raise ValueError(f"{tree.name}: geometry-node socket drivers are unsupported; expose a modifier input")
        record = graphs.tree_record(tree)
        if tree == root_tree:
            graphs.bind_attribute_inputs(record, tree, modifier)
        record["interface_inputs"] = graphs.tree_inputs(tree)
        geo_trees[tree.name] = record

    objects, collections, material_set, collection_excluded, object_targets = references
    # Blender keeps materials per mesh, and a generated mesh has none: joined with a mesh
    # that has materials, its faces take an empty slot. Index zero is that "no material"
    # entry, the default for generated geometry, so it stays apart from every real
    # material. It renders as the object's first material, or Blender's default surface.
    materials = sorted(material_set, key=lambda m: m.name)
    first = root_obj.material_slots[0].material if root_obj.material_slots else None
    if materials:
        materials.insert(0, None)
    material_index = {mat: idx for idx, mat in enumerate(materials) if mat is not None}
    shader_groups, image_paths = {}, {}
    material_records = [material_record(mat, root_obj, targets, out_dir, export_pack, shader_groups, image_paths)
                        if mat is not None else None for mat in materials]

    def read_slots(obj):
        return [material_index.get(mat, 0) for mat in slot_materials(obj)]

    def read_mesh(obj, source):
        return mesh.geometry_mesh(source, read_slots(obj), [vg.name for vg in obj.vertex_groups])

    curves, meshes = {}, {}
    for obj in sorted(objects, key=lambda o: o.name):
        if obj.type == "CURVE":
            curves[obj.name] = {**mesh.curve_object(obj), "material_slots": read_slots(obj)}
        elif obj.type == "MESH":
            meshes[obj.name] = read_mesh(obj, object_mesh(obj))
        elif obj.type == "CURVES" and obj in object_targets:
            kind, record = curves_target(obj, read_mesh, read_slots)
            (curves if kind == "curves" else meshes)[obj.name] = record
        elif obj.type == "EMPTY" and obj in object_targets:
            # Object Info reads only the transform of a plain empty. Geometry produced by its
            # own modifiers, or an instanced collection, is not exported.
            if has_modifiers(obj) or obj.instance_type != "NONE":
                raise ValueError(f"{obj.name}: Object Info on an empty with modifiers or instancing "
                                 "is unsupported")
        else:
            raise ValueError(f"{obj.name}: unsupported Object Info target type {obj.type}")

    mesh_ids, blobs = {}, []
    ao_bakes = {mat: occlusion.material_bake(mat) for mat in material_set - collection_excluded} if bake_ao else {}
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
    if not bake_ao:
        # The compiler rejects occlusion without a bake unless it was left out on purpose.
        shader_trees = [record["raw_blender_tree"] for record in material_records if record is not None]
        for tree in [*shader_trees, *shader_groups.values()]:
            for node in tree["nodes"]:
                if node["bl_idname"] == "ShaderNodeAmbientOcclusion":
                    node["properties"]["bbn_omitted_ao"] = True
    if materials:
        material_records[0] = no_material_record(material_records, material_index.get(first))
    if blobs:
        with (out_dir / "prototypes.pack").open("wb") as stream:
            stream.write(b"BBNDPK02" + struct.pack("<I", len(blobs)))
            for blob in blobs:
                stream.write(blob)
    transforms, modifier_drivers = drivers.object_drivers(root_obj, root_obj, targets)
    input_mesh = None
    if root_obj.type == "MESH":
        # The modifier's input is the original mesh; other enabled modifiers are rejected.
        slots = [material_index.get(slot.material, 0) for slot in root_obj.material_slots]
        input_mesh = mesh.geometry_mesh(root_obj.data, slots, [vg.name for vg in root_obj.vertex_groups])
    project = {
        "schema_version": 4, "asset_name": root_obj.name, "blender_version": bpy.app.version_string,
        "scene_frame": bpy.context.scene.frame_current_final,
        "inputs": inputs, "root_geo_tree": root_tree.name, "geo_trees": geo_trees,
        "shader_groups": shader_groups, "materials": material_records,
        "input_mesh": input_mesh,
        "referenced_curves": curves, "referenced_meshes": meshes,
        "referenced_modifiers": {name: {"tree": m.node_group.name, "inputs": graphs.tree_inputs(m.node_group, m)}
                                 for name, m in sorted(object_modifiers.items())},
        "object_relative_transforms": object_relative_transforms(root_obj, object_targets, trees),
        "object_world_transforms": {
            obj.name: [value for column in obj.matrix_world.col for value in column]
            for obj in sorted(object_targets, key=lambda o: o.name) if obj.type in {"MESH", "CURVE", "CURVES", "EMPTY"}
        },
        "collections": collection_records, "collection_children": collection_children(trees, collections),
        "root_drivers": transforms, "modifier_drivers": modifier_drivers,
        "output_attributes": output_attributes(modifier),
        "geo_images": {im.name: geo_image_record(im)
                       for im in sorted(collect_geo_images(trees, modifier, tuple(object_modifiers.values())), key=lambda im: im.name)},
        "fonts": fonts.export_fonts(trees, geo_trees, inputs),
        "volume_files": volumes.export_volume_files(trees),
    }
    out_json_path.write_text(json.dumps(project, indent=2, allow_nan=False), encoding="utf-8")
    return project
