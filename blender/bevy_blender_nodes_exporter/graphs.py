"""Serialize Blender Geometry and Shader Node trees, interfaces, socket links and drivers."""

import os
import re
import bpy
from .drivers import all_drivers, bindings


RUST_KEYWORDS = set("""as async await break const continue crate dyn else enum extern false fn for
gen if impl in let loop match mod move mut pub ref return self static struct super trait true type
unsafe use where while abstract become box do final macro override priv try typeof unsized virtual
yield union""".split())


def rust_ident(label):
    """Map an artist label to a valid Rust field name."""
    symbol = re.sub(r"[^a-z0-9]+", "_", label.lower()).strip("_") or "param"
    if symbol[0].isdigit():
        symbol = "p_" + symbol
    return symbol + "_val" if symbol in RUST_KEYWORDS else symbol


def default_value(value):
    """Convert socket defaults and RNA ID references to source IR literal values."""
    if value is None or isinstance(value, (str, bool, int, float)):
        return value
    if isinstance(value, set):
        return ",".join(sorted(str(v) for v in value))
    if isinstance(value, bpy.types.ID):
        return value.name
    if hasattr(value, "col") and len(value.col) == 4:
        try:
            return [float(v) for col in value.col for v in col]
        except (ValueError, TypeError):
            return None
    if hasattr(value, "__len__") and len(value) == 2:
        try:
            return [float(value[0]), float(value[1]), 0.0]
        except (ValueError, TypeError):
            return None
    if hasattr(value, "__len__") and len(value) in {3, 4}:
        try:
            return [float(v) for v in value]
        except (ValueError, TypeError):
            return None
    return None


def socket_type(item):
    """Return the IR value type of a Blender interface socket."""
    for prefix, kind in (("Float", "Float"), ("Int", "Int"), ("Bool", "Bool"),
                         ("Vector", "Vec3"), ("Rotation", "Rotation"), ("Color", "Color"),
                         ("Object", "Object"), ("Collection", "Collection"), ("Material", "Material"),
                         ("Image", "Image"), ("Matrix", "Matrix"),
                         ("String", "String"), ("Menu", "Menu")):
        if item.socket_type.startswith("NodeSocket" + prefix):
            return kind
    raise ValueError(f"{item.name}: unsupported interface socket type {item.socket_type}")


def modifier_property(modifier, item):
    """Look up the modifier-specific input value by persistent socket identifier."""
    inputs = getattr(getattr(modifier, "properties", None), "inputs", None)
    return getattr(inputs, item.identifier, None)


def attribute_input(modifier, item):
    """Return the attribute name a modifier input reads instead of a value, or None."""
    prop = modifier_property(modifier, item) if modifier is not None else None
    if prop is not None and getattr(prop, "type", "VALUE") == "ATTRIBUTE":
        return prop.attribute_name
    return None


# Named Attribute data types for the socket types a modifier can bind to an attribute.
ATTRIBUTE_DATA_TYPES = {"Float": "FLOAT", "Int": "INT", "Vec3": "FLOAT_VECTOR", "Color": "FLOAT_COLOR",
                        "Bool": "BOOLEAN", "Rotation": "QUATERNION", "Matrix": "FLOAT4X4"}


def named_attribute_record(name, data_type, attribute):
    """Record a Named Attribute node built in a scratch tree, so its sockets match Blender's."""
    scratch = bpy.data.node_groups.new(".bbn attribute input", "GeometryNodeTree")
    try:
        node = scratch.nodes.new("GeometryNodeInputNamedAttribute")
        node.data_type = data_type
        node.inputs["Name"].default_value = attribute
        record = node_record(node)
    finally:
        bpy.data.node_groups.remove(scratch)
    record["name"] = name
    return record


