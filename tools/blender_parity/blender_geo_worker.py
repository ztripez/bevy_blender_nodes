"""Persistent Blender worker for Geometry Nodes upstream parity tests.

Runs in two phases inside Blender 5.2.0:
  - `--mode export`: opens each upstream .blend fixture, inspects `test_object` and
    `expected_object`, and exports `test_object` via `bevy_blender_nodes_exporter`.
  - `--mode compare`: opens each fixture that evaluated in `bevy-blender-nodes eval`,
    reconstructs `bpy.types.Mesh` (or `Curves` / `PointCloud`) from `geo.json`, and
    runs Blender's exact `expected_object.data.unit_test_compare(..., threshold=1e-4)`
    plus `validate()`.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import traceback

import bpy

ROOT = Path(__file__).resolve().parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "blender"))

from bevy_blender_nodes_exporter.extractor import extract_project  # noqa: E402
from bevy_blender_nodes_exporter.graphs import walk_trees  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from geo_diff import THRESHOLD, diff_geometries  # noqa: E402

# `foreach_get` property and component count per Blender attribute data type.
ATTR_READERS = {
    "FLOAT": ("value", 1),
    "INT": ("value", 1),
    "INT8": ("value", 1),
    "BOOLEAN": ("value", 1),
    "FLOAT2": ("vector", 2),
    "INT32_2D": ("value", 2),
    "INT16_2D": ("value", 2),
    "FLOAT_VECTOR": ("vector", 3),
    "FLOAT_COLOR": ("color", 4),
    "BYTE_COLOR": ("color", 4),
    "QUATERNION": ("value", 4),
    "FLOAT4X4": ("value", 16),
}
# Editor selection layers `from_pydata` allocates on its own.
PYDATA_SELECTION = (".select_vert", ".select_edge", ".select_poly")
SNAPSHOT_DOMAINS = ("POINT", "EDGE", "FACE", "CORNER", "CURVE", "INSTANCE")


def collect_modifier_nodes(obj) -> list[str]:
    """Collect sorted unique bl_idnames across the object's Geometry Nodes modifier trees."""
    ids: set[str] = set()
    for mod in obj.modifiers:
        if mod.type == "NODES" and mod.node_group:
            for tree in walk_trees(mod.node_group):
                for node in tree.nodes:
                    ids.add(node.bl_idname)
    return sorted(ids)


def run_export(jobs: list[dict], out_path: Path) -> None:
    results: list[dict] = []
    for job in jobs:
        test_id = job["test_id"]
        blend_path = job["blend_path"]
        ir_path = Path(job["ir_path"])
        record: dict = {
            "test_id": test_id,
            "blend_path": blend_path,
            "ir_path": str(ir_path),
            "nodes": [],
        }
        try:
            bpy.ops.wm.open_mainfile(filepath=blend_path, load_ui=False)
        except Exception as exc:
            record["stage"] = "SKIP_NON_MODIFIER"
            record["detail"] = f"open_mainfile failed: {exc}"
            results.append(record)
            continue

        test_obj = bpy.data.objects.get("test_object")
        exp_obj = bpy.data.objects.get("expected_object")
        if test_obj is None or exp_obj is None:
            record["stage"] = "SKIP_NON_MODIFIER"
            record["detail"] = "missing test_object or expected_object"
            results.append(record)
            continue

        record["test_type"] = test_obj.type
        record["expected_type"] = exp_obj.type
        record["allow_index_change"] = bool(test_obj.get("allow_index_change"))
        record["nodes"] = collect_modifier_nodes(test_obj)

        if exp_obj.type not in {"MESH", "CURVE", "CURVES", "POINTCLOUD"}:
            record["stage"] = "SKIP_NON_MODIFIER"
            record["detail"] = f"unsupported expected_object type {exp_obj.type}"
            results.append(record)
            continue

        mods = [m for m in test_obj.modifiers if m.type == "NODES" and m.node_group]
        if not mods:
            record["stage"] = "SKIP_NON_MODIFIER"
            record["detail"] = "test_object has no Geometry Nodes modifier"
            results.append(record)
            continue

        try:
            ir_path.parent.mkdir(parents=True, exist_ok=True)
            extract_project(test_obj, ir_path, export_pack=True)
            record["stage"] = "EXPORTED"
        except Exception as exc:
            record["stage"] = "XFAIL_UNSUPPORTED_EXPORT"
            record["detail"] = str(exc)
        results.append(record)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2))


