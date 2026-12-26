"""Record what Blender makes of small node graphs, and export each graph for the compiler.

Usage: blender -b --factory-startup --python-exit-code 3 \
           --python record_cases.py -- CASES.py OUT_DIR

CASES.py defines `cases(case)` and calls `case(name, build)` once per graph. `build` gets a
`Graph` and returns the node whose first output is the result. OUT_DIR receives one
`<name>.bbn.json` per case and `ref.json` with Blender's evaluated geometry.
"""

import json
import runpy
import sys
from pathlib import Path

import bpy

ROOT = Path(__file__).resolve().parents[4]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "blender"))
from bevy_blender_nodes_exporter import extractor  # noqa: E402

VALUE_KEYS = {"FLOAT_VECTOR": "vector", "FLOAT2": "vector", "FLOAT_COLOR": "color"}
# Always present, derived from the topology that is compared by itself, or recorded by itself.
SKIPPED = {
    "position", "sharp_face", "material_index", "UVMap", "curve_type", "resolution", "cyclic",
}


def enabled(sockets, name=None):
    return next(s for s in sockets if s.enabled and name in (None, s.name))


class Graph:
    """Builds one Geometry Nodes tree."""

    def __init__(self, name):
        self.tree = bpy.data.node_groups.new(name, "GeometryNodeTree")
        for direction in ("INPUT", "OUTPUT"):
            self.tree.interface.new_socket(
                "Geometry", in_out=direction, socket_type="NodeSocketGeometry"
            )
        self.tree.nodes.new("NodeGroupInput")

    def node(self, kind, inputs=None, **properties):
        """Add a node. Inputs are named or numbered and take a value, a node, or a list of nodes.

        Blender puts every new link of a multi-input socket first, so a join lists its last
        input first.
        """
        node = self.tree.nodes.new(kind)
        for key, value in properties.items():
            setattr(node, key, value)
        for key, value in (inputs or {}).items():
            socket = node.inputs[key] if isinstance(key, int) else enabled(node.inputs, key)
            sources = value if isinstance(value, list) else [value]
            if isinstance(sources[0], bpy.types.Node):
                for source in sources:
                    self.tree.links.new(enabled(source.outputs), socket)
            else:
                socket.default_value = value
        return node


def attributes(data):
    result = {}
    for attribute in data.attributes:
        name, kind = attribute.name, attribute.data_type
        if name.startswith(".") or name in SKIPPED:
            continue
        values = [getattr(item, VALUE_KEYS.get(kind, "value")) for item in attribute.data]
        if kind == "FLOAT4X4":
            values = [[c for column in zip(*matrix) for c in column] for matrix in values]
        elif values and not isinstance(values[0], (bool, int, float)):
            values = [list(value) for value in values]
        result[name] = [attribute.domain, kind, values]
    return result


def snapshot(geometry):
    result = {}
    if geometry.mesh:
        mesh = geometry.mesh
        result["mesh"] = {
            "positions": [list(v.co) for v in mesh.vertices],
            "attributes": attributes(mesh),
            "materials": [m.name if m else "" for m in mesh.materials],
            "material_index": [face.material_index for face in mesh.polygons],
        }
    if geometry.pointcloud:
        cloud = geometry.pointcloud
        result["point_cloud"] = {
            "positions": [list(p.co) for p in cloud.points],
            "attributes": attributes(cloud),
        }
    if geometry.curves:
        curves = geometry.curves
        result["curves"] = {
            "sizes": [curve.points_length for curve in curves.curves],
            "attributes": attributes(curves),
        }
    return result


def main():
    cases_path, out = sys.argv[sys.argv.index("--") + 1 :]
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    references = {}

    def case(name, build):
        if name in references:
            raise ValueError(f"two cases are called {name}")
        graph = Graph(name)
        result = enabled(build(graph).outputs)
        output = graph.tree.nodes.new("NodeGroupOutput")
        graph.tree.links.new(result, output.inputs[0])
        host = bpy.data.objects.new(name, bpy.data.meshes.new(name))
        bpy.context.scene.collection.objects.link(host)
        host.modifiers.new("Nodes", "NODES").node_group = graph.tree
        extractor.extract_project(host, out / f"{name}.bbn.json", export_pack=True, bake_ao=False)
        depsgraph = bpy.context.evaluated_depsgraph_get()
        depsgraph.update()
        references[name] = snapshot(host.evaluated_get(depsgraph).evaluated_geometry())
        # Blender evaluates every object in the scene again for each new case.
        bpy.data.objects.remove(host)

    runpy.run_path(cases_path)["cases"](case)
    (out / "ref.json").write_text(json.dumps(references))
    print(f"recorded {len(references)} cases in {out} with Blender {bpy.app.version_string}")


main()
