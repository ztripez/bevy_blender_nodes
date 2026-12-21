"""Export a Geometry Nodes modifier, referenced datablocks and shader graphs to schema 2 IR."""

import json
from pathlib import Path
import struct

import bpy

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


def collect_references(geo_trees, root, modifier):
    """Find referenced datablocks in node sockets, modifier overrides and material slots."""
    references = {
        bpy.types.Object: set(),
        bpy.types.Collection: set(),
        bpy.types.Material: set(),
        bpy.types.Image: set(),
    }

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
            if node.bl_idname == "GeometryNodeInputImage":
                add(getattr(node, "image", None))
            if node.bl_idname == "GeometryNodeInputMaterial":
                add(getattr(node, "material", None))
            if node.bl_idname == "GeometryNodeInputActiveCamera":
                add(bpy.context.scene.camera)
            for socket in node.inputs:
                if socket.enabled and not socket.is_linked:
                    add(getattr(socket, "default_value", None))
        for item in tree.interface.items_tree:
            if (item.item_type == "SOCKET" and item.in_out == "INPUT"
                    and item.socket_type in {
                        "NodeSocketObject", "NodeSocketCollection",
                        "NodeSocketMaterial", "NodeSocketImage",
                    }):
                add(graphs.interface_value(item, modifier if tree == modifier.node_group else None))
    for obj in [root, *references[bpy.types.Object]]:
        references[bpy.types.Material].update(slot.material for slot in obj.material_slots if slot.material)
    collection_excluded = references[bpy.types.Material].copy()
    object_targets = references[bpy.types.Object].copy()
    if references[bpy.types.Collection]:
        # A render pack splits vertices at corners and material boundaries.
        # Editing or realizing a child needs original indexing and hierarchy.
        collections = references[bpy.types.Collection]
        for collection in needs_collection_sources(modifier.node_group, modifier):
            collections.update(collection.children_recursive)
            references[bpy.types.Object].update(collection.all_objects)
        if any(n.bl_idname == "GeometryNodeCollectionChildren" for t in geo_trees for n in t.nodes):
            for col in list(collections):
                collections.update(col.children_recursive)
    for collection in references[bpy.types.Collection]:
        for obj in collection.all_objects:
            references[bpy.types.Material].update(slot.material for slot in obj.material_slots if slot.material)
    return (
        references[bpy.types.Object],
        references[bpy.types.Collection],
        references[bpy.types.Material],
        references[bpy.types.Image],
        collection_excluded,
        object_targets,
    )


def object_relative_transforms(root, objects, trees):
    """Capture full source-to-host matrices without changing shared original-space geometry."""
    needs_relative = any(
        n.bl_idname in ("GeometryNodeObjectInfo", "GeometryNodeBoneInfo")
        and getattr(n, "transform_space", "ORIGINAL") == "RELATIVE"
        for t in trees for n in t.nodes
    )
    if not needs_relative:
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


def object_world_transforms(objects):
    """Capture world matrices (`object_to_world`) for referenced objects."""
    return {
        obj.name: [value for column in obj.matrix_world.col for value in column]
        for obj in sorted(objects, key=lambda o: o.name)
    }


