//! MaterialX `1.39` (`open_pbr_surface` `1.1.1` and `1.1.2`) reader, validator, length-unit
//! normalizer, constant folder, and procedural `nodegraph` lowerer.

use crate::{
    Input, OpenPbrSurface, TextureBinding, TextureEncoding, WrapMode,
    expr::{ColorBlendMode, ExprGraph, ExprId, ExprNode, ScalarBinaryOp},
};
use roxmltree::{Document, Node};
use thiserror::Error;

/// Errors returned while parsing, validating, or lowering a MaterialX `1.39` document.
#[derive(Debug, Error)]
pub enum MaterialXError {
    /// Underlying XML syntax error.
    #[error("invalid MaterialX XML: {0}")]
    Xml(#[from] roxmltree::Error),
    /// Root element is not `<materialx version="1.39">`.
    #[error("expected root <materialx version=\"1.39\">, found <{tag}> version={version:?}")]
    InvalidRoot {
        /// Actual XML root tag name.
        tag: String,
        /// Actual `version` attribute, if present.
        version: Option<String>,
    },
    /// Requested surface material or shader element does not exist.
    #[error("material `{0}` not found in MaterialX document")]
    MaterialNotFound(String),
    /// `<open_pbr_surface>` declared an unsupported OpenPBR specification version.
    #[error("unsupported OpenPBR version `{0}` (expected 1.1.1 or 1.1.2)")]
    UnsupportedSurfaceVersion(String),
    /// `<open_pbr_surface>` specified an input port outside the supported 32-input profile.
    #[error("unsupported or out-of-profile OpenPBR input `{port}` on `{material}`")]
    UnsupportedOpenPbrInput {
        /// Name of the rejected material.
        material: String,
        /// Name of the out-of-profile OpenPBR input port.
        port: String,
    },
    /// Encountered an unsupported MaterialX node tag inside a `nodegraph`.
    #[error("unsupported MaterialX node `<{tag}>` (`{name}`)")]
    UnsupportedNode {
        /// XML element tag name.
        tag: String,
        /// Node `name` attribute.
        name: String,
    },
    /// Malformed numeric literal or unknown physical unit attribute.
    #[error("invalid value `{value}` for `{field}`: {reason}")]
    InvalidValue {
        /// Input or attribute name.
        field: String,
        /// Raw string value.
        value: String,
        /// Human-readable parse failure reason.
        reason: String,
    },
    /// Missing `nodename`/`nodegraph` target or cyclic reference.
    #[error("cycle or missing node `{0}` in MaterialX graph")]
    BrokenReference(String),
}

/// Imported MaterialX surface lowered into [`OpenPbrSurface`] and [`ExprGraph`].
#[derive(Debug, Clone)]
pub struct ImportedMaterialX {
    /// Selected surface material name.
    pub material_name: String,
    /// Declared `version` attribute on `<open_pbr_surface>` (`"1.1.1"` or `"1.1.2"`).
    pub source_openpbr_version: String,
    /// Lowered OpenPBR `1.1.2` surface definition.
    pub surface: OpenPbrSurface,
    /// Procedural expression DAG referenced by [`Self::surface`].
    pub expressions: ExprGraph,
    /// Non-fatal upgrade or normalization notes recorded during import.
    pub notes: Vec<String>,
}

/// Lists all selectable `<surfacematerial>` (or standalone `surfaceshader`) names in a MaterialX `1.39` XML string.
///
/// # Errors
///
/// Returns [`MaterialXError::Xml`] if `xml` is malformed, or [`MaterialXError::InvalidRoot`] if
/// the root element is not `<materialx version="1.39">`.
pub fn list_materialx_materials(xml: &str) -> Result<Vec<String>, MaterialXError> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    validate_root(root)?;
    let mut names: Vec<String> = root
        .children()
        .filter(|n| n.has_tag_name("surfacematerial"))
        .filter_map(|n| n.attribute("name").map(String::from))
        .collect();
    if names.is_empty() {
        names = root
            .children()
            .filter(|n| n.attribute("type") == Some("surfaceshader"))
            .filter_map(|n| n.attribute("name").map(String::from))
            .collect();
    }
    Ok(names)
}

