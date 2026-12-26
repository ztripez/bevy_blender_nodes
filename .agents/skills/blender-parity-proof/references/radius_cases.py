"""Built-in attributes by name: radius and tilt of curves and clouds, position, slots, shading.

Blender's curve primitives have no radius, so `Exists` is false and reads give zero. Input of
`record_cases.py`. All cases match Blender 5.2.
"""

import bpy

RADIUS = "GeometryNodeInputRadius"


def out(node):
    return next(s for s in node.outputs if s.enabled)


def geometry(sockets):
    return next(s for s in sockets if s.enabled and s.type == "GEOMETRY")


def through(g, source, kind, inputs=None, **properties):
    """Pass `source` through the first geometry input of a new node."""
    node = g.node(kind, inputs, **properties)
    g.tree.links.new(geometry(source.outputs), geometry(node.inputs))
    return node


def store(g, source, name, value, kind="FLOAT", domain="POINT"):
    node = through(g, source, "GeometryNodeStoreNamedAttribute", {"Name": name}, data_type=kind, domain=domain)
    socket = value if isinstance(value, bpy.types.NodeSocket) else out(value)
    g.tree.links.new(socket, next(s for s in node.inputs if s.enabled and s.name == "Value"))
    return node


def named(g, name):
    return g.node("GeometryNodeInputNamedAttribute", {"Name": name}, data_type="FLOAT")


def index(g):
    return g.node("GeometryNodeInputIndex")


def ramp(g):
    return g.node("ShaderNodeMath", {0: index(g), 1: 0.25, 2: 0.5}, operation="MULTIPLY_ADD")


def first_only(g, node):
    """Limit `node` to the first element."""
    less = g.node("ShaderNodeMath", {0: index(g), 1: 1.0}, operation="LESS_THAN")
    g.tree.links.new(out(less), node.inputs["Selection"])
    return node


def told(g, node, name="radius", field=RADIUS):
    """Store what the field input, the named attribute and its `Exists` say."""
    attribute = named(g, name)
    node = store(g, node, "value", g.node(field))
    node = store(g, node, "named", attribute)
    return store(g, node, "there", attribute.outputs["Exists"], "BOOLEAN")


def join(g, *nodes):
    node = g.node("GeometryNodeJoinGeometry")
    for each in nodes:
        g.tree.links.new(geometry(each.outputs), node.inputs[0])
    return node


def info(g, obj):
    return g.node("GeometryNodeObjectInfo", {"Object": obj})


def linked(name, data):
    obj = bpy.data.objects.new(name, data)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def curve_object(kind):
    """Two splines of four points, each with another radius and tilt."""
    data = bpy.data.curves.new(kind.lower(), "CURVE")
    data.dimensions = "3D"
    for s in range(2):
        spline = data.splines.new(kind)
        points = spline.bezier_points if kind == "BEZIER" else spline.points
        points.add(3)
        for i, p in enumerate(points):
            co = (i, (i % 2) * 1.5 + s * 3, 0.3 * i)
            p.co = co if kind == "BEZIER" else (*co, 1)
            p.radius, p.tilt = 0.5 + 0.25 * i + s, 0.1 * i
            if kind == "BEZIER":
                p.handle_left_type = p.handle_right_type = "AUTO"
        if kind == "NURBS":
            spline.use_endpoint_u, spline.order_u = True, 3
    return linked(data.name, data)


def bare_curves():
    """A `CURVES` object without a radius."""
    data = bpy.data.hair_curves.new("bare")
    data.add_curves([3, 2])
    data.position_data.foreach_set("vector", [c for i in range(5) for c in (i, i % 2, i / 4)])
    if "radius" in data.attributes:
        data.attributes.remove(data.attributes["radius"])
    return linked("bare", data)


def sweep(g, path):
    """Curve to Mesh as Blender upgrades it: the scale is the named radius if that exists."""
    attribute = named(g, "radius")
    size = g.node("GeometryNodeSwitch", input_type="FLOAT")
    switch, other, stored = (s for s in size.inputs if s.enabled)
    g.tree.links.new(attribute.outputs["Exists"], switch)
    other.default_value = 1.0
    g.tree.links.new(out(attribute), stored)
    circle = g.node("GeometryNodeCurvePrimitiveCircle", {"Resolution": 4})
    node = g.node("GeometryNodeCurveToMesh", {"Profile Curve": circle, "Scale": size})
    g.tree.links.new(geometry(path.outputs), node.inputs["Curve"])
    return node


