"""Material slots: which list a mesh has after a node, and which slot each face uses.

Input of `record_cases.py`. All cases match Blender 5.2.
"""

import bpy

QUAD_ROW = [(i, i + 1, i + 6, i + 5) for i in range(4)]
BOX = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]


def materials():
    return [bpy.data.materials.get(n) or bpy.data.materials.new(n) for n in ("Zinc", "Amber", "Moss")]


def mesh_object(name, slots, indices, box=False, offset=0.0):
    """A row of four quads, or a cube, with these material slots and face indices."""
    if box:
        corners = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        verts = [(x + offset, y + offset, z + top + offset) for top in (0, 1) for x, y, z in corners]
        faces = BOX
    else:
        verts, faces = [(x, y + offset, 0) for y in range(2) for x in range(5)], QUAD_ROW
    data = bpy.data.meshes.new(name)
    data.from_pydata(verts, [], faces)
    for slot in slots:
        data.materials.append(slot)
    if any(indices):
        data.attributes.new("material_index", "INT", "FACE").data.foreach_set("value", indices)
    obj = bpy.data.objects.new(name, data)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def info(g, obj):
    return g.node("GeometryNodeObjectInfo", {"Object": obj})


def geometry(sockets):
    return next(s for s in sockets if s.enabled and s.type == "GEOMETRY")


def through(g, source, kind, inputs=None, **properties):
    """Pass `source` through the first geometry input of a new node."""
    node = g.node(kind, inputs, **properties)
    g.tree.links.new(geometry(source.outputs), geometry(node.inputs))
    return node


def menu(node, value):
    next(s for s in node.inputs if s.type == "MENU").default_value = value
    return node


def math(g, operation, *operands):
    return g.node("ShaderNodeMath", dict(enumerate(operands)), operation=operation)


def index(g):
    return g.node("GeometryNodeInputIndex")


def every(g, step):
    """True for every `step`-th element."""
    rest = math(g, "FLOORED_MODULO", index(g), float(step))
    return math(g, "LESS_THAN", rest, 0.5)


def stored(g, source, value, kind="INT", domain="FACE", name="read"):
    node = through(g, source, "GeometryNodeStoreNamedAttribute", {"Name": name}, data_type=kind, domain=domain)
    link(g, value, next(s for s in node.inputs if s.enabled and s.name == "Value"))
    return node


def in_order(g, source):
    """Sort points and faces by position, for nodes that number them in an order of their own."""
    place = g.node("ShaderNodeVectorMath", {0: g.node("GeometryNodeInputPosition"), 1: (1.0, 7.3, 53.1)}, operation="DOT_PRODUCT")
    for domain in ("POINT", "FACE"):
        source = through(g, source, "GeometryNodeSortElements", domain=domain)
        link(g, place, source.inputs["Sort Weight"])
    return source


def link(g, source, socket):
    g.tree.links.new(next(s for s in source.outputs if s.enabled), socket)


def joined(g, *sources):
    node = g.node("GeometryNodeJoinGeometry")
    for source in reversed(sources):  # Blender puts the newest link first.
        g.tree.links.new(geometry(source.outputs), node.inputs[0])
    return node


def primitives(g):
    line = g.node("GeometryNodeCurvePrimitiveLine", {"End": (0.0, 0.0, 1.0)})
    circle = g.node("GeometryNodeCurvePrimitiveCircle", {"Resolution": 5})
    sweep = g.node("GeometryNodeCurveToMesh", {"Curve": line, "Profile Curve": circle})
    disc = g.node("GeometryNodeMeshCircle", {"Vertices": 5}, fill_type="NGON")
    return {
        "cube": lambda: g.node("GeometryNodeMeshCube"),
        "grid": lambda: g.node("GeometryNodeMeshGrid"),
        "disc": lambda: disc,
        "cone": lambda: g.node("GeometryNodeMeshCone", {"Vertices": 5}),
        "cylinder": lambda: g.node("GeometryNodeMeshCylinder", {"Vertices": 5}),
        "uv_sphere": lambda: g.node("GeometryNodeMeshUVSphere", {"Segments": 5, "Rings": 4}),
        "ico_sphere": lambda: g.node("GeometryNodeMeshIcoSphere"),
        "sweep": lambda: sweep,
        "fill": lambda: through(g, circle, "GeometryNodeFillCurve"),
        "hull": lambda: through(g, g.node("GeometryNodeMeshCube"), "GeometryNodeConvexHull"),
        "bounds": lambda: through(g, g.node("GeometryNodeMeshGrid"), "GeometryNodeBoundBox"),
        "dual": lambda: through(g, g.node("GeometryNodeMeshIcoSphere"), "GeometryNodeDualMesh"),
    }


