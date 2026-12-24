"""Export a modifier from an open .blend file in background Blender.

    blender -b asset.blend --python-exit-code 1 --python cli_extract.py -- \
        --object Panel --out /tmp/panel/panel.bbn.json
"""

import argparse
from pathlib import Path
import sys

import bpy

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from bevy_blender_nodes_exporter import extractor


def main():
    """Export the selected object using the arguments after Blender’s double dash."""
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    parser = argparse.ArgumentParser(description="Export a Blender asset to a schema 3 IR bundle")
    parser.add_argument("--object", required=True, help="Name of the object carrying the Geometry Nodes modifier")
    parser.add_argument("--out", required=True, type=Path, help="Output .bbn.json filename")
    parser.add_argument("--no-pack", action="store_true", help="Export metadata only, for inspection")
    parser.add_argument("--no-ao", action="store_true",
                        help="Leave out the ambient occlusion bake: faster, and materials render unoccluded")
    args = parser.parse_args(argv)
    obj = bpy.data.objects.get(args.object)
    if obj is None:
        parser.error(f"object {args.object!r} does not exist in {bpy.data.filepath}")
    ir = extractor.extract_project(obj, args.out, export_pack=not args.no_pack, bake_ao=not args.no_ao)
    print(f"Exported {ir['asset_name']!r} to {args.out} "
          f"({len(ir['geo_trees'])} geometry trees, {len(ir['materials'])} materials)")


if __name__ == "__main__":
    main()
