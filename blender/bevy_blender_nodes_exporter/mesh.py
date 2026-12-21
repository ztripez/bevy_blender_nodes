"""Convert Blender mesh and curve datablocks to schema 2 geometry and mesh packs."""

import struct
import numpy as np

from . import occlusion


ATTRIBUTE_TYPES = {
    "FLOAT": ("Float", "value", 1, np.float32),
    "INT": ("Int", "value", 1, np.int32),
    "INT8": ("Int", "value", 1, np.int8),
    "BOOLEAN": ("Bool", "value", 1, np.bool_),
    "FLOAT2": ("Vec2", "vector", 2, np.float32),
    "FLOAT_VECTOR": ("Vec3", "vector", 3, np.float32),
    "FLOAT_COLOR": ("Color", "color", 4, np.float32),
    "BYTE_COLOR": ("Color", "color", 4, np.float32),
}

CURVE_TYPES = {0: "CATMULL_ROM", 1: "POLY", 2: "BEZIER", 3: "NURBS"}
HANDLE_TYPES = {0: "FREE", 1: "AUTO", 2: "VECTOR", 3: "ALIGN"}
KNOTS_MODES = {0: "NORMAL", 1: "ENDPOINT", 2: "BEZIER", 3: "ENDPOINT_BEZIER"}
GP_STRUCTURAL_ATTRS = {
    "position", "radius", "tilt", "handle_left", "handle_right",
    "handle_type_left", "handle_type_right", "curve_type", "cyclic",
    "resolution", "nurbs_order", "knots_mode", "nurbs_weight", "normal_mode",
}


def column(collection, field, width, dtype=np.float32):
    """Read an RNA collection property as a contiguous numeric array."""
    array = np.empty((len(collection), width), dtype=dtype)
    if len(collection):
        collection.foreach_get(field, array.ravel())
    return array if width != 1 else array[:, 0]


MESH_TOPOLOGY_ATTRS = {"position", ".edge_verts", ".corner_vert", ".corner_edge"}


def attributes(mesh):
    """Yield named user and propagatable internal attributes on supported polygon-mesh domains."""
    for attr in mesh.attributes:
        if attr.name in MESH_TOPOLOGY_ATTRS or getattr(attr, "is_required", False):
            continue
        if attr.data_type not in ATTRIBUTE_TYPES:
            if attr.is_internal:
                continue
            raise ValueError(f"{mesh.name}.{attr.name}: unsupported {attr.data_type} mesh attribute")
        kind, field, width, dtype = ATTRIBUTE_TYPES[attr.data_type]
        yield attr, kind, column(attr.data, field, width, dtype)


def geometry_mesh(mesh, material_slots, vertex_groups=None):
    """Extract indexed polygons, per-face materials and typed domain attributes."""
    offsets = [face.loop_start for face in mesh.polygons]
    if offsets:
        offsets.append(len(mesh.loops))
    uv_layer = mesh.uv_layers.active
    attrs = [{"name": a.name, "domain": a.domain.title(), "values": {k: v.tolist()}}
             for a, k, v in attributes(mesh)]
    if vertex_groups:
        existing = {a["name"] for a in attrs}
        n_verts = len(mesh.vertices)
        vg_cols = {}
        for vg in vertex_groups:
            if vg.name not in existing:
                vg_cols[vg.index] = (vg.name, [0.0] * n_verts)
        if vg_cols:
            for vi, vert in enumerate(mesh.vertices):
                for g in vert.groups:
                    entry = vg_cols.get(g.group)
                    if entry is not None:
                        entry[1][vi] = float(g.weight)
            for vg in vertex_groups:
                entry = vg_cols.get(vg.index)
                if entry is not None:
                    attrs.append({"name": entry[0], "domain": "Point", "values": {"Float": entry[1]}})
    return {
        "name": mesh.name,
        "positions": column(mesh.vertices, "co", 3).tolist(),
        "edges": column(mesh.edges, "vertices", 2, np.int32).tolist(),
        "face_offsets": offsets,
        "face_corners": column(mesh.loops, "vertex_index", 1, np.int32).tolist(),
        "corner_uvs": column(uv_layer.uv, "vector", 2).tolist() if uv_layer else [],
        "shade_smooth": [face.use_smooth for face in mesh.polygons],
        "face_materials": [material_slots[face.material_index] if material_slots else 0
                           for face in mesh.polygons],
        "attributes": attrs,
    }


