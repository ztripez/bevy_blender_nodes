"""Joins and realizes whose inputs store an attribute on different domains or in different types.

Input of `record_cases.py`. All cases match Blender 5.2 and 5.3.
"""

DOMAINS = ["EDGE", "FACE", "POINT", "CORNER"]
TYPES = ["BOOLEAN", "INT", "FLOAT", "FLOAT_VECTOR", "QUATERNION", "FLOAT_COLOR", "FLOAT4X4"]


def grid(g, x, y):
    size = {"Size X": 2.0, "Size Y": 1.0}
    return g.node("GeometryNodeMeshGrid", {**size, "Vertices X": x, "Vertices Y": y})


def line(g, count, y=0.0):
    ends = {"Start": (0.0, y, 0.0), "End": (1.0, y, 0.5)}
    curve = g.node("GeometryNodeCurvePrimitiveLine", ends)
    return g.node("GeometryNodeResampleCurve", {"Curve": curve, "Count": count})


def cloud(g, x, y):
    return g.node("GeometryNodeMeshToPoints", {"Mesh": grid(g, x, y)})


def join(g, *inputs):
    return g.node("GeometryNodeJoinGeometry", {"Geometry": list(inputs)})


def place(g, sites, prototype):
    points = g.node("GeometryNodeMeshLine", {"Count": sites, "Offset": (3.0, 0.0, 0.0)})
    return g.node("GeometryNodeInstanceOnPoints", {"Points": points, "Instance": prototype})


def realize(g, geometry, **inputs):
    inputs = {name.replace("_", " "): value for name, value in inputs.items()}
    return g.node("GeometryNodeRealizeInstances", {"Geometry": geometry, **inputs})


def math(g, operation, *operands):
    return g.node("ShaderNodeMath", dict(enumerate(operands)), operation=operation)


def every(g, step, below):
    """True where `index % step < below`."""
    rest = math(g, "FLOORED_MODULO", g.node("GeometryNodeInputIndex"), step)
    return g.node(
        "FunctionNodeCompare", {"A": rest, "B": below}, data_type="FLOAT", operation="LESS_THAN"
    )


def values(g, kind, start):
    """A field that differs from element to element, so that a wrong order shows."""
    number = math(g, "MULTIPLY_ADD", g.node("GeometryNodeInputIndex"), 1.75, start + 0.5)
    if kind == "BOOLEAN":
        return every(g, 3.0, 1.5)
    if kind == "INT":
        return g.node("FunctionNodeFloatToInt", {0: number})
    if kind == "FLOAT":
        return number
    if kind == "FLOAT_COLOR":
        red = math(g, "MULTIPLY", number, 0.05)
        return g.node("FunctionNodeCombineColor", {0: red, 1: 0.4, 2: 0.1, 3: 0.25})
    y = math(g, "MULTIPLY", number, -0.25)
    vector = g.node("ShaderNodeCombineXYZ", {0: number, 1: y, 2: 0.3})
    if kind == "FLOAT_VECTOR":
        return vector
    angles = g.node("ShaderNodeVectorMath", {0: vector, 1: (0.1,) * 3}, operation="MULTIPLY")
    rotation = g.node("FunctionNodeEulerToRotation", {0: angles})
    if kind == "QUATERNION":
        return rotation
    scale = (1.0, 2.0, 1.0)
    return g.node("FunctionNodeCombineTransform", {0: vector, 1: rotation, 2: scale})


def store(g, geometry, domain, kind, start=0.0, name="x", selection=None):
    inputs = {"Geometry": geometry, "Name": name, "Value": values(g, kind, start)}
    if selection:
        inputs["Selection"] = selection
    return g.node("GeometryNodeStoreNamedAttribute", inputs, data_type=kind, domain=domain)


def on_instances(g, sites, prototype, kind, start, name="x"):
    return store(g, place(g, sites, prototype), "INSTANCE", kind, start, name)


def half(g):
    return every(g, 2.0, 0.5)


def pairs(items):
    return [(a, b) for i, a in enumerate(items) for b in items[i + 1 :]]


def cases(case):
    for a, b in pairs(DOMAINS):
        for kind in ("FLOAT", "BOOLEAN", "INT"):
            case(
                f"domains_{a}_{b}_{kind}".lower(),
                lambda g: join(
                    g, store(g, grid(g, 3, 2), a, kind), store(g, grid(g, 2, 3), b, kind, 10.0)
                ),
            )
    for simple, complex_ in pairs(TYPES):
        for first, second in ((simple, complex_), (complex_, simple)):
            case(
                f"types_{first}_{second}".lower(),
                lambda g: join(
                    g,
                    store(g, grid(g, 3, 2), "POINT", first),
                    store(g, grid(g, 2, 3), "POINT", second, 10.0),
                    grid(g, 2, 2),
                ),
            )
    joins(case)
    stores(case)
    instances(case)
    curves(case)


