"""Compare Blender's realized surfaces against Bevy's visible child meshes in metres."""

import argparse
import json
from collections import defaultdict
from itertools import product
from math import dist, floor, fsum, hypot, isclose
from pathlib import Path

TOLERANCE = 1e-5
NEIGHBORS = tuple(product((-1, 0, 1), repeat=3))


def surface_groups(filename):
    """Match by surface name, ignoring vertex duplication at seams and the order of caps."""
    scene = json.loads(filename.read_text())
    points = [tuple(p) for p in scene["positions"]]
    groups = defaultdict(lambda: {"vertices": set(), "areas": [], "volumes": []})
    for slot, i, j, k in scene["triangles"]:
        mat = groups[scene["materials"][slot]]
        a, b, c = points[i], points[j], points[k]
        mat["vertices"].update((a, b, c))
        x, y, z = a
        u, v, w = b[0] - x, b[1] - y, b[2] - z
        cx, cy, cz = c[0] - x, c[1] - y, c[2] - z
        dx, dy, dz = v * cz - w * cy, w * cx - u * cz, u * cy - v * cx
        mat["areas"].append(hypot(dx, dy, dz) / 2)
        mat["volumes"].append((x * dx + y * dy + z * dz) / 6)
    return groups


def cell(p):
    """Identify a cell in a spatial hash at the comparison tolerance."""
    return tuple(floor(x / TOLERANCE) for x in p)


def distance_to(source, target):
    """Measure worst nearest position mismatch, with a cutoff at the acceptance tolerance."""
    grid = defaultdict(list)
    for vertex in target:
        grid[cell(vertex)].append(vertex)
    maximum = 0.0
    for p in source:
        x, y, z = cell(p)
        d = min(
            (dist(p, q) for a, b, c in NEIGHBORS for q in grid.get((x + a, y + b, z + c), ())),
            default=float("inf"),
        )
        if d > TOLERANCE:
            raise ValueError(f"unmatched vertex {p} within {TOLERANCE:g} m")
        maximum = max(maximum, d)
    return maximum


def compare(reference, measured):
    """Compare counts, vertex sets, area and signed volume for each material."""
    if reference.keys() != measured.keys() or len(reference) != 6:
        raise ValueError(f"surface names differ: {list(reference)}, {list(measured)}")
    details = {}
    for name in sorted(reference):
        a, b = reference[name], measured[name]
        count = len(a["areas"])
        if not count or count != len(b["areas"]):
            raise ValueError(f"{name} triangle count mismatch")
        try:
            error = max(
                distance_to(a["vertices"], b["vertices"]), distance_to(b["vertices"], a["vertices"])
            )
        except ValueError as exc:
            raise ValueError(f"{name}: {exc}") from exc
        record = {"triangles": count, "max_vertex_error_m": error}
        for field in ("areas", "volumes"):
            left, right = fsum(a[field]), fsum(b[field])
            if not isclose(left, right, rel_tol=2e-5, abs_tol=1e-7):
                raise ValueError(f"{name} sum of {field}: {left} vs {right}")
            record[field] = [left, right]
        details[name] = record
    return details


def main():
    """Write all 13 per-material comparison results to an external report."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("blender", type=Path)
    parser.add_argument("bevy", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    report = {}
    for case in json.loads(Path(__file__).with_name("cases.json").read_text()):
        name = case["name"]
        file = name + ".json"
        data = compare(surface_groups(args.blender / file), surface_groups(args.bevy / file))
        count = sum(mat["triangles"] for mat in data.values())
        worst = max(mat["max_vertex_error_m"] for mat in data.values())
        print(f"{name:12} {count:6} triangles   max distance {worst:.3g} m", flush=True)
        report[name] = data
    args.output.write_text(json.dumps(report, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
