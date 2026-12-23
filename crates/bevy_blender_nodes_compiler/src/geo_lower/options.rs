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
            &["POINT", "EDGE", "FACE", "CURVE", "INSTANCE"],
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
            "GeometryNodeTranslateInstances" | "GeometryNodeRotateInstances" => {
                self.literal("Local Space")?;
            }
            "GeometryNodeScaleInstances"
                if self.literal("Local Space")? == Some(&SocketValue::Bool(false)) =>
            {
                self.uniform_scale()?;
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
                    &["POINT", "EDGE", "FACE", "SPLINE", "CURVE", "INSTANCE"],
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
                    &["POINT", "EDGE", "FACE", "CURVE", "INSTANCE"],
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
            "GeometryNodeSeparateComponents" => {
                output(out, &["Mesh", "Point Cloud", "Curve", "Instances"])?;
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
            "GeometryNodeScaleElements" => self.scale_elements()?,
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

    fn scale_elements(&self) -> Result<(), String> {
        self.property("domain", "FACE", &["FACE", "EDGE"])?;
        self.property("scale_mode", "UNIFORM", &["UNIFORM", "SINGLE_AXIS"])?;
        if let Some(mode) = self.literal("Scale Mode")?.and_then(SocketValue::as_str)
            && !matches!(mode, "Uniform" | "Single Axis" | "UNIFORM" | "SINGLE_AXIS")
        {
            return Err(format!("unsupported Scale Elements `Scale Mode` `{mode}`"));
        }
        Ok(())
    }

    fn object_info(&self, out: &str) -> Result<(), String> {
        output(
            out,
            &["Geometry", "Transform", "Location", "Rotation", "Scale"],
        )?;
        self.property("transform_space", "ORIGINAL", &["ORIGINAL", "RELATIVE"])?;
        if out == "Geometry" {
            self.fixed("As Instance", &SocketValue::Bool(false))?;
        }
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

    /// Nodes whose kernel covers a subset of their data types or modes.
    fn value_modes(&self) -> Result<(), String> {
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
            "FunctionNodeCombineColor" | "FunctionNodeSeparateColor" => {
                self.property("mode", "RGB", &["RGB"])
            }
            "GeometryNodeCurveSpiral" => self.literal("Reverse").map(drop),
            "GeometryNodeCurveToMesh" => self.literal("Fill Caps").map(drop),
            "GeometryNodeProximity" => {
                self.property("target_element", "FACES", &["POINTS", "EDGES", "FACES"])
            }
            "GeometryNodeSampleNearestSurface" | "GeometryNodeSampleUVSurface" => self.property(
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
                    "QUATERNION",
                    "FLOAT4X4",
                ],
            ),
            "GeometryNodeRaycast" => {
                self.property(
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
                        "QUATERNION",
                        "FLOAT4X4",
                    ],
                )?;
                if let Some(m) = self.literal("Interpolation")?.and_then(SocketValue::as_str)
                    && !matches!(m.to_ascii_uppercase().as_str(), "INTERPOLATED" | "NEAREST")
                {
                    return Err(format!("unsupported Raycast `Interpolation` `{m}`"));
                }
                self.property("mapping", "INTERPOLATED", &["INTERPOLATED", "NEAREST"])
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

    /// A global Scale Instances keeps instances as TRS only with one scale factor.
    fn uniform_scale(&self) -> Result<(), String> {
        let message = "Scale Instances in global space needs a constant uniform Scale: a \
                       non-uniform scale shears rotated instances";
        let value = self.literal("Scale").map_err(|_| message.to_owned())?;
        let [x, y, z] = value.map_or([1.0; 3], SocketValue::as_vec3);
        if (x - y).abs() <= f32::EPSILON && (y - z).abs() <= f32::EPSILON {
            Ok(())
        } else {
            Err(message.into())
        }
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
    opts.value_modes()?;
    match node.bl_idname.as_str() {
        "GeometryNodeMaterialSelection" => {
            super::fields_attrs::datablock_name(tree, node, "Material")?;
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

/// Whether a Scale Elements node scales along one axis, from its `Scale Mode` menu socket or
/// the older `scale_mode` property.
pub(super) fn scale_elements_single_axis(node: &GraphNodeIr) -> bool {
    crate::sockets::input(node, "Scale Mode")
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .map_or_else(
            || node_prop_str(node, "scale_mode", "UNIFORM") == "SINGLE_AXIS",
            |mode| matches!(mode, "Single Axis" | "SINGLE_AXIS"),
        )
}
