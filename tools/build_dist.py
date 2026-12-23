"""Build the two release artifacts reproducibly: the static Linux CLI archive and the Blender
extension ZIP, with a SHA256SUMS file.

    python3 tools/build_dist.py --output-dir /external/dist [--blender blender | --flatpak]

The CLI archive comes from package_linux.py, which builds a static, stripped binary with source
paths remapped and packs it with fixed owners, modes and timestamps. The ZIP comes from
Blender's own `extension build`, run on a copy of the extension whose files all carry the
same timestamp, so the ZIP does not depend on when the checkout was made. Blender adds the
files in directory order, which differs between file systems, so the entries are then
sorted by name. Building the same commit twice with the same Rust toolchain and Blender gives
byte-identical files, also from another checkout path.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path

from package_linux import ROOT, build_archive, version

EXTENSION = "bevy_blender_nodes_exporter"
# 1980-01-01, the earliest time a ZIP entry can hold.
TIMESTAMP = 315532800


def blender_command(args: argparse.Namespace, paths: list[Path]) -> list[str]:
    if not args.flatpak:
        return [args.blender, "-b", "--factory-startup"]
    mounts = [f"--filesystem={p}" for p in paths]
    return ["flatpak", "run", "--command=blender", "--nodevice=all", *mounts,
            "--env=PYTHONDONTWRITEBYTECODE=1", "org.blender.Blender", "-b", "--factory-startup"]


def sort_zip(path: Path) -> None:
    """Rewrites the ZIP at `path` with its entries sorted by name, keeping their metadata."""
    with zipfile.ZipFile(path) as source:
        entries = sorted(((info, source.read(info)) for info in source.infolist()),
                         key=lambda entry: entry[0].filename)
    sorted_path = path.with_suffix(".sorted")
    with zipfile.ZipFile(sorted_path, "w") as target:
        for info, data in entries:
            copy = zipfile.ZipInfo(info.filename, info.date_time)
            copy.compress_type = info.compress_type
            copy.external_attr = info.external_attr
            copy.create_system = info.create_system
            target.writestr(copy, data, compresslevel=9)
    sorted_path.replace(path)


def build_extension(args: argparse.Namespace, output: Path) -> Path:
    """Blender's `extension build` on a timestamp-normalized copy of the exporter."""
    with tempfile.TemporaryDirectory(dir=output) as temp:
        source = Path(temp) / EXTENSION
        shutil.copytree(ROOT / "blender" / EXTENSION, source,
                        ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        for path in [source, *source.rglob("*")]:
            os.utime(path, (TIMESTAMP, TIMESTAMP))
        subprocess.run([*blender_command(args, [Path(temp), output]), "--command", "extension",
                        "build", "--source-dir", source, "--output-dir", output],
                       cwd=temp, check=True)
    zip_path = output / f"{EXTENSION}-{version()}.zip"
    if not zip_path.is_file():
        raise RuntimeError(f"Blender did not write {zip_path}")
    sort_zip(zip_path)
    return zip_path


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--output-dir", required=True, type=Path)
    launch = parser.add_mutually_exclusive_group()
    launch.add_argument("--blender", default="blender")
    launch.add_argument("--flatpak", action="store_true")
    args = parser.parse_args()
    output = args.output_dir.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", output / "target")).resolve()
    if any(p.is_relative_to(ROOT) for p in (output, target)):
        parser.error("use output and Cargo target directories outside the source checkout")
    output.mkdir(parents=True, exist_ok=True)
    artifacts = [build_archive(output, target), build_extension(args, output)]
    sums = [f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}" for p in artifacts]
    (output / "SHA256SUMS").write_text("\n".join(sums) + "\n")
    print("\n".join(sums))


if __name__ == "__main__":
    main()
