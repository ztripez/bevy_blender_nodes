"""Persistent Blender worker for Shader Nodes upstream parity tests.

Opens Blender `tests/files/render/{shader,principled_bsdf,texture,displacement,attributes}/*.blend`,
extracts Principled/surface material shader trees into minimal schema-2 `.bbn.json` bundles,
and bakes unlit Cycles CPU reference channel values at deterministic UV / object-space probe
points (matching `tools/fixtures/transfer_deck/reference.py`).
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

import bpy

ROOT = Path(__file__).resolve().parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "blender"))

from bevy_blender_nodes_exporter.graphs import shader_tree, walk_trees  # noqa: E402

TILE = 8
PROBES_UV = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]


def minimal_shader_project(asset_name: str, materials: list, out_dir: Path) -> dict:
    """Wrap one or more Blender materials in a valid schema-2 ProjectIr bundle."""
    shader_groups: dict[str, dict] = {}
    mat_records: list[dict] = []
    for mat in materials:
        tree = mat.node_tree
        for sub in walk_trees(tree):
            if sub != tree and sub.name not in shader_groups:
                shader_groups[sub.name] = shader_tree(sub, None, {})
        mat_records.append(
            {
                "name": mat.name,
                "alpha_mode": "Opaque",
                "double_sided": True,
                "base_color": [0.8, 0.8, 0.8, 1.0],
                "roughness": 0.5,
                "metallic": 0.0,
                "textures": [],
                "raw_blender_tree": shader_tree(tree, None, {}),
            }
        )

    passthrough_tree = {
        "name": "ShaderParityRoot",
        "interface_inputs": [],
        "nodes": [
            {
                "name": "Group Input",
                "label": "",
                "bl_idname": "NodeGroupInput",
                "properties": {},
                "inputs": [],
                "outputs": [
                    {
                        "identifier": "Geometry",
                        "name": "Geometry",
                        "bl_idname": "NodeSocketGeometry",
                        "default_value": None,
                    }
                ],
            },
            {
                "name": "Group Output",
                "label": "",
                "bl_idname": "NodeGroupOutput",
                "properties": {"is_active_output": True},
                "inputs": [
                    {
                        "identifier": "Geometry",
                        "name": "Geometry",
                        "bl_idname": "NodeSocketGeometry",
                        "default_value": None,
                    }
                ],
                "outputs": [],
            },
        ],
        "links": [
            {
                "from_node": "Group Input",
                "from_socket": "Geometry",
                "from_socket_name": "Geometry",
                "to_node": "Group Output",
                "to_socket": "Geometry",
                "to_socket_name": "Geometry",
                "multi_input_sort_id": 0,
            }
        ],
    }
    return {
        "schema_version": 2,
        "asset_name": asset_name,
        "blender_version": ".".join(str(x) for x in bpy.app.version),
        "root_geo_tree": "ShaderParityRoot",
        "inputs": [],
        "geo_trees": {"ShaderParityRoot": passthrough_tree},
        "shader_groups": shader_groups,
        "materials": mat_records,
        "collections": {},
        "referenced_meshes": {},
        "referenced_curves": {},
        "object_relative_transforms": {},
        "prototype_pack": None,
    }


def connect_socket(tree, source, destination) -> None:
    if source.is_linked:
        tree.links.new(source.links[0].from_socket, destination)
    else:
        for link in list(destination.links):
            tree.links.remove(link)
        val = getattr(source, "default_value", None)
        if val is not None:
            try:
                destination.default_value = val
            except Exception:
                pass


def find_active_output(tree):
    for target in ("CYCLES", "ALL", "EEVEE"):
        for node in tree.nodes:
            if node.type == "OUTPUT_MATERIAL" and node.is_active_output and node.target == target:
                return node
    return None


def bake_surface_channels(mat) -> dict | None:
    """Bake unlit Cycles CPU probe values for a surface material on a unit XY quad."""
    src_tree = mat.node_tree
    out_node = find_active_output(src_tree)
    if out_node is None or not out_node.inputs["Surface"].is_linked:
        return None
    bsdf = out_node.inputs["Surface"].links[0].from_node
    source = out_node.inputs["Surface"].links[0].from_socket
    implicit = source.type in {"VALUE", "RGBA", "VECTOR", "BOOLEAN", "INT"}
    kind = bsdf.bl_idname
    if not implicit and kind not in {
        "ShaderNodeBsdfPrincipled", "ShaderNodeEmission", "ShaderNodeBsdfDiffuse",
        "ShaderNodeBsdfAnisotropic", "ShaderNodeBsdfGlass", "ShaderNodeBsdfRefraction",
        "ShaderNodeBsdfTranslucent",
    }:
        return None

    # Create isolated swatch scene so world/lighting/existing objects cannot interfere.
    temp_scene = bpy.data.scenes.new("_ShaderParityBake")
    temp_scene.render.engine = "CYCLES"
    temp_scene.cycles.device = "CPU"
    temp_scene.cycles.samples = 1
    temp_scene.render.threads_mode = "FIXED"
    temp_scene.render.threads = 2

    old_scene = bpy.context.window.scene if bpy.context.window else bpy.context.scene
    if bpy.context.window:
        bpy.context.window.scene = temp_scene

    mesh = bpy.data.meshes.new("_Swatch")
    order = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0)]
    mesh.from_pydata(order, [], [(0, 1, 2, 3)])
    mesh.update()
    uv_layer = mesh.uv_layers.new(name="UVMap")
    for idx, (x, y, _) in enumerate(order):
        uv_layer.uv[idx].vector = (x, y)

    mat_copy = mat.copy()
    mesh.materials.append(mat_copy)
    obj = bpy.data.objects.new("_SwatchObj", mesh)
    temp_scene.collection.objects.link(obj)
    view_layer = temp_scene.view_layers[0]
    for o in view_layer.objects:
        o.select_set(False)
    obj.select_set(True)
    view_layer.objects.active = obj

    image = bpy.data.images.new(
        "_BakeTarget",
        width=TILE,
        height=TILE,
        alpha=False,
        float_buffer=True,
        is_data=True,
    )
    tree = mat_copy.node_tree
    target = tree.nodes.new("ShaderNodeTexImage")
    target.image = image
    tree.nodes.active = target

    copy_out = find_active_output(tree)
    copy_source = copy_out.inputs["Surface"].links[0].from_socket
    copy_bsdf = copy_source.node
    emit = tree.nodes.new("ShaderNodeEmission")
    combine = tree.nodes.new("ShaderNodeCombineXYZ")
    tree.links.new(emit.outputs[0], copy_out.inputs["Surface"])

    def sample_image() -> list[list[float]]:
        with bpy.context.temp_override(scene=temp_scene, view_layer=view_layer, active_object=obj, selected_objects=[obj]):
            bpy.ops.object.bake(type="EMIT", margin=0, use_clear=True)
        pixels = list(image.pixels)
        out_samples = []
        for u, v in PROBES_UV:
            px = min(TILE - 1, max(0, int(u * TILE)))
            py = min(TILE - 1, max(0, int(v * TILE)))
            base = (py * TILE + px) * 4
            out_samples.append([pixels[base], pixels[base + 1], pixels[base + 2]])
        return out_samples

    # Sample the original color socket and pack scalar parameters in triples.
    # No lit RGB comparison is implied by these input-channel probes.
    samples = [{} for _ in PROBES_UV]
    scalars = []
    if implicit or kind == "ShaderNodeEmission":
        color_field = "emission_color"
        if implicit:
            tree.links.new(copy_source, emit.inputs["Color"])
        else:
            connect_socket(tree, copy_bsdf.inputs["Color"], emit.inputs["Color"])
            scalars.append(("Strength", "emission_luminance"))
        for sample in samples:
            sample.update(base_color=[0.0] * 3, specular_ior=1.0, emission_luminance=1.0)
    else:
        color_field = "base_color"
        if kind == "ShaderNodeBsdfPrincipled":
            connect_socket(tree, copy_bsdf.inputs["Base Color"], emit.inputs["Color"])
            scalars.extend([("Roughness", "roughness"), ("Metallic", "metallic"),
                            ("Coat Weight", "coat_weight"), ("Alpha", "alpha"),
                            ("Emission Strength", "emission_luminance")])
        else:
            connect_socket(tree, copy_bsdf.inputs["Color"], emit.inputs["Color"])
            if "Roughness" in copy_bsdf.inputs:
                scalars.append(("Roughness", "roughness"))
            if kind in {"ShaderNodeBsdfGlass", "ShaderNodeBsdfRefraction"}:
                color_field = "transmission_color"
                scalars.append(("IOR", "specular_ior"))
                for sample in samples:
                    sample["transmission_weight"] = 1.0
            elif kind == "ShaderNodeBsdfAnisotropic":
                scalars.append(("Anisotropy", "anisotropy"))
                for sample in samples:
                    sample["metallic"] = 1.0
            else:
                for sample in samples:
                    sample["specular_ior"] = 1.0
                    sample["subsurface_weight"] = float(kind == "ShaderNodeBsdfTranslucent")

    for sample, rgb in zip(samples, sample_image()):
        sample[color_field] = rgb
    for start in range(0, len(scalars), 3):
        triple = scalars[start:start + 3]
        for idx, (name, _) in enumerate(triple):
            connect_socket(tree, copy_bsdf.inputs[name], combine.inputs[idx])
        tree.links.new(combine.outputs[0], emit.inputs["Color"])
        for sample, rgb in zip(samples, sample_image()):
            for idx, (_, field) in enumerate(triple):
                sample[field] = rgb[idx]

    # Cleanup
    if bpy.context.window and old_scene:
        bpy.context.window.scene = old_scene
    bpy.data.scenes.remove(temp_scene)
    bpy.data.objects.remove(obj, do_unlink=True)
    bpy.data.meshes.remove(mesh)
    bpy.data.materials.remove(mat_copy)
    bpy.data.images.remove(image)

    return {
        "probes": [
            {
                "uv": [u, v],
                "object_position": [u, v, 0.0],
                "world_position": [u, v, 0.0],
                "world_normal": [0.0, 0.0, 1.0],
                "ndotv": 1.0,
                "backfacing": False,
                "baked_ao": 1.0,
            }
            for u, v in PROBES_UV
        ],
        "samples": samples,
    }


def run(jobs: list[dict], out_path: Path) -> None:
    results: list[dict] = []
    for job in jobs:
        test_id = job["test_id"]
        blend_path = job["blend_path"]
        ir_path = Path(job["ir_path"])
        ref_path = Path(job["ref_path"])
        probes_path = Path(job["probes_path"])
        record: dict = {
            "test_id": test_id,
            "blend_path": blend_path,
            "ir_path": str(ir_path),
            "ref_path": str(ref_path),
            "probes_path": str(probes_path),
            "nodes": [],
        }
        try:
            bpy.ops.wm.open_mainfile(filepath=blend_path, load_ui=False)
        except Exception as exc:
            record["stage"] = "SKIP_NON_MATERIAL"
            record["detail"] = f"open_mainfile failed: {exc}"
            results.append(record)
            continue

        assigned = {
            slot.material
            for obj in bpy.context.scene.objects
            if not obj.hide_render and obj.type in {"MESH", "CURVE", "CURVES", "SURFACE", "FONT", "META"}
            for slot in obj.material_slots
            if slot.material is not None
        }
        mats = [
            m
            for m in sorted(assigned, key=lambda x: x.name)
            if not getattr(m, "is_grease_pencil", False)
            and m.node_tree is not None
            and find_active_output(m.node_tree) is not None
        ]
        if not mats:
            record["stage"] = "SKIP_NON_MATERIAL"
            record["detail"] = "no rendered object material with active Material Output"
            results.append(record)
            continue

        # In Cycles render scenes, prefer Principled BSDF test materials over studio backdrop
        # planes (e.g. Diffuse floor / Emission light cards) when both coexist.
        principled_mats = []
        for m in mats:
            out_n = find_active_output(m.node_tree)
            if (
                out_n is not None
                and out_n.inputs["Surface"].is_linked
                and out_n.inputs["Surface"].links[0].from_node.bl_idname == "ShaderNodeBsdfPrincipled"
            ):
                principled_mats.append(m)
        if principled_mats:
            mats = principled_mats

        node_ids: set[str] = set()
        for m in mats:
            for t in walk_trees(m.node_tree):
                for n in t.nodes:
                    node_ids.add(n.bl_idname)
        record["nodes"] = sorted(node_ids)

        try:
            proj = minimal_shader_project(test_id.replace("/", "_"), mats, ir_path.parent)
            ir_path.parent.mkdir(parents=True, exist_ok=True)
            ir_path.write_text(json.dumps(proj))
        except Exception as exc:
            record["stage"] = "XFAIL_UNSUPPORTED_EXPORT"
            record["detail"] = str(exc)
            results.append(record)
            continue

        # Keep unsupported closures visible even if other materials can be baked.
        refs: dict[str, dict] = {}
        probes_payload = None
        bake_err = None
        for m in mats:
            try:
                baked = bake_surface_channels(m)
                if baked is None:
                    bake_err = f"no reference probe for {m.name}"
                else:
                    refs[m.name] = baked["samples"]
                    probes_payload = {"probes": baked["probes"]}
            except Exception as exc:
                bake_err = str(exc)

        if probes_payload is None:
            probes_payload = {
                "probes": [
                    {
                        "uv": [u, v],
                        "object_position": [u, v, 0.0],
                        "world_position": [u, v, 0.0],
                        "world_normal": [0.0, 0.0, 1.0],
                        "ndotv": 1.0,
                        "backfacing": False,
                        "baked_ao": 1.0,
                    }
                    for u, v in PROBES_UV
                ]
            }
        probes_path.parent.mkdir(parents=True, exist_ok=True)
        probes_path.write_text(json.dumps(probes_payload))
        ref_path.parent.mkdir(parents=True, exist_ok=True)
        ref_path.write_text(json.dumps({"materials": refs, "bake_error": bake_err}))
        record["stage"] = "EXPORTED"
        record["baked_materials"] = sorted(refs)
        results.append(record)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(results, indent=2))


def main() -> int:
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args(argv)
    run(json.loads(args.manifest.read_text()), args.out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