def guided(g, guides, points):
    node = g.node("GeometryNodeInterpolateCurves")
    g.tree.links.new(geometry(guides.outputs), node.inputs["Guide Curves"])
    g.tree.links.new(geometry(points.outputs), node.inputs["Points"])
    return told(g, node)


def curve_cases(case, sources):
    edits = {
        "plain": lambda g, s: s,
        "resample": lambda g, s: through(g, s, "GeometryNodeResampleCurve"),
        "subdivide": lambda g, s: through(g, s, "GeometryNodeSubdivideCurve"),
        "trim": lambda g, s: through(g, s, "GeometryNodeTrimCurve", {"Start": 0.2, "End": 0.7}),
        "fillet": lambda g, s: through(g, s, "GeometryNodeFilletCurve", {"Radius": 0.1}),
        "reverse": lambda g, s: through(g, s, "GeometryNodeReverseCurve"),
        "move": lambda g, s: through(g, s, "GeometryNodeTransform"),
        "pieces": lambda g, s: through(g, s, "GeometryNodeDuplicateElements", {"Amount": 2}, domain="POINT"),
        "copies": lambda g, s: through(g, s, "GeometryNodeDuplicateElements", {"Amount": 2}, domain="SPLINE"),
        "less": lambda g, s: first_only(g, through(g, s, "GeometryNodeDeleteGeometry", domain="POINT")),
        "as_poly": lambda g, s: through(g, s, "GeometryNodeCurveSplineType", spline_type="POLY"),
        "as_nurbs": lambda g, s: through(g, s, "GeometryNodeCurveSplineType", spline_type="NURBS"),
        "set_none": lambda g, s: through(g, s, "GeometryNodeSetCurveRadius", {"Selection": False, "Radius": 0.3}),
        "set_all": lambda g, s: through(g, s, "GeometryNodeSetCurveRadius", {"Radius": 0.3}),
        "set_some": lambda g, s: first_only(g, through(g, s, "GeometryNodeSetCurveRadius", {"Radius": 0.3})),
        "store_all": lambda g, s: store(g, s, "radius", ramp(g)),
        "store_some": lambda g, s: first_only(g, store(g, s, "radius", ramp(g))),
        "store_curve": lambda g, s: store(g, s, "radius", ramp(g), domain="CURVE"),
        "store_int": lambda g, s: store(g, s, "radius", index(g), "INT"),
        "remove": lambda g, s: through(g, store(g, s, "radius", ramp(g)), "GeometryNodeRemoveAttribute", {"Name": "radius"}),
        "before": lambda g, s: join(g, s, sized_line(g)),
        "after": lambda g, s: join(g, sized_line(g), s),
        "evaluated": lambda g, s: through(g, s, "GeometryNodeCurveToPoints", mode="EVALUATED"),
        "counted": lambda g, s: through(g, s, "GeometryNodeCurveToPoints", {"Count": 4}, mode="COUNT"),
    }

    def sized_line(g):
        line = g.node("GeometryNodeCurvePrimitiveLine", {"End": (0.0, 2.0, 0.0)})
        return through(g, line, "GeometryNodeSetCurveRadius", {"Radius": 0.3})

    # Blender evaluates NURBS before a trim, and we trim their control points.
    known = {("trim", "nurbs")}
    for source, build in sources.items():
        for label, edit in edits.items():
            if (label, source) not in known:
                case(f"{label}_{source}", lambda g, b=build, e=edit: told(g, e(g, b(g))))
        case(f"on_curves_{source}", lambda g, b=build: store(g, b(g), "value", g.node(RADIUS), domain="CURVE"))
        case(f"some_tilt_{source}", lambda g, b=build: told(g, first_only(g, store(g, b(g), "tilt", ramp(g))), "tilt", "GeometryNodeInputCurveTilt"))
        case(f"sweep_{source}", lambda g, b=build: sweep(g, b(g)))
        case(f"sweep_set_{source}", lambda g, b=build: sweep(g, edits["set_all"](g, b(g))))
        case(f"sweep_stored_{source}", lambda g, b=build: sweep(g, store(g, b(g), "radius", ramp(g))))
        case(f"sweep_tilted_{source}", lambda g, b=build: sweep(g, store(g, b(g), "tilt", ramp(g))))
        case(f"sweep_resampled_{source}", lambda g, b=build: sweep(g, edits["resample"](g, b(g))))