def curve_object(obj):
    """Extract Bézier, poly, and NURBS splines, preserving radius, tilt, handles, and cyclic state."""
    splines = []
    for spline in obj.data.splines:
        if spline.type not in {"BEZIER", "POLY", "NURBS"}:
            raise ValueError(f"{obj.name}: unsupported spline type {spline.type}")
        points = []
        weights = []
        bezier = spline.type == "BEZIER"
        nurbs = spline.type == "NURBS"
        for point in (spline.bezier_points if bezier else spline.points):
            co = list(point.co[:3])
            rec = {
                "co": co,
                "handle_left": list(point.handle_left) if bezier else co,
                "handle_right": list(point.handle_right) if bezier else co,
                "radius": point.radius, "tilt": point.tilt,
            }
            if bezier:
                rec["handle_left_type"] = str(point.handle_left_type)
                rec["handle_right_type"] = str(point.handle_right_type)
            points.append(rec)
            if nurbs:
                weights.append(float(point.co[3]))
        entry = {
            "spline_type": str(spline.type),
            "resolution_u": spline.resolution_u if (bezier or nurbs) else 1,
            "cyclic": spline.use_cyclic_u,
            "points": points,
        }
        if nurbs:
            if spline.use_endpoint_u and spline.use_bezier_u:
                knots_mode = "ENDPOINT_BEZIER"
            elif spline.use_endpoint_u:
                knots_mode = "ENDPOINT"
            elif spline.use_bezier_u:
                knots_mode = "BEZIER"
            else:
                knots_mode = "NORMAL"
            entry["order_u"] = int(spline.order_u)
            entry["knots_mode"] = knots_mode
            entry["weights"] = weights
        splines.append(entry)
    return {"name": obj.name, "splines": splines}


def _gp_attr_list(owner, skip_names):
    """Extract supported named attributes from a Grease Pencil datablock or drawing."""
    out = []
    for attr in owner.attributes:
        if attr.is_internal or attr.name in skip_names or getattr(attr, "is_required", False):
            continue
        if attr.data_type not in ATTRIBUTE_TYPES:
            continue
        kind, field, width, dtype = ATTRIBUTE_TYPES[attr.data_type]
        values = column(attr.data, field, width, dtype)
        out.append({"name": attr.name, "domain": attr.domain.title(), "values": {kind: values.tolist()}})
    return out