def bind_attribute_inputs(record, tree, modifier):
    """Replace modifier inputs set to an attribute with Named Attribute reads.

    Blender evaluates such an input as a field that reads the attribute, so each
    link from the Group Input socket is rewired to a Named Attribute node.
    """
    group_inputs = {n.name for n in tree.nodes if n.type == "GROUP_INPUT"}
    taken = {n["name"] for n in record["nodes"]}
    for item in tree.interface.items_tree:
        if item.item_type != "SOCKET" or item.in_out != "INPUT":
            continue
        attribute = attribute_input(modifier, item)
        if attribute is None:
            continue
        data_type = ATTRIBUTE_DATA_TYPES.get(socket_type(item))
        if data_type is None:
            raise ValueError(f"{tree.name}.{item.name}: {item.socket_type} cannot read an attribute")
        name = f"Modifier attribute {item.name}"
        while name in taken:
            name += "'"
        taken.add(name)
        record["nodes"].append(named_attribute_record(name, data_type, attribute))
        for link in record["links"]:
            if link["from_node"] in group_inputs and link["from_socket"] == item.identifier:
                link.update(from_node=name, from_socket="Attribute", from_socket_name="Attribute")


def interface_value(item, modifier=None):
    """Resolve the same datablock or value for socket serialization and resource discovery."""
    prop = modifier_property(modifier, item)
    if prop is not None:
        if getattr(prop, "type", "VALUE") == "ATTRIBUTE":
            raise ValueError(f"{item.id_data.name}.{item.name}: modifier attribute inputs are unsupported")
        return prop.value
    if modifier is not None and item.identifier in modifier:
        return modifier[item.identifier]
    return getattr(item, "default_value", None)


def tree_inputs(tree, modifier=None):
    """Capture authoring defaults and overrides using stable modifier socket identifiers."""
    result = []
    for item in tree.interface.items_tree:
        if item.item_type != "SOCKET" or item.in_out != "INPUT" or item.socket_type == "NodeSocketGeometry":
            continue
        if attribute_input(modifier, item) is not None:
            continue  # Read as a Named Attribute field; see bind_attribute_inputs.
        kind = socket_type(item)
        value = default_value(interface_value(item, modifier))
        if value is None and kind in {"Object", "Material", "Collection", "Image", "String"}:
            value = ""
        if value is None and kind == "Matrix":
            value = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
        if value is None:
            raise ValueError(f"{tree.name}.{item.name}: cannot serialize {kind} socket default")
        result.append({
            "name": item.name, "rust_ident": rust_ident(item.name),
            "panel": item.parent.name if item.parent and item.parent.name else None,
            "value_type": kind, "default_value": value,
            "min_value": getattr(item, "min_value", None), "max_value": getattr(item, "max_value", None),
            "description": item.description, "hidden": item.hide_in_modifier,
            "source": {"ModifierSocket": {"identifier": item.identifier}},
        })
    return result


def socket_record(socket):
    """Preserve the socket identifier, display name, Blender type and literal."""
    return {"identifier": socket.identifier, "name": socket.name,
            "bl_idname": socket.bl_idname, "default_value": default_value(getattr(socket, "default_value", None))}


def curve_mapping_record(node, mapping):
    """Sample Blender's CurveMapping table so auto handles and extensions survive export."""
    mapping.initialize()
    channels = [[list(p.location) for p in curve.points] for curve in mapping.curves]
    tables = []
    # Only BKE_curvemapping_evaluateF clips the output. RGB and vector curves use
    # BKE_curvemap_evaluateF for each channel, just like mapping.evaluate().
    clip = None
    if node.bl_idname == "ShaderNodeFloatCurve" and mapping.use_clip:
        clip = [mapping.clip_min_y, mapping.clip_max_y]
    for curve, points in zip(mapping.curves, channels):
        lo = min([mapping.clip_min_x] + [x for x, _ in points])
        hi = max([mapping.clip_max_x] + [x for x, _ in points])
        span = hi - lo
        if span <= 0.0:
            raise ValueError(f"{node.name}: degenerate curve mapping range")
        # Blender 5.x uses CM_TABLE = 256 and linear interpolation between entries.
        samples = [mapping.evaluate(curve, lo + span * i / 256) for i in range(257)]
        slopes = [(samples[0] - mapping.evaluate(curve, lo - span)) / span,
                  (mapping.evaluate(curve, hi + span) - samples[-1]) / span]
        tables.append({"range": [lo, hi], "slopes": slopes, "samples": samples, "clip": clip})
    return {"curves": channels, "tables": tables}