def joins(case):
    case(
        "domain_and_type",
        lambda g: join(
            g,
            store(g, grid(g, 3, 2), "FACE", "BOOLEAN"),
            store(g, grid(g, 2, 3), "EDGE", "FLOAT", 10.0),
        ),
    )
    case(
        "three_domains",
        lambda g: join(
            g,
            store(g, grid(g, 3, 2), "FACE", "FLOAT"),
            store(g, grid(g, 2, 3), "EDGE", "FLOAT", 10.0),
            store(g, grid(g, 3, 3), "POINT", "FLOAT", 20.0),
            grid(g, 2, 2),
        ),
    )
    case("one_input", lambda g: join(g, store(g, grid(g, 3, 2), "FACE", "BOOLEAN")))
    case(
        "clouds",
        lambda g: join(
            g,
            store(g, cloud(g, 3, 2), "POINT", "BOOLEAN"),
            store(g, cloud(g, 2, 2), "POINT", "FLOAT"),
        ),
    )

    def read_back(g, domain):
        a = store(g, grid(g, 3, 2), "FACE", "FLOAT")
        b = store(g, grid(g, 2, 3), "EDGE", "BOOLEAN", 3.0)
        read = g.node("GeometryNodeInputNamedAttribute", {"Name": "x"}, data_type="FLOAT")
        inputs = {"Geometry": join(g, a, b), "Name": "y", "Value": read}
        return g.node(
            "GeometryNodeStoreNamedAttribute", inputs, data_type="FLOAT", domain=domain
        )

    for domain in DOMAINS:
        case(f"read_on_{domain}".lower(), lambda g: read_back(g, domain))


def stores(case):
    """Storing a name again on another domain or type replaces it."""

    def again(name, first, second, geometry=lambda g: grid(g, 3, 2), selected=False):
        case(
            name,
            lambda g: store(
                g,
                store(g, geometry(g), *first),
                *second,
                10.0,
                selection=half(g) if selected else None,
            ),
        )

    def two_lines(g):
        return join(g, line(g, 3), line(g, 4, 1.0))

    again("store_domain", ("POINT", "FLOAT"), ("EDGE", "FLOAT"))
    again("store_type", ("POINT", "FLOAT"), ("POINT", "BOOLEAN"))
    again("store_from_corner", ("CORNER", "FLOAT"), ("POINT", "FLOAT"))
    again("store_some", ("POINT", "FLOAT"), ("EDGE", "FLOAT"), selected=True)
    again("store_some_up", ("FACE", "FLOAT"), ("POINT", "FLOAT"), selected=True)
    again("store_some_type", ("POINT", "FLOAT"), ("POINT", "INT"), selected=True)
    again("store_curve", ("POINT", "FLOAT"), ("CURVE", "FLOAT"), two_lines)
    again("store_curve_point", ("CURVE", "FLOAT"), ("POINT", "FLOAT"), two_lines)
    case(
        "store_then_join",
        lambda g: join(
            g,
            store(g, store(g, grid(g, 3, 2), "POINT", "FLOAT"), "EDGE", "FLOAT", 10.0),
            store(g, grid(g, 2, 3), "FACE", "FLOAT", 20.0),
        ),
    )


def instances(case):
    def both(name, sites, domain, kind):
        case(
            name,
            lambda g: realize(
                g,
                on_instances(g, sites, store(g, grid(g, 3, 2), domain, kind), "FLOAT", 50.0),
            ),
        )

    for domain in DOMAINS:
        both(f"instance_{domain}".lower(), 3, domain, "FLOAT")
    both("instance_type", 3, "POINT", "BOOLEAN")
    # A single mesh is copied as it is, so nothing moves to the points.
    both("instance_alone", 1, "FACE", "BOOLEAN")
    for name, domain, kind in (("corner", "CORNER", "FLOAT"), ("face", "FACE", "INT")):
        case(
            f"instance_beside_{name}",
            lambda g: realize(
                g,
                join(
                    g,
                    store(g, grid(g, 3, 2), domain, kind),
                    on_instances(g, 2, grid(g, 2, 2), "FLOAT", 50.0),
                ),
            ),
        )
    case(
        "instance_types",
        lambda g: realize(
            g,
            join(
                g,
                on_instances(g, 2, grid(g, 2, 2), "BOOLEAN", 0.0),
                on_instances(g, 2, grid(g, 3, 2), "FLOAT_VECTOR", 5.0),
            ),
        ),
    )
    case(
        "instance_cloud",
        lambda g: realize(
            g,
            on_instances(g, 2, store(g, cloud(g, 3, 2), "POINT", "BOOLEAN"), "FLOAT", 50.0),
        ),
    )
    case(
        "instance_components",
        lambda g: realize(
            g,
            on_instances(
                g,
                2,
                join(g, store(g, grid(g, 3, 2), "EDGE", "INT"), line(g, 3), cloud(g, 2, 2)),
                "FLOAT",
                50.0,
            ),
        ),
    )
    nested(case)


