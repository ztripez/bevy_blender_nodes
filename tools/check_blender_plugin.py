"""Export real Blender node graphs and exercise their generated plugins in a Bevy App."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def main():
    """Run the producer and consumer in separate processes with external build storage."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", required=True, type=Path)
    blender = parser.add_mutually_exclusive_group()
    blender.add_argument("--blender", default="blender")
    blender.add_argument("--flatpak", action="store_true")
    args = parser.parse_args()
    work = args.work_dir.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    if any(path.is_relative_to(ROOT) for path in (work, target)):
        parser.error("choose fixture and build directories outside the source checkout")
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        parser.error("--work-dir must be empty")
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), PYTHONDONTWRITEBYTECODE="1")
    source = work / "blender-export"
    launch = ["flatpak", "run", "--command=blender", f"--filesystem={work}", "org.blender.Blender"] if args.flatpak else [args.blender]
    subprocess.run([*launch, "-b", "--factory-startup", "--python-exit-code", "1",
                    "--python", str(ROOT / "blender/tests/export_smoke.py"), "--", str(source)],
                   cwd=ROOT, env=env, check=True)
    runner = ["cargo", "run", "--locked", "--quiet", "-p", "bevy_blender_nodes_cli", "--"]
    fixtures = (("grid", "panel"), ("tiles", "tiles"),
                ("racks/racks", "racks"), ("sites/sites", "sites"))
    for filename, package in fixtures:
        ir = source / f"{filename}.bbn.json"
        subprocess.run([*runner, "validate", ir], cwd=ROOT, env=env, check=True)
        subprocess.run([*runner, "compile", ir, "--out", work / package,
                        "--crate-name", package], cwd=ROOT, env=env, check=True)
    app = work / "consumer"
    (app / "src").mkdir(parents=True)
    shutil.copyfile(ROOT / "tools/fixtures/panel_consumer.rs", app / "src/main.rs")
    for filename, _ in fixtures:
        reference = source / f"{filename}-reference.json"
        shutil.copyfile(reference, app / reference.name)
    source.rename(work / "moved-export")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    manifest = f"""[package]
name = "export-acceptance"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
bevy = {{ version = "0.20.1", default-features = false }}
bevy_blender_nodes = "{version}"
panel = {{ path = "../panel" }}
tiles = {{ path = "../tiles" }}
racks = {{ path = "../racks" }}
sites = {{ path = "../sites" }}
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"

[patch.crates-io]
bevy_blender_nodes = {{ path = {str(ROOT / "crates/bevy_blender_nodes")!r} }}
"""
    (app / "Cargo.toml").write_text(manifest)
    shutil.copyfile(ROOT / "Cargo.lock", app / "Cargo.lock")
    subprocess.run(["cargo", "run", "--quiet"], cwd=app, env=env, check=True)


if __name__ == "__main__":
    main()