def node_record(node):
    """Extract operation settings from the node's RNA type without serializing editor state."""
    props = {}
    base = bpy.types.Node.bl_rna.properties
    for prop in node.bl_rna.properties:
        if prop.identifier in base or prop.type == "COLLECTION":
            continue
        value = default_value(getattr(node, prop.identifier))
        if value is not None:
            props[prop.identifier] = value
    if node.bl_idname == "GeometryNodeInputSceneTime":
        scene = bpy.context.scene
        props["scene_frame"] = scene.frame_current_final
        props["scene_fps"] = scene.render.fps / scene.render.fps_base
    elif node.bl_idname in ("GeometryNodeSimulationInput", "GeometryNodeSimulationOutput"):
        scene = bpy.context.scene
        props["scene_frame"] = scene.frame_current_final
        props["scene_frame_start"] = scene.frame_start
        props["scene_fps"] = scene.render.fps / scene.render.fps_base
    elif node.bl_idname == "GeometryNodeForeachGeometryElementOutput":
        props["generation_domains"] = ",".join(
            it.domain for it in getattr(node, "generation_items", ())
        )
    elif node.bl_idname.startswith("GeometryNodeImport") and bpy.data.filepath:
        props["bbn_blend_dir"] = os.path.dirname(bpy.data.filepath)
        for sock in node.inputs:
            if sock.identifier == "Path" and isinstance(getattr(sock, "default_value", None), str):
                props["bbn_resolved_path"] = bpy.path.abspath(sock.default_value)
    if node.bl_idname == "GeometryNodeImportVDB":
        # The key of the grids exported for this file, also when the blend file is unsaved.
        path = getattr(node.inputs.get("Path"), "default_value", None)
        if isinstance(path, str):
            props["bbn_resolved_path"] = bpy.path.abspath(path)
    if node.bl_idname == "FunctionNodeInputIntVector":
        vec = list(getattr(node, "vector", (0, 0, 0)))
        props["vector"] = [float(vec[0]), float(vec[1]), float(vec[2]) if len(vec) > 2 else 0.0]
    if node.bl_idname == "ShaderNodeTexCoord" and node.object is not None:
        # Cycles maps the Object output through the inverse of this world matrix.
        props["object_matrix_world"] = [v for column in node.object.matrix_world.col for v in column]
    if getattr(node, "image", None):
        props["image_name"] = node.image.name
        props["colorspace"] = node.image.colorspace_settings.name
    if node.mute:
        raise ValueError(f"{node.id_data.name}.{node.name}: muted nodes require bypass wiring")
    record = {
        "name": node.name, "label": node.label, "bl_idname": node.bl_idname, "properties": props,
        "inputs": [socket_record(s) for s in node.inputs if s.enabled],
        "outputs": [socket_record(s) for s in node.outputs if s.enabled],
    }
    ramp = getattr(node, "color_ramp", None)
    if ramp:
        record["color_ramp"] = {"interpolation": ramp.interpolation,
                                "stops": [{"position": s.position, "color": list(s.color)} for s in ramp.elements]}
    mapping = getattr(node, "mapping", None)
    if hasattr(mapping, "curves"):
        record["curve_map"] = curve_mapping_record(node, mapping)
    paired = getattr(node, "paired_output", None)
    if paired:
        record["paired_output_node"] = paired.name
    for prop in ("capture_items", "repeat_items", "enum_items", "index_switch_items"):
        items = getattr(node, prop, None)
        if items is not None:
            dynamic_items = []
            # Dynamic inputs follow item order. Labels may shadow fixed ports such as Geometry.
            fixed = {"Geometry", "Selection", "Iterations", "Index", "Menu", "__extend__"}
            sockets = [s for s in node.inputs if s.identifier not in fixed]
            if len(sockets) != len(items):
                raise ValueError(f"{node.name}: cannot pair {prop} with node input sockets")
            for item, sock in zip(items, sockets, strict=True):
                dynamic_items.append({
                    "name": getattr(item, "name", sock.name), "identifier": sock.identifier,
                    "data_type": getattr(item, "data_type", getattr(item, "socket_type", getattr(node, "data_type", ""))),
                })
            record["dynamic_items"] = dynamic_items
            break
    return record


