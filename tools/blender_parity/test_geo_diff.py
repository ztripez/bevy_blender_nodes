"""Unit tests for `geo_diff`, runnable without Blender.

    PYTHONDONTWRITEBYTECODE=1 python3 -I -m unittest discover -s tools/blender_parity -p 'test_*.py'
"""

from __future__ import annotations

from pathlib import Path
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from geo_diff import cluster_key, diff_geometries  # noqa: E402

CUBE_POSITIONS = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]


def snapshot(attrs: dict, counts: dict | None = None) -> dict:
    return {"counts": counts or {"POINT": 4, "EDGE": 4, "FACE": 1, "CORNER": 4}, "attributes": attrs}


def position(values: list) -> dict:
    return {"domain": "POINT", "data_type": "FLOAT_VECTOR", "values": values}


class DiffGeometriesTest(unittest.TestCase):
    def test_diff_reports_missing_and_extra(self) -> None:
        expected = snapshot(
            {
                "position": position(CUBE_POSITIONS),
                ".sculpt_mask": {"domain": "POINT", "data_type": "FLOAT", "values": [0.0] * 4},
            }
        )
        actual = snapshot(
            {
                "position": position(CUBE_POSITIONS),
                "UVMap": {"domain": "CORNER", "data_type": "FLOAT2", "values": [[0.0, 0.0]] * 4},
            }
        )
        diff = diff_geometries(expected, actual)
        self.assertEqual(diff["missing_attrs"], [".sculpt_mask"])
        self.assertEqual(diff["extra_attrs"], ["UVMap"])
        self.assertEqual(diff["type_mismatch"], [])
        self.assertEqual(diff["count"], {})
        self.assertIsNone(diff["first_value_diff"])

    def test_diff_reports_first_value(self) -> None:
        moved = [list(p) for p in CUBE_POSITIONS]
        moved[2][2] = 0.5
        moved[3][2] = 0.5
        diff = diff_geometries(snapshot({"position": position(CUBE_POSITIONS)}), snapshot({"position": position(moved)}))
        first = diff["first_value_diff"]
        self.assertIsNotNone(first)
        self.assertEqual(first["index"], 2)
        self.assertEqual(first["attr"], "position")
        self.assertEqual(first["domain"], "POINT")
        self.assertEqual(first["expected"], [1.0, 1.0, 0.0])
        self.assertEqual(first["actual"], [1.0, 1.0, 0.5])

    def test_diff_within_threshold_is_same(self) -> None:
        nudged = [[x + 1e-6 for x in p] for p in CUBE_POSITIONS]
        diff = diff_geometries(snapshot({"position": position(CUBE_POSITIONS)}), snapshot({"position": position(nudged)}))
        self.assertIsNone(diff["first_value_diff"])

    def test_diff_reports_count_and_skips_values_in_that_domain(self) -> None:
        expected = snapshot({"position": position(CUBE_POSITIONS)})
        actual = snapshot(
            {"position": position(CUBE_POSITIONS[:3])},
            {"POINT": 3, "EDGE": 3, "FACE": 1, "CORNER": 3},
        )
        diff = diff_geometries(expected, actual)
        self.assertEqual(diff["count"], {"POINT": [4, 3], "EDGE": [4, 3], "CORNER": [4, 3]})
        self.assertIsNone(diff["first_value_diff"])

    def test_diff_reports_type_and_domain_mismatch(self) -> None:
        expected = snapshot(
            {
                "position": position(CUBE_POSITIONS),
                "a": {"domain": "POINT", "data_type": "FLOAT", "values": [0.0] * 4},
                "b": {"domain": "FACE", "data_type": "INT", "values": [0]},
            }
        )
        actual = snapshot(
            {
                "position": position(CUBE_POSITIONS),
                "a": {"domain": "POINT", "data_type": "INT", "values": [0] * 4},
                "b": {"domain": "POINT", "data_type": "INT", "values": [0] * 4},
            }
        )
        diff = diff_geometries(expected, actual)
        self.assertEqual(diff["type_mismatch"], [["a", "FLOAT", "INT"], ["b", "FACE:INT", "POINT:INT"]])

    def test_diff_ignores_attributes_blender_ignores(self) -> None:
        expected = snapshot({"position": position(CUBE_POSITIONS), ".uv_select_vert": {"domain": "CORNER", "data_type": "BOOLEAN"}})
        actual = snapshot({"position": position(CUBE_POSITIONS), ".a_123": {"domain": "POINT", "data_type": "FLOAT"}})
        diff = diff_geometries(expected, actual)
        self.assertEqual(diff["missing_attrs"], [])
        self.assertEqual(diff["extra_attrs"], [])

    def test_diff_compares_booleans_and_ints_exactly(self) -> None:
        expected = snapshot({"sharp_face": {"domain": "FACE", "data_type": "BOOLEAN", "values": [True]}})
        actual = snapshot({"sharp_face": {"domain": "FACE", "data_type": "BOOLEAN", "values": [False]}})
        first = diff_geometries(expected, actual)["first_value_diff"]
        self.assertEqual(first, {"attr": "sharp_face", "domain": "FACE", "index": 0, "expected": True, "actual": False})


class ClusterKeyTest(unittest.TestCase):
    def test_attribute_set_cluster(self) -> None:
        diff = {"missing_attrs": [".sculpt_mask", ".sculpt_face_set"], "extra_attrs": [], "count": {"POINT": [1, 2]}}
        self.assertEqual(
            cluster_key(diff),
            ("attribute set", "missing [.sculpt_face_set, .sculpt_mask] / extra []"),
        )

    def test_count_cluster(self) -> None:
        diff = {"missing_attrs": [], "extra_attrs": [], "count": {"POINT": [1, 2], "EDGE": [0, 1]}}
        self.assertEqual(cluster_key(diff), ("count", "domain POINT, EDGE"))

    def test_empty_domain_clusters_by_count(self) -> None:
        diff = {"missing_attrs": ["position", ".edge_verts", "sharp_edge"], "extra_attrs": [], "count": {"POINT": [16, 0]}}
        self.assertEqual(cluster_key(diff), ("attribute set", "missing [sharp_edge] / extra []"))
        diff["missing_attrs"] = ["position", ".edge_verts"]
        self.assertEqual(cluster_key(diff), ("count", "domain POINT"))

    def test_value_cluster_and_missing_diff(self) -> None:
        diff = {"missing_attrs": [], "extra_attrs": [], "count": {}, "type_mismatch": [], "first_value_diff": {"attr": "position", "domain": "POINT"}}
        self.assertEqual(cluster_key(diff), ("value", "POINT `position`"))
        self.assertEqual(cluster_key(None)[0], "no diff")
        self.assertEqual(cluster_key({"error": "boom\ntrace"}), ("error", "boom"))

    def test_reordering_clusters_by_blender_message(self) -> None:
        diff = {"missing_attrs": [], "extra_attrs": [], "count": {}, "type_mismatch": [], "first_value_diff": None}
        message = "The geometries are the same up to a change of indices"
        self.assertEqual(cluster_key(diff, message), ("other", message))


if __name__ == "__main__":
    unittest.main()