def nested(case):
    """Every level counts towards the one domain and type."""

    def faces_and_child(g):
        child = on_instances(g, 2, grid(g, 2, 2), "INT", 7.0)
        return join(g, store(g, grid(g, 3, 2), "FACE", "FLOAT"), child)

    case(
        "nested",
        lambda g: realize(g, on_instances(g, 2, faces_and_child(g), "FLOAT", 50.0)),
    )
    case(
        "nested_types",
        lambda g: realize(
            g,
            on_instances(
                g,
                2,
                on_instances(g, 2, store(g, grid(g, 3, 2), "FACE", "BOOLEAN"), "INT", 7.0),
                "FLOAT_VECTOR",
                50.0,
            ),
        ),
    )
    case(
        "nested_three_domains",
        lambda g: realize(
            g,
            on_instances(
                g,
                2,
                join(
                    g,
                    store(g, grid(g, 3, 2), "FACE", "FLOAT"),
                    store(g, grid(g, 2, 3), "EDGE", "BOOLEAN", 4.0),
                    on_instances(g, 2, grid(g, 2, 2), "INT", 7.0),
                ),
                "FLOAT",
                50.0,
            ),
        ),
    )
    case(
        "nested_beside_points",
        lambda g: realize(
            g,
            join(
                g,
                store(g, grid(g, 3, 2), "POINT", "FLOAT"),
                place(
                    g,
                    2,
                    join(
                        g,
                        store(g, grid(g, 3, 2), "FACE", "BOOLEAN"),
                        store(g, grid(g, 2, 3), "EDGE", "BOOLEAN", 4.0),
                    ),
                ),
            ),
        ),
    )
    case(
        "nested_alone",
        lambda g: realize(
            g,
            on_instances(
                g,
                1,
                on_instances(g, 1, store(g, grid(g, 3, 2), "EDGE", "INT"), "FLOAT", 5.0),
                "FLOAT_VECTOR",
                50.0,
            ),
        ),
    )
    case(
        "nested_names",
        lambda g: realize(
            g,
            on_instances(
                g,
                2,
                on_instances(
                    g, 2, store(g, grid(g, 3, 2), "EDGE", "INT", name="a"), "FLOAT", 5.0, "b"
                ),
                "FLOAT_VECTOR",
                50.0,
                "c",
            ),
        ),
    )
    case(
        "nested_in_two_steps",
        lambda g: realize(
            g,
            realize(
                g,
                on_instances(g, 2, faces_and_child(g), "FLOAT", 50.0),
                Realize_All=False,
                Depth=1,
            ),
        ),
    )


def curves(case):
    for name, domain, kind in (
        ("domain", "CURVE", "FLOAT"),
        ("type", "POINT", "BOOLEAN"),
        ("domain_and_type", "CURVE", "BOOLEAN"),
    ):
        case(
            f"curves_{name}",
            lambda g: join(
                g,
                store(g, line(g, 3), domain, kind),
                store(g, line(g, 4, 1.0), "POINT", "FLOAT", 10.0),
                line(g, 2, 2.0),
            ),
        )
    case(
        "curves_instance",
        lambda g: realize(g, on_instances(g, 2, line(g, 3), "FLOAT", 50.0)),
    )
    for name, sites, domain in (("point", 2, "POINT"), ("alone", 1, "CURVE")):
        case(
            f"curves_instance_{name}",
            lambda g: realize(
                g,
                on_instances(
                    g, sites, store(g, line(g, 3), domain, "BOOLEAN"), "FLOAT", 50.0
                ),
            ),
        )
    # The curves inside instances come before the ones beside them.
    case(
        "curves_order",
        lambda g: realize(
            g,
            join(
                g,
                line(g, 5),
                on_instances(
                    g,
                    2,
                    join(g, line(g, 4), on_instances(g, 2, line(g, 3), "INT", 7.0)),
                    "FLOAT",
                    50.0,
                ),
            ),
        ),
    )
    case(
        "curves_to_mesh",
        lambda g: g.node(
            "GeometryNodeCurveToMesh",
            {"Curve": realize(g, on_instances(g, 2, line(g, 3), "FLOAT", 50.0))},
        ),
    )