def geo_edge_order(mesh, geo_edges: list) -> list[int] | None:
    """Map each edge of the rebuilt mesh to its index in geo-bevy's edge list.

    `from_pydata` derives face edges itself, in its own order, so geo-bevy's EDGE attribute
    values must be permuted onto the rebuilt edges. None if the edge sets do not match.
    """
    index = {}
    for i, (a, b) in enumerate(geo_edges):
        index.setdefault((min(int(a), int(b)), max(int(a), int(b))), i)
    if len(index) != len(geo_edges) or len(geo_edges) != len(mesh.edges):
        return None
    order = []
    for edge in mesh.edges:
        a, b = edge.vertices
        i = index.get((min(a, b), max(a, b)))
        if i is None:
            return None
        order.append(i)
    return order


def build_mesh_from_geo(geo: dict, expected_mesh) -> bpy.types.Mesh:
    """Reconstruct a Blender Mesh datablock from geo-bevy's evaluated GeoData JSON."""
    mesh = bpy.data.meshes.new("_GeoBevyActual")
    mesh_data = geo.get("mesh")
    if mesh_data is None:
        mesh.from_pydata([], [], [])
        mesh.update()
        return mesh

    positions = [tuple(p) for p in mesh_data.get("positions", [])]
    offsets = mesh_data.get("face_offsets", [])
    corners = mesh_data.get("face_corners", [])
    faces = [
        tuple(corners[offsets[i]:offsets[i + 1]])
        for i in range(max(0, len(offsets) - 1))
    ]
    face_edge_set: set[tuple[int, int]] = set()
    for poly in faces:
        n = len(poly)
        for i in range(n):
            a, b = poly[i], poly[(i + 1) % n]
            face_edge_set.add((a, b) if a <= b else (b, a))

    raw_edges = mesh_data.get("edges", [])
    if faces:
        loose_edges = [
            (int(a), int(b))
            for a, b in raw_edges
            if ((int(a), int(b)) if int(a) <= int(b) else (int(b), int(a))) not in face_edge_set
        ]
        # Pass only loose edges when faces exist; Blender constructs polygon edges itself.
        if loose_edges:
            mesh.from_pydata(positions, loose_edges, faces)
        else:
            mesh.from_pydata(positions, [], faces)
    else:
        mesh.from_pydata(positions, [(int(a), int(b)) for a, b in raw_edges], [])

    mesh.update()

    # `from_pydata` allocates editor selection attributes that `modifier_apply` omits.
    for sel_attr in PYDATA_SELECTION:
        if sel_attr in mesh.attributes and sel_attr not in expected_mesh.attributes:
            mesh.attributes.remove(mesh.attributes[sel_attr])

    # Face-less meshes created via `from_pydata` omit empty corner topology attributes that
    # Blender's C++ `BKE_mesh_new_nomain` allocates.
    if len(mesh.polygons) == 0:
        for cname in (".corner_vert", ".corner_edge"):
            if cname in expected_mesh.attributes and cname not in mesh.attributes:
                mesh.attributes.new(cname, "INT", "CORNER")
    # Likewise edge-less meshes omit the empty `.edge_verts` layer and vertex-less ones the
    # empty `position` layer, which `BKE_mesh_new_nomain` always allocates.
    if len(mesh.edges) == 0 and ".edge_verts" in expected_mesh.attributes and ".edge_verts" not in mesh.attributes:
        mesh.attributes.new(".edge_verts", "INT32_2D", "EDGE")
    if len(mesh.vertices) == 0 and "position" in expected_mesh.attributes and "position" not in mesh.attributes:
        mesh.attributes.new("position", "FLOAT_VECTOR", "POINT")

    # geo-bevy's face materials index the project-wide `materials` name table, while Blender's
    # `material_index` is local to each mesh's slot list. Rebuild the slots from the expected
    # mesh and point every face at the slot holding its material, appending materials Blender
    # does not have; a face with a different material still gets a different index. Index 0 is
    # the exporter's default for generated geometry (the object's first slot), so when its name
    # holds no slot it stays on slot 0, as it always did. An object without a first material
    # gets an unnamed index 0 instead, which goes to an empty slot.
    exp_mats = list(expected_mesh.materials)
    for mat in exp_mats:
        mesh.materials.append(mat)
    slot_of = {}
    for slot, mat in enumerate(exp_mats):
        if mat is not None:
            slot_of.setdefault(mat.name, slot)
    geo_mats = geo.get("materials", [])
    local_index = {}
    for global_index, mat_name in enumerate(geo_mats):
        if mat_name == "":
            continue
        if mat_name not in slot_of and global_index == 0 and exp_mats:
            local_index[0] = 0
            continue
        if mat_name not in slot_of:
            mat = bpy.data.materials.get(mat_name) or bpy.data.materials.new(mat_name)
            mesh.materials.append(mat)
            slot_of[mat_name] = len(mesh.materials) - 1
        local_index[global_index] = slot_of[mat_name]
    # The exporter's "no material" entry (empty name) is Blender's empty slot, or no slot at all.
    if "" in geo_mats:
        slots = list(mesh.materials)
        if None in slots:
            empty = slots.index(None)
        elif slots:
            mesh.materials.append(None)
            empty = len(slots)
        else:
            empty = 0
        local_index[geo_mats.index("")] = empty

    face_materials = [local_index.get(m, m) for m in mesh_data.get("face_materials", [])]
    if len(face_materials) == len(mesh.polygons) and len(mesh.polygons) > 0:
        if any(m != 0 for m in face_materials) or "material_index" in expected_mesh.attributes:
            mesh.polygons.foreach_set("material_index", face_materials)

    # `from_pydata` shades every face flat, creating `sharp_face`. In Blender a missing
    # `sharp_face` means every face is smooth, and geo-bevy's `face_smooth` has no separate
    # "attribute absent" state. So an all-smooth result is stored as Blender's expected mesh
    # stores it (no attribute, or an all-false one), while any flat face always writes
    # `sharp_face`, so a flat-vs-smooth difference cannot be hidden by dropping it.
    face_smooth = mesh_data.get("face_smooth", [])
    if len(face_smooth) == len(mesh.polygons) and len(mesh.polygons) > 0:
        if not all(face_smooth) or "sharp_face" in expected_mesh.attributes:
            mesh.polygons.foreach_set("use_smooth", face_smooth)
        elif "sharp_face" in mesh.attributes:
            mesh.attributes.remove(mesh.attributes["sharp_face"])
    elif "sharp_face" in mesh.attributes and "sharp_face" not in expected_mesh.attributes:
        mesh.attributes.remove(mesh.attributes["sharp_face"])

    corner_uvs = mesh_data.get("corner_uvs", [])
    if len(corner_uvs) == len(mesh.loops) and len(mesh.loops) > 0 and expected_mesh.uv_layers:
        uv_name = expected_mesh.uv_layers[0].name
        uv_layer = mesh.uv_layers.new(name=uv_name)
        flat_uv = [c for uv in corner_uvs for c in uv]
        uv_layer.uv.foreach_set("vector", flat_uv)

    skip_builtin = {
        "position",
        ".edge_verts",
        "material_index",
        "sharp_face",
        ".corner_vert",
        ".corner_edge",
    }
    if mesh.uv_layers:
        skip_builtin.add(mesh.uv_layers[0].name)

    domain_counts = {
        "POINT": len(mesh.vertices),
        "EDGE": len(mesh.edges),
        "FACE": len(mesh.polygons),
        "CORNER": len(mesh.loops),
    }

    edge_order = geo_edge_order(mesh, mesh_data.get("edges", []))

    for attr in mesh_data.get("attributes", []):
        name = attr["name"]
        domain = attr["domain"]
        dtype = attr["data_type"]
        values = attr["values"]
        if name in skip_builtin or domain not in domain_counts:
            continue
        if len(values) != domain_counts[domain]:
            continue
        if domain == "EDGE" and edge_order is not None:
            values = [values[i] for i in edge_order]
        # Match expected attribute storage type when compatible (e.g. FLOAT2 / BYTE_COLOR).
        exp_attr = expected_mesh.attributes.get(name)
        target_type = dtype
        if exp_attr is not None and exp_attr.domain == domain:
            if exp_attr.data_type in {"FLOAT2", "FLOAT_VECTOR", "FLOAT_COLOR", "BYTE_COLOR", "FLOAT", "INT", "BOOLEAN", "QUATERNION", "FLOAT4X4"}:
                target_type = exp_attr.data_type
        if name in PYDATA_SELECTION and name in mesh.attributes:
            # `from_pydata` filled this with its own default selection; geo-bevy's values win.
            mesh.attributes.remove(mesh.attributes[name])
        if name in mesh.attributes:
            continue
        battr = mesh.attributes.new(name=name, type=target_type, domain=domain)
        if target_type in {"FLOAT", "INT", "BOOLEAN"}:
            battr.data.foreach_set("value", values)
        elif target_type == "QUATERNION":
            flat = [c for v in values for c in (v[:4] if isinstance(v, list) else (1.0, 0.0, 0.0, 0.0))]
            battr.data.foreach_set("value", flat)
        elif target_type == "FLOAT4X4":
            flat = [c for v in values for c in (v[:16] if isinstance(v, list) else (1.0,0.0,0.0,0.0, 0.0,1.0,0.0,0.0, 0.0,0.0,1.0,0.0, 0.0,0.0,0.0,1.0))]
            battr.data.foreach_set("value", flat)
        elif target_type == "FLOAT2":
            flat = [c for v in values for c in (v[:2] if isinstance(v, list) else (v, 0.0))]
            battr.data.foreach_set("vector", flat)
        elif target_type == "FLOAT_VECTOR":
            flat = [c for v in values for c in (v[:3] if isinstance(v, list) else (v, v, v))]
            battr.data.foreach_set("vector", flat)
        elif target_type in {"FLOAT_COLOR", "BYTE_COLOR"}:
            flat = [
                c
                for v in values
                for c in (
                    (v[0], v[1], v[2], v[3] if len(v) > 3 else 1.0)
                    if isinstance(v, list)
                    else (v, v, v, 1.0)
                )
            ]
            battr.data.foreach_set("color", flat)

    mesh.update()
    return mesh


