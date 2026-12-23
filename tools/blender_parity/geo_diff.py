"""Structured geometry diff for the Geometry Nodes parity worker.

Pure Python, no `bpy`: the worker turns each Blender geometry into a plain snapshot and
calls `diff_geometries` only after Blender's own `unit_test_compare` reports a mismatch.
The diff says which attribute, domain count or element differs, so a failure explains
itself without a manual investigation.

A snapshot is a dict:

    {
        "counts": {"POINT": 8, "EDGE": 12, "FACE": 6, "CORNER": 24},
        "attributes": {
            "position": {"domain": "POINT", "data_type": "FLOAT_VECTOR", "values": [[x, y, z], ...]},
            ...
        },
    }

`values` may be omitted (or None) when an attribute's data could not be read; such an
attribute takes part in the name/type checks but not in the value check.
"""

from __future__ import annotations

import math
from typing import Any

THRESHOLD = 1e-4

DOMAIN_ORDER = ("POINT", "EDGE", "FACE", "CORNER", "CURVE", "INSTANCE", "LAYER")

# Attributes whose values are topology that Blender's comparator matches up to a change of
# indices, so an index-wise value diff would only report the reordering.
TOPOLOGY_ATTRS = frozenset({".edge_verts", ".corner_vert", ".corner_edge"})
LAYOUT_ATTRS = TOPOLOGY_ATTRS | {"position"}


def ignored_attribute(name: str) -> bool:
    """Mirror `ignored_attribute` in Blender's `blenkernel/intern/geometry_compare.cc`.

    The comparator drops anonymous attributes, `.pn.*` layers and the UV selection layers
    before it compares the attribute name sets, so the diff drops them too.
    """
    return (
        name.startswith(".a_")
        or name.startswith(".pn.")
        or name in {".uv_select_vert", ".uv_select_edge", ".uv_select_face"}
    )


def _type_label(info: dict, other: dict) -> str:
    """Describe an attribute's type, naming the domain too when the domains differ."""
    if info.get("domain") != other.get("domain"):
        return f"{info.get('domain')}:{info.get('data_type')}"
    return str(info.get("data_type"))


def _components(value: Any) -> list:
    if isinstance(value, (list, tuple)):
        return list(value)
    return [value]


def _float_differs(a: float, b: float, threshold: float) -> bool:
    if math.isnan(a) or math.isnan(b):
        return not (math.isnan(a) and math.isnan(b))
    # Relative for large magnitudes, absolute near zero, as Blender's threshold compare.
    scale = max(1.0, abs(a), abs(b))
    return abs(a - b) > threshold * scale


def values_differ(expected: Any, actual: Any, threshold: float = THRESHOLD) -> bool:
    """Compare two attribute values: floats within `threshold`, everything else exactly."""
    exp_c = _components(expected)
    act_c = _components(actual)
    if len(exp_c) != len(act_c):
        return True
    for a, b in zip(exp_c, act_c):
        if isinstance(a, bool) or isinstance(b, bool) or not (
            isinstance(a, (int, float)) and isinstance(b, (int, float))
        ):
            if a != b:
                return True
        elif isinstance(a, float) or isinstance(b, float):
            if _float_differs(float(a), float(b), threshold):
                return True
        elif a != b:
            return True
    return False


def _domain_rank(domain: Any) -> tuple:
    rank = DOMAIN_ORDER.index(domain) if domain in DOMAIN_ORDER else len(DOMAIN_ORDER)
    return (rank, str(domain))


def _value_order(attrs: dict) -> list[str]:
    """Order attributes for the value check: by domain, `position` first, then by name."""

    def key(name: str) -> tuple:
        return (_domain_rank(attrs[name].get("domain")), name != "position", name)

    return sorted(attrs, key=key)


def _first_value_diff(
    expected: dict,
    actual: dict,
    common: list[str],
    count_mismatch: set[str],
    threshold: float,
) -> dict | None:
    exp_attrs = expected.get("attributes", {})
    act_attrs = actual.get("attributes", {})
    for name in _value_order({n: exp_attrs[n] for n in common}):
        exp_info = exp_attrs[name]
        act_info = act_attrs[name]
        domain = exp_info.get("domain")
        if name in TOPOLOGY_ATTRS or domain in count_mismatch:
            continue
        if domain != act_info.get("domain") or exp_info.get("data_type") != act_info.get("data_type"):
            continue
        exp_vals = exp_info.get("values")
        act_vals = act_info.get("values")
        if exp_vals is None or act_vals is None:
            continue
        for index, (ev, av) in enumerate(zip(exp_vals, act_vals)):
            if values_differ(ev, av, threshold):
                return {"attr": name, "domain": domain, "index": index, "expected": ev, "actual": av}
    return None


