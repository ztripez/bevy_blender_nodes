"""Rebuild TransferDeck, export it with the packaged CLI and compare Bevy with Blender."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tomllib
import zipfile
from collections import Counter
from pathlib import Path

from package_linux import FOLDER, NAME, ROOT, build_archive, check_executable, version

FIXTURE = ROOT / "tools/fixtures/transfer_deck"
EXTENSION = "bevy_blender_nodes_exporter"
CRATES = (
    "openpbr-core",
    "bevy_blender_nodes_ir",
    "bevy_blender_nodes_core",
    "bevy_blender_nodes",
    "bevy_blender_nodes_compiler",
)


def blender_command(args: argparse.Namespace, work: Path) -> list[str]:
    """Restrict the optional Flatpak run to software rendering and external outputs."""
    if not args.flatpak:
        return [args.blender, "-b", "--factory-startup"]
    return [
        "flatpak",
        "run",
        "--command=blender",
        "--nodevice=all",
        "--nodevice=dri",
        f"--filesystem={ROOT}:ro",
        f"--filesystem={work}",
        "--env=PYTHONDONTWRITEBYTECODE=1",
        "--env=LIBGL_ALWAYS_SOFTWARE=1",
        "org.blender.Blender",
        "-b",
        "--factory-startup",
    ]


def unpack_tools(packages: Path, work: Path) -> Path:
    """Extract both distribution archives and verify the actual executable and manifest."""
    unpacked = work / "tools"
    with tarfile.open(packages / f"{NAME}-{version()}-linux-x86_64.tar.gz") as tar:
        tar.extractall(unpacked, filter="data")
    check_executable(unpacked / FOLDER / NAME)
    with zipfile.ZipFile(packages / f"{EXTENSION}-{version()}.zip") as archive:
        archive.extractall(unpacked / EXTENSION)
    with (unpacked / EXTENSION / "blender_manifest.toml").open("rb") as file:
        if tomllib.load(file)["version"] != version():
            raise ValueError("the exporter version differs from the CLI")
    return unpacked


def plugin_files(folder: Path) -> dict[str, str]:
    """Fingerprint all generated Rust, shader, manifest and asset files."""
    return {
        str(path.relative_to(folder)): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in folder.rglob("*")
        if path.is_file()
    }


def verify_export(work: Path, cli: Path) -> None:
    """Prove both operands are exercised and the host CLI emits identical plugin bytes."""
    ir = work / "export/deck.bbn.json"
    project = json.loads(ir.read_text())
    ids = Counter()
    for material in project["materials"]:
        if material["name"] == "":
            # The unnamed "no material" entry repeats the object's first material.
            continue
        tree = material["raw_blender_tree"]
        rain = next(node for node in tree["nodes"] if node["name"] == "Rain")
        (driver,) = tree["drivers"]
        if (
            rain["properties"].get("operation") != "MULTIPLY"
            or driver["node_name"] != "Rain"
            or [s["name"] for s in rain["inputs"]] != ["Value", "Value"]
        ):
            raise ValueError(f"{material['name']} lost its driven Multiply node")
        ids[driver["socket_identifier"]] += 1
    if ids != {"Value": 3, "Value_001": 3}:
        raise ValueError(f"expected three drivers on each operand, got {ids}")
    subprocess.run([cli, "validate", ir], cwd=work, check=True)
    subprocess.run([cli, "compile", ir, "--out", work / "host"], cwd=work, check=True)
    plugin = work / "export/plugin"
    if plugin_files(plugin) != plugin_files(work / "host"):
        raise ValueError("Blender and standalone compilation produced different files")
    with (plugin / "Cargo.toml").open("rb") as file:
        if tomllib.load(file)["dependencies"]["bevy_blender_nodes"] != version():
            raise ValueError("generated manifest does not target this runtime")


def make_consumer(work: Path, packages: Path) -> Path:
    """Use packaged Rust crates if present, or the workspace for a source checkout."""
    app = work / "consumer"
    src = app / "src"
    src.mkdir(parents=True)
    shutil.copyfile(FIXTURE / "consumer.rs", src / "main.rs")
    for item in ("materials.rs", "cases.json"):
        shutil.copyfile(FIXTURE / item, src / item)
    dependencies = ROOT / "crates"
    packaged = any(packages.glob("*.crate"))
    if packaged:
        dependencies = work / "vendor"
        for name in CRATES:
            with tarfile.open(packages / f"{name}-{version()}.crate") as tar:
                tar.extractall(dependencies, filter="data")
    patches = []
    for name in CRATES:
        folder = dependencies / (f"{name}-{version()}" if packaged else name)
        patches.append(f"{name} = {{ path = {json.dumps(str(folder))} }}")
    (app / "Cargo.toml").write_text(
        f"""[package]
