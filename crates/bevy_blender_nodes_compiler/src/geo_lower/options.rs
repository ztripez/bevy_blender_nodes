//! Validates authoring modes and sockets for which a kernel implements only a subset.

use super::{GeoTreeIr, GraphNodeIr, ProjectIr, SocketValue, has_incoming_link, node_prop_str};

struct Options<'a> {
    node: &'a GraphNodeIr,
    tree: &'a GeoTreeIr,
}

impl Options<'_> {
    fn object_info(&self, project: &ProjectIr, out: &str) -> Result<(), String> {
        output(out, &["Geometry"])?;
        self.property("transform_space", "ORIGINAL", &["ORIGINAL"])?;
        self.fixed("As Instance", &SocketValue::Bool(false))?;
        let object = self
            .literal("Object")?
            .and_then(SocketValue::as_str)
            .unwrap_or_else(|| node_prop_str(self.node, "object_name", ""));
        if !project.referenced_curves.contains_key(object)
            && !project.referenced_meshes.contains_key(object)
        {
            return Err(format!(
                "Object Info requires an exported mesh or curve for `{object}`"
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

pub(super) fn validate(
    node: &GraphNodeIr,
    tree: &GeoTreeIr,
    project: &ProjectIr,
    out: &str,
) -> Result<(), String> {
    let opts = Options { node, tree };
    let yes = SocketValue::Bool(true);
    let origin = SocketValue::Vec3([0.0; 3]);
    match node.bl_idname.as_str() {
        "GeometryNodeObjectInfo" => opts.object_info(project, out)?,
        "GeometryNodeRepeatOutput" => {
            let mut items = node.inputs.iter().filter(|s| s.identifier != "__extend__");
            if items
                .next()
                .is_none_or(|s| s.bl_idname != "NodeSocketGeometry")
                || items.next().is_some()
            {
                return Err("Repeat Zone requires exactly one geometry item".into());
            }
        }
        "GeometryNodeCaptureAttribute" => {
            if !out.starts_with("Attribute_") {
                output(out, &["Geometry", "Attribute"])?;
            }
        }
        "GeometryNodeExtrudeMesh" => {
            opts.property("mode", "FACES", &["FACES"])?;
            opts.fixed("Individual", &yes)?;
        }
        "GeometryNodeDeleteGeometry" => {
            let domain = node_prop_str(node, "domain", "POINT");
            let mode = node_prop_str(node, "mode", "ALL");
            if !matches!(
                (domain, mode),
                ("POINT" | "INSTANCE", "ALL") | ("FACE", "ONLY_FACE")
            ) {
                return Err(format!(
                    "unsupported Delete Geometry domain `{domain}` and mode `{mode}`"
                ));
            }
        }
        "GeometryNodeSeparateGeometry" => {
            opts.property("domain", "POINT", &["POINT", "INSTANCE"])?;
        }
        "GeometryNodeInstanceOnPoints" => {
            opts.literal("Pick Instance")?;
        }
        "GeometryNodeTranslateInstances" => {
            opts.literal("Local Space")?;
        }
        "GeometryNodeRotateInstances" => {
            opts.fixed("Pivot Point", &origin)?;
            opts.fixed("Local Space", &yes)?;
        }
        "GeometryNodeScaleInstances" => {
            opts.fixed("Center", &origin)?;
            opts.fixed("Local Space", &yes)?;
        }
        "GeometryNodeTransform" => {
            opts.fixed("Mode", &SocketValue::Str("Components".into()))?;
        }
        "GeometryNodeMeshToPoints" => {
            opts.property("mode", "VERTICES", &["VERTICES", "FACES"])?;
            opts.fixed("Selection", &yes)?;
            opts.fixed("Position", &origin)?;
        }
        "GeometryNodeInputNamedAttribute" => {
            output(out, &["Attribute"])?;
            opts.literal("Name")?;
        }
        "GeometryNodeStoreNamedAttribute" => {
            opts.literal("Name")?;
        }
        "GeometryNodeSetShadeSmooth" => opts.property("domain", "FACE", &["FACE"])?,
        "GeometryNodeScaleElements" => {
            opts.property("domain", "FACE", &["FACE"])?;
            opts.property("scale_mode", "UNIFORM", &["UNIFORM"])?;
            opts.fixed("Scale Mode", &SocketValue::Str("Uniform".into()))?;
            opts.fixed("Center", &origin)?;
        }
        "GeometryNodeMergeByDistance" => {
            opts.property("mode", "ALL", &["ALL"])?;
            opts.fixed("Mode", &SocketValue::Str("All".into()))?;
            opts.fixed("Selection", &yes)?;
        }
        "GeometryNodeMeshCylinder" | "GeometryNodeMeshCone" => {
            output(out, &["Mesh"])?;
            opts.property("fill_type", "NGON", &["NGON"])?;
            opts.fixed("Fill Segments", &SocketValue::Int(1))?;
        }
        "GeometryNodeMeshCube"
        | "GeometryNodeMeshGrid"
        | "GeometryNodeMeshUVSphere"
        | "GeometryNodeMeshIcoSphere" => output(out, &["Mesh"])?,
        "GeometryNodeDistributePointsOnFaces" => {
            opts.property("distribute_method", "RANDOM", &["RANDOM", "POISSON"])?;
            if node_prop_str(node, "distribute_method", "RANDOM") == "POISSON" {
                opts.fixed("Density Factor", &SocketValue::Float(1.0))?;
            }
        }
        _ => {}
    }
    Ok(())
}