def read_attribute_values(attr, size: int) -> list | None:
    """Read a Blender attribute's values as plain Python values, or None if unreadable."""
    reader = ATTR_READERS.get(attr.data_type)
    if reader is None or size == 0:
        return [] if reader is not None else None
    prop, ncomp = reader
    flat = [0] * (size * ncomp) if attr.data_type in {"INT", "INT8", "BOOLEAN", "INT32_2D", "INT16_2D"} else [0.0] * (size * ncomp)
    try:
        attr.data.foreach_get(prop, flat)
    except Exception:
        return None
    if attr.data_type == "BOOLEAN":
        return [bool(v) for v in flat]
    if ncomp == 1:
        return flat
    return [flat[i:i + ncomp] for i in range(0, len(flat), ncomp)]


def vertex_group_attributes(mesh, group_names: list[str]) -> dict[str, dict]:
    """Vertex groups as float POINT attributes, as Blender's mesh AttributeAccessor lists them.

    `mesh.attributes` omits them, but `unit_test_compare` sees every name in the mesh's
    vertex group list, with weight 0 where a vertex is not in the group.
    """
    weights = [[0.0] * len(mesh.vertices) for _ in group_names]
    for vert in mesh.vertices:
        for elem in vert.groups:
            if 0 <= elem.group < len(group_names):
                weights[elem.group][vert.index] = elem.weight
    return {
        name: {"domain": "POINT", "data_type": "FLOAT", "values": weights[i]}
        for i, name in enumerate(group_names)
    }