/// Imports `material_name` from a MaterialX `1.39` XML string into [`OpenPbrSurface`] + [`ExprGraph`].
///
/// # Errors
///
/// Returns [`MaterialXError`] if XML parsing fails, the document version is not `1.39`,
/// `material_name` is missing, the shader is not `<open_pbr_surface>` `1.1.1`/`1.1.2`,
/// an out-of-profile OpenPBR port (such as dispersion) is present, or a referenced node is invalid.
pub fn import_materialx_str(
    xml: &str,
    material_name: &str,
) -> Result<ImportedMaterialX, MaterialXError> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    validate_root(root)?;

    let shader_node = resolve_shader_node(root, material_name)?;
    if !shader_node.has_tag_name("open_pbr_surface") {
        return Err(MaterialXError::UnsupportedNode {
            tag: shader_node.tag_name().name().to_string(),
            name: material_name.to_string(),
        });
    }
    let version = shader_node.attribute("version").unwrap_or("");
    if version != "1.1.1" && version != "1.1.2" {
        return Err(MaterialXError::UnsupportedSurfaceVersion(
            version.to_string(),
        ));
    }

    let mut notes = Vec::new();
    if version == "1.1.1" {
        notes.push("Upgraded compatible OpenPBR 1.1.1 surface to 1.1.2 profile".to_string());
    }

    let mut surface = OpenPbrSurface::new(material_name);
    let mut graph = ExprGraph::new();

    for input in shader_node.children().filter(Node::is_element) {
        if !input.has_tag_name("input") {
            continue;
        }
        let port = input.attribute("name").unwrap_or("");
        if !OpenPbrSurface::NAMED_OPENPBR_INPUTS.contains(&port) {
            return Err(MaterialXError::UnsupportedOpenPbrInput {
                material: material_name.to_string(),
                port: port.to_string(),
            });
        }
        apply_shader_input(root, input, port, &mut surface, &mut graph)?;
    }

    Ok(ImportedMaterialX {
        material_name: material_name.to_string(),
        source_openpbr_version: version.to_string(),
        surface,
        expressions: graph,
        notes,
    })
}

fn validate_root(root: Node<'_, '_>) -> Result<(), MaterialXError> {
    let ver = root.attribute("version");
    if !root.has_tag_name("materialx") || ver != Some("1.39") {
        return Err(MaterialXError::InvalidRoot {
            tag: root.tag_name().name().to_string(),
            version: ver.map(String::from),
        });
    }
    Ok(())
}

fn find_named<'a, 'b>(parent: Node<'a, 'b>, name: &str) -> Result<Node<'a, 'b>, MaterialXError> {
    parent
        .children()
        .find(|n| n.is_element() && n.attribute("name") == Some(name))
        .ok_or_else(|| MaterialXError::BrokenReference(name.to_string()))
}

fn resolve_shader_node<'a, 'b>(
    root: Node<'a, 'b>,
    material_name: &str,
) -> Result<Node<'a, 'b>, MaterialXError> {
    let candidate = root
        .children()
        .find(|n| n.is_element() && n.attribute("name") == Some(material_name))
        .ok_or_else(|| MaterialXError::MaterialNotFound(material_name.to_string()))?;

    if candidate.has_tag_name("surfacematerial") {
        let shader_in = candidate
            .children()
            .find(|n| n.has_tag_name("input") && n.attribute("name") == Some("surfaceshader"))
            .ok_or_else(|| {
                MaterialXError::BrokenReference(format!("{material_name}.surfaceshader"))
            })?;
        let shader_name = shader_in.attribute("nodename").ok_or_else(|| {
            MaterialXError::BrokenReference(format!("{material_name}.surfaceshader@nodename"))
        })?;
        find_named(root, shader_name)
    } else {
        Ok(candidate)
    }
}

