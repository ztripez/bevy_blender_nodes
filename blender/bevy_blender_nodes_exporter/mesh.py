"""Convert Blender mesh and curve datablocks to schema 2 geometry and mesh packs."""

import struct
import numpy as np

from . import occlusion


ATTRIBUTE_TYPES = {
    "FLOAT": ("Float", "value", 1, np.float32),
    "INT": ("Int", "value", 1, np.int32),
    "BOOLEAN": ("Bool", "value", 1, np.bool_),
    "FLOAT2": ("Vec2", "vector", 2, np.float32),
    "FLOAT_VECTOR": ("Vec3", "vector", 3, np.float32),
    "FLOAT_COLOR": ("Color", "color", 4, np.float32),
    "BYTE_COLOR": ("Color", "color", 4, np.float32),
}


def column(collection, field, width, dtype=np.float32):
    """Read an RNA collection property as a contiguous numeric array."""
    array = np.empty((len(collection), width), dtype=dtype)
    if len(collection):
        collection.foreach_get(field, array.ravel())
    return array if width != 1 else array[:, 0]


# Internal layers Blender's own geometry comparator ignores (`ignored_attribute` in
# `blenkernel/intern/geometry_compare.cc`): UV selection and pin state, editor-only.
COMPARE_IGNORED_INTERNAL = (".uv_select_vert", ".uv_select_edge", ".uv_select_face")


# Position and topology layers, exported through dedicated fields instead.
TOPOLOGY_ATTRIBUTES = ("position", ".edge_verts", ".corner_vert", ".corner_edge")


def carried_internal(name):
    """Whether an internal (dot-prefixed) attribute is carried into node evaluation."""
    return not (name.startswith(".pn.") or name.startswith(".a_") or name in COMPARE_IGNORED_INTERNAL)


def attributes(mesh, include_internal=False):
    """Yield named attributes on supported polygon-mesh domains.

    User attributes always; internal ones such as `.sculpt_mask`, `.sculpt_face_set` and
    `.select_vert` only with `include_internal`, for a mesh that feeds node evaluation:
    Blender's nodes carry those through like any other attribute.
    """
    for attr in mesh.attributes:
        if attr.name in TOPOLOGY_ATTRIBUTES or getattr(attr, "is_required", False):
            continue
        if attr.is_internal and not (include_internal and carried_internal(attr.name)):
            continue
        if attr.data_type not in ATTRIBUTE_TYPES:
            raise ValueError(f"{mesh.name}.{attr.name}: unsupported {attr.data_type} mesh attribute")
        kind, field, width, dtype = ATTRIBUTE_TYPES[attr.data_type]
        yield attr, kind, column(attr.data, field, width, dtype)


def vertex_group_attributes(mesh, group_names):
    """Vertex groups as float point attributes, the way Blender's nodes read them.

    Geometry Nodes see each vertex group as a float `POINT` attribute, with weight 0 where a
    vertex is not in the group, and carry it through like any other attribute.
    """
    weights = np.zeros((len(group_names), len(mesh.vertices)), dtype=np.float32)
    if group_names:
        for vert in mesh.vertices:
            for elem in vert.groups:
                if 0 <= elem.group < len(group_names):
                    weights[elem.group, vert.index] = elem.weight
    return [{"name": name, "domain": "Point", "values": {"Float": weights[i].tolist()}}
            for i, name in enumerate(group_names)]


def geometry_mesh(mesh, material_slots, vertex_groups=()):
    """Extract indexed polygons, per-face materials and typed domain attributes.

    `vertex_groups` names the object's vertex groups (`obj.vertex_groups`), which the mesh
    datablock's attribute collection does not list.
    """
    offsets = [face.loop_start for face in mesh.polygons]
    if offsets:
        offsets.append(len(mesh.loops))
    uv_layer = mesh.uv_layers.active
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
        "attributes": [{"name": a.name, "domain": a.domain.title(), "values": {k: v.tolist()}}
                       for a, k, v in attributes(mesh, include_internal=True)]
        + vertex_group_attributes(mesh, list(vertex_groups)),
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
