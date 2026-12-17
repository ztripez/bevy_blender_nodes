#!/usr/bin/env python3
"""Fetch Blender v5.2.0 upstream .blend test fixtures via Git LFS into an external cache."""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import fnmatch
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
LFS_BATCH_URL = "https://projects.blender.org/blender/blender.git/info/lfs/objects/batch"
GEO_PREFIX = "tests/files/modeling/geometry_nodes/"
SHADER_SUBDIRS = ("shader", "principled_bsdf", "texture", "displacement", "attributes")
SHADER_PREFIXES = tuple(f"tests/files/render/{sub}/" for sub in SHADER_SUBDIRS)


def assert_outside_repo(path: Path, label: str) -> None:
    resolved = path.resolve()
    if resolved.is_relative_to(ROOT) or str(resolved).startswith("/mnt/code"):
        raise SystemExit(f"{label} ({resolved}) must live outside /mnt/code")


def list_blend_entries(blender_src: Path, suite: str, pattern: str | None) -> list[dict[str, str]]:
    """List upstream .blend test paths and git blob hashes from a Blender git checkout."""
    prefixes: list[tuple[str, str]] = []
    if suite in {"geo", "all"}:
        prefixes.append(("geo", GEO_PREFIX))
    if suite in {"shader", "all"}:
        for pref in SHADER_PREFIXES:
            prefixes.append(("shader", pref))

    entries: list[dict[str, str]] = []
    for kind, prefix in prefixes:
        res = subprocess.run(
            ["git", "-C", str(blender_src), "ls-tree", "-r", "HEAD", "--", prefix],
            capture_output=True,
            text=True,
            check=True,
        )
        for line in res.stdout.splitlines():
            if not line.strip():
                continue
            meta, rel_path = line.split("\t", 1)
            if not rel_path.endswith(".blend"):
                continue
            blob_sha = meta.split()[2]
            if kind == "geo":
                test_id = rel_path[len(GEO_PREFIX):-len(".blend")]
            else:
                test_id = rel_path[len("tests/files/render/"):-len(".blend")]
            if pattern and not fnmatch.fnmatch(test_id, pattern):
                continue
            entries.append(
                {
                    "suite": kind,
                    "test_id": test_id,
                    "repo_path": rel_path,
                    "blob_sha": blob_sha,
                }
            )
    entries.sort(key=lambda e: (e["suite"], e["test_id"]))
    return entries


def list_data_entries(blender_src: Path, suite: str) -> list[dict[str, str]]:
    """List auxiliary importer data files (`data_files/` CSV/OBJ/PLY/STL) next to geometry-node fixtures."""
    if suite not in {"geo", "all"}:
        return []
    res = subprocess.run(
        ["git", "-C", str(blender_src), "ls-tree", "-r", "HEAD", "--", GEO_PREFIX],
        capture_output=True,
        text=True,
        check=True,
    )
    entries: list[dict[str, str]] = []
    for line in res.stdout.splitlines():
        if not line.strip():
            continue
        meta, rel_path = line.split("\t", 1)
        if rel_path.endswith(".blend") or "/data_files/" not in rel_path:
            continue
        entries.append({"suite": "geo", "test_id": "", "repo_path": rel_path, "blob_sha": meta.split()[2]})
    return entries


