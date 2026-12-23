//! Map Range uses distinct socket identifiers for scalar and vector inputs. Expand
//! the vector form into scalar operations so every backend shares the same semantics.

use crate::geo_lower::{GeoInstr, GeoReg, GeoSsaProgram};
use bevy_blender_nodes_ir::{GraphNodeIr, SocketValue};
use openpbr_core::expr::{ExprGraph, ExprId, ExprNode, MapRangeInterp};

pub(crate) struct MapRange {
    vector: bool,
    interpolation: MapRangeInterp,
    clamp: bool,
}

impl MapRange {
    pub(crate) fn parse(node: &GraphNodeIr) -> Result<Self, &str> {
        let prop = |name| node.properties.get(name).and_then(SocketValue::as_str);
        let vector = match prop("data_type").unwrap_or("FLOAT") {
            "FLOAT" => false,
            "FLOAT_VECTOR" => true,
            ty => return Err(ty),
        };
        let interpolation = match prop("interpolation_type").unwrap_or("LINEAR") {
            "LINEAR" => MapRangeInterp::Linear,
            "STEPPED" => MapRangeInterp::Stepped,
            "SMOOTHSTEP" => MapRangeInterp::Smoothstep,
            "SMOOTHERSTEP" => MapRangeInterp::Smootherstep,
            mode => return Err(mode),
        };
        let clamp = node
            .properties
            .get("clamp")
            .is_none_or(SocketValue::as_bool);
        Ok(Self {
            vector,
            interpolation,
            clamp,
        })
    }

    pub(crate) fn inputs<T: Copy>(&self, mut read: impl FnMut(&str, usize) -> T) -> [T; 6] {
        let ids = if self.vector {
            [
                "Vector",
                "From_Min_FLOAT3",
                "From_Max_FLOAT3",
                "To_Min_FLOAT3",
                "To_Max_FLOAT3",
                "Steps_FLOAT3",
            ]
        } else {
            ["Value", "From Min", "From Max", "To Min", "To Max", "Steps"]
        };
        // A disabled Steps input may be absent from the export. Reuse an existing
        // dependency rather than pulling in a link from an inactive socket.
        let value = read(ids[0], 0);
        std::array::from_fn(|i| {
            if i == 0 || (i == 5 && self.interpolation != MapRangeInterp::Stepped) {
                value
            } else {
                read(ids[i], i)
            }
        })
    }

    pub(crate) fn geometry(&self, inputs: [GeoReg; 6], program: &mut GeoSsaProgram) -> GeoReg {
        let scalar = |[value, from_min, from_max, to_min, to_max, steps]: [GeoReg; 6]| {
            GeoInstr::MapRangeScalar {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                interpolation: self.interpolation,
                clamp: self.clamp,
            }
        };
        if !self.vector {
            return program.push(scalar(inputs));
        }
        let [x, y, z] = [0, 1, 2].map(|component| {
            let parts = inputs.map(|vec| program.push(GeoInstr::SeparateXyz { vec, component }));
            program.push(scalar(parts))
        });
        program.push(GeoInstr::CombineXyz {
            x,
            y,
            z,
            alpha: None,
        })
    }

    pub(crate) fn material(&self, inputs: [ExprId; 6], graph: &mut ExprGraph) -> ExprId {
        let scalar =
            |[value, from_min, from_max, to_min, to_max, steps]: [ExprId; 6]| ExprNode::MapRange {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                interp: self.interpolation,
                clamp: self.clamp,
            };
        if !self.vector {
            return graph.push(scalar(inputs));
        }
        let [x, y, z] = [0, 1, 2].map(|index| {
            let parts = inputs.map(|vec| graph.push(ExprNode::ExtractComponent { vec, index }));
            graph.push(scalar(parts))
        });
        graph.push(ExprNode::CombineVec3 { x, y, z })
    }
}