fn unit_scale_for_port(port: &str, unit: Option<&str>) -> Result<f32, MaterialXError> {
    let Some(u) = unit else {
        return Ok(1.0);
    };
    let meters = match u {
        "meter" | "m" => 1.0,
        "centimeter" | "cm" => 0.01,
        "millimeter" | "mm" => 0.001,
        "micrometer" | "um" | "µm" => 1e-6,
        "nanometer" | "nm" => 1e-9,
        other => {
            return Err(MaterialXError::InvalidValue {
                field: port.to_string(),
                value: other.to_string(),
                reason: "unknown length unit".to_string(),
            });
        }
    };
    if port == "thin_film_thickness" {
        Ok(meters * 1e6)
    } else {
        Ok(meters)
    }
}

fn parse_f32_str(field: &str, s: &str) -> Result<f32, MaterialXError> {
    s.trim()
        .parse::<f32>()
        .map_err(|e| MaterialXError::InvalidValue {
            field: field.to_string(),
            value: s.to_string(),
            reason: e.to_string(),
        })
}

fn parse_vec2_str(field: &str, s: &str) -> Result<[f32; 2], MaterialXError> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 2 {
        return Err(MaterialXError::InvalidValue {
            field: field.to_string(),
            value: s.to_string(),
            reason: "expected 2 comma-separated floats".to_string(),
        });
    }
    Ok([
        parse_f32_str(field, parts[0])?,
        parse_f32_str(field, parts[1])?,
    ])
}

fn parse_vec3_str(field: &str, s: &str) -> Result<[f32; 3], MaterialXError> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 3 {
        return Err(MaterialXError::InvalidValue {
            field: field.to_string(),
            value: s.to_string(),
            reason: "expected 3 comma-separated floats".to_string(),
        });
    }
    Ok([
        parse_f32_str(field, parts[0])?,
        parse_f32_str(field, parts[1])?,
        parse_f32_str(field, parts[2])?,
    ])
}

fn resolve_connection<'a, 'b>(
    root: Node<'a, 'b>,
    scope: Node<'a, 'b>,
    input: Node<'a, 'b>,
) -> Result<(Node<'a, 'b>, Node<'a, 'b>), MaterialXError> {
    if let Some(ng_name) = input.attribute("nodegraph") {
        let ng = find_named(root, ng_name)?;
        let out_el = if let Some(out_name) = input.attribute("output") {
            find_named(ng, out_name)?
        } else {
            ng.children()
                .find(|n| n.has_tag_name("output"))
                .ok_or_else(|| MaterialXError::BrokenReference(format!("{ng_name}.<output>")))?
        };
        let target_name = out_el
            .attribute("nodename")
            .ok_or_else(|| MaterialXError::BrokenReference(format!("{ng_name}.output")))?;
        Ok((ng, find_named(ng, target_name)?))
    } else if let Some(node_name) = input.attribute("nodename") {
        Ok((scope, find_named(scope, node_name)?))
    } else {
        Err(MaterialXError::BrokenReference(
            input.attribute("name").unwrap_or("?").to_string(),
        ))
    }
}

fn lower_mtlx_input_expr(
    root: Node<'_, '_>,
    scope: Node<'_, '_>,
    input: Node<'_, '_>,
    scale: f32,
    graph: &mut ExprGraph,
    depth: usize,
) -> Result<ExprId, MaterialXError> {
    if depth > 64 {
        return Err(MaterialXError::BrokenReference("graph cycle".to_string()));
    }
    if let Some(val_str) = input.attribute("value") {
        let ty = input.attribute("type").unwrap_or("float");
        return match ty {
            "color3" | "vector3" => {
                let v = parse_vec3_str(ty, val_str)?;
                Ok(graph.const_vec3([v[0] * scale, v[1] * scale, v[2] * scale]))
            }
            "boolean" => Ok(graph.push(ExprNode::ConstBool(val_str.trim() == "true"))),
            _ => Ok(graph.const_f32(parse_f32_str(ty, val_str)? * scale)),
        };
    }
    let (next_scope, node) = resolve_connection(root, scope, input)?;
    lower_mtlx_node(root, next_scope, node, scale, graph, depth + 1)
}