def cloud_cases(case, clouds):
    edits = {
        "plain": lambda g, s: s,
        "set_some": lambda g, s: first_only(g, through(g, s, "GeometryNodeSetPointRadius", {"Radius": 0.7})),
        "store_some": lambda g, s: first_only(g, store(g, s, "radius", ramp(g))),
        "remove": lambda g, s: through(g, s, "GeometryNodeRemoveAttribute", {"Name": "radius"}),
        "to_curves": lambda g, s: through(g, s, "GeometryNodePointsToCurves"),
        "to_vertices": lambda g, s: through(g, s, "GeometryNodePointsToVertices"),
        "some_position": lambda g, s: first_only(g, store(g, s, "position", moved(g), "FLOAT_VECTOR")),
    }
    for source, build in clouds.items():
        for label, edit in edits.items():
            case(f"cloud_{label}_{source}", lambda g, b=build, e=edit: told(g, e(g, b(g))))


def moved(g):
    return g.node("ShaderNodeCombineXYZ", {"X": 5.0, "Y": index(g)})


def mesh_cases(case):
    def grid(g):
        return g.node("GeometryNodeMeshGrid", {"Vertices X": 3, "Vertices Y": 3})

    def to_curve(g, source, mode):
        return told(g, through(g, source, "GeometryNodeMeshToCurve", mode=mode))

    for domain in ("POINT", "EDGE", "FACE"):
        for mode in ("EDGES", "FACES"):
            name = f"mesh_radius_{domain}_{mode}".lower()
            case(name, lambda g, d=domain, m=mode: to_curve(g, store(g, grid(g), "radius", ramp(g), domain=d), m))
    case("mesh_radius_int", lambda g: to_curve(g, store(g, grid(g), "radius", index(g), "INT"), "EDGES"))
    case("mesh_some_position", lambda g: first_only(g, store(g, grid(g), "position", moved(g), "FLOAT_VECTOR")))

    def slots(g, domain):
        source = through(g, grid(g), "GeometryNodeSetMaterialIndex", {"Material Index": 3})
        return first_only(g, store(g, source, "material_index", index(g), "INT", domain))

    def shading(g, domain):
        source = through(g, grid(g), "GeometryNodeSetShadeSmooth", {"Shade Smooth": False})
        node = first_only(g, store(g, source, "sharp_face", g.node("FunctionNodeInputBool"), "BOOLEAN", domain))
        return store(g, node, "value", g.node("GeometryNodeInputShadeSmooth"), "BOOLEAN", "FACE")

    for domain in ("FACE", "POINT"):
        case(f"mesh_some_slots_{domain}".lower(), lambda g, d=domain: slots(g, d))
        case(f"mesh_some_sharp_{domain}".lower(), lambda g, d=domain: shading(g, d))


def cases(case):
    curves = {
        "line": lambda g: g.node("GeometryNodeCurvePrimitiveLine", {"End": (0.0, 0.0, 1.0)}),
        "circle": lambda g: g.node("GeometryNodeCurvePrimitiveCircle", {"Resolution": 5}),
        "segment": lambda g: g.node("GeometryNodeCurvePrimitiveBezierSegment", {"Resolution": 4}),
        "arc": lambda g: g.node("GeometryNodeCurveArc", {"Resolution": 5}),
        "star": lambda g: g.node("GeometryNodeCurveStar", {"Points": 3}),
        "from_mesh": lambda g: through(g, g.node("GeometryNodeMeshLine", {"Count": 3}), "GeometryNodeMeshToCurve"),
    }
    for obj in [*(curve_object(kind) for kind in ("POLY", "BEZIER", "NURBS")), bare_curves()]:
        curves[obj.name] = lambda g, o=obj: info(g, o)

    def dots(g):
        return through(g, curves["line"](g), "GeometryNodeCurveToPoints", {"Count": 3}, mode="COUNT")

    def disks(g):
        line = g.node("GeometryNodeMeshLine", {"Count": 3, "Offset": (0.0, 1.0, 0.5)})
        return through(g, line, "GeometryNodeMeshToPoints", {"Radius": 0.3})

    clouds = {
        "dots": dots,
        "disks": disks,
        "dots_disks": lambda g: join(g, disks(g), dots(g)),
        "disks_dots": lambda g: join(g, dots(g), disks(g)),
    }
    curve_cases(case, curves)
    cloud_cases(case, clouds)
    mesh_cases(case)

    both = {"both": lambda g: join(g, curves["circle"](g), curves["poly"](g))}
    for name, build in {**curves, **clouds, **both}.items():
        case(f"bounds_{name}", lambda g, b=build: through(g, b(g), "GeometryNodeBoundBox", {"Use Radius": True}))
    for name in ("line", "poly", "bare", "both"):
        case(f"guided_{name}", lambda g, b={**curves, **both}[name]: guided(g, b(g), disks(g)))
