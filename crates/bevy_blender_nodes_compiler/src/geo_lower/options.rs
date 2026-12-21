//! Validates authoring modes and sockets for which a kernel implements only a subset.

use super::{GeoTreeIr, GraphNodeIr, SocketValue, has_incoming_link, node_prop_str};

/// Domain identifiers that `parse_domain` distinguishes.
const DOMAINS: &[&str] = &[
    "POINT",
    "EDGE",
    "EDGES",
    "FACE",
    "FACES",
    "CORNER",
    "CORNERS",
    "CURVE",
    "SPLINE",
    "INSTANCE",
    "INSTANCES",
    "LAYER",
    "LAYERS",
];

struct Options<'a> {
    node: &'a GraphNodeIr,
    tree: &'a GeoTreeIr,
}

impl Options<'_> {
    fn delete_geometry(&self) -> Result<(), String> {
        self.property(
            "domain",
            "POINT",
            &["POINT", "EDGE", "FACE", "CURVE", "INSTANCE", "LAYER"],
        )?;
        self.property("mode", "ALL", &["ALL", "EDGE_FACE", "ONLY_FACE"])
    }

    fn instances(&self) -> Result<(), String> {
        match self.node.bl_idname.as_str() {
            "GeometryNodeCollectionInfo" => {
                self.property("transform_space", "ORIGINAL", &["ORIGINAL"])?;
                self.fixed("Reset Children", &SocketValue::Bool(false))?;
            }
            "GeometryNodeInstanceOnPoints" => {
                self.literal("Pick Instance")?;
            }
            "GeometryNodeRealizeInstances" => {
                self.fixed("Preserve Normals", &SocketValue::Bool(false))?;
            }
            "GeometryNodeTranslateInstances" => {
                self.literal("Local Space")?;
            }
            _ => {}
        }
        Ok(())
    }

    fn mesh_and_domain_modes(&self, out: &str) -> Result<(), String> {
        match self.node.bl_idname.as_str() {
            "GeometryNodeExtrudeMesh" => {
                self.property("mode", "FACES", &["VERTICES", "EDGES", "FACES"])?;
                output(out, &["Mesh", "Top", "Side"])?;
            }
            "GeometryNodeDuplicateElements" => {
                self.property(
                    "domain",
                    "POINT",
                    &[
                        "POINT", "EDGE", "FACE", "SPLINE", "CURVE", "INSTANCE", "LAYER",
                    ],
                )?;
                output(out, &["Geometry", "Duplicate Index"])?;
            }
            "GeometryNodeRemoveAttribute" | "GeometryNodeRemoveNamedAttribute" => {
                let mode = self
                    .literal("Pattern Mode")?
                    .and_then(SocketValue::as_str)
                    .unwrap_or("Exact");
                let name = super::strings::input(self.tree, self.node, "Name")?;
                if mode.eq_ignore_ascii_case("wildcard") {
                    if name.matches('*').count() > 1 {
                        return Err("Remove Named Attribute allows only one wildcard".into());
                    }
                } else if !mode.eq_ignore_ascii_case("exact") {
                    return Err(format!("unsupported attribute pattern mode `{mode}`"));
                }
            }
            "GeometryNodeDeleteGeometry" => self.delete_geometry()?,
            "GeometryNodeSeparateGeometry" | "GeometryNodeSortElements" => {
                self.property(
                    "domain",
                    "POINT",
                    &["POINT", "EDGE", "FACE", "CURVE", "INSTANCE", "LAYER"],
                )?;
            }
            "GeometryNodeTransform" => {
                if let Some(value) = self.literal("Mode")?
                    && !matches!(
                        value.as_str().map(str::to_ascii_lowercase).as_deref(),
                        Some("components" | "matrix")
                    )
                {
                    return Err(format!("`Mode` value {value:?} is unsupported"));
                }
            }
            "GeometryNodeMeshToPoints" => {
                self.property(
                    "mode",
                    "VERTICES",
                    &["VERTICES", "EDGES", "FACES", "CORNERS"],
                )?;
            }
            "GeometryNodeInputNamedAttribute" => {
                output(out, &["Attribute", "Exists"])?;
            }
            "GeometryNodeTransferAttributes" => {
                output(out, &["Target"])?;
            }
            "GeometryNodeSetShadeSmooth" => self.property("domain", "FACE", &["FACE"])?,
            "GeometryNodeSetMeshNormal" => {
                self.property("mode", "SHARPNESS", &["SHARPNESS", "FREE", "TANGENT_SPACE"])?;
                if node_prop_str(self.node, "mode", "SHARPNESS") == "FREE" {
                    self.property("domain", "POINT", &["POINT", "FACE", "CORNER"])?;
                }
            }
            "GeometryNodeScaleElements" => {
                self.property("domain", "FACE", &["FACE", "EDGE"])?;
                self.property("scale_mode", "UNIFORM", &["UNIFORM", "SINGLE_AXIS"])?;
                if let Some(m) = self.literal("Scale Mode")?.and_then(SocketValue::as_str)
                    && !matches!(m, "Uniform" | "Single Axis" | "UNIFORM" | "SINGLE_AXIS")
                {
                    return Err(format!("unsupported Scale Elements `Scale Mode` `{m}`"));
                }
            }
            _ => self.mesh_w4_or_instances(out)?,
        }
        Ok(())
    }

    fn mesh_w4_or_instances(&self, out: &str) -> Result<(), String> {
        match self.node.bl_idname.as_str() {
            "GeometryNodeMeshBoolean" => {
                self.property(
                    "operation",
                    "DIFFERENCE",
                    &["INTERSECT", "UNION", "DIFFERENCE"],
                )?;
                self.property("solver", "FLOAT", &["EXACT", "FLOAT", "MANIFOLD"])?;
            }
            "GeometryNodeMeshBevel" => {
                if let Some(a) = self.literal("Affect Kind")?.and_then(SocketValue::as_str)
                    && !matches!(a, "Edges" | "Vertices" | "EDGES" | "VERTICES")
                {
                    return Err(format!("unsupported Mesh Bevel `Affect Kind` `{a}`"));
                }
            }
            "GeometryNodeMergeByDistance" => {
                self.property("mode", "ALL", &["ALL", "CONNECTED"])?;
                if let Some(m) = self.literal("Mode")?.and_then(SocketValue::as_str)
                    && !matches!(m, "All" | "Connected" | "ALL" | "CONNECTED")
                {
                    return Err(format!("unsupported Merge by Distance `Mode` `{m}`"));
                }
            }
            "GeometryNodeMeshCylinder" | "GeometryNodeMeshCone" => {
                output(out, &["Mesh", "Top", "Side", "Bottom", "UV Map"])?;
                self.property("fill_type", "NGON", &["NONE", "NGON", "TRIANGLE_FAN"])?;
            }
            "GeometryNodeMeshCube"
            | "GeometryNodeMeshGrid"
            | "GeometryNodeMeshUVSphere"
            | "GeometryNodeMeshIcoSphere" => output(out, &["Mesh", "UV Map"])?,
            "GeometryNodeDistributePointsOnFaces" => {
                self.property("distribute_method", "RANDOM", &["RANDOM", "POISSON"])?;
                if node_prop_str(self.node, "distribute_method", "RANDOM") == "POISSON" {
                    self.fixed("Density Factor", &SocketValue::Float(1.0))?;
                }
            }
            _ => self.instances()?,
        }
        Ok(())
    }

    fn object_info(&self, out: &str) -> Result<(), String> {
        output(
            out,
            &["Transform", "Location", "Rotation", "Scale", "Geometry"],
        )?;
        self.property("transform_space", "ORIGINAL", &["ORIGINAL", "RELATIVE"])?;
        if crate::sockets::input(self.node, "Object").is_none()
            && !self.node.properties.contains_key("object_name")
        {
            return Err(format!(
                "{} Object Info requires an Object socket",
                node_prop_str(self.node, "transform_space", "ORIGINAL")
            ));
        }
        Ok(())
    }

    /// Rejects enum values that lowering would otherwise replace with a default.
    fn enumerations(&self) -> Result<(), String> {
        for key in ["domain", "generation_domains"] {
            let listed = node_prop_str(self.node, key, "");
            if let Some(unknown) = listed
                .split(',')
                .find(|d| !d.is_empty() && !DOMAINS.contains(d))
            {
                return Err(format!("unsupported `{key}` value `{unknown}`"));
            }
        }
        let type_property = match self.node.bl_idname.as_str() {
            "GeometryNodeSwitch" => "input_type",
            "GeometryNodeIndexSwitch" => "data_type",
            _ => return Ok(()),
        };
        match node_prop_str(self.node, type_property, "") {
            ty @ ("MATERIAL" | "IMAGE" | "FONT") => {
                Err(format!("unsupported `{type_property}` value `{ty}`"))
            }
            _ => Ok(()),
        }
    }

    const SAMPLE_DATA_TYPES: &[&str] = &[
        "FLOAT",
        "INT",
        "BOOLEAN",
        "FLOAT_VECTOR",
        "FLOAT_COLOR",
        "BYTE_COLOR",
        "FLOAT2",
        "QUATERNION",
        "FLOAT4X4",
    ];

    /// Nodes whose kernel covers a subset of their data types or modes.
    fn value_modes(&self, out: &str) -> Result<(), String> {
        match self.node.bl_idname.as_str() {
            "GeometryNodeAttributeStatistic" => {
                self.property("data_type", "FLOAT", &["FLOAT", "FLOAT_VECTOR"])
            }
            "GeometryNodeFieldOnDomain" => self.property(
                "data_type",
                "FLOAT",
                &[
                    "FLOAT",
                    "INT",
                    "BOOLEAN",
                    "FLOAT_VECTOR",
                    "FLOAT_COLOR",
                    "BYTE_COLOR",
                    "FLOAT2",
                    "FLOAT4X4",
                ],
            ),
            "GeometryNodeMeshLine" if node_prop_str(self.node, "mode", "") == "END_POINTS" => {
                self.property("count_mode", "TOTAL", &["TOTAL"])
            }
            "FunctionNodeCombineColor" => self.property("mode", "RGB", &["RGB", "HSV", "HSL"]),
            "FunctionNodeSeparateColor" => {
                self.property("mode", "RGB", &["RGB", "HSV", "HSL"])?;
                output(
                    out,
                    &[
                        "Red",
                        "Green",
                        "Blue",
                        "Hue",
                        "Saturation",
                        "Value",
                        "Lightness",
                        "Alpha",
                    ],
                )
            }
            "GeometryNodeCurveSpiral" => self.literal("Reverse").map(drop),
            "GeometryNodeCurveToMesh" => self.literal("Fill Caps").map(drop),
            "GeometryNodeProximity" => {
                self.property("target_element", "FACES", &["POINTS", "EDGES", "FACES"])
            }
            "GeometryNodeSampleNearestSurface" | "GeometryNodeSampleUVSurface" => {
                self.property("data_type", "FLOAT", Self::SAMPLE_DATA_TYPES)
            }
            "GeometryNodeRaycast" => {
                self.property("data_type", "FLOAT", Self::SAMPLE_DATA_TYPES)?;
                self.menu_or_prop(
                    "Interpolation",
                    "mapping",
                    "INTERPOLATED",
                    &["INTERPOLATED", "NEAREST"],
                )
            }
            "GeometryNodeUVTangent" => {
                self.menu_or_prop("Method", "method", "EXACT", &["EXACT", "FAST"])
            }
            "GeometryNodeUVUnwrap" => self.menu_or_prop(
                "Method",
                "method",
                "ANGLE_BASED",
                &["ANGLE_BASED", "CONFORMAL", "MINIMUM_STRETCH"],
            ),
            "GeometryNodeUVPackIslands" => {
                self.menu_or_prop("Method", "method", "AABB", &["AABB", "CONVEX", "CONCAVE"])
            }
            "GeometryNodeMergeLayers" => {
                self.property("mode", "MERGE_BY_NAME", &["MERGE_BY_NAME", "MERGE_BY_ID"])
            }
            "GeometryNodeSetGreasePencilColor" => {
                self.property("mode", "STROKE", &["STROKE", "FILL"])
            }
            "GeometryNodeSetGreasePencilDepth" => self.property("depth_order", "2D", &["2D", "3D"]),
            _ => Ok(()),
        }
    }

    fn menu_or_prop(
        &self,
        sock: &str,
        prop: &str,
        default: &str,
        supported: &[&str],
    ) -> Result<(), String> {
        if let Some(m) = self.literal(sock)?.and_then(SocketValue::as_str) {
            let norm = m.trim().to_ascii_uppercase().replace([' ', '-'], "_");
            if !supported.contains(&norm.as_str()) {
                return Err(format!("unsupported `{sock}` value `{m}`"));
            }
        }
        let prop_val = node_prop_str(self.node, prop, default);
        let norm_prop = prop_val
            .trim()
            .to_ascii_uppercase()
            .replace([' ', '-'], "_");
        if supported.contains(&norm_prop.as_str()) {
            Ok(())
        } else {
            Err(format!("unsupported `{prop}` value `{prop_val}`"))
        }
    }

    fn literal(&self, name: &str) -> Result<Option<&SocketValue>, String> {
        let Some(socket) = crate::sockets::input(self.node, name) else {
            return Ok(None);
        };
        if has_incoming_link(self.tree, &self.node.name, &socket.identifier) {
            return Err(format!("linked `{name}` input is unsupported"));
        }
        Ok(socket.default_value.as_ref())
    }

    fn fixed(&self, name: &str, expected: &SocketValue) -> Result<(), String> {
        if let Some(value) = self.literal(name)?
            && value != expected
        {
            return Err(format!(
                "`{name}` value {value:?} is unsupported (expected {expected:?})"
            ));
        }
        Ok(())
    }

    fn property(&self, name: &str, default: &str, supported: &[&str]) -> Result<(), String> {
        let value = node_prop_str(self.node, name, default);
        if supported.contains(&value) {
            Ok(())
        } else {
            Err(format!("unsupported `{name}` value `{value}`"))
        }
    }
}