fn child_input<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children()
        .find(|c| c.has_tag_name("input") && c.attribute("name") == Some(name))
}

fn lower_mtlx_node(
    root: Node<'_, '_>,
    scope: Node<'_, '_>,
    node: Node<'_, '_>,
    scale: f32,
    graph: &mut ExprGraph,
    depth: usize,
) -> Result<ExprId, MaterialXError> {
    let tag = node.tag_name().name();
    let name = node.attribute("name").unwrap_or("unnamed");
    match tag {
        "constant" => {
            let val_in = child_input(node, "value")
                .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.value")))?;
            lower_mtlx_input_expr(root, scope, val_in, scale, graph, depth + 1)
        }
        "add" | "subtract" | "multiply" | "divide" => {
            lower_mtlx_arith(tag, name, root, scope, node, scale, graph, depth)
        }
        "mix" => lower_mtlx_mix(name, root, scope, node, scale, graph, depth),
        "checkerboard" => lower_mtlx_checkerboard(root, scope, node, graph, depth),
        "image" => lower_mtlx_image(name, node, graph),
        "normalmap" => {
            let inner = child_input(node, "in")
                .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.in")))?;
            let expr = lower_mtlx_input_expr(root, scope, inner, 1.0, graph, depth + 1)?;
            if let Some(ExprNode::Texture(mut tex)) = graph.get(expr).cloned() {
                tex.encoding = TextureEncoding::TangentNormal;
                Ok(graph.push(ExprNode::Texture(tex)))
            } else {
                Ok(expr)
            }
        }
        other => Err(MaterialXError::UnsupportedNode {
            tag: other.to_string(),
            name: name.to_string(),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_mtlx_arith(
    tag: &str,
    name: &str,
    root: Node<'_, '_>,
    scope: Node<'_, '_>,
    node: Node<'_, '_>,
    scale: f32,
    graph: &mut ExprGraph,
    depth: usize,
) -> Result<ExprId, MaterialXError> {
    let op = match tag {
        "add" => ScalarBinaryOp::Add,
        "subtract" => ScalarBinaryOp::Subtract,
        "multiply" => ScalarBinaryOp::Multiply,
        _ => ScalarBinaryOp::Divide,
    };
    let in1 = child_input(node, "in1")
        .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.in1")))?;
    let in2 = child_input(node, "in2")
        .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.in2")))?;
    let a = lower_mtlx_input_expr(root, scope, in1, 1.0, graph, depth + 1)?;
    let b = lower_mtlx_input_expr(root, scope, in2, 1.0, graph, depth + 1)?;
    let out = graph.binary(op, a, b, false);
    if (scale - 1.0).abs() > 1e-7 {
        let s = graph.const_f32(scale);
        Ok(graph.binary(ScalarBinaryOp::Multiply, out, s, false))
    } else {
        Ok(out)
    }
}

fn lower_mtlx_mix(
    name: &str,
    root: Node<'_, '_>,
    scope: Node<'_, '_>,
    node: Node<'_, '_>,
    scale: f32,
    graph: &mut ExprGraph,
    depth: usize,
) -> Result<ExprId, MaterialXError> {
    let fg_in = child_input(node, "fg")
        .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.fg")))?;
    let bg_in = child_input(node, "bg")
        .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.bg")))?;
    let mix_in = child_input(node, "mix")
        .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.mix")))?;
    let fg = lower_mtlx_input_expr(root, scope, fg_in, scale, graph, depth + 1)?;
    let bg = lower_mtlx_input_expr(root, scope, bg_in, scale, graph, depth + 1)?;
    let factor = lower_mtlx_input_expr(root, scope, mix_in, 1.0, graph, depth + 1)?;
    let is_vec = matches!(node.attribute("type"), Some("color3" | "vector3"));
    if is_vec {
        Ok(graph.mix_vec3(factor, bg, fg, ColorBlendMode::Mix, false))
    } else if let (
        Some(&ExprNode::ConstFloat(t)),
        Some(&ExprNode::ConstFloat(b_val)),
        Some(&ExprNode::ConstFloat(f_val)),
    ) = (graph.get(factor), graph.get(bg), graph.get(fg))
    {
        Ok(graph.const_f32(b_val + (f_val - b_val) * t))
    } else {
        Ok(graph.push(ExprNode::MixScalar {
            factor,
            a: bg,
            b: fg,
            mode: ColorBlendMode::Mix,
            clamp_01: false,
        }))
    }
}

fn lower_mtlx_checkerboard(
    root: Node<'_, '_>,
    scope: Node<'_, '_>,
    node: Node<'_, '_>,
    graph: &mut ExprGraph,
    depth: usize,
) -> Result<ExprId, MaterialXError> {
    let c1 = match child_input(node, "color1") {
        Some(i) => lower_mtlx_input_expr(root, scope, i, 1.0, graph, depth + 1)?,
        None => graph.const_vec3([1.0, 1.0, 1.0]),
    };
    let c2 = match child_input(node, "color2") {
        Some(i) => lower_mtlx_input_expr(root, scope, i, 1.0, graph, depth + 1)?,
        None => graph.const_vec3([0.0, 0.0, 0.0]),
    };
    let uv_tiling = match child_input(node, "uvtiling").and_then(|i| i.attribute("value")) {
        Some(s) => parse_vec2_str("uvtiling", s)?,
        None => [8.0, 8.0],
    };
    let uv_offset = match child_input(node, "uvoffset").and_then(|i| i.attribute("value")) {
        Some(s) => parse_vec2_str("uvoffset", s)?,
        None => [0.0, 0.0],
    };
    Ok(graph.push(ExprNode::Checkerboard2d {
        color1: c1,
        color2: c2,
        uv_tiling,
        uv_offset,
    }))
}

fn lower_mtlx_image(
    name: &str,
    node: Node<'_, '_>,
    graph: &mut ExprGraph,
) -> Result<ExprId, MaterialXError> {
    let file_in = child_input(node, "file")
        .and_then(|i| i.attribute("value"))
        .ok_or_else(|| MaterialXError::BrokenReference(format!("{name}.file")))?;
    let colorspace = node
        .attribute("colorspace")
        .or_else(|| child_input(node, "file").and_then(|i| i.attribute("colorspace")));
    let encoding = if colorspace == Some("srgb_texture") {
        TextureEncoding::Srgb
    } else {
        TextureEncoding::Linear
    };
    let wrap = match child_input(node, "uaddressmode").and_then(|i| i.attribute("value")) {
        Some("clamp") => WrapMode::Clamp,
        Some("mirror") => WrapMode::Mirror,
        _ => WrapMode::Periodic,
    };
    Ok(graph.push(ExprNode::Texture(TextureBinding {
        slot_name: name.to_string(),
        relative_path: Some(file_in.to_string()),
        encoding,
        wrap,
        swizzle: crate::TextureSwizzle::Rgb,
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
    })))
}

fn expr_to_scalar_input(id: ExprId, graph: &ExprGraph) -> Input<f32> {
    match graph.get(id) {
        Some(ExprNode::ConstFloat(v)) => Input::Constant(*v),
        Some(ExprNode::Texture(tex)) => Input::Texture(tex.clone()),
        Some(ExprNode::Attribute(attr)) => Input::Attribute(attr.clone()),
        _ => Input::Expression(id),
    }
}

fn expr_to_vec3_input(id: ExprId, graph: &ExprGraph) -> Input<[f32; 3]> {
    match graph.get(id) {
        Some(ExprNode::ConstVec3(v)) => Input::Constant(*v),
        Some(ExprNode::Texture(tex)) => Input::Texture(tex.clone()),
        Some(ExprNode::Attribute(attr)) => Input::Attribute(attr.clone()),
        _ => Input::Expression(id),
    }
}

fn expr_to_bool_input(id: ExprId, graph: &ExprGraph) -> Input<bool> {
    match graph.get(id) {
        Some(ExprNode::ConstBool(b)) => Input::Constant(*b),
        _ => Input::Expression(id),
    }
}

fn apply_shader_input(
    root: Node<'_, '_>,
    input: Node<'_, '_>,
    port: &str,
    surface: &mut OpenPbrSurface,
    graph: &mut ExprGraph,
) -> Result<(), MaterialXError> {
    let scale = unit_scale_for_port(port, input.attribute("unit"))?;
    let id = lower_mtlx_input_expr(root, root, input, scale, graph, 0)?;

    match port {
        "base_color" => surface.base_color = expr_to_vec3_input(id, graph),
        "base_metalness" => surface.base_metalness = expr_to_scalar_input(id, graph),
        "specular_roughness" => surface.specular_roughness = expr_to_scalar_input(id, graph),
        "specular_ior" => surface.specular_ior = expr_to_scalar_input(id, graph),
        "specular_color" => surface.specular_color = expr_to_vec3_input(id, graph),
        "specular_roughness_anisotropy" => {
            surface.specular_roughness_anisotropy = expr_to_scalar_input(id, graph);
        }
        "geometry_tangent" => surface.geometry_tangent = expr_to_vec3_input(id, graph),
        "coat_weight" => surface.coat_weight = expr_to_scalar_input(id, graph),
        "coat_color" => surface.coat_color = expr_to_vec3_input(id, graph),
        "coat_roughness" => surface.coat_roughness = expr_to_scalar_input(id, graph),
        "coat_ior" => surface.coat_ior = expr_to_scalar_input(id, graph),
        "coat_darkening" => surface.coat_darkening = expr_to_scalar_input(id, graph),
        "fuzz_weight" => surface.fuzz_weight = expr_to_scalar_input(id, graph),
        "fuzz_color" => surface.fuzz_color = expr_to_vec3_input(id, graph),
        "fuzz_roughness" => surface.fuzz_roughness = expr_to_scalar_input(id, graph),
        "thin_film_weight" => surface.thin_film_weight = expr_to_scalar_input(id, graph),
        "thin_film_thickness" => surface.thin_film_thickness = expr_to_scalar_input(id, graph),
        "thin_film_ior" => surface.thin_film_ior = expr_to_scalar_input(id, graph),
        "subsurface_weight" => surface.subsurface_weight = expr_to_scalar_input(id, graph),
        "subsurface_color" => surface.subsurface_color = expr_to_vec3_input(id, graph),
        "subsurface_radius" => surface.subsurface_radius = expr_to_scalar_input(id, graph),
        "subsurface_radius_scale" => {
            surface.subsurface_radius_scale = expr_to_vec3_input(id, graph);
        }
        "subsurface_scatter_anisotropy" => {
            surface.subsurface_scatter_anisotropy = expr_to_scalar_input(id, graph);
        }
        "transmission_weight" => surface.transmission_weight = expr_to_scalar_input(id, graph),
        "transmission_color" => surface.transmission_color = expr_to_vec3_input(id, graph),
        "transmission_depth" => surface.transmission_depth = expr_to_scalar_input(id, graph),
        "geometry_thin_walled" => surface.geometry_thin_walled = expr_to_bool_input(id, graph),
        "emission_luminance" => surface.emission_luminance = expr_to_scalar_input(id, graph),
        "emission_color" => surface.emission_color = expr_to_vec3_input(id, graph),
        "geometry_opacity" => surface.geometry_opacity = expr_to_scalar_input(id, graph),
        "geometry_normal" => surface.geometry_normal = expr_to_vec3_input(id, graph),
        "geometry_coat_normal" => surface.geometry_coat_normal = expr_to_vec3_input(id, graph),
        _ => {}
    }
    Ok(())
}
