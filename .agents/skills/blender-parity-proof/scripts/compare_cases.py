#!/usr/bin/env python3
"""Compare the interpreter with the results that record_cases.py took from Blender.

Usage: compare_cases.py CLI RECORDED_DIR OUT_DIR

Checks element order and positions, then the domain, type and values of every attribute.
Prints one line per differing case and exits with 1 when there is any.
"""

import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

TOLERANCE = 2e-5


def flat(values):
    return [c for v in values for c in (v if isinstance(v, list) else [v])]


def near(a, b):
    a, b = flat(a), flat(b)
    return len(a) == len(b) and all(
        abs(x - y) <= TOLERANCE * max(1, abs(x)) for x, y in zip(a, b)
    )


def same_values(kind, a, b):
    if kind != "QUATERNION":
        return near(a, b)
    return len(a) == len(b) and all(
        near(p, q) or near([-c for c in p], q) for p, q in zip(a, b)
    )


def by_name(attributes):
    found = {}
    for a in attributes:
        found.setdefault(a["name"], []).append([a["domain"], a["data_type"], a["values"]])
    return found


def compare_attributes(where, ours, reference):
    for name, (domain, kind, values) in reference.items():
        if name == "radius":
            continue  # `eval` writes radii as a field of their own.
        found = ours.pop(name, [])
        if [f[:2] for f in found] != [[domain, kind]]:
            yield f"{where} {name}: {[f[:2] for f in found]}, Blender has {[domain, kind]}"
        elif not same_values(kind, found[0][2], values):
            yield f"{where} {name}: values differ"
    if ours:
        yield f"{where}: only we have {sorted(ours)}"


def compare(output, reference):
    for where in ("mesh", "point_cloud"):
        expected = reference.get(where)
        if not expected or not expected["positions"]:
            continue
        table = output[where] or {"positions": [], "attributes": []}
        if not near(table["positions"], expected["positions"]):
            yield f"{where}: positions or their order differ"
        yield from compare_attributes(where, by_name(table["attributes"]), expected["attributes"])
    if expected := reference.get("curves"):
        splines = output["curves"]
        if [s["control_point_count"] for s in splines] != expected["sizes"]:
            yield "curves: number, size or order of the splines differ"
            return
        # Our splines store their attributes one by one. All of them must agree on the kind.
        ours = {}
        for spline in splines:
            for name, [(domain, kind, values)] in by_name(spline["attributes"]).items():
                kinds = ours.setdefault(name, [])
                if kinds and kinds[0][:2] == [domain, kind]:
                    kinds[0][2] += values
                else:
                    kinds.append([domain, kind, values])
        ours = {name: kinds for name, kinds in ours.items() if name in expected["attributes"]}
        yield from compare_attributes("curves", ours, expected["attributes"])


def main():
    cli, recorded, out = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    out.mkdir(parents=True, exist_ok=True)
    references = json.loads((recorded / "ref.json").read_text())

    def differences(name):
        result = out / f"{name}.json"
        command = [cli, "eval", str(recorded / f"{name}.bbn.json"), "--out", str(result)]
        run = subprocess.run(command, capture_output=True, text=True)
        if run.returncode:
            return [run.stderr.strip()[-300:]]
        return list(compare(json.loads(result.read_text()), references[name]))

    with ThreadPoolExecutor(8) as pool:
        results = dict(zip(references, pool.map(differences, references)))
    for name, found in results.items():
        if found:
            print(f"{name}: {'; '.join(found)}")
    differing = sum(bool(found) for found in results.values())
    print(f"{differing} of {len(results)} cases differ from Blender")
    return 1 if differing else 0


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    sys.exit(main())
