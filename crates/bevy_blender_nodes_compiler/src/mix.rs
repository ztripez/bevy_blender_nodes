//! Shared socket identity and option decoding for Blender's Mix and legacy Mix RGB.

use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::ColorBlendMode;

pub(crate) enum MixKind {
    Float,
    Color(ColorBlendMode),
    Vector,
    VectorFactor,
    Rotation,
}

pub(crate) struct Mix {
    pub kind: MixKind,
    pub ports: [&'static str; 3],
    pub clamp_factor: bool,
    pub clamp_result: bool,
}

impl Mix {
    pub fn parse(node: &GraphNodeIr) -> Result<Self, String> {
        let legacy = node.bl_idname == "ShaderNodeMixRGB";
        let prop = |key| node.properties.get(key).and_then(SocketValue::as_str);
        let ty = if legacy {
            "RGBA"
        } else {
            prop("data_type").unwrap_or("FLOAT")
        };
        let (kind, ports) = match ty {
            "FLOAT" => (MixKind::Float, ["Factor_Float", "A_Float", "B_Float"]),
            "VECTOR" => match prop("factor_mode").unwrap_or("UNIFORM") {
                "UNIFORM" => (MixKind::Vector, ["Factor_Float", "A_Vector", "B_Vector"]),
                "NON_UNIFORM" => (
                    MixKind::VectorFactor,
                    ["Factor_Vector", "A_Vector", "B_Vector"],
                ),
                mode => return Err(format!("unsupported vector mix factor mode `{mode}`")),
            },
            "ROTATION" => (
                MixKind::Rotation,
                ["Factor_Float", "A_Rotation", "B_Rotation"],
            ),
            "RGBA" => {
                let mode = prop("blend_type").unwrap_or("MIX");
                let mode = ColorBlendMode::from_blender_str(mode)
                    .ok_or_else(|| format!("unsupported color blend mode `{mode}`"))?;
                let inputs = if legacy {
                    ["Fac", "Color1", "Color2"]
                } else {
                    ["Factor_Float", "A_Color", "B_Color"]
                };
                (MixKind::Color(mode), inputs)
            }
            _ => return Err(format!("unsupported Mix data type `{ty}`")),
        };
        // Early fixtures used the plain labels as identifiers. Prefer typed IDs when present.
        let ports = if legacy {
            ports
        } else {
            std::array::from_fn(|i| {
                if node.inputs.iter().any(|s| s.identifier == ports[i]) {
                    ports[i]
                } else {
                    ["Factor", "A", "B"][i]
                }
            })
        };
        Ok(Self {
            kind,
            ports,
            clamp_factor: legacy
                || node
                    .properties
                    .get("clamp_factor")
                    .is_none_or(SocketValue::as_bool),
            clamp_result: ty == "RGBA"
                && node
                    .properties
                    .get(if legacy { "use_clamp" } else { "clamp_result" })
                    .is_some_and(SocketValue::as_bool),
        })
    }
}
