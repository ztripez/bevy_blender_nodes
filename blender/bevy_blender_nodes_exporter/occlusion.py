"""Bake bind-pose ambient visibility on static prototype geometry in object space."""

from dataclasses import dataclass
import math

import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

from .drivers import all_drivers


ATTRIBUTE = "_bbn_baked_ao"


@dataclass(frozen=True)
class Bake:
    """Parameters Blender supplies to a static ambient occlusion query."""
    distance: float
    samples: int
    normal: tuple | None
    inside: bool
    only_local: bool


def material_bake(material):
    """Recognize one static AO configuration on a material's own shader tree."""
    tree = material.node_tree
    nodes = [n for n in tree.nodes if n.bl_idname == "ShaderNodeAmbientOcclusion"]
    if not nodes:
        return None
    animated = {curve.data_path for curve in all_drivers(tree)}
    animation = tree.animation_data
    if animation and (animation.action or animation.nla_tracks):
        return None
    bakes = set()
    for node in nodes:
        normal, distance = node.inputs["Normal"], node.inputs["Distance"]
        if distance.is_linked or distance.path_from_id("default_value") in animated:
            return None
        if normal.path_from_id("default_value") in animated:
            return None
        direction = None
        if normal.is_linked:
            source = normal.links[0].from_node
            if source.bl_idname != "ShaderNodeCombineXYZ":
                return None
            if any(s.is_linked or s.path_from_id("default_value") in animated for s in source.inputs):
                return None
            direction = tuple(s.default_value for s in source.inputs)
            if not any(direction):
                return None
        if distance.default_value <= 0 or node.samples <= 0:
            return None
        # A single corner channel cannot represent both local and assembled visibility.
        bakes.add(Bake(distance.default_value, node.samples, direction, node.inside, node.only_local))
    return next(iter(bakes)) if len(bakes) == 1 else None


def local_visibility(mesh, positions, normals, bake):
    """Cosine-weighted hemisphere visibility against the undistorted local mesh triangles."""
    mesh.calc_loop_triangles()
    bvh = BVHTree.FromPolygons([v.co.copy() for v in mesh.vertices],
                               [tuple(t.vertices) for t in mesh.loop_triangles], all_triangles=True)
    golden_angle = math.pi * (3 - math.sqrt(5))
    hemisphere = []
    for i in range(bake.samples):
        radius = math.sqrt((i + 0.5) / bake.samples)
        angle = i * golden_angle
        hemisphere.append(Vector((radius * math.cos(angle), radius * math.sin(angle),
                                  math.sqrt(1 - radius * radius))))

    def oriented(normal):
        rotation = Vector((0, 0, 1)).rotation_difference(normal)
        return [rotation @ ray for ray in hemisphere]

    normal_sign = -1 if bake.inside else 1
    fixed_rays = oriented(Vector(bake.normal).normalized() * normal_sign) if bake.normal else None
    epsilon = max(1e-8, bake.distance * 1e-5)
    results = np.empty(len(positions), dtype=np.float32)
    # UV seams repeat positions and normals. Share identical samples within this mesh.
    unique = {}
    for i, (position, normal) in enumerate(zip(positions, normals)):
        key = (position.tobytes(), normal.tobytes())
        if key not in unique:
            origin = Vector(position)
            surface = Vector(normal).normalized()
            rays = fixed_rays if fixed_rays is not None else oriented(surface * normal_sign)
            front, back = origin + surface * epsilon, origin - surface * epsilon
            visible = sum(bvh.ray_cast(front if ray.dot(surface) >= 0 else back, ray, bake.distance)[2] is None
                          for ray in rays)
            unique[key] = visible / bake.samples
        results[i] = unique[key]
    return results