def _gp_drawing_splines(drawing):
    """Convert a GreasePencilDrawing's curve geometry into BezierSplineIr records."""
    offsets = column(drawing.curve_offsets, "value", 1, np.int32)
    n_curves = max(0, len(offsets) - 1)
    if n_curves == 0:
        return []
    attrs = drawing.attributes
    n_pts = int(offsets[-1])
    pos = column(attrs["position"].data, "vector", 3) if "position" in attrs else np.zeros((n_pts, 3), dtype=np.float32)
    rad = column(attrs["radius"].data, "value", 1) if "radius" in attrs else np.ones(n_pts, dtype=np.float32)
    tilt = column(attrs["tilt"].data, "value", 1) if "tilt" in attrs else np.zeros(n_pts, dtype=np.float32)
    hl = column(attrs["handle_left"].data, "vector", 3) if "handle_left" in attrs else None
    hr = column(attrs["handle_right"].data, "vector", 3) if "handle_right" in attrs else None
    htl = column(attrs["handle_type_left"].data, "value", 1, np.int8) if "handle_type_left" in attrs else None
    htr = column(attrs["handle_type_right"].data, "value", 1, np.int8) if "handle_type_right" in attrs else None
    ctypes = column(attrs["curve_type"].data, "value", 1, np.int8) if "curve_type" in attrs else np.ones(n_curves, dtype=np.int8)
    cyclics = column(attrs["cyclic"].data, "value", 1, np.bool_) if "cyclic" in attrs else np.zeros(n_curves, dtype=np.bool_)
    res = column(attrs["resolution"].data, "value", 1, np.int32) if "resolution" in attrs else np.full(n_curves, 12, dtype=np.int32)
    orders = column(attrs["nurbs_order"].data, "value", 1, np.int8) if "nurbs_order" in attrs else None
    kmodes = column(attrs["knots_mode"].data, "value", 1, np.int8) if "knots_mode" in attrs else None
    weights = column(attrs["nurbs_weight"].data, "value", 1) if "nurbs_weight" in attrs else None

    splines = []
    for ci in range(n_curves):
        s, e = int(offsets[ci]), int(offsets[ci + 1])
        ctype = CURVE_TYPES.get(int(ctypes[ci]), "POLY")
        bezier = ctype == "BEZIER"
        nurbs = ctype == "NURBS"
        pts = []
        for pi in range(s, e):
            co = pos[pi].tolist()
            rec = {
                "co": co,
                "handle_left": hl[pi].tolist() if (bezier and hl is not None) else co,
                "handle_right": hr[pi].tolist() if (bezier and hr is not None) else co,
                "radius": float(rad[pi]),
                "tilt": float(tilt[pi]),
            }
            if bezier:
                rec["handle_left_type"] = HANDLE_TYPES.get(int(htl[pi]), "FREE") if htl is not None else "FREE"
                rec["handle_right_type"] = HANDLE_TYPES.get(int(htr[pi]), "FREE") if htr is not None else "FREE"
            pts.append(rec)
        entry = {
            "spline_type": ctype,
            "resolution_u": int(res[ci]) if (bezier or nurbs or ctype == "CATMULL_ROM") else 1,
            "cyclic": bool(cyclics[ci]),
            "points": pts,
        }
        if nurbs:
            entry["order_u"] = int(orders[ci]) if orders is not None else 4
            entry["knots_mode"] = KNOTS_MODES.get(int(kmodes[ci]), "NORMAL") if kmodes is not None else "NORMAL"
            entry["weights"] = [float(weights[pi]) for pi in range(s, e)] if weights is not None else [1.0] * (e - s)
        splines.append(entry)
    return splines


def grease_pencil_object(obj, gp_data=None):
    """Extract Grease Pencil layers, strokes, layer transforms and attributes."""
    gp = gp_data if gp_data is not None else obj.data
    layers = []
    for layer in gp.layers:
        frame = layer.current_frame()
        drawing = frame.drawing if frame else None
        splines = _gp_drawing_splines(drawing) if drawing else []
        attrs = _gp_attr_list(drawing, GP_STRUCTURAL_ATTRS) if drawing else []
        layers.append({
            "name": layer.name,
            "opacity": float(layer.opacity),
            "local_transform": [float(v) for col in layer.matrix_local.col for v in col],
            "splines": splines,
            "attributes": attrs,
        })
    depth_order = "3D" if getattr(gp, "stroke_depth_order", "2D") == "3D" else "2D"
    return {
        "name": obj.name,
        "depth_order": depth_order,
        "layers": layers,
        "attributes": _gp_attr_list(gp, set()),
    }


def packed_string(value):
    """Encode one UTF-8 length-prefixed string for BBNDPK02."""
    encoded = value.encode("utf-8")
    return struct.pack("<I", len(encoded)) + encoded


def floats(values):
    """Encode a contiguous stream of little-endian 32-bit floats."""
    return np.ascontiguousarray(values, dtype="<f4").tobytes()


def triangulated_tangents(positions, normals, uv, indices):
    """Build orthogonal corner tangents when Blender cannot evaluate an n-gon UV map."""
    faces = indices.reshape(-1, 3)
    p = positions[faces]
    coords = uv[faces]
    edge1, edge2 = p[:, 1] - p[:, 0], p[:, 2] - p[:, 0]
    uv1, uv2 = coords[:, 1] - coords[:, 0], coords[:, 2] - coords[:, 0]
    determinant = uv1[:, 0] * uv2[:, 1] - uv1[:, 1] * uv2[:, 0]
    scale = np.divide(1, determinant, out=np.zeros_like(determinant), where=abs(determinant) > 1e-12)
    tangent = (edge1 * uv2[:, 1:2] - edge2 * uv1[:, 1:2]) * scale[:, None]
    bitangent = (edge2 * uv1[:, 0:1] - edge1 * uv2[:, 0:1]) * scale[:, None]
    accumulated_t, accumulated_b = np.zeros_like(positions), np.zeros_like(positions)
    for corners in faces.T:
        np.add.at(accumulated_t, corners, tangent)
        np.add.at(accumulated_b, corners, bitangent)
    accumulated_t -= normals * (normals * accumulated_t).sum(axis=1, keepdims=True)
    lengths = np.linalg.norm(accumulated_t, axis=1)
    singular = lengths < 1e-12
    if np.any(singular):
        axes = np.eye(3)[np.argmin(np.abs(normals[singular]), axis=1)]
        accumulated_t[singular] = np.cross(axes, normals[singular])
        lengths = np.linalg.norm(accumulated_t, axis=1)
    accumulated_t /= np.maximum(lengths[:, None], 1e-12)
    sign = np.where((np.cross(normals, accumulated_t) * accumulated_b).sum(axis=1) < 0, -1, 1)
    return np.column_stack((accumulated_t, sign))