def snapshot_geometry(data, vertex_groups: list[str] | None = None) -> dict:
    """Snapshot a Mesh, Curves or PointCloud datablock for `geo_diff.diff_geometries`.

    Reads the same `data.attributes` collection Blender's `unit_test_compare` walks, so
    built-in and internal (dot-prefixed) attributes are included. A mesh's vertex groups
    are not in that collection; pass their names (`obj.vertex_groups`) to include them.
    """
    group = data.attributes
    counts: dict[str, int] = {}
    for domain in SNAPSHOT_DOMAINS:
        try:
            counts[domain] = int(group.domain_size(domain))
        except Exception:
            continue
    if isinstance(data, bpy.types.Mesh):
        counts.update(
            POINT=len(data.vertices), EDGE=len(data.edges), FACE=len(data.polygons), CORNER=len(data.loops)
        )
    attributes: dict[str, dict] = {}
    for attr in group:
        size = counts.get(attr.domain, len(attr.data))
        attributes[attr.name] = {
            "domain": attr.domain,
            "data_type": attr.data_type,
            "values": read_attribute_values(attr, size),
        }
    if vertex_groups and isinstance(data, bpy.types.Mesh):
        for name, info in vertex_group_attributes(data, vertex_groups).items():
            attributes.setdefault(name, info)
    return {"counts": counts, "attributes": attributes}


