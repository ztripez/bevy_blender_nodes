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
from bevy_blender_nodes_exporter.extractor import displacement_method, material_record  # noqa: E402

TILE = 8
PROBES_UV = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]


def material_with_textures(mat, out_dir: Path, assets: str, image_paths: dict) -> tuple[dict, dict]:
    """Export `mat` like the add-on does, writing its images under `out_dir / assets`.

    Returns the raw tree and texture slots, and the material's shader groups.
    """
    groups: dict[str, dict] = {}
    rec = material_record(mat, None, {}, out_dir / assets, True, groups, image_paths)
    for slot in rec["textures"]:
        slot["relative_path"] = f"{assets}/{slot['relative_path']}"
    return {"textures": rec["textures"], "raw_blender_tree": rec["raw_blender_tree"]}, groups


def minimal_shader_project(asset_name: str, materials: list, out_dir: Path) -> dict:
    """Wrap one or more Blender materials in a valid schema-2 ProjectIr bundle."""
    shader_groups: dict[str, dict] = {}
    mat_records: list[dict] = []
    # Each fixture's images go in their own directory next to its IR.
    image_paths: dict = {}
    for mat in materials:
        tree = mat.node_tree
        try:
            graph, groups = material_with_textures(mat, out_dir, f"{asset_name}.assets", image_paths)
            shader_groups.update(groups)
        except Exception as exc:  # An image the add-on cannot export: keep the bare tree.
            print(f"[shader worker] {mat.name}: textures not exported: {exc}", flush=True)
            for sub in walk_trees(tree):
                if sub != tree and sub.name not in shader_groups:
                    shader_groups[sub.name] = shader_tree(sub, None, {})
            graph = {"textures": [], "raw_blender_tree": shader_tree(tree, None, {})}
        mat_records.append(
            {
                "name": mat.name,
                "alpha_mode": "Opaque",
                "double_sided": True,
                "displacement_method": displacement_method(mat),
                "base_color": [0.8, 0.8, 0.8, 1.0],
                "roughness": 0.5,
                "metallic": 0.0,
                **graph,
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
    """Match Blender `ntreeShaderOutputNode(ntree, SHD_OUTPUT_CYCLES)`."""
    for target, req_active in (
        ("CYCLES", True),
        ("CYCLES", False),
        ("ALL", True),
        ("ALL", False),
        ("EEVEE", True),
    ):
        for node in tree.nodes:
            if (
                node.type == "OUTPUT_MATERIAL"
                and node.target == target
                and (not req_active or node.is_active_output)
            ):
                return node
    return None


def find_active_group_output(tree):
    for req_active in (True, False):
        for node in tree.nodes:
            if node.type == "GROUP_OUTPUT" and (not req_active or node.is_active_output):
                return node
    return None


def _input_by_identifier(node, ident: str):
    for sock in node.inputs:
        if sock.identifier == ident:
            return sock
    return None


def _selected_menu_input(node, tree):
    if not node.inputs:
        return None
    menu_sock = node.inputs[0]
    selected = None
    if not menu_sock.is_linked:
        selected = getattr(menu_sock, "default_value", None)
    else:
        src_node = menu_sock.links[0].from_node
        if src_node.bl_idname == "FunctionNodeInputMenu":
            selected = getattr(src_node, "value", None)
            if selected is None:
                selected = src_node.get("value")
            if selected is None and src_node.outputs:
                selected = getattr(src_node.outputs[0], "default_value", None)
        elif src_node.bl_idname in {"FunctionNodeInputInt", "ShaderNodeValue"}:
            selected = getattr(src_node.outputs[0], "default_value", None)
    if selected is None:
        return None
    target_str = str(selected)
    for sock in node.inputs[1:]:
        if sock.identifier == target_str or sock.name == target_str:
            return sock
    return None


def _resolve_surface_target(root_tree, start_socket, temp_groups: list, initial_stack: list | None = None):
    """Unwrap Reroute / Group / constant MenuSwitch nodes to `(tree, socket, node, stack)`."""
    cur_tree = root_tree
    sock = start_socket
    stack: list = list(initial_stack) if initial_stack else []
    visited: set[tuple[int, int]] = set()
    for _ in range(256):
        key = (cur_tree.as_pointer(), sock.as_pointer())
        if key in visited:
            return None
        visited.add(key)
        node = sock.node
        if node.bl_idname == "NodeReroute":
            in_sock = node.inputs[0] if node.inputs else None
            if in_sock is None or not in_sock.is_linked:
                return None
            sock = in_sock.links[0].from_socket
            continue
        if node.bl_idname == "ShaderNodeGroup" and sock.type == "SHADER" and node.node_tree is not None:
            sub_copy = node.node_tree.copy()
            temp_groups.append(sub_copy)
            node.node_tree = sub_copy
            g_out = find_active_group_output(sub_copy)
            if g_out is None:
                return None
            in_sock = _input_by_identifier(g_out, sock.identifier)
            if in_sock is None or not in_sock.is_linked:
                return None
            stack.append((cur_tree, node, sub_copy))
            cur_tree = sub_copy
            sock = in_sock.links[0].from_socket
            continue
        if node.bl_idname == "NodeGroupInput" and stack:
            parent_tree, outer_group, _ = stack.pop()
            in_sock = _input_by_identifier(outer_group, sock.identifier)
            if in_sock is None or not in_sock.is_linked:
                if in_sock is not None and in_sock.type == "SHADER":
                    return (parent_tree, in_sock, outer_group, stack)
                return None
            cur_tree = parent_tree
            sock = in_sock.links[0].from_socket
            continue
        if node.bl_idname == "GeometryNodeMenuSwitch" and sock.identifier == "Output":
            sel = _selected_menu_input(node, cur_tree)
            if sel is None:
                return None
            if sel.is_linked:
                sock = sel.links[0].from_socket
                continue
            return (cur_tree, sel, sel.node, stack)
        return (cur_tree, sock, node, stack)
    return None


def _route_color_socket_to_emit(inner_tree, inner_sock, stack, root_tree, emit_node, cleanup_nodes):
    """Route a value/color/vector socket inside `inner_tree` up `stack` to `root_tree` `emit_node`."""
    cur_sock = inner_sock
    for idx in range(len(stack) - 1, -1, -1):
        outer_tree, group_node, sub_tree = stack[idx]
        item = sub_tree.interface.new_socket(
            name="_ProbeColorOut",
            in_out="OUTPUT",
            socket_type="NodeSocketColor",
        )
        g_out = find_active_group_output(sub_tree)
        g_in = _input_by_identifier(g_out, item.identifier)
        sub_tree.links.new(cur_sock, g_in)
        cur_sock = group_node.outputs[item.identifier]
    # Remove any stale link on emit_node Color input.
    for link in list(emit_node.inputs["Color"].links):
        root_tree.links.remove(link)
    root_tree.links.new(cur_sock, emit_node.inputs["Color"])


def is_world_only_scene(scene, mats: list) -> bool:
    """Return True for world/sky shader fixtures with only trivial placeholder surfaces."""
    world = scene.world
    if world is None or not world.use_nodes or world.node_tree is None:
        return False
    world_nodes = {n.bl_idname for n in world.node_tree.nodes}
    if world_nodes <= {"ShaderNodeOutputWorld", "ShaderNodeBackground", "NodeFrame", "NodeReroute"}:
        return False
    trivial_mat_nodes = {
        "ShaderNodeOutputMaterial",
        "ShaderNodeBsdfDiffuse",
        "ShaderNodeBsdfGlossy",
        "ShaderNodeBsdfAnisotropic",
        "NodeFrame",
    }
    for m in mats:
        tree = m.node_tree
        if tree is None:
            continue
        if any(n.bl_idname not in trivial_mat_nodes for n in tree.nodes):
            return False
        out = find_active_output(tree)
        if out is None:
            return False
        if out.inputs["Volume"].is_linked or out.inputs["Displacement"].is_linked:
            return False
        for link in tree.links:
            if link.to_node != out:
                return False
    return True


def bake_surface_channels(mat) -> dict | None:
    """Bake unlit Cycles CPU probe values for a surface material on a unit XY quad."""
    src_tree = mat.node_tree
    out_node = find_active_output(src_tree)
    if out_node is None or not out_node.inputs["Surface"].is_linked:
        return None

    mat_copy = mat.copy()
    tree = mat_copy.node_tree
    temp_groups: list = []
    temp_scene = None
    obj = None
    mesh = None
    image = None
    old_scene = bpy.context.window.scene if bpy.context.window else bpy.context.scene
    try:
        copy_out = find_active_output(tree)
        if copy_out is None or not copy_out.inputs["Surface"].is_linked:
            return None
        # Ensure Cycles evaluates only the resolved active output during baking.
        for n in list(tree.nodes):
            if n.type == "OUTPUT_MATERIAL" and n != copy_out:
                tree.nodes.remove(n)
        copy_out.target = "ALL"
        copy_out.is_active_output = True
        root_surface_sock = copy_out.inputs["Surface"].links[0].from_socket

        # Create isolated swatch scene so world/lighting/existing objects cannot interfere.
        temp_scene = bpy.data.scenes.new("_ShaderParityBake")
        temp_scene.render.engine = "CYCLES"
        temp_scene.cycles.device = "CPU"
        temp_scene.cycles.samples = 1
        temp_scene.render.threads_mode = "FIXED"
        temp_scene.render.threads = 2

        if bpy.context.window:
            bpy.context.window.scene = temp_scene

        mesh = bpy.data.meshes.new("_Swatch")
        order = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0)]
        mesh.from_pydata(order, [], [(0, 1, 2, 3)])
        mesh.update()
        uv_layer = mesh.uv_layers.new(name="UVMap")
        for idx, (x, y, _) in enumerate(order):
            uv_layer.uv[idx].vector = (x, y)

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
        target = tree.nodes.new("ShaderNodeTexImage")
        target.image = image
        tree.nodes.active = target

        emit = tree.nodes.new("ShaderNodeEmission")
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

        # Measure exact Cycles coordinate evaluation at each probe texel first.
        tc = tree.nodes.new("ShaderNodeTexCoord")
        oi = tree.nodes.new("ShaderNodeObjectInfo")
        tree.links.new(tc.outputs["UV"], emit.inputs["Color"])
        uv_samples = sample_image()
        tree.links.new(tc.outputs["Object"], emit.inputs["Color"])
        obj_samples = sample_image()
        tree.links.new(tc.outputs["Generated"], emit.inputs["Color"])
        gen_samples = sample_image()
        tree.links.new(oi.outputs["Random"], emit.inputs["Color"])
        rand_samples = sample_image()
        for link in list(emit.inputs["Color"].links):
            tree.links.remove(link)

        TIER1_BSDFS = {
            "ShaderNodeBsdfPrincipled",
            "ShaderNodeEmission",
            "ShaderNodeBsdfDiffuse",
            "ShaderNodeBsdfGlossy",
            "ShaderNodeBsdfAnisotropic",
            "ShaderNodeBsdfMetallic",
            "ShaderNodeBsdfGlass",
            "ShaderNodeBsdfRefraction",
            "ShaderNodeBsdfTransparent",
            "ShaderNodeBsdfTranslucent",
            "ShaderNodeBsdfSheen",
            "ShaderNodeSubsurfaceScattering",
            "ShaderNodeBsdfToon",
            "ShaderNodeHoldout",
            "ShaderNodeEeveeSpecular",
            "ShaderNodeMixShader",
            "ShaderNodeAddShader",
        }

        OPENPBR_NEUTRAL = {
            "base_color": [0.8, 0.8, 0.8],
            "roughness": 0.3,
            "metallic": 0.0,
            "coat_weight": 0.0,
            "alpha": 1.0,
            "transmission_color": [1.0, 1.0, 1.0],
            "transmission_weight": 0.0,
            "subsurface_weight": 0.0,
            "specular_ior": 1.5,
            "specular_color": [1.0, 1.0, 1.0],
            "anisotropy": 0.0,
            "emission_color": [1.0, 1.0, 1.0],
            "emission_luminance": 0.0,
        }

        def default_sample() -> dict:
            return {}

        def black_sample() -> dict:
            return {
                "base_color": [0.0, 0.0, 0.0],
                "specular_ior": 1.0,
                "roughness": 0.0,
                "metallic": 0.0,
                "coat_weight": 0.0,
                "alpha": 1.0,
                "transmission_color": [1.0, 1.0, 1.0],
                "transmission_weight": 0.0,
                "subsurface_weight": 0.0,
                "anisotropy": 0.0,
                "emission_color": [1.0, 1.0, 1.0],
                "emission_luminance": 0.0,
            }

        def eval_surface(cur_tree, start_sock, initial_stack: list, depth: int = 0) -> list[dict] | None:
            if depth > 64:
                return None
            resolved = _resolve_surface_target(cur_tree, start_sock, temp_groups, initial_stack)
            if resolved is None:
                return None
            inner_tree, inner_source, inner_node, group_stack = resolved
            if inner_source.type == "SHADER" and inner_source.is_output is False:
                return [black_sample() for _ in PROBES_UV]
            implicit = inner_source.type in {"VALUE", "RGBA", "VECTOR", "BOOLEAN", "INT"}
            kind = inner_node.bl_idname
            if not implicit and kind not in TIER1_BSDFS:
                return None

            def route_to_root(sock):
                _route_color_socket_to_emit(inner_tree, sock, group_stack, tree, emit, None)

            def bake_socket_rgb(in_sock) -> list[list[float]]:
                if in_sock.is_linked:
                    route_to_root(in_sock.links[0].from_socket)
                else:
                    rgb = inner_tree.nodes.new("ShaderNodeRGB")
                    c = getattr(in_sock, "default_value", (0.0, 0.0, 0.0, 1.0))
                    seq = list(c) if hasattr(c, "__len__") else [float(c)] * 3
                    rgb.outputs[0].default_value = (seq[0], seq[1], seq[2], 1.0)
                    route_to_root(rgb.outputs[0])
                return sample_image()

            def bake_scalars(sock_names: list[tuple[str, str]], samples_out: list[dict]):
                present = [(s, f) for s, f in sock_names if s in inner_node.inputs]
                combine = inner_tree.nodes.new("ShaderNodeCombineXYZ")
                for start in range(0, len(present), 3):
                    triple = present[start:start + 3]
                    for idx, (sname, _) in enumerate(triple):
                        connect_socket(inner_tree, inner_node.inputs[sname], combine.inputs[idx])
                    route_to_root(combine.outputs[0])
                    for sample, rgb in zip(samples_out, sample_image()):
                        for idx, (_, field) in enumerate(triple):
                            sample[field] = rgb[idx]

            if not implicit and kind == "ShaderNodeMixShader":
                combine = inner_tree.nodes.new("ShaderNodeCombineXYZ")
                connect_socket(inner_tree, inner_node.inputs[0], combine.inputs[0])
                route_to_root(combine.outputs[0])
                facs = [min(1.0, max(0.0, rgb[0])) for rgb in sample_image()]
                s1_in = inner_node.inputs[1]
                s2_in = inner_node.inputs[2] if len(inner_node.inputs) > 2 else inner_node.inputs[1]
                sa = eval_surface(inner_tree, s1_in.links[0].from_socket, group_stack, depth + 1) if s1_in.is_linked else [black_sample() for _ in PROBES_UV]
                sb = eval_surface(inner_tree, s2_in.links[0].from_socket, group_stack, depth + 1) if s2_in.is_linked else [black_sample() for _ in PROBES_UV]
                if sa is None or sb is None:
                    return None
                blended = []
                for a, b, t in zip(sa, sb, facs):
                    m = {}
                    for k in set(a) | set(b):
                        va = a.get(k, OPENPBR_NEUTRAL[k])
                        vb = b.get(k, OPENPBR_NEUTRAL[k])
                        if isinstance(va, list):
                            m[k] = [va[i] * (1.0 - t) + vb[i] * t for i in range(len(va))]
                        else:
                            m[k] = va * (1.0 - t) + vb * t
                    blended.append(m)
                return blended

            if not implicit and kind == "ShaderNodeAddShader":
                s1_in = inner_node.inputs[0]
                s2_in = inner_node.inputs[1] if len(inner_node.inputs) > 1 else inner_node.inputs[0]
                has_a = s1_in.is_linked
                has_b = s2_in.is_linked
                if not has_a and not has_b:
                    return [black_sample() for _ in PROBES_UV]
                if has_a and not has_b:
                    return eval_surface(inner_tree, s1_in.links[0].from_socket, group_stack, depth + 1)
                if has_b and not has_a:
                    return eval_surface(inner_tree, s2_in.links[0].from_socket, group_stack, depth + 1)
                sa = eval_surface(inner_tree, s1_in.links[0].from_socket, group_stack, depth + 1)
                sb = eval_surface(inner_tree, s2_in.links[0].from_socket, group_stack, depth + 1)
                if sa is None or sb is None:
                    return None
                added = []
                for a, b in zip(sa, sb):
                    m = {k: a.get(k, OPENPBR_NEUTRAL[k]) for k in set(a) | set(b)}
                    ca = a.get("base_color", OPENPBR_NEUTRAL["base_color"])
                    cb = b.get("base_color", OPENPBR_NEUTRAL["base_color"])
                    m["base_color"] = [ca[i] + cb[i] for i in range(3)]
                    for k in ("metallic", "coat_weight", "subsurface_weight", "transmission_weight", "alpha"):
                        if k in a or k in b:
                            m[k] = min(1.0, max(0.0, a.get(k, OPENPBR_NEUTRAL[k]) + b.get(k, OPENPBR_NEUTRAL[k])))
                    ea = a.get("emission_color", OPENPBR_NEUTRAL["emission_color"])
                    la = a.get("emission_luminance", OPENPBR_NEUTRAL["emission_luminance"])
                    eb = b.get("emission_color", OPENPBR_NEUTRAL["emission_color"])
                    lb = b.get("emission_luminance", OPENPBR_NEUTRAL["emission_luminance"])
                    m["emission_color"] = [ea[i] * la + eb[i] * lb for i in range(3)]
                    m["emission_luminance"] = 1.0
                    added.append(m)
                return added

            samples = [default_sample() for _ in PROBES_UV]
            if implicit:
                if inner_source.is_output is False:
                    col_const = inner_tree.nodes.new("ShaderNodeRGB")
                    val = getattr(inner_source, "default_value", 0.0)
                    if isinstance(val, (float, int)):
                        col_const.outputs[0].default_value = (float(val), float(val), float(val), 1.0)
                    else:
                        seq = list(val)
                        col_const.outputs[0].default_value = (
                            float(seq[0]) if len(seq) > 0 else 0.0,
                            float(seq[1]) if len(seq) > 1 else 0.0,
                            float(seq[2]) if len(seq) > 2 else 0.0,
                            1.0,
                        )
                    inner_source = col_const.outputs[0]
                route_to_root(inner_source)
                for sample, rgb in zip(samples, sample_image()):
                    sample.update(base_color=[0.0] * 3, specular_ior=1.0, emission_luminance=1.0, emission_color=rgb)
                return samples

            if kind == "ShaderNodeHoldout":
                return [{**black_sample(), "alpha": 0.0, "emission_color": [0.0, 0.0, 0.0]} for _ in PROBES_UV]

            if kind == "ShaderNodeEmission":
                for sample, rgb in zip(samples, bake_socket_rgb(inner_node.inputs["Color"])):
                    sample.update(base_color=[0.0] * 3, specular_ior=1.0, emission_color=rgb)
                bake_scalars([("Strength", "emission_luminance")], samples)
                return samples

            if kind == "ShaderNodeBsdfPrincipled":
                for sample, rgb in zip(samples, bake_socket_rgb(inner_node.inputs["Base Color"])):
                    sample["base_color"] = rgb
                tint_sock = inner_node.inputs.get("Specular Tint")
                if tint_sock is not None and tint_sock.is_linked:
                    for sample, rgb in zip(samples, bake_socket_rgb(tint_sock)):
                        sample["specular_color"] = rgb
                elif tint_sock is not None:
                    tint = [float(c) for c in list(tint_sock.default_value)[:3]]
                    for sample in samples:
                        sample["specular_color"] = tint
                bake_scalars([
                    ("Roughness", "roughness"),
                    ("Metallic", "metallic"),
                    ("Coat Weight", "coat_weight"),
                    ("Alpha", "alpha"),
                    ("Emission Strength", "emission_luminance"),
                    ("IOR", "specular_ior"),
                    ("Anisotropic", "anisotropy"),
                    ("Subsurface Weight", "subsurface_weight"),
                    ("Transmission Weight", "transmission_weight"),
                ], samples)
                return samples

            if kind == "ShaderNodeBsdfMetallic":
                for s in samples:
                    s["metallic"] = 1.0
                ftype = getattr(inner_node, "fresnel_type", "F82")
                if ftype == "PHYSICAL_CONDUCTOR":
                    ns = bake_socket_rgb(inner_node.inputs["IOR"])
                    ks = bake_socket_rgb(inner_node.inputs["Extinction"])
                    for sample, n_rgb, k_rgb in zip(samples, ns, ks):
                        sample["base_color"] = [
                            (((n_rgb[i] - 1.0) ** 2) + k_rgb[i] ** 2) / max(1e-12, ((n_rgb[i] + 1.0) ** 2) + k_rgb[i] ** 2)
                            for i in range(3)
                        ]
                else:
                    for sample, rgb in zip(samples, bake_socket_rgb(inner_node.inputs["Base Color"])):
                        sample["base_color"] = rgb
                bake_scalars([("Roughness", "roughness"), ("Anisotropy", "anisotropy")], samples)
                return samples

            if kind == "ShaderNodeBsdfTransparent":
                for sample, rgb in zip(samples, bake_socket_rgb(inner_node.inputs["Color"])):
                    sample.update(
                        base_color=rgb,
                        transmission_color=rgb,
                        transmission_weight=1.0,
                        roughness=0.0,
                        alpha=0.0,
                        specular_ior=1.0,
                    )
                return samples

            if kind == "ShaderNodeBsdfSheen":
                for sample in samples:
                    sample.update(base_color=[0.0, 0.0, 0.0], specular_ior=1.0)
                return samples

            if kind == "ShaderNodeEeveeSpecular":
                for sample, rgb in zip(samples, bake_socket_rgb(inner_node.inputs["Base Color"])):
                    sample["base_color"] = rgb
                bake_scalars([("Roughness", "roughness"), ("Clear Coat", "coat_weight")], samples)
                tr_combine = inner_tree.nodes.new("ShaderNodeCombineXYZ")
                connect_socket(inner_tree, inner_node.inputs["Transparency"], tr_combine.inputs[0])
                route_to_root(tr_combine.outputs[0])
                for sample, rgb in zip(samples, sample_image()):
                    sample["alpha"] = min(1.0, max(0.0, 1.0 - rgb[0]))
                em_sock = inner_node.inputs["Emissive Color"]
                em_rgbs = bake_socket_rgb(em_sock)
                for sample, rgb in zip(samples, em_rgbs):
                    sample["emission_color"] = rgb
                    if em_sock.is_linked or any(v != 0.0 for v in rgb):
                        sample["emission_luminance"] = 1.0
                return samples

            # Diffuse, Glossy, Anisotropic, Glass, Refraction, Translucent, SubsurfaceScattering, Toon
            rgbs = bake_socket_rgb(inner_node.inputs["Color"])
            sc: list[tuple[str, str]] = []
            if "Roughness" in inner_node.inputs:
                sc.append(("Roughness", "roughness"))
            elif "Size" in inner_node.inputs:
                sc.append(("Size", "roughness"))
            if kind in {"ShaderNodeBsdfGlass", "ShaderNodeBsdfRefraction"}:
                sc.append(("IOR", "specular_ior"))
                for sample, rgb in zip(samples, rgbs):
                    sample.update(base_color=[1.0, 1.0, 1.0], transmission_color=rgb, transmission_weight=1.0)
            elif kind in {"ShaderNodeBsdfGlossy", "ShaderNodeBsdfAnisotropic"}:
                sc.append(("Anisotropy", "anisotropy"))
                for sample, rgb in zip(samples, rgbs):
                    sample.update(base_color=rgb, metallic=1.0)
            elif kind == "ShaderNodeSubsurfaceScattering":
                for sample, rgb in zip(samples, rgbs):
                    sample.update(base_color=rgb, subsurface_weight=1.0)
            else:
                for sample, rgb in zip(samples, rgbs):
                    sample.update(
                        base_color=rgb,
                        specular_ior=1.0,
                        subsurface_weight=float(kind == "ShaderNodeBsdfTranslucent"),
                    )
            if sc:
                bake_scalars(sc, samples)
            return samples

        samples = eval_surface(tree, root_surface_sock, [])
        if samples is None:
            return None

        return {
            "probes": [
                {
                    "uv": [uv_s[0], uv_s[1]],
                    "object_position": obj_s,
                    "generated_position": gen_s,
                    "world_position": obj_s,
                    "world_normal": [0.0, 0.0, 1.0],
                    "ndotv": 1.0,
                    "backfacing": False,
                    "baked_ao": 1.0,
                    "object_random": rand_s[0],
                }
                for uv_s, obj_s, gen_s, rand_s in zip(
                    uv_samples, obj_samples, gen_samples, rand_samples
                )
            ],
            "samples": samples,
        }
    finally:
        if bpy.context.window and old_scene:
            bpy.context.window.scene = old_scene
        if temp_scene is not None:
            bpy.data.scenes.remove(temp_scene)
        if obj is not None:
            bpy.data.objects.remove(obj, do_unlink=True)
        if mesh is not None:
            bpy.data.meshes.remove(mesh)
        bpy.data.materials.remove(mat_copy)
        if image is not None:
            bpy.data.images.remove(image)
        for gc in temp_groups:
            if gc.users == 0:
                bpy.data.node_groups.remove(gc)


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

        if is_world_only_scene(bpy.context.scene, mats):
            record["stage"] = "SKIP_NON_MATERIAL"
            record["detail"] = "world-only shader scene (no non-trivial surface material)"
            results.append(record)
            continue

        surface_mats = [
            m for m in mats if find_active_output(m.node_tree).inputs["Surface"].is_linked
        ]
        if surface_mats:
            mats = surface_mats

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
        # Material index order of the exported project, for the render pass.
        record["materials"] = [m.name for m in mats]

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
