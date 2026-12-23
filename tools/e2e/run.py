"""End-to-end artist test: Blender extension → Save as Bevy 0.20 Plugin → a Bevy game.

1. Builds the static Linux CLI archive and the Blender extension ZIP (or takes them from
   --packages).
2. Installs the extension ZIP into an isolated Blender user directory, so the test uses the
   installed extension as an artist would and leaves the user's own Blender untouched.
3. Authors the Picket Fence asset with author_fence.py, then runs the installed extension's
   Save as Bevy 0.20 Plugin operator on it with the archived CLI on Blender's PATH.
4. Builds a game crate that depends on the generated plugin. It spawns the fence, checks its
   mesh and material against Blender's evaluated mesh, changes modifier inputs at run time and
   checks again. With --render it also draws the fence offscreen on the GPU and saves a PNG.

All outputs go to --work-dir, which must be outside the source checkout and empty.
"""

import argparse
import os
import shutil
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from package_linux import FOLDER, NAME, ROOT, build_archive, check_executable, version  # noqa: E402

HERE = Path(__file__).resolve().parent
EXTENSION = "bevy_blender_nodes_exporter"


def blender_command(args, work: Path, user: Path) -> list[str]:
    """Blender with its user resources in `user`. The Flatpak sees only the checkout and `work`."""
    if not args.flatpak:
        os.environ["BLENDER_USER_RESOURCES"] = str(user)
        return [args.blender, "-b"]
    return [
        "flatpak", "run", "--command=blender", "--nodevice=all", "--nodevice=dri",
        f"--filesystem={ROOT}:ro", f"--filesystem={work}",
        f"--env=BLENDER_USER_RESOURCES={user}", "--env=PYTHONDONTWRITEBYTECODE=1",
        "--env=LIBGL_ALWAYS_SOFTWARE=1", "org.blender.Blender", "-b",
    ]


def build_packages(blender: list[str], packages: Path, target: Path, work: Path) -> None:
    """The two release artifacts: the CLI archive and the extension ZIP."""
    build_archive(packages, target)
    subprocess.run([*blender, "--factory-startup", "--command", "extension", "build",
                    "--source-dir", ROOT / "blender" / EXTENSION, "--output-dir", packages],
                   cwd=work, check=True)


def unpack_cli(packages: Path, work: Path) -> Path:
    with tarfile.open(packages / f"{NAME}-{version()}-linux-x86_64.tar.gz") as tar:
        tar.extractall(work / "cli", filter="data")
    folder = work / "cli" / FOLDER
    check_executable(folder / NAME)
    return folder


def game_crate(work: Path, plugin: Path) -> Path:
    """A standalone game crate that depends on the generated plugin and this checkout's runtime."""
    with (plugin / "Cargo.toml").open("rb") as file:
        package = tomllib.load(file)["package"]["name"]
    game = work / "game"
    (game / "src").mkdir(parents=True)
    shutil.copyfile(HERE / "game.rs", game / "src/main.rs")
    features = ["std", "multi_threaded", "bevy_asset", "bevy_log", "bevy_window", "bevy_render",
                "bevy_core_pipeline", "bevy_pbr", "bevy_light", "bevy_mikktspace",
                "tonemapping_luts", "zstd_rust", "png"]
    (game / "Cargo.toml").write_text(f"""[package]
name = "fence-game"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
anyhow = "1"
bevy = {{ version = "0.20.1", default-features = false, features = {features!r} }}
bevy_blender_nodes = "={version()}"
fence_plugin = {{ package = "{package}", path = {str(plugin)!r} }}
serde_json = "1"

[patch.crates-io]
bevy_blender_nodes = {{ path = {str(ROOT / "crates/bevy_blender_nodes")!r} }}
bevy_blender_nodes_core = {{ path = {str(ROOT / "crates/bevy_blender_nodes_core")!r} }}
bevy_blender_nodes_ir = {{ path = {str(ROOT / "crates/bevy_blender_nodes_ir")!r} }}
openpbr-core = {{ path = {str(ROOT / "crates/openpbr-core")!r} }}
""".replace("'", '"'))
    shutil.copyfile(ROOT / "Cargo.lock", game / "Cargo.lock")
    return game


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", required=True, type=Path)
    launch = parser.add_mutually_exclusive_group()
    launch.add_argument("--blender", default="blender")
    launch.add_argument("--flatpak", action="store_true")
    parser.add_argument("--packages", type=Path, help="directory with a prebuilt CLI archive and extension ZIP")
    parser.add_argument("--render", action="store_true", help="also render the fence offscreen on the GPU")
    args = parser.parse_args()
    work = args.work_dir.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    if any(path.is_relative_to(ROOT) for path in (work, target)):
        parser.error("keep work and build directories outside the source checkout")
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        parser.error("--work-dir must be empty")
    os.environ.update(CARGO_TARGET_DIR=str(target), PYTHONDONTWRITEBYTECODE="1")
    user = work / "blender-user"
    user.mkdir()
    blender = blender_command(args, work, user)
    packages = args.packages.resolve() if args.packages else work / "dist"
    if not args.packages:
        build_packages(blender, packages, target, work)
    archive = packages / f"{EXTENSION}-{version()}.zip"
    cli = unpack_cli(packages, work)
    subprocess.run([*blender, "--command", "extension", "install-file", "--repo", "user_default",
                    "--enable", archive], cwd=work, check=True)
    source = work / "Fence.blend"
    run = [*blender, "--python-exit-code", "1"]
    subprocess.run([*run, "--factory-startup", "-P", HERE / "author_fence.py", "--", source],
                   cwd=work, check=True)
    plugin, reference = work / "plugin", work / "reference.json"
    subprocess.run([*run, source, "-P", HERE / "save_plugin.py", "--", cli, plugin, reference],
                   cwd=work, check=True)
    game = game_crate(work, plugin)
    cargo = ["cargo", "run", "--quiet", "--"]
    subprocess.run([*cargo, "ecs", reference], cwd=game, check=True)
    if args.render:
        subprocess.run([*cargo, "render", reference, work / "fence.png"], cwd=game, check=True)
    print(f"End-to-end test passed; outputs in {work}")


if __name__ == "__main__":
    main()
