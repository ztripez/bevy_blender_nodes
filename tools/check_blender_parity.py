#!/usr/bin/env python3
"""Run Blender v5.2.0 upstream Geometry Nodes & Shader Nodes tests against geo-bevy.

Mirrors Blender's own `tests/python/geo_node_test.py` (`unit_test_compare`, threshold 1e-4)
and Cycles unlit surface-input probes, enforcing a non-regression ratchet against
`tools/blender_parity/baseline.json`.
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools/blender_parity"))

from fetch_blends import assert_outside_repo, fetch_fixtures  # noqa: E402
from geo_diff import cluster_key  # noqa: E402
from render_pass import report_lines as render_report_lines, run_render_pass  # noqa: E402

GEO_WORKER = ROOT / "tools/blender_parity/blender_geo_worker.py"
SHADER_WORKER = ROOT / "tools/blender_parity/blender_shader_worker.py"
DEFAULT_BASELINE = ROOT / "tools/blender_parity/baseline.json"
DEFAULT_REPORT = ROOT / "docs/PARITY_REPORT.md"

SHADER_TOLERANCE = 1e-3
# Relative floor for large channel values: about 8 float32 ulps. Cycles and geo-bevy both
# compute in float32, so a value near 4727 cannot agree to better than a few ulps (0.0005).
SHADER_REL_TOLERANCE = 1e-6


def blender_cmd(args: argparse.Namespace, extra_mounts: list[Path]) -> list[str]:
    if not args.flatpak:
        return [args.blender, "-b", "--factory-startup", "--python-exit-code", "1"]
    mounts = [f"--filesystem={ROOT}:ro"]
    for p in extra_mounts:
        mounts.append(f"--filesystem={p}")
    return [
        "flatpak",
        "run",
        "--command=blender",
        "--nodevice=all",
        "--nodevice=dri",
        *mounts,
        "--env=PYTHONDONTWRITEBYTECODE=1",
        "--env=LIBGL_ALWAYS_SOFTWARE=1",
        "org.blender.Blender",
        "-b",
        "--factory-startup",
        "--python-exit-code",
        "1",
    ]


def build_cli(target_dir: Path) -> Path:
    env = dict(os.environ, CARGO_TARGET_DIR=str(target_dir), PYTHONDONTWRITEBYTECODE="1")
    subprocess.run(
        ["cargo", "build", "--locked", "--quiet", "-p", "bevy_blender_nodes_cli"],
        cwd=ROOT,
        env=env,
        check=True,
    )
    cli = target_dir / "debug/bevy-blender-nodes"
    if not cli.exists():
        raise RuntimeError(f"Expected CLI binary at {cli}")
    return cli


def first_diagnostic_line(stderr: str) -> str:
    for line in stderr.splitlines():
        s = line.strip()
        if s.startswith("[Error]"):
            return s
    lines = [l.strip() for l in stderr.splitlines() if l.strip()]
    return lines[0] if lines else "validation failed"


def run_geo_suite(
    args: argparse.Namespace,
    cli: Path,
    entries: list[dict[str, str]],
    work: Path,
    cache_dir: Path,
) -> list[dict]:
    geo_work = work / "geo"
    geo_work.mkdir(parents=True, exist_ok=True)

    export_jobs = [
        {
            "test_id": e["test_id"],
            "blend_path": e["local_path"],
            "ir_path": str(geo_work / "ir" / f"{e['test_id']}.bbn.json"),
        }
        for e in entries
    ]
    export_manifest = geo_work / "export_jobs.json"
    export_out = geo_work / "export_results.json"
    export_manifest.write_text(json.dumps(export_jobs))

    print(f"[geo] Exporting {len(export_jobs)} Blender fixtures...", flush=True)
    subprocess.run(
        [
            *blender_cmd(args, [cache_dir, work]),
            "-P",
            str(GEO_WORKER),
            "--",
            "--mode",
            "export",
            "--manifest",
            str(export_manifest),
            "--out",
            str(export_out),
        ],
        cwd=ROOT,
        check=True,
    )
    exported = json.loads(export_out.read_text())

    by_id: dict[str, dict] = {r["test_id"]: r for r in exported}
    to_eval = [r for r in exported if r["stage"] == "EXPORTED"]
    print(f"[geo] Evaluating {len(to_eval)} exported IR bundles via bevy-blender-nodes eval...", flush=True)

    def eval_one(rec: dict) -> tuple[str, str, str, str]:
        # Blender's expected mesh leaves out the instances next to it, so do not realize them.
        geo_path = geo_work / "eval" / f"{rec['test_id']}.geo.json"
        res = subprocess.run(
            [
                str(cli),
                "eval",
                rec["ir_path"],
                "--out",
                str(geo_path),
                "--check-regions",
            ],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0:
            return rec["test_id"], "EVALUATED", "", str(geo_path)
        return rec["test_id"], "XFAIL_UNSUPPORTED_VALIDATE", first_diagnostic_line(res.stderr or res.stdout), ""

    compare_jobs: list[dict] = []
    with ThreadPoolExecutor(max_workers=min(8, os.cpu_count() or 4)) as pool:
        futs = [pool.submit(eval_one, r) for r in to_eval]
        for fut in as_completed(futs):
            tid, status, detail, geo_path = fut.result()
            rec = by_id[tid]
            if status == "EVALUATED":
                rec["geo_path"] = geo_path
                compare_jobs.append(
                    {
                        "test_id": tid,
                        "blend_path": rec["blend_path"],
                        "geo_path": geo_path,
                    }
                )
            else:
                rec["status"] = status
                rec["detail"] = detail

    compare_jobs.sort(key=lambda j: j["test_id"])
    if compare_jobs:
        print(f"[geo] Comparing {len(compare_jobs)} evaluated meshes/curves inside Blender 5.2.0...", flush=True)
        cmp_manifest = geo_work / "compare_jobs.json"
        cmp_out = geo_work / "compare_results.json"
        cmp_manifest.write_text(json.dumps(compare_jobs))
        subprocess.run(
            [
                *blender_cmd(args, [cache_dir, work]),
                "-P",
                str(GEO_WORKER),
                "--",
                "--mode",
                "compare",
                "--manifest",
                str(cmp_manifest),
                "--out",
                str(cmp_out),
            ],
            cwd=ROOT,
            check=True,
        )
        for cre in json.loads(cmp_out.read_text()):
            rec = by_id[cre["test_id"]]
            rec["status"] = cre["status"]
            rec["detail"] = cre.get("detail", "")
            if "diff" in cre:
                rec["diff"] = cre["diff"]

    final_records: list[dict] = []
    for e in entries:
        rec = by_id[e["test_id"]]
        status = rec.get("status") or rec.get("stage", "SKIP_NON_MODIFIER")
        final = {
            "suite": "geo",
            "test_id": e["test_id"],
            "category": e["test_id"].rsplit("/", 1)[0] if "/" in e["test_id"] else "root",
            "status": status,
            "detail": rec.get("detail", ""),
            "ir_path": rec.get("ir_path", ""),
            "geo_path": rec.get("geo_path", ""),
            "nodes": rec.get("nodes", []),
        }
        if status == "XFAIL_COMPARE" and "diff" in rec:
            final["diff"] = rec["diff"]
        final_records.append(final)
    return final_records


def compare_shader_samples(got: dict, ref: dict) -> tuple[bool, str]:
    ref_mats = ref.get("materials", {})
    if not ref_mats or ref.get("bake_error"):
        return False, ref.get("bake_error") or "no surface material baked for comparison"
    got_by_name = {m["name"]: m["samples"] for m in got.get("materials", [])}
    max_diff = 0.0
    worst = ""
    worst_excess = 0.0
    for mat_name, ref_samples in ref_mats.items():
        got_samples = got_by_name.get(mat_name)
        if not got_samples or len(got_samples) != len(ref_samples):
            return False, f"material `{mat_name}` missing or sample count mismatch"
        for i, (gs, rs) in enumerate(zip(got_samples, ref_samples)):
            if not rs:
                return False, f"empty reference sample for {mat_name}[{i}]"
            for field, expected in rs.items():
                actual = gs.get(field)
                values = expected if isinstance(expected, list) else [expected]
                measured = actual if isinstance(actual, list) else [actual]
                if not values or len(measured) != len(values):
                    return False, f"invalid channel shape for {mat_name}[{i}].{field}"
                for channel, (a, b) in enumerate(zip(measured, values)):
                    if not all(isinstance(v, (int, float)) and math.isfinite(v) for v in (a, b)):
                        return False, f"missing or nonfinite channel for {mat_name}[{i}].{field}"
                    d = abs(a - b)
                    # How far past its tolerance this channel is; > 1 fails.
                    excess = d / max(SHADER_TOLERANCE, SHADER_REL_TOLERANCE * abs(b))
                    if excess > worst_excess:
                        worst_excess = excess
                        max_diff = d
                        suffix = "." + "RGB"[channel] if len(values) == 3 else ""
                        worst = f"{mat_name}[{i}].{field}{suffix} (got={a:.5f}, cycles={b:.5f})"
    if worst_excess <= 1.0:
        return True, f"Same (max_diff={max_diff:.2e})"
    return False, f"Shader channel mismatch (max_diff={max_diff:.5f} at {worst})"


def run_shader_suite(
    args: argparse.Namespace,
    cli: Path,
    entries: list[dict[str, str]],
    work: Path,
    cache_dir: Path,
) -> list[dict]:
    sh_work = work / "shader"
    sh_work.mkdir(parents=True, exist_ok=True)
    jobs = [
        {
            "test_id": e["test_id"],
            "blend_path": e["local_path"],
            "ir_path": str(sh_work / "ir" / f"{e['test_id']}.bbn.json"),
            "ref_path": str(sh_work / "ref" / f"{e['test_id']}.ref.json"),
            "probes_path": str(sh_work / "probes" / f"{e['test_id']}.probes.json"),
        }
        for e in entries
    ]
    manifest = sh_work / "shader_jobs.json"
    out_json = sh_work / "shader_export_results.json"
    manifest.write_text(json.dumps(jobs))

    print(f"[shader] Exporting & Cycles-baking {len(jobs)} Blender shader fixtures...", flush=True)
    subprocess.run(
        [
            *blender_cmd(args, [cache_dir, work]),
            "-P",
            str(SHADER_WORKER),
            "--",
            "--manifest",
            str(manifest),
            "--out",
            str(out_json),
        ],
        cwd=ROOT,
        check=True,
    )
    exported = json.loads(out_json.read_text())
    by_id = {r["test_id"]: r for r in exported}
    to_eval = [r for r in exported if r["stage"] == "EXPORTED"]
    print(f"[shader] Evaluating {len(to_eval)} shader IR bundles via bevy-blender-nodes eval-shader...", flush=True)

    def eval_one(rec: dict) -> tuple[str, str, str]:
        out_path = sh_work / "eval" / f"{rec['test_id']}.samples.json"
        res = subprocess.run(
            [
                str(cli),
                "eval-shader",
                rec["ir_path"],
                "--probes",
                rec["probes_path"],
                "--out",
                str(out_path),
            ],
            capture_output=True,
            text=True,
        )
        if res.returncode != 0:
            return rec["test_id"], "XFAIL_UNSUPPORTED_VALIDATE", first_diagnostic_line(res.stderr or res.stdout)
        got = json.loads(out_path.read_text())
        ref = json.loads(Path(rec["ref_path"]).read_text())
        ok, detail = compare_shader_samples(got, ref)
        return rec["test_id"], ("PASS" if ok else "XFAIL_COMPARE"), detail

    with ThreadPoolExecutor(max_workers=min(8, os.cpu_count() or 4)) as pool:
        for fut in as_completed([pool.submit(eval_one, r) for r in to_eval]):
            tid, status, detail = fut.result()
            by_id[tid]["status"] = status
            by_id[tid]["detail"] = detail

    final_records: list[dict] = []
    for e in entries:
        rec = by_id[e["test_id"]]
        status = rec.get("status") or rec.get("stage", "SKIP_NON_MATERIAL")
        final_records.append(
            {
                "suite": "shader",
                "test_id": e["test_id"],
                "category": e["test_id"].rsplit("/", 1)[0] if "/" in e["test_id"] else "root",
                "status": status,
                "detail": rec.get("detail", ""),
                "nodes": rec.get("nodes", []),
                # For the render pass.
                "ir_path": rec.get("ir_path"),
                "blend_path": rec.get("blend_path"),
                "materials": rec.get("materials", []),
            }
        )
    return final_records


def verify_codegen_batch(cli: Path, target_dir: Path, geo_records: list[dict], work: Path) -> None:
    """Compile all passing Geometry Nodes bundles into one workspace and run cargo check."""
    passing = [r for r in geo_records if r["status"] == "PASS" and r.get("ir_path")]
    if not passing:
        print("[codegen] No passing geometry tests to compile.", flush=True)
        return
    cg_dir = work / "codegen_batch"
    if cg_dir.exists():
        shutil.rmtree(cg_dir)
    cg_dir.mkdir(parents=True)

    print(f"[codegen] Compiling {len(passing)} passing geometry fixtures to Bevy plugins...", flush=True)
    members: list[str] = []
    for idx, rec in enumerate(passing):
        pkg = f"parity_case_{idx:03d}"
        out_dir = cg_dir / pkg
        subprocess.run(
            [
                str(cli),
                "compile",
                rec["ir_path"],
                "--out",
                str(out_dir),
                "--crate-name",
                pkg,
                "--workspace-root",
                str(ROOT),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        members.append(pkg)

    ws_toml = "[workspace]\nresolver = \"3\"\nmembers = [\n" + "".join(
        f'    "{m}",\n' for m in members
    ) + "]\n"
    (cg_dir / "Cargo.toml").write_text(ws_toml)
    shutil.copyfile(ROOT / "Cargo.lock", cg_dir / "Cargo.lock")
    env = dict(os.environ, CARGO_TARGET_DIR=str(target_dir), PYTHONDONTWRITEBYTECODE="1")
    print(f"[codegen] Running `cargo check --workspace` on {len(members)} generated plugin crates...", flush=True)
    subprocess.run(["cargo", "check", "--workspace", "--quiet"], cwd=cg_dir, env=env, check=True)
    print(f"[codegen] All {len(members)} generated Bevy 0.20 plugin crates type-checked cleanly!", flush=True)


def divergence_cluster_lines(xfails: list[dict]) -> list[str]:
    """Render "Divergence clusters": compare failures grouped by root cause, largest first.

    Geometry failures group by the worker's structured `diff` (see `geo_diff.cluster_key`):
    attribute-set mismatches by (missing, extra) attributes, count mismatches by domain.
    """
    clusters: dict[tuple[str, str, str], list[str]] = defaultdict(list)
    for r in xfails:
        if r["suite"] == "geo":
            kind, label = cluster_key(r.get("diff"), r.get("detail", ""))
        else:
            kind, label = "shader", "channel mismatch"
        clusters[(r["suite"], kind, label)].append(r["test_id"])
    lines = [
        "",
        f"## 5. Divergence clusters ({len(clusters)})",
        "",
        "`XFAIL_COMPARE` failures grouped by root cause, largest first. Attribute-set clusters list "
        "the attributes Blender has that geo-bevy lacks (missing) and the reverse (extra); count "
        "clusters list the domains whose sizes differ.",
        "",
        "| Suite | Kind | Cluster | Count | Fixtures |",
        "| --- | --- | --- | ---: | --- |",
    ]
    for (suite, kind, label), ids in sorted(clusters.items(), key=lambda kv: (-len(kv[1]), kv[0])):
        cell = label.replace("|", "\\|")
        fixtures = ", ".join(f"`{t}`" for t in sorted(ids))
        lines.append(f"| {suite} | {kind} | {cell} | {len(ids)} | {fixtures} |")
    return lines


def write_report(blender_src: Path, records: list[dict], out_path: Path) -> None:
    res = subprocess.run(
        ["git", "-C", str(blender_src), "describe", "--tags", "--always"],
        capture_output=True,
        text=True,
        check=False,
    )
    tag = res.stdout.strip() or "v5.2.0"

    def summarize(recs: list[dict]) -> Counter:
        return Counter(r["status"] for r in recs)

    geo_recs = [r for r in records if r["suite"] == "geo"]
    sh_recs = [r for r in records if r["suite"] == "shader"]

    lines = [
        "# Blender Upstream Parity Report",
        "",
        f"Automated parity scoreboard running upstream **Blender `{tag}`** test suites against `geo-bevy`.",
        "",
        "> **Re-run:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/check_blender_parity.py --blender-src /path/to/blender --cache-dir /path/to/cache --work-dir /path/to/work --flatpak`",
        "",
        "## 1. Executive Summary",
        "",
        "| Suite | Total | ✅ PASS | ⚠️ XFAIL_COMPARE (Parity Bug) | 🟡 XFAIL_UNSUPPORTED (Validate) | 🟠 XFAIL_UNSUPPORTED (Export) | ⚪ SKIP | Pass / Runnable |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for label, recs in (("Geometry Nodes", geo_recs), ("Shader Nodes", sh_recs)):
        if not recs:
            continue
        c = summarize(recs)
        runnable = c["PASS"] + c["XFAIL_COMPARE"]
        pct = f"{100.0 * c['PASS'] / runnable:.1f}%" if runnable else "—"
        skip = c["SKIP_NON_MODIFIER"] + c["SKIP_NON_MATERIAL"]
        lines.append(
            f"| **{label}** | {len(recs)} | **{c['PASS']}** | {c['XFAIL_COMPARE']} | "
            f"{c['XFAIL_UNSUPPORTED_VALIDATE']} | {c['XFAIL_UNSUPPORTED_EXPORT']} | {skip} | "
            f"**{c['PASS']}/{runnable} ({pct})** |"
        )

    def add_cat_table(title: str, recs: list[dict]) -> None:
        if not recs:
            return
        lines.extend(["", f"## {title}", ""])
        lines.append("| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |")
        lines.append("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
        by_cat: dict[str, list[dict]] = defaultdict(list)
        for r in recs:
            by_cat[r["category"]].append(r)
        for cat in sorted(by_cat):
            c = summarize(by_cat[cat])
            skip = c["SKIP_NON_MODIFIER"] + c["SKIP_NON_MATERIAL"]
            lines.append(
                f"| `{cat}` | {len(by_cat[cat])} | {c['PASS']} | {c['XFAIL_COMPARE']} | "
                f"{c['XFAIL_UNSUPPORTED_VALIDATE']} | {c['XFAIL_UNSUPPORTED_EXPORT']} | {skip} |"
            )

    add_cat_table("2. Geometry Nodes Breakdown by Blender Directory", geo_recs)
    add_cat_table("3. Shader Nodes Breakdown by Blender Directory", sh_recs)

    xfails = [r for r in records if r["status"] == "XFAIL_COMPARE"]
    lines.extend(
        [
            "",
            f"## 4. Known Parity Divergences (`XFAIL_COMPARE`: {len(xfails)})",
            "",
            "Tests that export, validate, and evaluate cleanly in `geo-bevy`, but diverge from Blender's ground-truth oracle:",
            "",
            "| Suite | Test ID | Blender Comparison / Divergence Detail |",
            "| --- | --- | --- |",
        ]
    )
    for r in sorted(xfails, key=lambda x: (x["suite"], x["test_id"])):
        detail = r["detail"].splitlines()[0].replace("|", "\\|")[:200]
        lines.append(f"| {r['suite']} | `{r['test_id']}` | {detail} |")

    lines.extend(divergence_cluster_lines(xfails))

    passing = [r for r in records if r["status"] == "PASS"]
    lines.extend(
        [
            "",
            f"## 6. Passing Upstream Blender Tests ({len(passing)})",
            "",
            "| Suite | Test ID | Oracle Result |",
            "| --- | --- | --- |",
        ]
    )
    for r in sorted(passing, key=lambda x: (x["suite"], x["test_id"])):
        detail = r["detail"].splitlines()[0].replace("|", "\\|")[:140]
        lines.append(f"| {r['suite']} | `{r['test_id']}` | {detail} |")

    lines.extend(render_report_lines(records))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text("\n".join(lines).rstrip() + "\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--blender-src", required=True, type=Path)
    parser.add_argument("--cache-dir", required=True, type=Path)
    parser.add_argument("--work-dir", required=True, type=Path)
    blender = parser.add_mutually_exclusive_group()
    blender.add_argument("--blender", default="blender")
    blender.add_argument("--flatpak", action="store_true")
    parser.add_argument("--suite", choices=("geo", "shader", "all"), default="all")
    parser.add_argument("--filter", dest="pattern", default=None)
    parser.add_argument("--verify-codegen", action="store_true")
    parser.add_argument(
        "--render",
        action="store_true",
        help="also render evaluated shader fixtures with Bevy and EEVEE and report CIEDE2000 (needs a GPU)",
    )
    parser.add_argument("--baseline", default=DEFAULT_BASELINE, type=Path)
    parser.add_argument("--report", default=DEFAULT_REPORT, type=Path)
    parser.add_argument("--update-baseline", action="store_true")
    args = parser.parse_args()

    blender_src = args.blender_src.resolve()
    cache_dir = args.cache_dir.resolve()
    work_dir = args.work_dir.resolve()
    assert_outside_repo(cache_dir, "--cache-dir")
    assert_outside_repo(work_dir, "--work-dir")
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", work_dir / "target")).resolve()
    assert_outside_repo(target_dir, "CARGO_TARGET_DIR")

    work_dir.mkdir(parents=True, exist_ok=True)
    cli = build_cli(target_dir)
    entries = fetch_fixtures(blender_src, cache_dir, args.suite, args.pattern)
    geo_entries = [e for e in entries if e["suite"] == "geo"]
    sh_entries = [e for e in entries if e["suite"] == "shader"]

    records: list[dict] = []
    if geo_entries:
        geo_records = run_geo_suite(args, cli, geo_entries, work_dir, cache_dir)
        records.extend(geo_records)
        if args.verify_codegen:
            verify_codegen_batch(cli, target_dir, geo_records, work_dir)
    if sh_entries:
        sh_records = run_shader_suite(args, cli, sh_entries, work_dir, cache_dir)
        records.extend(sh_records)
        if args.render:
            run_render_pass(blender_cmd(args, [cache_dir, work_dir]), cli, target_dir, sh_records, work_dir, cache_dir)

    # Full per-fixture results, including each compare failure's structured `diff`, and a
    # report preview, both in the work dir so a run without --update-baseline can be read.
    results_path = work_dir / "parity_results.json"
    results_path.write_text(json.dumps(records, indent=2) + "\n")
    preview_path = work_dir / "PARITY_REPORT.md"
    write_report(blender_src, records, preview_path)
    print(f"Wrote results ({results_path}) and report preview ({preview_path}).")

    print("\n=== Blender Parity Summary ===")
    for suite in ("geo", "shader"):
        suite_recs = [r for r in records if r["suite"] == suite]
        if not suite_recs:
            continue
        c = Counter(r["status"] for r in suite_recs)
        print(
            f"  {suite:6s}: total={len(suite_recs)} PASS={c['PASS']} "
            f"XFAIL_COMPARE={c['XFAIL_COMPARE']} "
            f"XFAIL_VALIDATE={c['XFAIL_UNSUPPORTED_VALIDATE']} "
            f"XFAIL_EXPORT={c['XFAIL_UNSUPPORTED_EXPORT']} "
            f"SKIP={c['SKIP_NON_MODIFIER'] + c['SKIP_NON_MATERIAL']}"
        )

    if args.update_baseline:
        if args.pattern or args.suite != "all":
            # Merge into existing baseline when updating a filtered subset.
            existing = json.loads(args.baseline.read_text()) if args.baseline.exists() else {"tests": {}}
        else:
            existing = {"blender_version": "v5.2.0", "tests": {}}
        existing["blender_version"] = "v5.2.0"
        for r in records:
            key = f"{r['suite']}:{r['test_id']}"
            existing["tests"][key] = {
                "status": r["status"],
                "nodes": sorted(set(r["nodes"])),
                "detail": r["detail"].splitlines()[0] if r["detail"] else "",
            }
        existing["tests"] = dict(sorted(existing["tests"].items()))
        args.baseline.parent.mkdir(parents=True, exist_ok=True)
        args.baseline.write_text(json.dumps(existing, indent=2) + "\n")
        write_report(blender_src, records, args.report)
        print(f"Updated baseline ({args.baseline}) and report ({args.report}).")
        return 0

    if not args.baseline.exists():
        print(f"No baseline found at {args.baseline}; run with --update-baseline to initialize.", file=sys.stderr)
        return 1

    baseline = json.loads(args.baseline.read_text()).get("tests", {})
    regressions: list[str] = []
    xpasses: list[str] = []
    for r in records:
        key = f"{r['suite']}:{r['test_id']}"
        exp = baseline.get(key, {}).get("status")
        act = r["status"]
        if exp == "PASS" and act != "PASS":
            regressions.append(f"{key}: expected PASS, got {act} ({r['detail'].splitlines()[0] if r['detail'] else ''})")
        elif exp is not None and exp != "PASS" and act == "PASS":
            xpasses.append(f"{key}: improved from {exp} -> PASS!")

    if xpasses:
        print(f"\nXPASS ({len(xpasses)} test(s) improved! Run --update-baseline to lock in):")
        for msg in xpasses:
            print(f"  + {msg}")
    if regressions:
        print(f"\nREGRESSIONS ({len(regressions)} test(s) regressed!):", file=sys.stderr)
        for msg in regressions:
            print(f"  - {msg}", file=sys.stderr)
        return 1
    print("\nRatchet check PASSED (0 regressions).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
