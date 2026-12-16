"""Serialize Blender Geometry and Shader Node trees, interfaces, socket links and drivers."""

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
    if isinstance(value, bpy.types.ID):
        return value.name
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
                         ("String", "String"), ("Menu", "Menu")):
        if item.socket_type.startswith("NodeSocket" + prefix):
            return kind
    raise ValueError(f"{item.name}: unsupported interface socket type {item.socket_type}")


def modifier_property(modifier, item):
    """Look up the modifier-specific input value by persistent socket identifier."""
    inputs = getattr(getattr(modifier, "properties", None), "inputs", None)
    return getattr(inputs, item.identifier, None)


def tree_inputs(tree, modifier=None):
    """Capture authoring defaults and overrides using stable modifier socket identifiers."""
    result = []
    for item in tree.interface.items_tree:
        if item.item_type != "SOCKET" or item.in_out != "INPUT" or item.socket_type == "NodeSocketGeometry":
            continue
        value = getattr(item, "default_value", None)
        prop = modifier_property(modifier, item)
        if prop is not None:
            if getattr(prop, "type", "VALUE") == "ATTRIBUTE":
                raise ValueError(f"{tree.name}.{item.name}: modifier attribute inputs are unsupported")
            value = prop.value
        elif modifier is not None and item.identifier in modifier:
            value = modifier[item.identifier]
        kind = socket_type(item)
        value = default_value(value)
        if value is None and kind in {"Object", "Material", "Collection", "String"}:
            value = ""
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
        record["curve_map"] = {"curves": [[list(p.location) for p in c.points] for c in mapping.curves]}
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


def tree_record(tree):
    """Serialize nodes and order multi-input edges according to their Blender sort IDs."""
    nodes = sorted(tree.nodes, key=lambda n: not getattr(n, "is_active_output", False))
    links = []
    for link in tree.links:
        if link.is_valid and not link.is_muted and link.to_socket.enabled and link.from_socket.enabled:
            links.append({"from_node": link.from_node.name, "from_socket": link.from_socket.identifier,
                          "from_socket_name": link.from_socket.name, "to_node": link.to_node.name,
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
    return {"name": tree.name, "nodes": [node_record(n) for n in nodes], "links": links}


def walk_trees(root):
    """Visit each node group once, preserving datablock identity across nested groups."""
    seen, pending = set(), [root]
    while pending:
        tree = pending.pop()
        if tree in seen:
            continue
        seen.add(tree)
        yield tree
        pending.extend(n.node_tree for n in tree.nodes if getattr(n, "node_tree", None))


def shader_tree(tree, root, modifier_targets):
    """Export a shader tree with its interface, links and supported scalar input drivers."""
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
        if not target or not isinstance(getattr(target[1], "default_value", None), (float, int, bool)):
            raise ValueError(f"{tree.name}: unsupported driven socket at {curve.data_path}")
        node, sock = target
        drivers.append({"node_name": node.name, "socket_name": sock.name, "socket_identifier": sock.identifier,
                        **bindings(curve, root, modifier_targets)})
    record["drivers"] = drivers
    return record
