"""GPU render parity: Bevy renders of generated plugins against Blender EEVEE renders.

For every shader fixture that evaluates (PASS or XFAIL_COMPARE), the pass

1. compiles the fixture's IR into a plugin crate and links all of them into one harness
   binary, built on `tools/render-parity`;
2. renders the fixture's first material with Blender EEVEE (`blender_render_worker.py`) and
   with the harness in headless Bevy, on the scene of `tools/render-parity/scene.json`;
3. compares the two PNGs with CIEDE2000 over the pixels both renders cover.

The result is reported, not ratcheted: a renderer difference is not a compiler bug, so the
status of a fixture stays its channel-parity status. See `tools/render-parity/README.md`.
"""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
RENDER_WORKER = ROOT / "tools/blender_parity/blender_render_worker.py"
SCENE = ROOT / "tools/render-parity/scene.json"

# Chosen from the full runs (see tools/render-parity/README.md). Shading both renderers
# implement alike stays under a mean ΔE₀₀ of 3, near the just-noticeable 2.3; edge aliasing
# of fine textures, which EEVEE supersamples and Bevy does not, stays under a p95 of 10.
MEAN_TOLERANCE = 3.0
P95_TOLERANCE = 10.0


def within_tolerance(stats: dict) -> bool:
    """Whether a fixture's ΔE₀₀ statistics are within the render tolerance."""
    return stats["mean"] <= MEAN_TOLERANCE and stats["p95"] <= P95_TOLERANCE


def eevee_blender_cmd(base_cmd: list[str]) -> list[str]:
    """The parity Blender command with GPU access, which EEVEE needs to render."""
    return [
        arg
        for arg in base_cmd
        if arg not in {"--nodevice=all", "--nodevice=dri", "--env=LIBGL_ALWAYS_SOFTWARE=1"}
    ]


def asset_type(lib_rs: Path) -> str:
    match = re.search(r"impl CompiledNodeAsset for (\w+)", lib_rs.read_text())
    if match is None:
        raise RuntimeError(f"no CompiledNodeAsset impl in {lib_rs}")
    return match.group(1)


def build_harness(cli: Path, target_dir: Path, records: list[dict], work: Path) -> tuple[Path, dict]:
    """Compiles each fixture's plugin and one harness binary; returns it and compile errors."""
    ws = work / "harness_ws"
    if ws.exists():
        shutil.rmtree(ws)
    ws.mkdir(parents=True)
    members, arms, deps, errors = [], [], [], {}
    for idx, rec in enumerate(records):
        pkg = f"render_case_{idx:03d}"
        res = subprocess.run(
            [str(cli), "compile", rec["ir_path"], "--out", str(ws / pkg), "--crate-name", pkg,
             "--workspace-root", str(ROOT)],
            capture_output=True,
            text=True,
        )
        if res.returncode != 0:
            errors[rec["test_id"]] = (res.stderr or res.stdout).strip().splitlines()[-1:]
            continue
        members.append(pkg)
        deps.append(f'{pkg} = {{ path = "../{pkg}" }}')
        arms.append(f'        ({json.dumps(rec["test_id"])}, render_parity::render::<{pkg}::{asset_type(ws / pkg / "src/lib.rs")}>),')
    (ws / "harness/src").mkdir(parents=True)
    (ws / "harness/Cargo.toml").write_text(
        '[package]\nname = "render_harness"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
        "[dependencies]\n"
        f"render-parity = {{ path = {json.dumps(str(ROOT / 'tools/render-parity'))} }}\n"
        + "\n".join(deps) + "\n"
    )
    (ws / "harness/src/main.rs").write_text(
        "//! Generated render parity harness: one arm per fixture plugin.\n"
        "fn main() -> std::process::ExitCode {\n    render_parity::harness_main(&[\n"
        + "\n".join(arms) + "\n    ])\n}\n"
    )
    (ws / "Cargo.toml").write_text(
        '[workspace]\nresolver = "3"\nmembers = [\n'
        + "".join(f'    "{m}",\n' for m in ["harness", *members])
        + "]\n\n[profile.release]\ndebug = false\n"
    )
    shutil.copyfile(ROOT / "Cargo.lock", ws / "Cargo.lock")
    env = dict(os.environ, CARGO_TARGET_DIR=str(target_dir), PYTHONDONTWRITEBYTECODE="1")
    print(f"[render] Building the Bevy harness with {len(members)} fixture plugins...", flush=True)
    subprocess.run(["cargo", "build", "--release", "--quiet", "-p", "render_harness"], cwd=ws, env=env, check=True)
    subprocess.run(["cargo", "build", "--release", "--quiet", "-p", "render-parity"], cwd=ROOT, env=env, check=True)
    return target_dir / "release", errors


