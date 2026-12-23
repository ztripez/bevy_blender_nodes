"""Blender EEVEE worker for the GPU render parity pass.

Opens each shader parity fixture, hides its objects, and renders one of its materials on the
render parity scene: the meshes written by `render-parity mesh`, and the camera and sun of
`tools/render-parity/scene.json`, which the Bevy harness reads too. Colour management is the
Standard view transform with no look, exposure 0 and gamma 1; there is no world light, no
shadow and no dithering, so the image holds direct lighting only, like the Bevy render.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import traceback

import bpy
from mathutils import Vector

sys.dont_write_bytecode = True


def build_mesh_object(data: dict, material) -> bpy.types.Object:
    """A smooth-shaded object from `render-parity mesh` data, with UV map `UVMap`."""
    mesh = bpy.data.meshes.new(data["name"])
    idx = data["indices"]
    tris = [idx[i:i + 3] for i in range(0, len(idx), 3)]
    mesh.from_pydata([tuple(p) for p in data["positions"]], [], tris)
    mesh.update()
    uv = mesh.uv_layers.new(name="UVMap")
    corner_uv = [c for loop in mesh.loops for c in data["uv0"][loop.vertex_index]]
    uv.data.foreach_set("uv", corner_uv)
    mesh.polygons.foreach_set("use_smooth", [True] * len(mesh.polygons))
    mesh.normals_split_custom_set_from_vertices([tuple(n) for n in data["normals"]])
    mesh.materials.append(material)
    obj = bpy.data.objects.new(data["name"], mesh)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def look_rotation(direction: Vector):
    """Rotation whose -Z axis points along `direction`, with +Y towards world +Z."""
    return direction.to_track_quat("-Z", "Y")


def set_if_present(owner, name: str, value) -> None:
    if hasattr(owner, name):
        setattr(owner, name, value)


def setup_scene(scene_def: dict) -> None:
    scene = bpy.context.scene
    for obj in scene.objects:
        obj.hide_render = True
    cam_def = scene_def["camera"]
    cam_data = bpy.data.cameras.new("ParityCamera")
    cam_data.sensor_fit = "VERTICAL"
    cam_data.angle = cam_def["fov_y_degrees"] * 3.141592653589793 / 180.0
    cam_data.clip_start = cam_def["clip_start"]
    cam_data.clip_end = cam_def["clip_end"]
    cam = bpy.data.objects.new("ParityCamera", cam_data)
    scene.collection.objects.link(cam)
    location = Vector(cam_def["location"])
    cam.location = location
    cam.rotation_mode = "QUATERNION"
    cam.rotation_quaternion = look_rotation(Vector(cam_def["target"]) - location)
    scene.camera = cam

    sun_def = scene_def["sun"]
    sun_data = bpy.data.lights.new("ParitySun", "SUN")
    sun_data.energy = sun_def["strength"]
    sun_data.angle = 0.0
    sun_data.use_shadow = False
    set_if_present(sun_data, "specular_factor", 1.0)
    set_if_present(sun_data, "diffuse_factor", 1.0)
    sun = bpy.data.objects.new("ParitySun", sun_data)
    scene.collection.objects.link(sun)
    sun.rotation_mode = "QUATERNION"
    sun.rotation_quaternion = look_rotation(-Vector(sun_def["direction_to_light"]).normalized())

    world = bpy.data.worlds.new("ParityWorld")
    world.use_nodes = True
    background = world.node_tree.nodes.get("Background")
    if background is not None:
        background.inputs["Color"].default_value = (0.0, 0.0, 0.0, 1.0)
        background.inputs["Strength"].default_value = 0.0
    world.color = (0.0, 0.0, 0.0)
    scene.world = world

    engines = {e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items}
    scene.render.engine = "BLENDER_EEVEE" if "BLENDER_EEVEE" in engines else "BLENDER_EEVEE_NEXT"
    render = scene.render
    render.resolution_x, render.resolution_y = scene_def["resolution"]
    render.resolution_percentage = 100
    render.pixel_aspect_x = render.pixel_aspect_y = 1.0
    render.film_transparent = True
    render.dither_intensity = 0.0
    render.use_motion_blur = False
    render.use_compositing = False
    render.use_sequencer = False
    render.image_settings.file_format = "PNG"
    render.image_settings.color_mode = "RGBA"
    render.image_settings.color_depth = "8"
    view = scene.view_settings
    view.view_transform = "Standard"
    view.look = "None"
    view.exposure = 0.0
    view.gamma = 1.0
    view.use_curve_mapping = False
    scene.display_settings.display_device = "sRGB"
    eevee = scene.eevee
    set_if_present(eevee, "taa_render_samples", 16)
    set_if_present(eevee, "use_raytracing", False)
    set_if_present(eevee, "use_shadows", False)
    set_if_present(eevee, "use_gtao", False)
    set_if_present(eevee, "use_bloom", False)
    set_if_present(eevee, "use_volumetric_shadows", False)


def run(jobs: list[dict], scene_def: dict, meshes: list[dict], out_path: Path) -> None:
    results = []
    for job in jobs:
        record = {"test_id": job["test_id"], "out": job["out"]}
        try:
            bpy.ops.wm.open_mainfile(filepath=job["blend_path"], load_ui=False)
            material = bpy.data.materials[job["material"]]
            setup_scene(scene_def)
            for data in meshes:
                build_mesh_object(data, material)
            Path(job["out"]).parent.mkdir(parents=True, exist_ok=True)
            bpy.context.scene.render.filepath = job["out"]
            bpy.ops.render.render(write_still=True)
            record["status"] = "RENDERED"
        except Exception as exc:  # One fixture's failure must not stop the others.
            record["status"] = "ERROR"
            record["detail"] = f"{exc}"
            traceback.print_exc()
        results.append(record)
        print(f"[render worker] {job['test_id']}: {record['status']}", flush=True)
    out_path.write_text(json.dumps(results, indent=2))


def main() -> int:
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--scene", required=True, type=Path)
    parser.add_argument("--meshes", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args(argv)
    run(
        json.loads(args.manifest.read_text()),
        json.loads(args.scene.read_text()),
        json.loads(args.meshes.read_text()),
        args.out,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