def packed_mesh(mesh_id, mesh, material_slot, ao_bake=None):
    """Write one indexed material primitive, splitting vertices at Blender face corners."""
    mesh.calc_loop_triangles()
    triangles = [tri for tri in mesh.loop_triangles if tri.material_index == material_slot]
    loops, indices = np.unique(
        np.array([idx for tri in triangles for idx in tri.loops], dtype=np.int32),
        return_inverse=True,
    )
    vertices = column(mesh.loops, "vertex_index", 1, np.int32)[loops]
    positions = column(mesh.vertices, "co", 3)[vertices]
    normals = column(mesh.corner_normals, "vector", 3)[loops]
    uv_layer = mesh.uv_layers.active
    tangents = np.zeros((len(loops), 4), dtype=np.float32)
    tangents[:, 0] = tangents[:, 3] = 1
    if uv_layer and len(loops):
        uv0 = column(uv_layer.uv, "vector", 2)[loops]
        if all(face.loop_total <= 4 for face in mesh.polygons):
            mesh.calc_tangents(uvmap=uv_layer.name)
            tangents[:, :3] = column(mesh.loops, "tangent", 3)[loops]
            tangents[:, 3] = column(mesh.loops, "bitangent_sign", 1)[loops]
        else:
            tangents = triangulated_tangents(positions, normals, uv0, indices)
    else:
        uv0 = np.zeros((len(loops), 2), dtype=np.float32)

    face_for_loop = np.empty(len(mesh.loops), dtype=np.int32)
    for face in mesh.polygons:
        face_for_loop[face.loop_start:face.loop_start + face.loop_total] = face.index
    domain_indices = {"POINT": vertices, "CORNER": loops, "FACE": face_for_loop[loops],
                      "EDGE": column(mesh.loops, "edge_index", 1, np.int32)[loops]}
    active_color = mesh.color_attributes.active_color
    colors = None
    attrs = []
    for attribute, _kind, values in attributes(mesh):
        stream = values[domain_indices[attribute.domain]]
        if active_color and attribute.name == active_color.name:
            colors = stream
        width = 1 if stream.ndim == 1 else stream.shape[1]
        attrs.append(packed_string(attribute.name) + struct.pack("<I", width) + floats(stream))

    if ao_bake is not None:
        if mesh.attributes.get(occlusion.ATTRIBUTE):
            raise ValueError(f"{mesh.name}: generated AO attribute conflicts with {occlusion.ATTRIBUTE}")
        ao = occlusion.local_visibility(mesh, positions, normals, ao_bake)
        attrs.append(packed_string(occlusion.ATTRIBUTE) + struct.pack("<I", 1) + floats(ao))

    morphs = []
    if mesh.shape_keys:
        if not mesh.shape_keys.use_relative:
            raise ValueError(f"{mesh.name}: absolute shape keys are unsupported")
        for key in list(mesh.shape_keys.key_blocks)[1:]:
            delta = column(key.data, "co", 3) - column(key.relative_key.data, "co", 3)
            morphs.append(packed_string(key.name) + floats(delta[vertices]))
    return b"".join([
        struct.pack("<I", mesh_id), packed_string(mesh.name),
        struct.pack("<5I", len(loops), len(indices), int(colors is not None), len(attrs), len(morphs)),
        floats(positions), floats(normals), floats(uv0), floats(tangents),
        floats(colors) if colors is not None else b"", *attrs, *morphs,
        np.ascontiguousarray(indices, dtype="<u4").tobytes(),
    ])