def cases(case):
    zinc, amber, moss = materials()
    meshes = {
        "three": ([zinc, amber, moss], [0, 1, 2, 1]),
        "reversed": ([moss, amber], [0, 1, 1, 0]),
        "empty_first": ([None, moss], [1, 0, 1, 0]),
        "bare": ([], [0, 0, 0, 0]),
        "bare_indexed": ([], [0, 2, 1, 0]),
        "twice": ([amber, amber, zinc], [1, 2, 0, 1]),
        "beyond": ([zinc, moss], [5, 1, 0, 2]),
        "one": ([amber], [0, 0, 0, 0]),
        "unused": ([zinc, moss, amber], [1, 1, 1, 1]),
        "one_beyond": ([zinc, moss], [4, 4, 4, 4]),
    }
    objects = {n: mesh_object(n, slots, faces) for n, (slots, faces) in meshes.items()}
    boxes = {n: mesh_object("box_" + n, slots, (faces * 2)[:6], True, 0.1 * i)
             for i, (n, (slots, faces)) in enumerate(meshes.items())}
    material_index = lambda g: g.node("GeometryNodeInputMaterialIndex")

    for name, obj in objects.items():
        case(f"read_{name}", lambda g, o=obj: stored(g, stored(g, info(g, o), material_index(g)), material_index(g), "FLOAT", "POINT", "mean"))
        for label, material in (("amber", amber), ("moss", moss), ("nothing", None)):
            def select(g, o=obj, m=material):
                chosen = g.node("GeometryNodeMaterialSelection", {"Material": m} if m else None)
                return stored(g, info(g, o), chosen, "BOOLEAN")
            case(f"select_{label}_{name}", select)
            for part in ("all", "some", "none"):
                def assign(g, o=obj, m=material, part=part):
                    node = through(g, info(g, o), "GeometryNodeSetMaterial", {"Material": m} if m else None)
                    if part == "some":
                        link(g, every(g, 2), node.inputs["Selection"])
                    elif part == "none":
                        node.inputs["Selection"].default_value = False
                    return node
                case(f"set_{label}_{part}_{name}", assign)
        for old, new in ((amber, zinc), (moss, None), (None, moss), (zinc, amber)):
            def replace(g, o=obj, old=old, new=new):
                chosen = {k: m for k, m in (("Old", old), ("New", new)) if m}
                return through(g, info(g, o), "GeometryNodeReplaceMaterial", chosen)
            case(f"replace_{old and old.name}_{new and new.name}_{name}".lower(), replace)
        def set_index(g, o=obj):
            value = math(g, "MULTIPLY_ADD", index(g), 1.0, -1.0)
            node = through(g, info(g, o), "GeometryNodeSetMaterialIndex")
            link(g, value, node.inputs["Material Index"])
            return node
        case(f"set_index_field_{name}", set_index)
        case(f"set_index_one_{name}", lambda g, o=obj: through(g, info(g, o), "GeometryNodeSetMaterialIndex", {"Material Index": 1}))
        case(f"store_index_{name}", lambda g, o=obj: stored(g, info(g, o), index(g), name="material_index"))
        case(f"remove_index_{name}", lambda g, o=obj: through(g, info(g, o), "GeometryNodeRemoveAttribute", {"Name": "material_index"}))

        for other, second in objects.items():
            if other != name:
                case(f"join_{name}_{other}", lambda g, a=obj, b=second: joined(g, info(g, a), info(g, b)))
                case(f"join_index_{name}_{other}", lambda g, a=obj, b=second: stored(g, joined(g, info(g, a), info(g, b)), material_index(g)))
        case(f"join_cube_{name}", lambda g, o=obj: joined(g, g.node("GeometryNodeMeshCube"), info(g, o)))
        case(f"join_before_cube_{name}", lambda g, o=obj: joined(g, info(g, o), g.node("GeometryNodeMeshCube")))
        case(f"join_points_{name}", lambda g, o=obj: joined(g, g.node("GeometryNodePoints"), info(g, o)))
        case(f"join_line_{name}", lambda g, o=obj: joined(g, g.node("GeometryNodeMeshLine"), info(g, o)))

        def realize(g, o=obj, beside=None):
            points = g.node("GeometryNodeMeshLine", {"Count": 2, "Offset": (0.0, 3.0, 0.0)})
            placed = g.node("GeometryNodeInstanceOnPoints", {"Points": points})
            g.tree.links.new(geometry(info(g, o).outputs), placed.inputs["Instance"])
            both = joined(g, placed, info(g, beside)) if beside else placed
            return through(g, both, "GeometryNodeRealizeInstances")
        case(f"realize_{name}", realize)
        for other in ("three", "bare", "empty_first"):
            case(f"realize_{name}_beside_{other}", lambda g, o=obj, b=objects[other], r=realize: r(g, o, b))

        half = lambda g, n: link(g, every(g, 2), n.inputs["Selection"]) or n
        operations = {
            "extrude": lambda g, s: half(g, through(g, s, "GeometryNodeExtrudeMesh")),
            "extrude_edges": lambda g, s: through(g, s, "GeometryNodeExtrudeMesh", mode="EDGES"),
            "split": lambda g, s: through(g, s, "GeometryNodeSplitEdges"),
            "subdivide": lambda g, s: through(g, s, "GeometryNodeSubdivideMesh"),
            "surface": lambda g, s: through(g, s, "GeometryNodeSubdivisionSurface"),
            "triangulate": lambda g, s: through(g, s, "GeometryNodeTriangulate"),
            "flip": lambda g, s: through(g, s, "GeometryNodeFlipFaces"),
            "dual": lambda g, s: through(g, s, "GeometryNodeDualMesh"),
            "delete": lambda g, s: half(g, through(g, s, "GeometryNodeDeleteGeometry", domain="FACE")),
            "separate": lambda g, s: half(g, through(g, s, "GeometryNodeSeparateGeometry", domain="FACE")),
            "duplicate": lambda g, s: half(g, through(g, s, "GeometryNodeDuplicateElements", {"Amount": 2}, domain="FACE")),
            "merge": lambda g, s: through(g, s, "GeometryNodeMergeByDistance"),
            "scale": lambda g, s: through(g, s, "GeometryNodeScaleElements", {"Scale": 0.5}),
            "sort": lambda g, s: sort(g, s),
            "bounds": lambda g, s: through(g, s, "GeometryNodeBoundBox"),
            "edges": lambda g, s: half(g, through(g, s, "GeometryNodeDeleteGeometry", domain="FACE", mode="ONLY_FACE")),
            "components": lambda g, s: through(g, joined(g, s, g.node("GeometryNodePoints")), "GeometryNodeSeparateComponents"),
        }
        def sort(g, source):
            node = through(g, source, "GeometryNodeSortElements", domain="FACE")
            link(g, math(g, "MULTIPLY", index(g), -1.0), node.inputs["Sort Weight"])
            return node
        for label, operation in operations.items():
            case(f"{label}_{name}", lambda g, o=obj, f=operation: f(g, info(g, o)))

    for name in boxes:
        other = {"three": "reversed", "bare": "three"}.get(name, "bare")
        for solver in ("FLOAT", "EXACT", "MANIFOLD"):
            for operation in ("DIFFERENCE", "UNION", "INTERSECT"):
                def boolean(g, a=boxes[name], b=boxes[other], solver=solver, operation=operation):
                    node = g.node("GeometryNodeMeshBoolean", operation=operation, solver=solver)
                    if operation == "DIFFERENCE":
                        g.tree.links.new(geometry(info(g, a).outputs), node.inputs["Mesh 1"])
                        g.tree.links.new(geometry(info(g, b).outputs), node.inputs["Mesh 2"])
                    else:
                        for source in (info(g, b), info(g, a)):
                            g.tree.links.new(geometry(source.outputs), node.inputs["Mesh 2"])
                    return in_order(g, node)
                case(f"boolean_{operation}_{solver}_{name}".lower(), boolean)
        case(f"bevel_{name}", lambda g, o=boxes[name]: through(g, info(g, o), "GeometryNodeMeshBevel"))
        case(f"hull_{name}", lambda g, o=boxes[name]: in_order(g, through(g, info(g, o), "GeometryNodeConvexHull")))

    for name in ("cube", "grid", "disc", "cone", "cylinder", "uv_sphere", "ico_sphere", "sweep", "fill", "hull", "bounds", "dual"):
        ordered = in_order if name in ("fill", "hull") else lambda g, source: source
        case(f"new_{name}", lambda g, n=name, ordered=ordered: ordered(g, primitives(g)[n]()))
        for part in ("all", "some"):
            def assign(g, n=name, part=part, ordered=ordered):
                node = through(g, ordered(g, primitives(g)[n]()), "GeometryNodeSetMaterial", {"Material": amber})
                if part == "some":
                    link(g, every(g, 2), node.inputs["Selection"])
                return stored(g, node, material_index(g))
            case(f"new_{name}_set_{part}", assign)

    # Slots that the modifiers of an object change.
    painted_by_nodes = mesh_object("painted_by_nodes", [zinc, moss], [0, 1, 1, 0])
    tree = bpy.data.node_groups.new("paint", "GeometryNodeTree")
    for direction in ("INPUT", "OUTPUT"):
        tree.interface.new_socket("Geometry", in_out=direction, socket_type="NodeSocketGeometry")
    paint = tree.nodes.new("GeometryNodeSetMaterial")
    paint.inputs["Material"].default_value = amber
    less = tree.nodes.new("ShaderNodeMath")
    less.operation = "LESS_THAN"
    tree.links.new(tree.nodes.new("GeometryNodeInputIndex").outputs[0], less.inputs[0])
    less.inputs[1].default_value = 1.0
    tree.links.new(less.outputs[0], paint.inputs["Selection"])
    tree.links.new(tree.nodes.new("NodeGroupInput").outputs[0], paint.inputs[0])
    tree.links.new(paint.outputs[0], tree.nodes.new("NodeGroupOutput").inputs[0])
    painted_by_nodes.modifiers.new("Nodes", "NODES").node_group = tree
    case("read_painted", lambda g: stored(g, info(g, painted_by_nodes), material_index(g)))
    case("join_painted", lambda g: joined(g, info(g, objects["three"]), info(g, painted_by_nodes)))

    # The materials of a curve go to the mesh that is made from it.
    data = bpy.data.curves.new("painted", "CURVE")
    data.dimensions = "3D"
    data.splines.new("POLY").points.add(2)
    for point, co in zip(data.splines[0].points, ((0, 0, 0, 1), (0, 0, 1, 1), (0, 1, 2, 1))):
        point.co = co
    data.materials.append(moss)
    data.materials.append(zinc)
    painted = bpy.data.objects.new("painted", data)
    bpy.context.scene.collection.objects.link(painted)

    def swept(g, source):
        node = through(g, source, "GeometryNodeCurveToMesh")
        circle = g.node("GeometryNodeCurvePrimitiveCircle", {"Resolution": 4})
        g.tree.links.new(circle.outputs[0], node.inputs["Profile Curve"])
        return node
    line = lambda g: g.node("GeometryNodeCurvePrimitiveLine", {"End": (0.0, 0.0, 1.0)})
    set_amber = lambda g, source: through(g, source, "GeometryNodeSetMaterial", {"Material": amber})
    case("curve_object", lambda g: swept(g, info(g, painted)))
    case("curve_object_set", lambda g: swept(g, set_amber(g, info(g, painted))))
    case("curve_set", lambda g: swept(g, set_amber(g, line(g))))
    case("curve_set_resample", lambda g: swept(g, through(g, set_amber(g, line(g)), "GeometryNodeResampleCurve")))
    case("curve_set_fillet", lambda g: swept(g, through(g, set_amber(g, line(g)), "GeometryNodeFilletCurve")))
    case("curve_set_trim", lambda g: swept(g, through(g, set_amber(g, line(g)), "GeometryNodeTrimCurve")))
    case("curve_set_fill", lambda g: in_order(g, through(g, set_amber(g, g.node("GeometryNodeCurvePrimitiveCircle")), "GeometryNodeFillCurve")))
    case("curve_join_ab", lambda g: swept(g, joined(g, info(g, painted), set_amber(g, line(g)))))
    case("curve_join_ba", lambda g: swept(g, joined(g, set_amber(g, line(g)), info(g, painted))))
    case("curve_join_bare", lambda g: swept(g, joined(g, line(g), info(g, painted))))
    case("curve_from_mesh", lambda g: swept(g, through(g, info(g, objects["three"]), "GeometryNodeMeshToCurve")))
    data = data.copy()
    data.splines.new("POLY").points.add(1)
    data.splines[1].points[1].co = (1, 0, 0, 1)
    data.splines[1].material_index = 1
    two = bpy.data.objects.new("two", data)
    bpy.context.scene.collection.objects.link(two)
    case("curve_object_splines", lambda g: swept(g, info(g, two)))
    case("curve_object_wire", lambda g: through(g, info(g, two), "GeometryNodeCurveToMesh"))
    case("curve_transform", lambda g: swept(g, through(g, info(g, painted), "GeometryNodeTransform")))
