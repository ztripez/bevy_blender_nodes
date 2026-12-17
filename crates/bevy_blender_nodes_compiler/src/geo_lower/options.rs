//! Validates authoring modes and sockets for which a kernel implements only a subset.

use super::{GeoTreeIr, GraphNodeIr, SocketValue, has_incoming_link, node_prop_str};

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
        let origin = SocketValue::Vec3([0.0; 3]);
        let local = SocketValue::Bool(true);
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
            "GeometryNodeRotateInstances" => {
                self.fixed("Pivot Point", &origin)?;
                self.fixed("Local Space", &local)?;
            }
            "GeometryNodeScaleInstances" => {
                self.fixed("Center", &origin)?;
                self.fixed("Local Space", &local)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn object_info(&self, out: &str) -> Result<(), String> {
        output(out, &["Geometry"])?;
        self.property("transform_space", "ORIGINAL", &["ORIGINAL", "RELATIVE"])?;
        self.fixed("As Instance", &SocketValue::Bool(false))?;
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
    let origin = SocketValue::Vec3([0.0; 3]);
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
        "GeometryNodeExtrudeMesh" => {
            opts.property("mode", "FACES", &["VERTICES", "EDGES", "FACES"])?;
            output(out, &["Mesh", "Top", "Side"])?;
        }
        "GeometryNodeSortElements" => {
            opts.property(
                "domain",
                "POINT",
                &["POINT", "EDGE", "FACE", "CURVE", "INSTANCE"],
            )?;
        }
        "GeometryNodeDuplicateElements" => {
            opts.property(
                "domain",
                "POINT",
                &["POINT", "EDGE", "FACE", "SPLINE", "CURVE", "INSTANCE"],
            )?;
            output(out, &["Geometry", "Duplicate Index"])?;
        }
        "GeometryNodeRemoveAttribute" | "GeometryNodeRemoveNamedAttribute" => {
            let mode = opts
                .literal("Pattern Mode")?
                .and_then(SocketValue::as_str)
                .unwrap_or("Exact");
            let name = super::strings::input(tree, node, "Name")?;
            if mode.eq_ignore_ascii_case("wildcard") {
                if name.matches('*').count() > 1 {
                    return Err("Remove Named Attribute allows only one wildcard".into());
                }
            } else if !mode.eq_ignore_ascii_case("exact") {
                return Err(format!("unsupported attribute pattern mode `{mode}`"));
            }
        }
        "GeometryNodeDeleteGeometry" => opts.delete_geometry()?,
        "GeometryNodeSeparateGeometry" => {
            opts.property(
                "domain",
                "POINT",
                &["POINT", "EDGE", "FACE", "CURVE", "INSTANCE"],
            )?;
        }
        "GeometryNodeTransform" => {
            if let Some(value) = opts.literal("Mode")?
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
            opts.property(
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
        "GeometryNodeSetShadeSmooth" => opts.property("domain", "FACE", &["FACE"])?,
        "GeometryNodeScaleElements" => {
            opts.property("domain", "FACE", &["FACE"])?;
            opts.property("scale_mode", "UNIFORM", &["UNIFORM"])?;
            opts.fixed("Scale Mode", &SocketValue::Str("Uniform".into()))?;
            opts.fixed("Center", &origin)?;
        }
        "GeometryNodeMergeByDistance" => {
            opts.property("mode", "ALL", &["ALL", "CONNECTED"])?;
            if let Some(m) = opts.literal("Mode")?.and_then(SocketValue::as_str)
                && !matches!(m, "All" | "Connected" | "ALL" | "CONNECTED")
            {
                return Err(format!("unsupported Merge by Distance `Mode` `{m}`"));
            }
        }
        "GeometryNodeMeshCylinder" | "GeometryNodeMeshCone" => {
            output(out, &["Mesh", "Top", "Side", "Bottom", "UV Map"])?;
            opts.property("fill_type", "NGON", &["NONE", "NGON", "TRIANGLE_FAN"])?;
        }
        "GeometryNodeMeshCube"
        | "GeometryNodeMeshGrid"
        | "GeometryNodeMeshUVSphere"
        | "GeometryNodeMeshIcoSphere" => output(out, &["Mesh", "UV Map"])?,
        "GeometryNodeDistributePointsOnFaces" => {
            opts.property("distribute_method", "RANDOM", &["RANDOM", "POISSON"])?;
            if node_prop_str(node, "distribute_method", "RANDOM") == "POISSON" {
                opts.fixed("Density Factor", &SocketValue::Float(1.0))?;
            }
        }
        _ => opts.instances()?,
    }
    Ok(())
}
