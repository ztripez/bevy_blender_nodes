"""Build and verify a Linux x86-64 CLI archive for Blender and standalone use."""

import argparse
import gzip
import os
import platform
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
NAME = "bevy-blender-nodes"
FOLDER = f"{NAME}-linux-x86_64"


def version() -> str:
    """Read the compiler version from the workspace manifest."""
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        return tomllib.load(manifest)["workspace"]["package"]["version"]


def check_executable(binary: Path) -> None:
    """Require a runnable executable with neither a dynamic loader nor shared libraries."""
    elf = subprocess.check_output(
        ["readelf", "--wide", "-l", "-d", binary], env={**os.environ, "LC_ALL": "C"}, text=True
    )
    if "INTERP" in elf or "(NEEDED)" in elf:
        raise RuntimeError(f"{binary} depends on a runtime linker or a shared library")
    actual = subprocess.check_output([binary, "--version"], text=True).strip()
    if actual != f"{NAME} {version()}":
        raise RuntimeError(f"unexpected compiler version {actual!r}")


def build_archive(output: Path, target: Path) -> Path:
    """Build the CLI against static GNU libc and archive the tested, stripped binary."""
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise RuntimeError("the Linux x86-64 release must be built and tested on Linux x86-64")
    if any(p.resolve().is_relative_to(ROOT) for p in (output, target)):
        raise ValueError("use output and Cargo target directories outside the source checkout")
    output.mkdir(parents=True, exist_ok=True)
    # An explicit target keeps crt-static off host-side build scripts and proc macros.
    # Source paths in panic messages are remapped, so the binary does not depend on where the
    # checkout, the Cargo home or the target directory are.
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    flags = [
        "-Ctarget-feature=+crt-static",
        f"--remap-path-prefix={ROOT}=/build/bevy_blender_nodes",
        f"--remap-path-prefix={cargo_home}=/build/cargo",
        f"--remap-path-prefix={target.resolve()}=/build/target",
    ]
    env = {
        **os.environ,
        "CARGO_TARGET_DIR": str(target.resolve()),
        "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags),
    }
    subprocess.run(
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--target",
            TARGET,
            "-p",
            "bevy_blender_nodes_cli",
        ],
        cwd=ROOT,
        env=env,
        check=True,
    )
    archive = output / f"{NAME}-{version()}-linux-x86_64.tar.gz"
    with tempfile.TemporaryDirectory(dir=output) as temp:
        folder = Path(temp) / FOLDER
        folder.mkdir()
        binary = folder / NAME
        shutil.copy(target / TARGET / "release" / NAME, binary)
        subprocess.run(["strip", "--strip-unneeded", binary], check=True)
        check_executable(binary)
        for license_name in ("LICENSE-APACHE", "LICENSE-MIT"):
            shutil.copyfile(ROOT / license_name, folder / license_name)
        shutil.copyfile(ROOT / "crates/bevy_blender_nodes_cli/README.md", folder / "README.md")
        pending = Path(temp) / archive.name
        with (
            pending.open("wb") as file,
            gzip.GzipFile(filename="", fileobj=file, mode="wb", mtime=0) as compressed,
            tarfile.open(fileobj=compressed, mode="w") as tar,
        ):
            for path in sorted(folder.iterdir()):
                info = tar.gettarinfo(str(path), arcname=f"{FOLDER}/{path.name}")
                info.uid = info.gid = info.mtime = 0
                info.uname = info.gname = ""
                info.mode = 0o755 if path == binary else 0o644
                with path.open("rb") as data:
                    tar.addfile(info, data)
        pending.replace(archive)
    return archive


def main() -> None:
    """Create the versioned release archive in a caller-supplied output directory."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True, type=Path)
    output = parser.parse_args().output_dir.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", output / "target")).resolve()
    print(build_archive(output, target))


if __name__ == "__main__":
    main()
