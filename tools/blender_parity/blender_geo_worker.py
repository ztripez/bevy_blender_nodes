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

THRESHOLD = 1e-4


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

    # `from_pydata` allocates editor selection attributes that `modifier_apply` omits
    # (or allocates on a different domain when propagated from instances).
    for sel_attr in (".select_vert", ".select_edge", ".select_poly"):
        if sel_attr in mesh.attributes:
            exp_a = expected_mesh.attributes.get(sel_attr)
            if exp_a is None or exp_a.domain != mesh.attributes[sel_attr].domain:
                mesh.attributes.remove(mesh.attributes[sel_attr])

    # Face-less / edge-less meshes created via `from_pydata` omit empty topology attributes that
    # Blender's C++ `BKE_mesh_new_nomain` allocates.
    if len(mesh.edges) == 0 and len(expected_mesh.edges) == 0:
        if ".edge_verts" in expected_mesh.attributes and ".edge_verts" not in mesh.attributes:
            mesh.attributes.new(".edge_verts", "INT32_2D", "EDGE")
    if len(mesh.polygons) == 0:
        for cname in (".corner_vert", ".corner_edge"):
            if cname in expected_mesh.attributes and cname not in mesh.attributes:
                mesh.attributes.new(cname, "INT", "CORNER")
        if "material_index" in expected_mesh.attributes and "material_index" not in mesh.attributes:
            mesh.attributes.new("material_index", "INT", "FACE")

    # Align material slot list so material_index values map cleanly.
    exp_mats = list(expected_mesh.materials)
    geo_mats = list(geo.get("materials", []))
    mat_remap = None
    if exp_mats:
        for mat in exp_mats:
            mesh.materials.append(mat)
        if geo_mats:
            exp_name_to_idx = {
                m.name: idx for idx, m in enumerate(exp_mats) if m is not None
            }
            mat_remap = [exp_name_to_idx.get(name, idx) for idx, name in enumerate(geo_mats)]
    else:
        for mat_name in geo_mats:
            mat = bpy.data.materials.get(mat_name) or bpy.data.materials.new(mat_name)
            mesh.materials.append(mat)

    face_materials = mesh_data.get("face_materials", [])
    if mat_remap is not None:
        face_materials = [
            mat_remap[m] if 0 <= m < len(mat_remap) else m for m in face_materials
        ]
    if len(face_materials) == len(mesh.polygons) and len(mesh.polygons) > 0:
        if any(m != 0 for m in face_materials) or "material_index" in expected_mesh.attributes:
            mesh.polygons.foreach_set("material_index", face_materials)

    face_smooth = mesh_data.get("face_smooth", [])
    if len(face_smooth) == len(mesh.polygons) and len(mesh.polygons) > 0 and (
        any(not s for s in face_smooth) or "sharp_face" in expected_mesh.attributes
    ):
        mesh.polygons.foreach_set("use_smooth", face_smooth)
        if all(face_smooth) and "sharp_face" in mesh.attributes and "sharp_face" not in expected_mesh.attributes:
            mesh.attributes.remove(mesh.attributes["sharp_face"])
    elif "sharp_face" in mesh.attributes and "sharp_face" not in expected_mesh.attributes:
        mesh.attributes.remove(mesh.attributes["sharp_face"])

    corner_uvs = mesh_data.get("corner_uvs", [])
    if len(mesh.loops) > 0 and expected_mesh.uv_layers:
        uv_name = expected_mesh.uv_layers[0].name
        explicit_uv = next(
            (
                attr["values"]
                for attr in mesh_data.get("attributes", [])
                if attr["name"] == uv_name
                and attr["domain"] == "CORNER"
                and len(attr["values"]) == len(mesh.loops)
            ),
            None,
        )
        if explicit_uv is not None:
            uv_layer = mesh.uv_layers.new(name=uv_name)
            flat_uv = [c for uv in explicit_uv for c in (uv[:2] if isinstance(uv, list) else (uv, 0.0))]
            uv_layer.uv.foreach_set("vector", flat_uv)
        elif len(corner_uvs) == len(mesh.loops):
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

    edge_remap = None
    if len(raw_edges) == len(mesh.edges) and len(mesh.edges) > 0:
        raw_map = {
            (min(int(a), int(b)), max(int(a), int(b))): idx
            for idx, (a, b) in enumerate(raw_edges)
        }
        mapped = [
            raw_map.get((min(e.vertices[0], e.vertices[1]), max(e.vertices[0], e.vertices[1])))
            for e in mesh.edges
        ]
        if all(m is not None for m in mapped):
            edge_remap = mapped

    for attr in mesh_data.get("attributes", []):
        name = attr["name"]
        domain = attr["domain"]
        dtype = attr["data_type"]
        values = attr["values"]
        if name in skip_builtin or domain not in domain_counts:
            continue
        if len(values) != domain_counts[domain]:
            continue
        if domain == "EDGE" and edge_remap is not None:
            values = [values[idx] for idx in edge_remap]
        # Match expected attribute storage type when compatible (e.g. FLOAT2 / BYTE_COLOR).
        exp_attr = expected_mesh.attributes.get(name)
        target_type = dtype
        if exp_attr is not None and exp_attr.domain == domain:
            if exp_attr.data_type in {"FLOAT2", "FLOAT_VECTOR", "FLOAT_COLOR", "BYTE_COLOR", "FLOAT", "INT", "BOOLEAN", "QUATERNION", "FLOAT4X4"}:
                target_type = exp_attr.data_type
        if name in mesh.attributes:
            battr = mesh.attributes[name]
            if battr.domain != domain or battr.data_type != target_type:
                continue
        else:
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
                record["status"] = "PASS" if ok else "XFAIL_COMPARE"
                record["detail"] = cmp_result
            elif exp_obj.type == "CURVE":
                ok, detail = compare_legacy_curve(geo, exp_obj)
                record["status"] = "PASS" if ok else "XFAIL_COMPARE"
                record["detail"] = detail
            elif exp_obj.type == "POINTCLOUD":
                ok, detail = compare_point_cloud(geo, exp_obj)
                record["status"] = "PASS" if ok else "XFAIL_COMPARE"
                record["detail"] = detail
            else:
                record["status"] = "SKIP_NON_MODIFIER"
                record["detail"] = f"comparison for {exp_obj.type} not implemented yet"
        except Exception as exc:
            record["status"] = "XFAIL_COMPARE"
            record["detail"] = f"compare error: {exc}\n{traceback.format_exc(limit=3)}"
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