name = "transfer-deck-regression"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
anyhow = "1"
bevy = {{ version = "0.20.1", default-features = false }}
bevy_blender_nodes = "={version()}"
bevy_blender_nodes_compiler = "={version()}"
bevy_transferdeck_plugin = {{ path = "../export/plugin" }}
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"

[patch.crates-io]
"""
        + "\n".join(patches)
        + "\n"
    )
    shutil.copyfile(ROOT / "Cargo.lock", app / "Cargo.lock")
    return app


def main() -> None:
    """Run the same graph through Blender, the packaged exporter and an independent Bevy app."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", required=True, type=Path)
    launch = parser.add_mutually_exclusive_group()
    launch.add_argument("--blender", default="blender")
    launch.add_argument("--flatpak", action="store_true")
    parser.add_argument("--packages", type=Path, help="directory with prebuilt release archives")
    parser.add_argument(
        "--profile", action="store_true", help="build in release mode and time ECS updates"
    )
    args = parser.parse_args()
    work = args.work_dir.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    if any(path.is_relative_to(ROOT) for path in (work, target)):
        parser.error("keep work and build directories outside the source checkout")
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        parser.error("--work-dir must be empty")
    os.environ.update(CARGO_TARGET_DIR=str(target), PYTHONDONTWRITEBYTECODE="1")
    blender = blender_command(args, work)
    packages = args.packages.resolve() if args.packages else work / "archives"
    if not args.packages:
        build_archive(packages, target)
        subprocess.run(
            [
                *blender,
                "--command",
                "extension",
                "build",
                "--source-dir",
                ROOT / "blender" / EXTENSION,
                "--output-dir",
                packages,
            ],
            cwd=work,
            check=True,
        )
    tools = unpack_tools(packages, work)
    source = work / "TransferDeck.blend"
    command = [*blender, "--python-exit-code", "1"]
    subprocess.run([*command, "-P", FIXTURE / "author.py", "--", source], cwd=work, check=True)
    subprocess.run(
        [*command, source, "-P", FIXTURE / "export.py", "--", tools, work / "export"],
        cwd=work,
        check=True,
    )
    verify_export(work, tools / FOLDER / NAME)
    subprocess.run(
        [*command, source, "-P", FIXTURE / "reference.py", "--", "--out", work / "reference"],
        cwd=work,
        check=True,
    )
    app = make_consumer(work, packages)
    cargo = ["cargo", "run", "--quiet"]
    if args.profile:
        cargo.append("--release")
    subprocess.run(cargo, cwd=app, check=True)
    subprocess.run(
        [
            sys.executable,
            FIXTURE / "compare.py",
            work / "reference",
            work / "measured",
            work / "geometry.json",
        ],
        cwd=work,
        check=True,
    )
    if args.profile:
        with (work / "profile.csv").open("w") as data:
            subprocess.run([*cargo, "--locked", "--", "profile"], cwd=app, stdout=data, check=True)
        print((work / "profile.csv").read_text())


if __name__ == "__main__":
    main()