fn output(actual: &str, supported: &[&str]) -> Result<(), String> {
    if supported.contains(&actual) {
        Ok(())
    } else {
        Err(format!("unsupported output `{actual}`"))
    }
}

pub(super) fn validate(node: &GraphNodeIr, tree: &GeoTreeIr, out: &str) -> Result<(), String> {
    let opts = Options { node, tree };
    opts.enumerations()?;
    opts.value_modes(out)?;
    match node.bl_idname.as_str() {
        "GeometryNodeMaterialSelection" => {
            opts.literal("Material")?;
        }
        "GeometryNodeInputSceneTime" => output(out, &["Seconds", "Frame"])?,
        "GeometryNodeObjectInfo" => opts.object_info(out)?,
        "GeometryNodeTrimCurve" => opts.property("mode", "FACTOR", &["FACTOR", "LENGTH"])?,
        "GeometryNodeResampleCurve" => {
            opts.literal("Mode")?;
        }
        "GeometryNodeCurveOfPoint" => output(out, &["Curve Index", "Index in Curve"])?,
        "GeometryNodeOffsetPointInCurve" => output(out, &["Point Index", "Is Valid Offset"])?,
        "GeometryNodeSplineLength" => output(out, &["Length", "Point Count"])?,
        "GeometryNodeSeparateComponents" => output(
            out,
            &["Mesh", "Point Cloud", "Curve", "Instances", "Grease Pencil"],
        )?,
        "GeometryNodeDeformCurvesOnSurface" => {
            return Err(
                "Deform Curves on Surface requires a curves host object attached to a deforming surface mesh (surface_uv_map / rest_position), which is outside the export profile."
                    .into(),
            );
        }
        "GeometryNodeXPBDSolver" => {
            return Err(
                "XPBD Solver requires a full stateful multi-constraint XPBD physics runtime, which is outside the supported evaluation profile."
                    .into(),
            );
        }
        "GeometryNodeViewportTransform" => {
            return Err(
                "Viewport Transform is a viewport/tool-context node unavailable in offline modifier evaluation."
                    .into(),
            );
        }
        "GeometryNodeSampleSoundFrequencies" => {
            return Err(
                "Sample Sound Frequencies requires audio strips/FFmpeg decoding unavailable in the geometry export profile."
                    .into(),
            );
        }
        "GeometryNodeRepeatOutput" => {}
        // Rotation and matrix sampling have no runtime interpolation yet.
        "GeometryNodeSampleCurve" if out == "Value" => opts.property(
            "data_type",
            "FLOAT",
            &["FLOAT", "INT", "BOOLEAN", "FLOAT_VECTOR", "FLOAT_COLOR"],
        )?,
        "GeometryNodeCaptureAttribute" => {
            let valid = node
                .outputs
                .iter()
                .any(|s| s.identifier == out && s.identifier != "__extend__");
            if !valid
                && !matches!(out, "Geometry" | "Selection" | "Attribute")
                && !out.starts_with("Attribute_")
            {
                output(out, &["Geometry", "Selection", "Attribute"])?;
            }
        }
        _ => opts.mesh_and_domain_modes(out)?,
    }
    Ok(())
}