def read_git_blobs(blender_src: Path, shas: list[str]) -> dict[str, bytes]:
    """Read multiple git blobs in one `git cat-file --batch` invocation."""
    if not shas:
        return {}
    proc = subprocess.Popen(
        ["git", "-C", str(blender_src), "cat-file", "--batch"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    )
    assert proc.stdin is not None and proc.stdout is not None
    payload = ("\n".join(shas) + "\n").encode("ascii")
    proc.stdin.write(payload)
    proc.stdin.close()

    blobs: dict[str, bytes] = {}
    for sha in shas:
        header = proc.stdout.readline().decode("ascii").strip()
        parts = header.split()
        if len(parts) < 3 or parts[1] != "blob":
            raise RuntimeError(f"Unexpected git cat-file header for {sha}: {header!r}")
        size = int(parts[2])
        data = proc.stdout.read(size)
        proc.stdout.read(1)  # trailing LF
        blobs[sha] = data
    proc.wait()
    if proc.returncode != 0:
        raise RuntimeError(f"git cat-file --batch exited with {proc.returncode}")
    return blobs


def parse_lfs_pointer(data: bytes) -> tuple[str, int] | None:
    """Return `(oid, size)` if `data` is a Git LFS pointer, else None."""
    if not data.startswith(b"version https://git-lfs.github.com/spec/v1"):
        return None
    oid = None
    size = None
    for line in data.decode("utf-8", errors="replace").splitlines():
        if line.startswith("oid sha256:"):
            oid = line.split("sha256:", 1)[1].strip()
        elif line.startswith("size "):
            size = int(line.split(" ", 1)[1].strip())
    if oid and size is not None:
        return oid, size
    return None


def download_one(url: str, headers: dict[str, str], dest: Path, expected_oid: str) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(dest.suffix + ".part")
    req = urllib.request.Request(url, headers=headers)
    h = hashlib.sha256()
    with urllib.request.urlopen(req, timeout=60) as resp, tmp.open("wb") as out:
        while True:
            chunk = resp.read(65536)
            if not chunk:
                break
            h.update(chunk)
            out.write(chunk)
    actual = h.hexdigest()
    if actual != expected_oid:
        tmp.unlink(missing_ok=True)
        raise RuntimeError(f"SHA-256 mismatch for {dest.name}: expected {expected_oid}, got {actual}")
    tmp.replace(dest)


def fetch_fixtures(
    blender_src: Path,
    cache_dir: Path,
    suite: str = "all",
    pattern: str | None = None,
    workers: int = 8,
) -> list[dict[str, str]]:
    """Ensure all matching Blender .blend fixtures exist in `cache_dir` and return their records."""
    assert_outside_repo(cache_dir, "--cache-dir")
    entries = list_blend_entries(blender_src, suite, pattern)
    if not entries:
        return []
    data_entries = list_data_entries(blender_src, suite)

    blobs = read_git_blobs(blender_src, [e["blob_sha"] for e in [*entries, *data_entries]])
    pending: list[tuple[dict[str, str], str, int, Path]] = []

    for entry in [*entries, *data_entries]:
        dest = cache_dir / entry["repo_path"]
        entry["local_path"] = str(dest)
        raw = blobs[entry["blob_sha"]]
        ptr = parse_lfs_pointer(raw)
        if ptr is None:
            if not dest.exists() or dest.stat().st_size != len(raw):
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(raw)
            continue
        oid, size = ptr
        entry["lfs_oid"] = oid
        if dest.exists() and dest.stat().st_size == size:
            continue
        pending.append((entry, oid, size, dest))

    if pending:
        print(f"Fetching {len(pending)} Blender LFS .blend fixture(s) into {cache_dir}...", flush=True)
        # Resolve batch URLs in chunks of 50.
        download_jobs: list[tuple[str, dict[str, str], Path, str]] = []
        for i in range(0, len(pending), 50):
            chunk = pending[i:i + 50]
            body = json.dumps(
                {
                    "operation": "download",
                    "transfers": ["basic"],
                    "objects": [{"oid": oid, "size": size} for _, oid, size, _ in chunk],
                }
            ).encode("utf-8")
            req = urllib.request.Request(
                LFS_BATCH_URL,
                data=body,
                headers={
                    "Accept": "application/vnd.git-lfs+json",
                    "Content-Type": "application/vnd.git-lfs+json",
                },
            )
            with urllib.request.urlopen(req, timeout=60) as resp:
                batch = json.loads(resp.read().decode("utf-8"))
            by_oid = {o["oid"]: o for o in batch.get("objects", [])}
            for _, oid, _, dest in chunk:
                obj = by_oid.get(oid)
                action = (obj or {}).get("actions", {}).get("download")
                if not action:
                    raise RuntimeError(f"LFS batch missing download action for {dest.name} ({oid})")
                download_jobs.append((action["href"], action.get("header", {}), dest, oid))

        done = 0
        with ThreadPoolExecutor(max_workers=workers) as pool:
            futs = [pool.submit(download_one, *job) for job in download_jobs]
            for fut in as_completed(futs):
                fut.result()
                done += 1
                if done % 50 == 0 or done == len(download_jobs):
                    print(f"  downloaded {done}/{len(download_jobs)}", flush=True)

    return entries


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--blender-src", required=True, type=Path)
    parser.add_argument("--cache-dir", required=True, type=Path)
    parser.add_argument("--suite", choices=("geo", "shader", "all"), default="all")
    parser.add_argument("--filter", dest="pattern", default=None)
    parser.add_argument("--workers", type=int, default=8)
    args = parser.parse_args()
    entries = fetch_fixtures(args.blender_src.resolve(), args.cache_dir.resolve(), args.suite, args.pattern, args.workers)
    print(f"Ready: {len(entries)} fixture(s).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