def _srgb_to_linear(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def geo_image_record(image):
    """Export an image's linear float RGBA buffer for GeometryNodeImageTexture / ImageInfo."""
    w, h = int(image.size[0]), int(image.size[1])
    cs = image.colorspace_settings.name
    is_data = cs in {"Non-Color", "Raw", "Linear Rec.709", "Linear"} and cs in {"Non-Color", "Raw"}
    raw = list(image.pixels[:]) if (w > 0 and h > 0) else []
    if not image.is_float and cs == "sRGB" and raw:
        for i in range(0, len(raw), 4):
            raw[i] = _srgb_to_linear(raw[i])
            raw[i + 1] = _srgb_to_linear(raw[i + 1])
            raw[i + 2] = _srgb_to_linear(raw[i + 2])
    return {
        "name": image.name,
        "width": w,
        "height": h,
        "has_alpha": bool(image.channels >= 4 and image.depth in {32, 64, 128}),
        "alpha_mode": str(image.alpha_mode),
        "is_data": is_data,
        "pixels_rgba": [float(v) for v in raw],
    }


def armature_record(obj):
    """Export evaluated pose/rest bone matrices for GeometryNodeBoneInfo."""
    deps = bpy.context.evaluated_depsgraph_get()
    ev = obj.evaluated_get(deps)
    if not ev.pose:
        return {}
    ident = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
    def mat_cols(m):
        return [float(v) for col in m.col for v in col]
    bones = {}
    for pb in ev.pose.bones:
        b = pb.bone
        bones[pb.name] = {
            "pose_mat": mat_cols(pb.matrix),
            "rest_mat": mat_cols(b.matrix_local),
            "parent_pose_mat": mat_cols(pb.parent.matrix) if pb.parent else ident,
            "parent_rest_mat": mat_cols(b.parent.matrix_local) if b.parent else ident,
            "transform_pose": mat_cols(pb.matrix_basis),
            "rest_length": float(b.length),
        }
    return bones


def camera_record(obj):
    """Export evaluated camera projection and lens properties for GeometryNodeCameraInfo."""
    scene = bpy.context.scene
    deps = bpy.context.evaluated_depsgraph_get()
    cam = obj.data
    proj = obj.calc_matrix_camera(
        deps,
        x=scene.render.resolution_x,
        y=scene.render.resolution_y,
        scale_x=scene.render.pixel_aspect_x,
        scale_y=scene.render.pixel_aspect_y,
    )
    res_x = scene.render.resolution_x * scene.render.pixel_aspect_x
    res_y = scene.render.resolution_y * scene.render.pixel_aspect_y
    aspect = res_x / res_y if res_y else 1.0
    fit = cam.sensor_fit
    if fit == "AUTO":
        fit = "HORIZONTAL" if res_x >= res_y else "VERTICAL"
    sensor_size = cam.sensor_height if fit == "VERTICAL" else cam.sensor_width
    sensor = [sensor_size, sensor_size / aspect] if fit == "HORIZONTAL" else [sensor_size * aspect, sensor_size]
    shift = [cam.shift_x, cam.shift_y * aspect] if fit == "HORIZONTAL" else [cam.shift_x / aspect, cam.shift_y]
    focus_dist = float(cam.dof.focus_distance)
    if cam.dof.focus_object is not None:
        focus_dist = float((cam.dof.focus_object.matrix_world.translation - obj.matrix_world.translation).length)
    return {
        "projection_matrix": [float(v) for col in proj.col for v in col],
        "focal_length": float(cam.lens),
        "sensor": [float(sensor[0]), float(sensor[1])],
        "shift": [float(shift[0]), float(shift[1])],
        "clip_start": float(cam.clip_start),
        "clip_end": float(cam.clip_end),
        "focus_distance": focus_dist,
        "is_orthographic": cam.type == "ORTHO",
        "orthographic_scale": float(cam.ortho_scale),
    }


def collect_fonts_and_chars(trees):
    """Collect fonts referenced by StringToCurves/InputFont and extra chars in string literals."""
    fonts = set()
    extra_chars = set()
    needs_fonts = False
    for tree in trees:
        for node in tree.nodes:
            if node.bl_idname == "GeometryNodeStringToCurves":
                needs_fonts = True
                sock = node.inputs.get("Font")
                val = getattr(sock, "default_value", None) if sock else None
                if isinstance(val, bpy.types.VectorFont):
                    fonts.add(val)
            elif node.bl_idname == "GeometryNodeInputFont":
                needs_fonts = True
                val = getattr(node, "font", None)
                if isinstance(val, bpy.types.VectorFont):
                    fonts.add(val)
            if node.bl_idname == "FunctionNodeInputString":
                extra_chars.update(getattr(node, "string", ""))
            for sock in node.inputs:
                val = getattr(sock, "default_value", None)
                if isinstance(val, str):
                    extra_chars.update(val)
    if needs_fonts and not fonts:
        bfont = bpy.data.fonts.get("Bfont Regular")
        if bfont is not None:
            fonts.add(bfont)
    return fonts, extra_chars


def _extract_curves_splines_by_line(curves_data, num_lines):
    """Extract per-line Bezier splines from a realized Curves datablock carrying `_bbn_ch`."""
    ht_map = {0: "FREE", 1: "AUTO", 2: "VECTOR", 3: "ALIGNED"}
    attrs = curves_data.attributes
    n_pts = len(curves_data.points)
    n_crv = len(curves_data.curves)
    if n_crv == 0 or n_pts == 0:
        return {}
    pos = [0.0] * (n_pts * 3)
    hl = [0.0] * (n_pts * 3)
    hr = [0.0] * (n_pts * 3)
    attrs["position"].data.foreach_get("vector", pos)
    if "handle_left" in attrs:
        attrs["handle_left"].data.foreach_get("vector", hl)
    else:
        hl = pos[:]
    if "handle_right" in attrs:
        attrs["handle_right"].data.foreach_get("vector", hr)
    else:
        hr = pos[:]
    htl = [0] * n_pts
    htr = [0] * n_pts
    if "handle_type_left" in attrs:
        attrs["handle_type_left"].data.foreach_get("value", htl)
    if "handle_type_right" in attrs:
        attrs["handle_type_right"].data.foreach_get("value", htr)
    rad = [1.0] * n_pts
    if "radius" in attrs:
        attrs["radius"].data.foreach_get("value", rad)
    tilt = [0.0] * n_pts
    if "tilt" in attrs:
        attrs["tilt"].data.foreach_get("value", tilt)
    cyc = [False] * n_crv
    if "cyclic" in attrs:
        attrs["cyclic"].data.foreach_get("value", cyc)
    res = [12] * n_crv
    if "resolution" in attrs:
        attrs["resolution"].data.foreach_get("value", res)
    ch_line = [0] * n_crv
    if "_bbn_ch" in attrs:
        attrs["_bbn_ch"].data.foreach_get("value", ch_line)
    by_line = {}
    for ci, curve in enumerate(curves_data.curves):
        ln = int(ch_line[ci])
        if ln < 0 or ln >= num_lines:
            continue
        start = curve.first_point_index
        end = start + curve.points_length
        pts = []
        for pi in range(start, end):
            k = pi * 3
            pts.append({
                "co": [pos[k], pos[k + 1], pos[k + 2]],
                "handle_left": [hl[k], hl[k + 1], hl[k + 2]],
                "handle_right": [hr[k], hr[k + 1], hr[k + 2]],
                "handle_left_type": ht_map.get(int(htl[pi]), "FREE"),
                "handle_right_type": ht_map.get(int(htr[pi]), "FREE"),
                "radius": float(rad[pi]),
                "tilt": float(tilt[pi]),
            })
        by_line.setdefault(ln, []).append({
            "spline_type": "BEZIER",
            "resolution_u": int(res[ci]),
            "cyclic": bool(cyc[ci]),
            "points": pts,
        })
    return by_line


def font_atlas_record(font, extra_chars):
    """Extract exact Blender glyph Bezier outlines, advance widths, and metrics for a VectorFont."""
    chars = sorted(
        {chr(c) for c in range(32, 127)}
        | {ch for ch in extra_chars if ord(ch) >= 32}
    )
    hc = bpy.data.hair_curves.new("_bbn_font_probe")
    ob = bpy.data.objects.new("_bbn_font_probe", hc)
    bpy.context.scene.collection.objects.link(ob)
    ng = bpy.data.node_groups.new("_bbn_font_probe_ng", "GeometryNodeTree")
    ng.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    out = ng.nodes.new("NodeGroupOutput")
    stc = ng.nodes.new("GeometryNodeStringToCurves")
    link_direct = ng.links.new(stc.outputs["Curve Instances"], out.inputs["Geometry"])
    mod = ob.modifiers.new("GN", "NODES")
    mod.node_group = ng
    try:
        stc.inputs["Font"].default_value = font
        stc.inputs["Size"].default_value = 1.0
        # 1) Measure ascent & descent from Align Y = Top / Bottom on "A".
        stc.inputs["String"].default_value = "A"
        stc.inputs["Align Y"].default_value = "Top"
        deps = bpy.context.evaluated_depsgraph_get()
        ev = ob.evaluated_get(deps)
        ascent = 0.8
        for inst in deps.object_instances:
            if inst.is_instance and inst.parent == ev:
                ascent = float(-inst.matrix_world.translation.y)
                break
        stc.inputs["Align Y"].default_value = "Bottom"
        deps = bpy.context.evaluated_depsgraph_get()
        ev = ob.evaluated_get(deps)
        descent = 0.2
        for inst in deps.object_instances:
            if inst.is_instance and inst.parent == ev:
                descent = float(inst.matrix_world.translation.y)
                break
        # 2) Measure every glyph advance directly via lines `c + "I"` (no subtraction error).
        stc.inputs["Align Y"].default_value = "Top Baseline"
        stc.inputs["String"].default_value = "\n".join(c + "I" for c in chars)
        deps = bpy.context.evaluated_depsgraph_get()
        ev = ob.evaluated_get(deps)
        max_x_by_line = {}
        for inst in deps.object_instances:
            if inst.is_instance and inst.parent == ev:
                pos = inst.matrix_world.translation
                ln = int(round(-pos.y))
                x = float(pos.x)
                prev = max_x_by_line.get(ln)
                if prev is None or x > prev:
                    max_x_by_line[ln] = x
        # 3) Realize all glyph curves in one pass, tagged with `_bbn_ch` = Line.
        ng.links.remove(link_direct)
        store = ng.nodes.new("GeometryNodeStoreNamedAttribute")
        store.data_type = "INT"
        store.domain = "INSTANCE"
        store.inputs["Name"].default_value = "_bbn_ch"
        rlz = ng.nodes.new("GeometryNodeRealizeInstances")
        ng.links.new(stc.outputs["Curve Instances"], store.inputs["Geometry"])
        ng.links.new(stc.outputs["Line"], store.inputs["Value"])
        ng.links.new(store.outputs["Geometry"], rlz.inputs["Geometry"])
        ng.links.new(rlz.outputs["Geometry"], out.inputs["Geometry"])
        stc.inputs["Line Spacing"].default_value = 0.0
        stc.inputs["String"].default_value = "\n".join(chars)
        deps = bpy.context.evaluated_depsgraph_get()
        ev = ob.evaluated_get(deps)
        splines_by_line = _extract_curves_splines_by_line(ev.data, len(chars))
        glyphs = {}
        for line_idx, ch in enumerate(chars):
            end_x = max_x_by_line.get(line_idx)
            adv = float(end_x) if (end_x is not None and end_x > 1e-5) else 0.5
            glyphs[ch] = {
                "advance": adv,
                "splines": splines_by_line.get(line_idx, []),
            }
        return {
            "name": font.name,
            "ascent": float(ascent),
            "descent": float(descent),
            "glyphs": glyphs,
        }
    finally:
        bpy.data.objects.remove(ob, do_unlink=True)
        bpy.data.hair_curves.remove(hc)
        bpy.data.node_groups.remove(ng)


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
            if any(m.show_viewport for m in obj.modifiers):
                raise ValueError(f"{col.name}.{obj.name}: mesh prototypes with modifiers are unsupported")
            source = obj.data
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
        # A local instance edit rotates or scales a separated child around
        # its own origin. Direct objects can move via drivers after export.
        pivot = {"Collection": list(entry.instance_offset - offset)} if entry_is_collection else "Object"
        entries.append({"index": entry_index, "name": entry.name, "pivot": pivot, "parts": parts})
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

    objects, collections, material_set, geo_images, collection_excluded, object_targets = collect_references(
        trees, root_obj, modifier)
    has_self_object = any(n.bl_idname == "GeometryNodeSelfObject" for t in trees for n in t.nodes)
    if has_self_object:
        object_targets.add(root_obj)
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
        return mesh.geometry_mesh(obj.data, slots, vertex_groups=obj.vertex_groups)

    curves, meshes, grease_pencils, armatures, cameras = {}, {}, {}, {}, {}
    for obj in sorted(objects, key=lambda o: o.name):
        if obj.type == "CURVE":
            curves[obj.name] = mesh.curve_object(obj)
        elif obj.type == "MESH":
            meshes[obj.name] = read_mesh(obj)
        elif obj.type == "GREASEPENCIL":
            has_mods = any(m.show_viewport for m in obj.modifiers)
            gp_data = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data if has_mods else obj.data
            grease_pencils[obj.name] = mesh.grease_pencil_object(obj, gp_data)
        elif obj.type == "ARMATURE":
            armatures[obj.name] = armature_record(obj)
        elif obj.type == "CAMERA":
            cameras[obj.name] = camera_record(obj)
        elif obj.type in {"EMPTY", "LIGHT"}:
            pass
        else:
            raise ValueError(f"{obj.name}: unsupported Object Info target type {obj.type}")
    referenced_images = {
        im.name: geo_image_record(im)
        for im in sorted(geo_images, key=lambda i: i.name)
    }
    active_cam = bpy.context.scene.camera
    active_camera_name = active_cam.name if active_cam is not None else None
    fonts, extra_chars = collect_fonts_and_chars(trees)
    referenced_fonts = {
        f.name: font_atlas_record(f, extra_chars)
        for f in sorted(fonts, key=lambda ft: ft.name)
    }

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
    outputs_prop = getattr(getattr(modifier, "properties", None), "outputs", None)
    output_attributes = []
    if outputs_prop is not None:
        for item in modifier.node_group.interface.items_tree:
            if item.item_type != "SOCKET" or item.in_out != "OUTPUT" or item.socket_type == "NodeSocketGeometry":
                continue
            entry = outputs_prop.get(item.identifier)
            attr_name = entry.get("attribute_name", "") if entry else ""
            if attr_name:
                output_attributes.append({
                    "socket_identifier": item.identifier,
                    "attribute_name": attr_name,
                    "domain": getattr(item, "attribute_domain", "POINT"),
                    "data_type": item.socket_type,
                })
    project = {
        "schema_version": 2, "asset_name": root_obj.name, "blender_version": bpy.app.version_string,
        "inputs": inputs, "root_geo_tree": root_tree.name, "geo_trees": geo_trees,
        "shader_groups": shader_groups, "materials": material_records,
        "input_mesh": read_mesh(root_obj) if root_obj.type == "MESH" else None,
        "input_grease_pencil": mesh.grease_pencil_object(root_obj) if root_obj.type == "GREASEPENCIL" else None,
        "referenced_curves": curves, "referenced_meshes": meshes,
        "referenced_grease_pencils": grease_pencils,
        "object_relative_transforms": object_relative_transforms(root_obj, object_targets, trees),
        "object_world_transforms": object_world_transforms(object_targets),
        "referenced_images": referenced_images,
        "referenced_armatures": armatures,
        "referenced_cameras": cameras,
        "active_camera": active_camera_name,
        "referenced_fonts": referenced_fonts,
        "collections": collection_records, "root_drivers": transforms, "modifier_drivers": modifier_drivers,
        **({"output_attributes": output_attributes} if output_attributes else {}),
        "modifier_outputs": graphs.modifier_outputs(root_tree, modifier),
    }
    out_json_path.write_text(json.dumps(project, indent=2, allow_nan=False), encoding="utf-8")
    return project
