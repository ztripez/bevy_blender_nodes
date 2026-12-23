"""Export the grids `Import VDB` reads, using the `openvdb` module bundled with Blender.

Every stored voxel and tile of each grid is written with its active state, so the grids
arrive as Blender reads them. Inactive voxels that hold the background value are left out.
Anything the plugin cannot represent stops the export.
"""

import bpy

# `OpenVDB` grid types and their IR value type, with the number of value components.
GRID_TYPES = {"FloatGrid": ("FLOAT", 1), "Int32Grid": ("INT", 1), "BoolGrid": ("BOOLEAN", 1),
              "Vec3SGrid": ("VECTOR", 3)}
CLASSES = {"unknown": "UNKNOWN", "fog volume": "FOG_VOLUME", "level set": "LEVEL_SET"}
# Tiles larger than this cover too many 8^3 blocks to store.
MAX_TILE = 128


def import_paths(trees):
    """Absolute paths of the files read by `Import VDB` nodes with a literal `Path`."""
    paths = set()
    for tree in trees:
        for node in tree.nodes:
            path = node.inputs["Path"] if node.bl_idname == "GeometryNodeImportVDB" else None
            if path is not None and not path.is_linked and path.default_value:
                paths.add(bpy.path.abspath(path.default_value))
    return paths


def transform(grid, where):
    """Column-major index-to-object matrix of a linear grid transform."""
    xform = grid.transform
    if not xform.isLinear:
        raise ValueError(f"{where}: a non-linear (frustum) grid transform is unsupported")
    origin = xform.indexToWorld((0.0, 0.0, 0.0))
    columns = []
    for axis in ((1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)):
        point = xform.indexToWorld(axis)
        columns.append([point[i] - origin[i] for i in range(3)] + [0.0])
    return [v for column in columns for v in column] + [*origin, 1.0]


def components(value, count):
    """The value as a list of `count` floats."""
    return [float(v) for v in value] if count == 3 else [float(value)]


def grid_record(grid, where):
    """IR record of one `OpenVDB` grid."""
    kind = type(grid).__name__
    if kind not in GRID_TYPES:
        raise ValueError(f"{where}: {kind} grids are unsupported; use float, int, bool or vector grids")
    value_type, count = GRID_TYPES[kind]
    grid_class = CLASSES.get(str(grid.gridClass))
    if grid_class is None:
        raise ValueError(f"{where}: grids of class {grid.gridClass!r} are unsupported")
    background = components(grid.background, count)
    blocks, active, values = [], [], []

    def add(item):
        extent = item.max[0] - item.min[0] + 1
        if extent > MAX_TILE:
            raise ValueError(f"{where}: a {extent}^3 tile is too large to export")
        blocks.append([*item.min, extent])
        active.append(bool(item.active))
        values.extend(components(item.value, count))

    for item in grid.citerOnValues():
        add(item)
    for item in grid.citerOffValues():
        if components(item.value, count) != background:
            add(item)
    return {"name": grid.name, "value_type": value_type, "class": grid_class,
            "transform": transform(grid, where), "background": background,
            "blocks": blocks, "active": active, "values": values}


def file_record(path):
    """IR records of the grids in the `.vdb` file at `path`, in file order."""
    try:
        import openvdb
    except ImportError as error:
        raise ValueError(f"{path}: reading .vdb files needs Blender's openvdb module") from error
    try:
        grids, _ = openvdb.readAll(path)
    except Exception as error:  # openvdb raises plain runtime errors for unreadable files.
        raise ValueError(f"{path}: cannot read the file: {error}") from error
    names = [g.name for g in grids]
    repeated = sorted({n for n in names if names.count(n) > 1})
    if repeated:
        raise ValueError(f"{path}: grids sharing a name are unsupported: {repeated}")
    return [grid_record(g, f"{path} grid {g.name!r}") for g in grids]


def export_volume_files(trees):
    """Grid records keyed by absolute path for the `Import VDB` nodes in `trees`."""
    return {path: file_record(path) for path in sorted(import_paths(trees))}