def diff_geometries(expected: dict, actual: dict, threshold: float = THRESHOLD) -> dict:
    """Diff two geometry snapshots (see the module docstring for the format).

    Returns a dict with:
      - `missing_attrs`: attributes Blender has and geo-bevy does not, sorted.
      - `extra_attrs`: attributes geo-bevy has and Blender does not, sorted.
      - `type_mismatch`: `[name, expected_type, actual_type]` for shared names whose type or
        domain differs; the type is shown as `DOMAIN:TYPE` when the domains differ.
      - `count`: `{domain: [expected, actual]}` for every domain whose size differs.
      - `first_value_diff`: `{attr, domain, index, expected, actual}` for the first element,
        by index, whose value differs, or None. Domains whose sizes differ and topology
        attributes are skipped. Blender matches elements up to a reordering before it
        compares values; this check does not, so on a reordered mesh it can report a
        difference that Blender would accept.
    """
    exp_attrs = {n: a for n, a in expected.get("attributes", {}).items() if not ignored_attribute(n)}
    act_attrs = {n: a for n, a in actual.get("attributes", {}).items() if not ignored_attribute(n)}

    missing = sorted(set(exp_attrs) - set(act_attrs))
    extra = sorted(set(act_attrs) - set(exp_attrs))
    common = sorted(set(exp_attrs) & set(act_attrs))

    type_mismatch = [
        [name, _type_label(exp_attrs[name], act_attrs[name]), _type_label(act_attrs[name], exp_attrs[name])]
        for name in common
        if exp_attrs[name].get("domain") != act_attrs[name].get("domain")
        or exp_attrs[name].get("data_type") != act_attrs[name].get("data_type")
    ]

    exp_counts = expected.get("counts", {})
    act_counts = actual.get("counts", {})
    count: dict[str, list[int]] = {}
    for domain in sorted(set(exp_counts) | set(act_counts), key=_domain_rank):
        e = int(exp_counts.get(domain, 0))
        a = int(act_counts.get(domain, 0))
        if e != a:
            count[domain] = [e, a]

    first = _first_value_diff(
        {"attributes": exp_attrs},
        {"attributes": act_attrs},
        common,
        set(count),
        threshold,
    )
    return {
        "missing_attrs": missing,
        "extra_attrs": extra,
        "type_mismatch": type_mismatch,
        "count": count,
        "first_value_diff": first,
    }


def cluster_key(diff: dict | None, detail: str = "") -> tuple[str, str]:
    """Group a compare failure by root cause, for the report's "Divergence clusters".

    Attribute-set mismatches group by `(missing, extra)`; otherwise by the domains whose
    sizes differ, then by type mismatch, then by the attribute of the first value diff.
    A failure with none of those (e.g. an index reordering) groups by Blender's message,
    `detail`. Returns `(kind, label)`.
    """
    message = detail.splitlines()[0] if detail else ""
    if not diff:
        return ("no diff", message or "no structured diff recorded")
    if diff.get("error"):
        return ("error", str(diff["error"]).splitlines()[0][:120])
    missing = sorted(diff.get("missing_attrs") or [])
    extra = sorted(diff.get("extra_attrs") or [])
    count = diff.get("count") or {}
    if count:
        # A domain that is empty on one side also lacks its position/topology layers; that is
        # the count mismatch again, not a separate attribute-set cause.
        missing = [n for n in missing if n not in LAYOUT_ATTRS]
        extra = [n for n in extra if n not in LAYOUT_ATTRS]
    if missing or extra:
        label = f"missing [{', '.join(missing)}] / extra [{', '.join(extra)}]"
        return ("attribute set", label)
    if count:
        return ("count", "domain " + ", ".join(sorted(count, key=_domain_rank)))
    types = diff.get("type_mismatch") or []
    if types:
        return ("type", ", ".join(f"{n} ({e} vs {a})" for n, e, a in types))
    first = diff.get("first_value_diff")
    if first:
        return ("value", f"{first.get('domain')} `{first.get('attr')}`")
    return ("other", message or "no attribute, count or index-wise value difference")