def run_render_pass(blender_base_cmd: list[str], cli: Path, target_dir: Path, records: list[dict],
                    work: Path, cache_dir: Path) -> None:
    """Adds a `render` entry (ΔE statistics) or `render_error` to each evaluated shader record."""
    candidates = [
        r for r in records
        if r["suite"] == "shader" and r["status"] in ("PASS", "XFAIL_COMPARE")
        and r.get("ir_path") and r.get("materials")
    ]
    if not candidates:
        print("[render] No evaluated shader fixtures to render.", flush=True)
        return
    rw = work / "render"
    rw.mkdir(parents=True, exist_ok=True)
    bin_dir, compile_errors = build_harness(cli, target_dir, candidates, rw)
    meshes = rw / "meshes.json"
    subprocess.run([str(bin_dir / "render-parity"), "mesh", "--scene", str(SCENE), "--out", str(meshes)], check=True)

    def png(side: str, rec: dict) -> Path:
        return rw / side / f"{rec['test_id']}.png"

    jobs = [
        {"test_id": r["test_id"], "blend_path": r["blend_path"], "material": r["materials"][0],
         "out": str(png("eevee", r))}
        for r in candidates if r["test_id"] not in compile_errors
    ]
    manifest, results = rw / "eevee_jobs.json", rw / "eevee_results.json"
    manifest.write_text(json.dumps(jobs))
    print(f"[render] Rendering {len(jobs)} fixtures with EEVEE...", flush=True)
    subprocess.run(
        [*eevee_blender_cmd(blender_base_cmd), "-P", str(RENDER_WORKER), "--", "--manifest", str(manifest),
         "--scene", str(SCENE), "--meshes", str(meshes), "--out", str(results)],
        cwd=ROOT,
        check=True,
    )
    eevee = {r["test_id"]: r for r in json.loads(results.read_text())}

    print(f"[render] Rendering {len(jobs)} fixtures with Bevy and comparing...", flush=True)

    def bevy_one(rec: dict) -> None:
        tid = rec["test_id"]
        if tid in compile_errors:
            rec["render_error"] = f"plugin compile failed: {' '.join(compile_errors[tid])}"
            return
        if eevee.get(tid, {}).get("status") != "RENDERED":
            rec["render_error"] = f"EEVEE: {eevee.get(tid, {}).get('detail', 'not rendered')}"
            return
        out = png("bevy", rec)
        out.parent.mkdir(parents=True, exist_ok=True)
        res = subprocess.run(
            [str(bin_dir / "render_harness"), tid, "--scene", str(SCENE), "--out", str(out)],
            capture_output=True, text=True, timeout=600,
        )
        if res.returncode != 0:
            tail = (res.stderr or res.stdout).strip().splitlines()[-1:] or ["no output"]
            rec["render_error"] = f"Bevy: {tail[0][:200]}"
            return
        heatmap = rw / "delta_e" / f"{tid}.png"
        heatmap.parent.mkdir(parents=True, exist_ok=True)
        cmp = subprocess.run(
            [str(bin_dir / "render-parity"), "compare", str(out), str(png("eevee", rec)), "--heatmap", str(heatmap)],
            capture_output=True, text=True,
        )
        if cmp.returncode != 0:
            rec["render_error"] = f"compare: {cmp.stderr.strip()[:200]}"
            return
        rec["render"] = json.loads(cmp.stdout)

    # The GPU is shared; a few processes at once keep it busy without exhausting memory.
    with ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(bevy_one, candidates))
    rendered = [r for r in candidates if "render" in r]
    print(f"[render] Compared {len(rendered)} of {len(candidates)} fixtures; renders in {rw}.", flush=True)


def report_lines(records: list[dict]) -> list[str]:
    """The report section for the render pass, or nothing when it did not run."""
    recs = [r for r in records if "render" in r or "render_error" in r]
    if not recs:
        return []
    rendered = sorted((r for r in recs if "render" in r), key=lambda r: -r["render"]["p95"])
    within = [r for r in rendered if within_tolerance(r["render"])]
    lines = [
        "",
        f"## 7. GPU Render Parity (Bevy vs EEVEE, {len(within)}/{len(rendered)} within mean ΔE₀₀ ≤ "
        f"{MEAN_TOLERANCE} and p95 ≤ {P95_TOLERANCE})",
        "",
        "Each evaluated shader fixture's first material, rendered on a UV sphere and plane under one sun "
        "with no shadows or world light, by the generated plugin in headless Bevy and by Blender EEVEE. "
        "CIEDE2000 over pixels both renders cover, silhouettes excluded. Report only: not part of the "
        "ratchet. Method and error sources: `tools/render-parity/README.md`.",
        "",
        "| Test ID | Channel status | Mean ΔE₀₀ | p95 ΔE₀₀ | Max ΔE₀₀ | Coverage mismatch |",
        "| --- | --- | ---: | ---: | ---: | ---: |",
    ]
    for r in rendered:
        s = r["render"]
        mark = "" if within_tolerance(s) else " ⚠️"
        lines.append(
            f"| `{r['test_id']}`{mark} | {r['status']} | {s['mean']:.2f} | {s['p95']:.2f} | {s['max']:.2f} | "
            f"{100.0 * s['coverage_mismatch']:.1f}% |"
        )
    for r in sorted((r for r in recs if "render_error" in r), key=lambda r: r["test_id"]):
        detail = r["render_error"].replace("|", "\\|")
        lines.append(f"| `{r['test_id']}` ❌ | {r['status']} | — | — | — | {detail} |")
    return lines
