//! Shared lowering of Blender's scalar, vector and RGB Curve Mapping nodes.

use crate::geo_lower::{GeoInstr, GeoReg, GeoSsaProgram};
use bevy_blender_nodes_ir::{CurveMapIr, GraphNodeIr};
use openpbr_core::expr::{ColorBlendMode, ExprGraph, ExprId, ExprNode};

pub(crate) trait CurveBuilder {
    type Reg: Copy;
    fn one(&mut self) -> Self::Reg;
    fn channel(&mut self, vec: Self::Reg, index: u8) -> Self::Reg;
    fn lookup(
        &mut self,
        factor: Self::Reg,
        value: Self::Reg,
        map: &CurveMapIr,
        i: usize,
    ) -> Self::Reg;
    fn mix_channels(
        &mut self,
        factor: Self::Reg,
        value: Self::Reg,
        channels: [Self::Reg; 3],
    ) -> Self::Reg;

    fn lower_curves(
        &mut self,
        node: &GraphNodeIr,
        factor: Self::Reg,
        value: Self::Reg,
    ) -> Result<Self::Reg, String> {
        let count = match node.bl_idname.as_str() {
            "ShaderNodeFloatCurve" => 1,
            "ShaderNodeVectorCurve" => 3,
            _ => 4,
        };
        let map = node.curve_map.as_ref().ok_or("missing curve mapping")?;
        if map.curves.len() != count || map.curves.iter().any(|channel| channel.len() < 2) {
            return Err(format!(
                "expected {count} curve channels with at least two points each"
            ));
        }
        if !map.tables.is_empty()
            && (map.tables.len() != count || map.tables.iter().any(|t| !t.is_valid()))
        {
            return Err(format!("expected {count} valid sampled curve tables"));
        }
        if count == 1 {
            return Ok(self.lookup(factor, value, map, 0));
        }
        let one = self.one();
        let channels = [0u8, 1, 2].map(|i| {
            let mut x = self.channel(value, i);
            // BKE_curvemapping_evaluateRGBF applies the combined curve BEFORE R, G, B.
            if count == 4 {
                x = self.lookup(one, x, map, 3);
            }
            self.lookup(one, x, map, usize::from(i))
        });
        // The factor mixes with the original input, not the combined curve's result.
        Ok(self.mix_channels(factor, value, channels))
    }
}

impl CurveBuilder for ExprGraph {
    type Reg = ExprId;
    fn one(&mut self) -> ExprId {
        self.const_f32(1.0)
    }
    fn channel(&mut self, vec: ExprId, index: u8) -> ExprId {
        self.push(ExprNode::ExtractComponent { vec, index })
    }
    fn lookup(&mut self, factor: ExprId, value: ExprId, map: &CurveMapIr, i: usize) -> ExprId {
        self.push(ExprNode::FloatCurve {
            factor,
            value,
            points: map.curves[i].clone(),
            table: map.tables.get(i).cloned(),
        })
    }
    fn mix_channels(&mut self, factor: ExprId, a: ExprId, [x, y, z]: [ExprId; 3]) -> ExprId {
        let b = self.push(ExprNode::CombineVec3 { x, y, z });
        self.push(ExprNode::MixVec3 {
            factor,
            a,
            b,
            mode: ColorBlendMode::Mix,
            clamp_01: false,
            unclamped_factor: true,
        })
    }
}

impl CurveBuilder for GeoSsaProgram {
    type Reg = GeoReg;
    fn one(&mut self) -> GeoReg {
        self.push(GeoInstr::ConstFloat(1.0))
    }
    fn channel(&mut self, vec: GeoReg, component: u8) -> GeoReg {
        self.push(GeoInstr::SeparateXyz { vec, component })
    }
    fn lookup(&mut self, factor: GeoReg, value: GeoReg, map: &CurveMapIr, i: usize) -> GeoReg {
        self.push(GeoInstr::FloatCurve {
            factor,
            value,
            curve: CurveMapIr {
                curves: vec![map.curves[i].clone()],
                tables: map.tables.get(i).cloned().into_iter().collect(),
            },
        })
    }
    fn mix_channels(&mut self, factor: GeoReg, a: GeoReg, [x, y, z]: [GeoReg; 3]) -> GeoReg {
        let b = self.push(GeoInstr::CombineXyz {
            x,
            y,
            z,
            alpha: None,
        });
        self.push(GeoInstr::MixVec3 {
            factor,
            a,
            b,
            mode: ColorBlendMode::Mix,
            clamp_factor: false,
            clamp_result: false,
            color: false,
        })
    }
}