def snapshot_point_cloud_geo(pc: dict | None) -> dict:
    """Snapshot geo-bevy's evaluated point cloud JSON in the `geo_diff` format."""
    pc = pc or {}
    positions = pc.get("positions", [])
    attributes = {"position": {"domain": "POINT", "data_type": "FLOAT_VECTOR", "values": positions}}
    if pc.get("radii"):
        attributes["radius"] = {"domain": "POINT", "data_type": "FLOAT", "values": pc["radii"]}
    for attr in pc.get("attributes", []):
        attributes.setdefault(
            attr["name"], {"domain": attr["domain"], "data_type": attr["data_type"], "values": attr["values"]}
        )
    return {"counts": {"POINT": len(positions)}, "attributes": attributes}


def safe_diff(expected_fn, actual_fn) -> dict:
    """Run `diff_geometries` on lazily built snapshots; a failure becomes an `error` entry.

    With an `actual_fn` returning None, `expected_fn` must return the finished diff.
    """
    try:
        actual = actual_fn()
        if actual is None:
            return expected_fn()
        return diff_geometries(expected_fn(), actual)
    except Exception as exc:
        return {"error": f"diff failed: {exc}"}


def legacy_curve_count_diff(geo: dict, exp_obj) -> dict:
    """Count-only diff for a legacy CURVE expected_object, which has no attribute API."""
    exp_eval = exp_obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
    exp_splines = list(exp_eval.data.splines)
    exp_points = sum(len(sp.bezier_points if sp.type == "BEZIER" else sp.points) for sp in exp_splines)
    splines = geo.get("curves", [])
    act_points = sum(len(sp.get("positions", [])) for sp in splines)
    return diff_geometries(
        {"counts": {"CURVE": len(exp_splines), "POINT": exp_points}, "attributes": {}},
        {"counts": {"CURVE": len(splines), "POINT": act_points}, "attributes": {}},
    )


def compare_legacy_curve(geo: dict, exp_obj) -> tuple[bool, str]:
    """Compare evaluated curves against a legacy Blender CURVE expected_object."""
    splines = geo.get("curves", [])
    depsgraph = bpy.context.evaluated_depsgraph_get()
    exp_eval = exp_obj.evaluated_get(depsgraph)
    exp_splines = list(exp_eval.data.splines)
    if len(splines) != len(exp_splines):
        return False, f"Curve spline count mismatch: got {len(splines)}, expected {len(exp_splines)}"
    for idx, (got, exp) in enumerate(zip(splines, exp_splines)):
        if bool(got.get("cyclic", False)) != bool(exp.use_cyclic_u):
            return False, f"Spline {idx} cyclic mismatch"
        exp_pts = [tuple(p.co[:3]) for p in (exp.bezier_points if exp.type == "BEZIER" else exp.points)]
        got_pts = got.get("positions", [])
        if len(got_pts) != len(exp_pts):
            return False, f"Spline {idx} point count mismatch: got {len(got_pts)}, expected {len(exp_pts)}"
        for pi, (gp, ep) in enumerate(zip(got_pts, exp_pts)):
            if any(abs(gp[k] - ep[k]) > THRESHOLD for k in range(3)):
                return False, f"Spline {idx} point {pi} differs: {gp} vs {ep}"
    return True, "Same"


