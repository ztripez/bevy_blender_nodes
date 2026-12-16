"""Serialize Blender F-Curve drivers and bind their variables to root asset inputs."""

import json


def all_drivers(datablock):
    """Yield the active driver F-curves owned by a Blender datablock."""
    animation = getattr(datablock, "animation_data", None)
    if animation is None:
        return ()
    return [curve for curve in animation.drivers if not curve.mute]


def bindings(curve, root, modifier_targets):
    """Preserve expressions for the Rust driver parser and resolve SINGLE_PROP variables."""
    driver = curve.driver
    variables = {}
    for variable in driver.variables:
        target = variable.targets[0]
        if variable.type != "SINGLE_PROP" or target.id != root:
            raise ValueError(f"{curve.data_path}: {variable.name} must target a property on {root.name}")
        path = target.data_path
        if path in modifier_targets:
            name = modifier_targets[path].name
        elif path.startswith('["') and path.endswith('"]'):
            name = json.loads(path[1:-1])
            if not isinstance(root.get(name), (float, int, bool)):
                raise ValueError(f"{curve.data_path}: unsupported driver target {path}")
        else:
            raise ValueError(f"{curve.data_path}: unsupported driver target {path}")
        if path.startswith('["') and any(item.name == name for item in modifier_targets.values()):
            name = f"Object[{name}]"
        variables[variable.name] = name
    names = list(variables)
    if driver.type == "SCRIPTED":
        expr = driver.expression
    elif names and driver.type in {"SUM", "AVERAGE", "MIN", "MAX"}:
        if driver.type in {"MIN", "MAX"}:
            expr = f"{driver.type.lower()}({', '.join(names)})"
        else:
            expr = " + ".join(names)
            if driver.type == "AVERAGE":
                expr = f"({expr}) / {len(names)}"
    else:
        raise ValueError(f"{curve.data_path}: unsupported driver type {driver.type}")
    return {"variables": variables, "expr": expr}


CHANNELS = {"location": "Location", "rotation_euler": "RotationEuler", "scale": "Scale",
            "hide_viewport": "HideViewport", "hide_render": "HideViewport"}


def object_drivers(obj, root, modifier_targets):
    """Collect transform and modifier drivers using the root parameter bindings."""
    transforms, modifier = [], []
    for curve in all_drivers(obj):
        path = curve.data_path
        if path in CHANNELS:
            transforms.append({"channel": CHANNELS[path], "axis": curve.array_index,
                               **bindings(curve, root, modifier_targets)})
        elif obj == root and path in modifier_targets:
            item = modifier_targets[path]
            modifier.append({"socket_identifier": item.identifier, "socket_name": item.name,
                             **bindings(curve, root, modifier_targets)})
        else:
            raise ValueError(f"{obj.name}: unsupported driven object property {path}")
    return transforms, modifier


def morph_drivers(keys, root, modifier_targets):
    """Preserve each driven relative shape key weight and its source expression."""
    if keys is None:
        return []
    targets = {key.path_from_id("value"): key.name for key in keys.key_blocks}
    result = []
    for curve in all_drivers(keys):
        if curve.data_path not in targets:
            raise ValueError(f"{keys.name}: unsupported shape key driver target {curve.data_path}")
        result.append({"shape_key_name": targets[curve.data_path],
                       **bindings(curve, root, modifier_targets)})
    return result