def live_links(socket):
    """Return the links Blender evaluates into an input socket."""
    return [l for l in socket.links
            if l.is_valid and not l.is_muted and l.from_socket.enabled and l.to_socket.enabled]


ZONE_KINDS = ("Repeat", "Simulation", "Foreach", "Closure")


def is_zone_node(node):
    """Zone input and output nodes, which Blender cannot bypass one at a time."""
    name = node.bl_idname
    return name.endswith(("Input", "Output")) and any(kind in name for kind in ZONE_KINDS)


def bypass_source(socket):
    """Resolve an output of a muted node to the socket Blender passes through to it.

    A muted node forwards one input to each output through its internal links.
    Chains of muted nodes are followed. Blender gives an output with no internal link
    its type's default, and forwards an unlinked input's own value. Neither can be
    expressed as a link, so both raise instead of exporting a different value.
    """
    seen = set()
    while socket.node.mute:
        node = socket.node
        where = f"{node.id_data.name}.{node.name}"
        if node in seen:
            raise ValueError(f"{where}: muted nodes form a cycle")
        seen.add(node)
        passed = [l.from_socket for l in node.internal_links if l.to_socket == socket]
        if not passed:
            raise ValueError(
                f"{where}: muted node output `{socket.name}` has no pass-through input; "
                "Blender outputs a default value here, which the exporter cannot represent"
            )
        incoming = live_links(passed[0])
        if not incoming:
            raise ValueError(
                f"{where}: muted node passes the unlinked input `{passed[0].name}` to "
                f"`{socket.name}`; link the input or remove the node"
            )
        if len(incoming) > 1:
            raise ValueError(
                f"{where}: muted node passes the multi-input `{passed[0].name}`; "
                "remove the node or unmute it"
            )
        socket = incoming[0].from_socket
    return socket


def tree_record(tree):
    """Serialize nodes and order multi-input edges according to their Blender sort IDs.

    Muted nodes are left out, and links leaving them are rewired to the input
    Blender passes through (see `bypass_source`).
    """
    for node in tree.nodes:
        if node.mute and is_zone_node(node):
            raise ValueError(f"{tree.name}.{node.name}: muted zone nodes are unsupported")
    nodes = sorted((n for n in tree.nodes if not n.mute),
                   key=lambda n: not getattr(n, "is_active_output", False))
    links = []
    for link in tree.links:
        if link.is_valid and not link.is_muted and link.to_socket.enabled and link.from_socket.enabled:
            if link.to_node.mute:
                continue
            source = bypass_source(link.from_socket)
            links.append({"from_node": source.node.name, "from_socket": source.identifier,
                          "from_socket_name": source.name, "to_node": link.to_node.name,
                          "to_socket": link.to_socket.identifier, "to_socket_name": link.to_socket.name,
                          "multi_input_sort_id": link.multi_input_sort_id})
    # Blender stores the first visible multi-input link with the greatest sort ID.
    links.sort(key=lambda l: (l["to_node"], l["to_socket"], -l["multi_input_sort_id"]))
    previous = None
    for link in links:
        target = (link["to_node"], link["to_socket"])
        order = order + 1 if target == previous else 0
        link["multi_input_sort_id"] = order
        previous = target
    records = [node_record(n) for n in nodes]
    apply_invalid_list_links(tree, records)
    return {"name": tree.name, "nodes": records, "links": links}


