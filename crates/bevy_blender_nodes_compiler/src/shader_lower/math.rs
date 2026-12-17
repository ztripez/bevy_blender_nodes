//! Short-hand builders for composing expression graphs.

use openpbr_core::expr::{
    ColorBlendMode, ExprGraph, ExprId, ExprNode, ScalarBinaryOp, ScalarUnaryOp, VecBinaryOp,
    VecToScalarOp, VecUnaryOp,
};

/// Wraps an [`ExprGraph`] with terse scalar and vector operators.
pub(super) struct Math<'g>(pub &'g mut ExprGraph);

impl Math<'_> {
    pub fn k(&mut self, value: f32) -> ExprId {
        self.0.const_f32(value)
    }

    pub fn bin(&mut self, op: ScalarBinaryOp, a: ExprId, b: ExprId) -> ExprId {
        self.0.binary(op, a, b, false)
    }

    pub fn add(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.bin(ScalarBinaryOp::Add, a, b)
    }

    pub fn sub(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.bin(ScalarBinaryOp::Subtract, a, b)
    }

    pub fn mul(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.bin(ScalarBinaryOp::Multiply, a, b)
    }

    pub fn div(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.bin(ScalarBinaryOp::Divide, a, b)
    }

    pub fn un(&mut self, op: ScalarUnaryOp, a: ExprId) -> ExprId {
        self.0.unary(op, a, false)
    }

    /// `if_true` where the 0/1 `condition` is set, else `if_false`.
    pub fn select(&mut self, condition: ExprId, if_true: ExprId, if_false: ExprId) -> ExprId {
        self.0.push(ExprNode::MixScalar {
            factor: condition,
            a: if_false,
            b: if_true,
            mode: ColorBlendMode::Mix,
            clamp_01: false,
        })
    }

    pub fn vbin(&mut self, op: VecBinaryOp, a: ExprId, b: ExprId) -> ExprId {
        self.0.push(ExprNode::VecBinary { op, lhs: a, rhs: b })
    }

    pub fn vadd(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.vbin(VecBinaryOp::Add, a, b)
    }

    pub fn vsub(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.vbin(VecBinaryOp::Subtract, a, b)
    }

    pub fn cross(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.vbin(VecBinaryOp::Cross, a, b)
    }

    pub fn scale(&mut self, vec: ExprId, scale: ExprId) -> ExprId {
        self.0.push(ExprNode::VecScale { vec, scale })
    }

    pub fn dot(&mut self, a: ExprId, b: ExprId) -> ExprId {
        self.0.push(ExprNode::VecToScalar {
            op: VecToScalarOp::Dot,
            lhs: a,
            rhs: b,
        })
    }

    pub fn length(&mut self, a: ExprId) -> ExprId {
        self.0.push(ExprNode::VecToScalar {
            op: VecToScalarOp::Length,
            lhs: a,
            rhs: a,
        })
    }

    pub fn normalize(&mut self, a: ExprId) -> ExprId {
        self.0.push(ExprNode::VecUnary {
            op: VecUnaryOp::Normalize,
            input: a,
        })
    }

    pub fn component(&mut self, vec: ExprId, index: u8) -> ExprId {
        self.0.push(ExprNode::ExtractComponent { vec, index })
    }

    pub fn combine(&mut self, x: ExprId, y: ExprId, z: ExprId) -> ExprId {
        self.0.push(ExprNode::CombineVec3 { x, y, z })
    }

    /// Rotates `vector` around the unit `axis` by `angle` radians (Rodrigues' formula).
    pub fn rotate(&mut self, vector: ExprId, axis: ExprId, angle: ExprId) -> ExprId {
        let cos = self.un(ScalarUnaryOp::Cos, angle);
        let sin = self.un(ScalarUnaryOp::Sin, angle);
        let one = self.k(1.0);
        let rest = self.sub(one, cos);
        let along = self.dot(axis, vector);
        let along = self.mul(along, rest);
        let turned = self.cross(axis, vector);
        let a = self.scale(vector, cos);
        let b = self.scale(turned, sin);
        let c = self.scale(axis, along);
        let ab = self.vadd(a, b);
        self.vadd(ab, c)
    }
}