def compare_point_cloud(geo: dict, exp_obj) -> tuple[bool, str]:
    """Compare evaluated point cloud against a Blender POINTCLOUD expected_object."""
    pc = geo.get("point_cloud")
    exp_pts = exp_obj.data.points
    if pc is None:
        return (len(exp_pts) == 0, "Same" if len(exp_pts) == 0 else f"Empty cloud vs {len(exp_pts)} expected")
    got_pos = pc.get("positions", [])
    if len(got_pos) != len(exp_pts):
        return False, f"Point count mismatch: got {len(got_pos)}, expected {len(exp_pts)}"
    for i, (gp, ep) in enumerate(zip(got_pos, exp_pts)):
        if any(abs(gp[k] - ep.co[k]) > THRESHOLD for k in range(3)):
            return False, f"Point {i} position differs: {gp} vs {tuple(ep.co)}"
    return True, "Same"


def run_compare(jobs: list[dict], out_path: Path) -> None:
    results: list[dict] = []
    for job in jobs:
        test_id = job["test_id"]
        blend_path = job["blend_path"]
        geo_path = Path(job["geo_path"])
        record = {"test_id": test_id}
        try:
            bpy.ops.wm.open_mainfile(filepath=blend_path, load_ui=False)
            test_obj = bpy.data.objects["test_object"]
            exp_obj = bpy.data.objects["expected_object"]
            allow_index_change = bool(test_obj.get("allow_index_change"))
            geo = json.loads(geo_path.read_text())

            if exp_obj.type == "MESH":
                actual_mesh = build_mesh_from_geo(geo, exp_obj.data)
                try:
                    cmp_result = exp_obj.data.unit_test_compare(mesh=actual_mesh, threshold=THRESHOLD)
                    if cmp_result != "Same":
                        # Diff only after Blender's comparator has failed, against the very
                        # mesh it compared, before `validate()` can change it.
                        record["diff"] = safe_diff(
                            lambda: snapshot_geometry(exp_obj.data, [vg.name for vg in exp_obj.vertex_groups]),
                            lambda: snapshot_geometry(actual_mesh),
                        )
                    invalid = actual_mesh.validate(verbose=False)
                finally:
                    bpy.data.meshes.remove(actual_mesh)
                ok = cmp_result == "Same" or (
                    allow_index_change
                    and cmp_result == "The geometries are the same up to a change of indices"
                )
                if ok and invalid:
                    ok = False
                    cmp_result = "Invalid Mesh (mesh.validate() returned True)"
                    record["diff"] = {"error": "mesh.validate() reported an invalid mesh"}
                record["status"] = "PASS" if ok else "XFAIL_COMPARE"
                record["detail"] = cmp_result
                if ok:
                    record.pop("diff", None)
            elif exp_obj.type == "CURVE":
                ok, detail = compare_legacy_curve(geo, exp_obj)
                record["status"] = "PASS" if ok else "XFAIL_COMPARE"
                record["detail"] = detail
                if not ok:
                    record["diff"] = safe_diff(lambda: legacy_curve_count_diff(geo, exp_obj), lambda: None)
            elif exp_obj.type == "POINTCLOUD":
                ok, detail = compare_point_cloud(geo, exp_obj)
                record["status"] = "PASS" if ok else "XFAIL_COMPARE"
                record["detail"] = detail
                if not ok:
                    record["diff"] = safe_diff(
                        lambda: snapshot_geometry(exp_obj.data),
                        lambda: snapshot_point_cloud_geo(geo.get("point_cloud")),
                    )
            else:
                record["status"] = "SKIP_NON_MODIFIER"
                record["detail"] = f"comparison for {exp_obj.type} not implemented yet"
        except Exception as exc:
            record["status"] = "XFAIL_COMPARE"
            record["detail"] = f"compare error: {exc}\n{traceback.format_exc(limit=3)}"
            record.setdefault("diff", {"error": f"compare error: {exc}"})
        results.append(record)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2))


def main() -> int:
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("export", "compare"), required=True)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args(argv)
    jobs = json.loads(args.manifest.read_text())
    if args.mode == "export":
        run_export(jobs, args.out)
    else:
        run_compare(jobs, args.out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