# What a socket reads from a list linked into a socket that takes no lists: Blender keeps the
# invalid link, and `SocketValueVariant::extract` gives the type's default-constructed value.
LIST_LINK_VALUES = {"NodeSocketFloat": 0.0, "NodeSocketInt": 0, "NodeSocketBool": False,
                    "NodeSocketVector": [0.0, 0.0, 0.0], "NodeSocketColor": [0.0, 0.0, 0.0, 0.0],
                    "NodeSocketString": ""}


def list_link_value(bl_idname):
    """The value a socket of type `bl_idname` reads from an invalid list link, or None."""
    for prefix, value in LIST_LINK_VALUES.items():
        if bl_idname.startswith(prefix):
            return value
    return None


def apply_invalid_list_links(tree, records):
    """Give each input fed by an invalid list link the value Blender evaluates it to.

    Blender draws a list linked into a single-value or field input as an invalid link but still
    evaluates it, and the input then reads its type's default value instead of its own.
    """
    by_name = {r["name"]: r for r in records}
    for link in tree.links:
        if link.is_valid or link.is_muted or not (link.to_socket.enabled and link.from_socket.enabled):
            continue
        if link.from_socket.display_shape != "LIST" or link.to_socket.display_shape == "LIST":
            continue
        record = by_name.get(link.to_node.name)
        if record is None:
            continue
        value = list_link_value(link.to_socket.bl_idname)
        where = f"{tree.name}.{link.to_node.name}"
        if value is None:
            raise ValueError(f"{where}: a list linked into `{link.to_socket.name}` "
                             f"({link.to_socket.bl_idname}) is unsupported")
        for sock in record["inputs"]:
            if sock["identifier"] == link.to_socket.identifier:
                sock["default_value"] = value


def walk_trees(root):
    """Visit each node group once, preserving datablock identity across nested groups."""
    seen, pending = set(), [root]
    while pending:
        tree = pending.pop()
        if tree in seen:
            continue
        seen.add(tree)
        yield tree
        pending.extend(n.node_tree for n in tree.nodes if getattr(n, "node_tree", None) and not n.mute)


def shader_tree(tree, root, modifier_targets):
    """Export shader inputs and scalar F-curves, including individual RGB or XYZ channels."""
    record = tree_record(tree)
    for direction in ("INPUT", "OUTPUT"):
        record["interface_" + direction.lower() + "s"] = [
            {"name": s.name, "identifier": s.identifier, "bl_idname": s.socket_type,
             "default_value": default_value(getattr(s, "default_value", None))}
            for s in tree.interface.items_tree if s.item_type == "SOCKET" and s.in_out == direction
        ]
    targets = {s.path_from_id("default_value"): (n, s) for n in tree.nodes for s in n.inputs
               if hasattr(s, "default_value")}
    drivers = []
    for curve in all_drivers(tree):
        target = targets.get(curve.data_path)
        if not target:
            raise ValueError(f"{tree.name}: unsupported driven socket at {curve.data_path}")
        node, sock = target
        driver = {"node_name": node.name, "socket_name": sock.name, "socket_identifier": sock.identifier}
        if sock.type in {"RGBA", "VECTOR"}:
            if not 0 <= curve.array_index < 3:
                raise ValueError(
                    f"{tree.name}: unsupported channel {curve.array_index} at {curve.data_path}, "
                    "only RGB and XYZ components can be driven"
                )
            driver["array_index"] = curve.array_index
        elif not isinstance(sock.default_value, (float, int, bool)):
            raise ValueError(f"{tree.name}: unsupported driven socket at {curve.data_path}")
        drivers.append({**driver, **bindings(curve, root, modifier_targets)})
    record["drivers"] = drivers
    return record
