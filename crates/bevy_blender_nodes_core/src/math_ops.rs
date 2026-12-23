//! Complete ports of Blender `ShaderNodeMath`, `ShaderNodeVectorMath`, `FunctionNodeBooleanMath`,
//! `FunctionNodeIntegerMath`, and `FunctionNodeCompare`.

use bevy_math::Vec3;
use openpbr_core::{
    expr::VecTernaryOp,
    math::{eval_vector_ternary, vector_power, vector_sign, vector_snap},
};
use serde::{Deserialize, Serialize};

/// All scalar operations supported by Blender 5.x `ShaderNodeMath`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlenderMathOp {
    /// `a + b`
    Add,
    /// `a - b`
    Subtract,
    /// `a * b`
    Multiply,
    /// Safe `a / b` (`0` when `b == 0`).
    Divide,
    /// `a * b + c`
    MultiplyAdd,
    /// `a ^ b`
    Power,
    /// `log_b(a)`
    Logarithm,
    /// `sqrt(a)`
    Sqrt,
    /// `1 / sqrt(a)`
    InverseSqrt,
    /// `|a|`
    Absolute,
    /// `e ^ a`
    Exponent,
    /// `min(a, b)`
    Minimum,
    /// `max(a, b)`
    Maximum,
    /// `1.0` if `a < b` else `0.0`.
    LessThan,
    /// `1.0` if `a > b` else `0.0`.
    GreaterThan,
    /// Signum of `a`.
    Sign,
    /// `1.0` if `|a - b| <= max(c, 1e-5)` else `0.0`.
    Compare,
    /// Polynomial smooth minimum of `a` and `b` with distance `c`.
    SmoothMin,
    /// Polynomial smooth maximum of `a` and `b` with distance `c`.
    SmoothMax,
    /// Round half-up `floor(a + 0.5)`.
    Round,
    /// `floor(a)`
    Floor,
    /// `ceil(a)`
    Ceil,
    /// `trunc(a)`
    Trunc,
    /// `a - floor(a)`
    Fract,
    /// Truncated remainder `a % b`.
    Modulo,
    /// Euclidean modulo `rem_euclid(a, b)`.
    FlooredModulo,
    /// Periodic wrap of `a` into `[c, b)`.
    Wrap,
    /// Grid snap `floor(a / b) * b`.
    Snap,
    /// Ping-pong triangle wave with scale `b`.
    PingPong,
    /// `sin(a)`
    Sine,
    /// `cos(a)`
    Cosine,
    /// `tan(a)`
    Tangent,
    /// `asin(clamp(a, -1, 1))`
    Arcsine,
    /// `acos(clamp(a, -1, 1))`
    Arccosine,
    /// `atan(a)`
    Arctangent,
    /// `atan2(a, b)`
    Arctan2,
    /// `sinh(a)`
    Sinh,
    /// `cosh(a)`
    Cosh,
    /// `tanh(a)`
    Tanh,
    /// Degrees to radians.
    Radians,
    /// Radians to degrees.
    Degrees,
}

impl BlenderMathOp {
    /// Parses a Blender `ShaderNodeMath.operation` identifier.
    pub fn from_blender_str(s: &str) -> Option<Self> {
        Some(match s {
            "ADD" => Self::Add,
            "SUBTRACT" => Self::Subtract,
            "MULTIPLY" => Self::Multiply,
            "DIVIDE" => Self::Divide,
            "MULTIPLY_ADD" => Self::MultiplyAdd,
            "POWER" => Self::Power,
            "LOGARITHM" => Self::Logarithm,
            "SQRT" => Self::Sqrt,
            "INVERSE_SQRT" => Self::InverseSqrt,
            "ABSOLUTE" => Self::Absolute,
            "EXPONENT" => Self::Exponent,
            "MINIMUM" => Self::Minimum,
            "MAXIMUM" => Self::Maximum,
            "LESS_THAN" => Self::LessThan,
            "GREATER_THAN" => Self::GreaterThan,
            "SIGN" => Self::Sign,
            "COMPARE" => Self::Compare,
            "SMOOTH_MIN" => Self::SmoothMin,
            "SMOOTH_MAX" => Self::SmoothMax,
            "ROUND" => Self::Round,
            "FLOOR" => Self::Floor,
            "CEIL" => Self::Ceil,
            "TRUNC" => Self::Trunc,
            "FRACT" => Self::Fract,
            "MODULO" => Self::Modulo,
            "FLOORED_MODULO" => Self::FlooredModulo,
            "WRAP" => Self::Wrap,
            "SNAP" => Self::Snap,
            "PINGPONG" => Self::PingPong,
            "SINE" => Self::Sine,
            "COSINE" => Self::Cosine,
            "TANGENT" => Self::Tangent,
            "ARCSINE" => Self::Arcsine,
            "ARCCOSINE" => Self::Arccosine,
            "ARCTANGENT" => Self::Arctangent,
            "ARCTAN2" => Self::Arctan2,
            "SINH" => Self::Sinh,
            "COSH" => Self::Cosh,
            "TANH" => Self::Tanh,
            "RADIANS" => Self::Radians,
            "DEGREES" => Self::Degrees,
            _ => return None,
        })
    }
}

/// Evaluates Blender `ShaderNodeMath` with up to 3 scalar inputs `(a, b, c)` and optional `[0, 1]` clamp.
pub fn eval_blender_math(op: BlenderMathOp, a: f32, b: f32, c: f32, clamp: bool) -> f32 {
    let raw = match op {
        BlenderMathOp::Add => a + b,
        BlenderMathOp::Subtract => a - b,
        BlenderMathOp::Multiply => a * b,
        BlenderMathOp::Divide => {
            if b == 0.0 {
                0.0
            } else {
                a / b
            }
        }
        BlenderMathOp::MultiplyAdd => a.mul_add(b, c),
        BlenderMathOp::Power => {
            if (a < 0.0 && b.fract() != 0.0) || (a == 0.0 && b <= 0.0) {
                0.0
            } else {
                a.powf(b)
            }
        }
        BlenderMathOp::Logarithm => {
            if a <= 0.0 || b <= 0.0 || (b - 1.0).abs() <= f32::EPSILON {
                0.0
            } else {
                a.ln() / b.ln()
            }
        }
        BlenderMathOp::Sqrt => {
            if a > 0.0 {
                a.sqrt()
            } else {
                0.0
            }
        }
        BlenderMathOp::InverseSqrt => {
            if a > 0.0 {
                1.0 / a.sqrt()
            } else {
                0.0
            }
        }
        BlenderMathOp::Absolute => a.abs(),
        BlenderMathOp::Exponent => a.exp(),
        BlenderMathOp::Minimum => a.min(b),
        BlenderMathOp::Maximum => a.max(b),
        BlenderMathOp::LessThan => {
            if a < b {
                1.0
            } else {
                0.0
            }
        }
        BlenderMathOp::GreaterThan => {
            if a > b {
                1.0
            } else {
                0.0
            }
        }
        BlenderMathOp::Sign => {
            if a > 0.0 {
                1.0
            } else if a < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        other => eval_blender_math_ext(other, a, b, c),
    };
    if clamp { raw.clamp(0.0, 1.0) } else { raw }
}

fn eval_blender_math_ext(op: BlenderMathOp, a: f32, b: f32, c: f32) -> f32 {
    match op {
        BlenderMathOp::Compare => {
            if (a - b).abs() <= c.max(1e-5) {
                1.0
            } else {
                0.0
            }
        }
        BlenderMathOp::SmoothMin => {
            if c > 0.0 {
                let h = (c - (a - b).abs()).max(0.0) / c;
                a.min(b) - h * h * c * 0.25
            } else {
                a.min(b)
            }
        }
        BlenderMathOp::SmoothMax => {
            if c > 0.0 {
                let h = (c - (a - b).abs()).max(0.0) / c;
                a.max(b) + h * h * c * 0.25
            } else {
                a.max(b)
            }
        }
        BlenderMathOp::Round => (a + 0.5).floor(),
        BlenderMathOp::Floor => a.floor(),
        BlenderMathOp::Ceil => a.ceil(),
        BlenderMathOp::Trunc => a.trunc(),
        BlenderMathOp::Fract => a - a.floor(),
        BlenderMathOp::Modulo => {
            if b == 0.0 {
                0.0
            } else {
                a % b
            }
        }
        BlenderMathOp::FlooredModulo => {
            if b == 0.0 {
                0.0
            } else {
                a.rem_euclid(b)
            }
        }
        BlenderMathOp::Wrap => {
            // Blender `WRAP`: `a` wrapped into `[c, b)` (`b = Max`, `c = Min`).
            let range = b - c;
            if range.abs() < 1e-12 {
                c
            } else {
                a - (range * ((a - c) / range).floor())
            }
        }
        BlenderMathOp::Snap => {
            if b == 0.0 {
                0.0
            } else {
                (a / b).floor() * b
            }
        }
        BlenderMathOp::PingPong => {
            if b == 0.0 {
                0.0
            } else {
                let t = ((a - b) / (2.0 * b)).fract();
                let u = if t < 0.0 { t + 1.0 } else { t };
                (u * 2.0 - 1.0).abs() * b
            }
        }
        BlenderMathOp::Sine => a.sin(),
        BlenderMathOp::Cosine => a.cos(),
        BlenderMathOp::Tangent => a.tan(),
        BlenderMathOp::Arcsine => a.clamp(-1.0, 1.0).asin(),
        BlenderMathOp::Arccosine => a.clamp(-1.0, 1.0).acos(),
        BlenderMathOp::Arctangent => a.atan(),
        BlenderMathOp::Arctan2 => a.atan2(b),
        BlenderMathOp::Sinh => a.sinh(),
        BlenderMathOp::Cosh => a.cosh(),
        BlenderMathOp::Tanh => a.tanh(),
        BlenderMathOp::Radians => a.to_radians(),
        BlenderMathOp::Degrees => a.to_degrees(),
        _ => 0.0,
    }
}

/// All vector operations supported by Blender 5.x `ShaderNodeVectorMath`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlenderVecMathOp {
    /// `a + b`
    Add,
    /// `a - b`
    Subtract,
    /// Component-wise `a * b`.
    Multiply,
    /// Safe component-wise `a / b`.
    Divide,
    /// Component-wise `a * b + c`.
    MultiplyAdd,
    /// 3D cross product `a × b`.
    CrossProduct,
    /// Projection of `a` onto `b`.
    Project,
    /// Reflection of `a` across `normalize(b)`.
    Reflect,
    /// Snell refraction of `a` across normal `b` with IOR ratio `scale`.
    Refract,
    /// `a` if `dot(b, c) < 0` else `-a`.
    Faceforward,
    /// Scalar dot product `dot(a, b)`.
    DotProduct,
    /// Euclidean distance `|a - b|`.
    Distance,
    /// Magnitude `|a|`.
    Length,
    /// `a * scale`
    Scale,
    /// Unit vector `normalize(a)`.
    Normalize,
    /// Component-wise minimum.
    Minimum,
    /// Component-wise maximum.
    Maximum,
    /// Component-wise floor.
    Floor,
    /// Component-wise ceiling.
    Ceil,
    /// Component-wise fractional part `a - floor(a)`.
    Fraction,
    /// Component-wise truncated modulo `a % b`.
    Modulo,
    /// Component-wise periodic wrap into `[c, b)`.
    Wrap,
    /// Component-wise grid snap to increment `b`.
    Snap,
    /// Component-wise sine.
    Sine,
    /// Component-wise cosine.
    Cosine,
    /// Component-wise tangent.
    Tangent,
    /// Component-wise absolute value.
    Absolute,
    /// Component-wise power.
    Power,
    /// Component-wise sign.
    Sign,
    /// Round each component with ties toward positive infinity.
    Round,
}

impl BlenderVecMathOp {
    /// Parses a Blender `ShaderNodeVectorMath.operation` identifier.
    pub fn from_blender_str(s: &str) -> Option<Self> {
        Some(match s {
            "ADD" => Self::Add,
            "SUBTRACT" => Self::Subtract,
            "MULTIPLY" => Self::Multiply,
            "DIVIDE" => Self::Divide,
            "MULTIPLY_ADD" => Self::MultiplyAdd,
            "CROSS_PRODUCT" => Self::CrossProduct,
            "PROJECT" => Self::Project,
            "REFLECT" => Self::Reflect,
            "REFRACT" => Self::Refract,
            "FACEFORWARD" => Self::Faceforward,
            "DOT_PRODUCT" => Self::DotProduct,
            "DISTANCE" => Self::Distance,
            "LENGTH" => Self::Length,
            "SCALE" => Self::Scale,
            "NORMALIZE" => Self::Normalize,
            "MINIMUM" => Self::Minimum,
            "MAXIMUM" => Self::Maximum,
            "FLOOR" => Self::Floor,
            "CEIL" => Self::Ceil,
            "FRACTION" => Self::Fraction,
            "MODULO" => Self::Modulo,
            "WRAP" => Self::Wrap,
            "SNAP" => Self::Snap,
            "SINE" => Self::Sine,
            "COSINE" => Self::Cosine,
            "TANGENT" => Self::Tangent,
            "ABSOLUTE" => Self::Absolute,
            "POWER" => Self::Power,
            "SIGN" => Self::Sign,
            "ROUND" => Self::Round,
            _ => return None,
        })
    }
}

/// Evaluates Blender `ShaderNodeVectorMath` returning `(vector_output, value_output)`.
pub fn eval_blender_vec_math(
    op: BlenderVecMathOp,
    a: Vec3,
    b: Vec3,
    c: Vec3,
    scale: f32,
) -> (Vec3, f32) {
    match op {
        BlenderVecMathOp::Add => (a + b, 0.0),
        BlenderVecMathOp::Subtract => (a - b, 0.0),
        BlenderVecMathOp::Multiply => (a * b, 0.0),
        BlenderVecMathOp::Divide => (
            Vec3::new(
                if b.x == 0.0 { 0.0 } else { a.x / b.x },
                if b.y == 0.0 { 0.0 } else { a.y / b.y },
                if b.z == 0.0 { 0.0 } else { a.z / b.z },
            ),
            0.0,
        ),
        BlenderVecMathOp::MultiplyAdd => (a * b + c, 0.0),
        BlenderVecMathOp::CrossProduct => (a.cross(b), 0.0),
        BlenderVecMathOp::Project => {
            let len_sq = b.length_squared();
            let p = if len_sq > 0.0 {
                b * (a.dot(b) / len_sq)
            } else {
                Vec3::ZERO
            };
            (p, 0.0)
        }
        BlenderVecMathOp::Reflect => {
            let n = b.normalize_or_zero();
            (a - 2.0 * a.dot(n) * n, 0.0)
        }
        BlenderVecMathOp::Refract => (
            eval_vector_ternary(VecTernaryOp::Refract, a, b, Vec3::splat(scale)),
            0.0,
        ),
        BlenderVecMathOp::Faceforward => {
            (eval_vector_ternary(VecTernaryOp::Faceforward, a, b, c), 0.0)
        }
        BlenderVecMathOp::DotProduct => (Vec3::ZERO, a.dot(b)),
        BlenderVecMathOp::Distance => (Vec3::ZERO, a.distance(b)),
        BlenderVecMathOp::Length => (Vec3::ZERO, a.length()),
        BlenderVecMathOp::Scale => (a * scale, 0.0),
        BlenderVecMathOp::Normalize => (a.normalize_or_zero(), 0.0),
        BlenderVecMathOp::Minimum => (a.min(b), 0.0),
        BlenderVecMathOp::Maximum => (a.max(b), 0.0),
        BlenderVecMathOp::Floor => (a.floor(), 0.0),
        BlenderVecMathOp::Ceil => (a.ceil(), 0.0),
        BlenderVecMathOp::Fraction => (a - a.floor(), 0.0),
        BlenderVecMathOp::Modulo => (
            Vec3::new(
                eval_blender_math(BlenderMathOp::Modulo, a.x, b.x, 0.0, false),
                eval_blender_math(BlenderMathOp::Modulo, a.y, b.y, 0.0, false),
                eval_blender_math(BlenderMathOp::Modulo, a.z, b.z, 0.0, false),
            ),
            0.0,
        ),
        BlenderVecMathOp::Wrap => (eval_vector_ternary(VecTernaryOp::Wrap, a, b, c), 0.0),
        BlenderVecMathOp::Snap => (vector_snap(a, b), 0.0),
        BlenderVecMathOp::Power => (vector_power(a, b), 0.0),
        BlenderVecMathOp::Sign => (vector_sign(a), 0.0),
        BlenderVecMathOp::Round => ((a + Vec3::splat(0.5)).floor(), 0.0),
        BlenderVecMathOp::Sine => (Vec3::new(a.x.sin(), a.y.sin(), a.z.sin()), 0.0),
        BlenderVecMathOp::Cosine => (Vec3::new(a.x.cos(), a.y.cos(), a.z.cos()), 0.0),
        BlenderVecMathOp::Tangent => (Vec3::new(a.x.tan(), a.y.tan(), a.z.tan()), 0.0),
        BlenderVecMathOp::Absolute => (a.abs(), 0.0),
    }
}

/// Boolean logic operations supported by Blender 5.x `FunctionNodeBooleanMath`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BooleanMathOp {
    /// `a && b`
    And,
    /// `a || b`
    Or,
    /// `!a`
    Not,
    /// `!(a && b)`
    NotAnd,
    /// `!(a || b)`
    Nor,
    /// `a == b`
    Xnor,
    /// `a != b`
    Xor,
    /// `!a || b`
    Imply,
    /// `a && !b`
    Nimply,
}

impl BooleanMathOp {
    /// Parses a Blender `FunctionNodeBooleanMath.operation` identifier.
    pub fn from_blender_str(s: &str) -> Option<Self> {
        Some(match s {
            "AND" => Self::And,
            "OR" => Self::Or,
            "NOT" => Self::Not,
            "NAND" => Self::NotAnd,
            "NOR" => Self::Nor,
            "XNOR" => Self::Xnor,
            "XOR" => Self::Xor,
            "IMPLY" => Self::Imply,
            "NIMPLY" => Self::Nimply,
            _ => return None,
        })
    }
}

/// Evaluates `FunctionNodeBooleanMath`.
pub const fn eval_boolean_math(op: BooleanMathOp, a: bool, b: bool) -> bool {
    match op {
        BooleanMathOp::And => a && b,
        BooleanMathOp::Or => a || b,
        BooleanMathOp::Not => !a,
        BooleanMathOp::NotAnd => !(a && b),
        BooleanMathOp::Nor => !(a || b),
        BooleanMathOp::Xnor => a == b,
        BooleanMathOp::Xor => a != b,
        BooleanMathOp::Imply => !a || b,
        BooleanMathOp::Nimply => a && !b,
    }
}

/// Integer arithmetic and bit operations shared by Blender's Integer Math and Bit Math.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntegerMathOp {
    /// `a + b`
    Add,
    /// `a - b`
    Subtract,
    /// `a * b`
    Multiply,
    /// Truncated integer division `a / b`.
    Divide,
    /// Rounded integer division.
    DivideRound,
    /// Floored integer division.
    DivideFloor,
    /// Ceiling integer division.
    DivideCeil,
    /// Euclidean floored modulo.
    FlooredModulo,
    /// Truncated modulo `a % b`.
    Modulo,
    /// Integer power `a ^ b` (`0` for negative `b`).
    Power,
    /// Signum (`-1`, `0`, `1`).
    Sign,
    /// `|a|`
    Absolute,
    /// `min(a, b)`
    Minimum,
    /// `max(a, b)`
    Maximum,
    /// Greatest common divisor.
    Gcd,
    /// Least common multiple.
    Lcm,
    /// `-a`
    Negate,
    /// Bitwise intersection.
    BitAnd,
    /// Bitwise union.
    BitOr,
    /// Bitwise exclusive or.
    BitXor,
    /// Invert all 32 bits.
    BitNot,
    /// Logical shift, left for positive amounts and right for negative.
    BitShift,
    /// Rotate the 32-bit pattern by a signed amount.
    BitRotate,
}

impl IntegerMathOp {
    /// Parses a Blender `FunctionNodeIntegerMath.operation` identifier.
    pub fn from_blender_str(s: &str) -> Option<Self> {
        Some(match s {
            "ADD" => Self::Add,
            "SUBTRACT" => Self::Subtract,
            "MULTIPLY" => Self::Multiply,
            "DIVIDE" => Self::Divide,
            "DIVIDE_ROUND" => Self::DivideRound,
            "DIVIDE_FLOOR" => Self::DivideFloor,
            "DIVIDE_CEIL" => Self::DivideCeil,
            "FLOORED_MODULO" => Self::FlooredModulo,
            "MODULO" => Self::Modulo,
            "POWER" => Self::Power,
            "SIGN" => Self::Sign,
            "ABSOLUTE" => Self::Absolute,
            "MINIMUM" => Self::Minimum,
            "MAXIMUM" => Self::Maximum,
            "GCD" => Self::Gcd,
            "LCM" => Self::Lcm,
            "NEGATE" => Self::Negate,
            _ => return None,
        })
    }
}

const fn gcd_i32(mut a: i32, mut b: i32) -> i32 {
    a = a.wrapping_abs();
    b = b.wrapping_abs();
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Evaluates `FunctionNodeIntegerMath` with safe zero-division guards.
pub fn eval_integer_math(op: IntegerMathOp, a: i32, b: i32) -> i32 {
    match op {
        IntegerMathOp::Add => a.wrapping_add(b),
        IntegerMathOp::Subtract => a.wrapping_sub(b),
        IntegerMathOp::Multiply => a.wrapping_mul(b),
        IntegerMathOp::Divide => {
            if b == 0 {
                0
            } else {
                a.wrapping_div(b)
            }
        }
        IntegerMathOp::DivideRound => {
            if b == 0 {
                0
            } else {
                (f64::from(a) / f64::from(b)).round() as i32
            }
        }
        IntegerMathOp::DivideFloor => {
            if b == 0 {
                0
            } else {
                a.div_euclid(b)
            }
        }
        IntegerMathOp::DivideCeil => {
            if b == 0 {
                0
            } else {
                (f64::from(a) / f64::from(b)).ceil() as i32
            }
        }
        IntegerMathOp::FlooredModulo => {
            if b == 0 {
                0
            } else {
                a.rem_euclid(b)
            }
        }
        IntegerMathOp::Modulo => {
            if b == 0 {
                0
            } else {
                a.wrapping_rem(b)
            }
        }
        IntegerMathOp::Power => {
            if b < 0 {
                0
            } else {
                a.wrapping_pow(b as u32)
            }
        }
        IntegerMathOp::Sign => a.signum(),
        IntegerMathOp::Absolute => a.wrapping_abs(),
        IntegerMathOp::Minimum => a.min(b),
        IntegerMathOp::Maximum => a.max(b),
        IntegerMathOp::Gcd => gcd_i32(a, b),
        IntegerMathOp::Lcm => {
            let g = gcd_i32(a, b);
            if g == 0 {
                0
            } else {
                (a / g).wrapping_mul(b).wrapping_abs()
            }
        }
        IntegerMathOp::Negate => a.wrapping_neg(),
        IntegerMathOp::BitAnd => a & b,
        IntegerMathOp::BitOr => a | b,
        IntegerMathOp::BitXor => a ^ b,
        IntegerMathOp::BitNot => !a,
        IntegerMathOp::BitShift if b < 0 => {
            (a as u32).checked_shr(b.unsigned_abs()).unwrap_or(0) as i32
        }
        IntegerMathOp::BitShift => a.checked_shl(b as u32).unwrap_or(0),
        IntegerMathOp::BitRotate => a.rotate_left(b.rem_euclid(32) as u32),
    }
}

/// Comparison relation for `FunctionNodeCompare`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompareOp {
    /// `<`
    LessThan,
    /// `<=`
    LessEqual,
    /// `>`
    GreaterThan,
    /// `>=`
    GreaterEqual,
    /// `|a - b| <= epsilon`
    Equal,
    /// `|a - b| > epsilon`
    NotEqual,
}

impl CompareOp {
    /// Parses a Blender `FunctionNodeCompare.operation` identifier.
    pub fn from_blender_str(s: &str) -> Option<Self> {
        Some(match s {
            "LESS_THAN" => Self::LessThan,
            "LESS_EQUAL" => Self::LessEqual,
            "GREATER_THAN" => Self::GreaterThan,
            "GREATER_EQUAL" => Self::GreaterEqual,
            "EQUAL" => Self::Equal,
            "NOT_EQUAL" => Self::NotEqual,
            _ => return None,
        })
    }
}

/// Evaluates `FunctionNodeCompare` on scalar floats.
pub fn eval_compare_f32(op: CompareOp, a: f32, b: f32, epsilon: f32) -> bool {
    match op {
        CompareOp::LessThan => a < b,
        CompareOp::LessEqual => a <= b,
        CompareOp::GreaterThan => a > b,
        CompareOp::GreaterEqual => a >= b,
        CompareOp::Equal => (a - b).abs() <= epsilon,
        CompareOp::NotEqual => (a - b).abs() > epsilon,
    }
}

/// Compare integer sockets without first rounding to single precision.
pub const fn eval_compare_i32(op: CompareOp, a: i32, b: i32) -> bool {
    match op {
        CompareOp::LessThan => a < b,
        CompareOp::LessEqual => a <= b,
        CompareOp::GreaterThan => a > b,
        CompareOp::GreaterEqual => a >= b,
        CompareOp::Equal => a == b,
        CompareOp::NotEqual => a != b,
    }
}

/// Blender Compare modes for vector and color sockets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VectorCompareMode {
    /// Compare each corresponding pair.
    Element,
    /// Compare magnitudes.
    Length,
    /// Compare the component averages.
    Average,
    /// Compare the dot product against C.
    DotProduct,
    /// Compare the angle in radians against Angle.
    Direction,
    /// Compare scene-linear RGB luminance.
    Luminance,
}

/// Evaluate Compare using Blender's element, reduction or threshold convention.
pub fn eval_compare_vector(
    mode: VectorCompareMode,
    op: CompareOp,
    a: Vec3,
    b: Vec3,
    threshold: f32,
    epsilon: f32,
) -> bool {
    let (lhs, rhs) = match mode {
        VectorCompareMode::Element => {
            let matches = |i: usize| eval_compare_f32(op, a[i], b[i], epsilon);
            return if op == CompareOp::NotEqual {
                (0..3).any(matches)
            } else {
                (0..3).all(matches)
            };
        }
        VectorCompareMode::Length => (a.length(), b.length()),
        VectorCompareMode::Average => (a.element_sum() / 3.0, b.element_sum() / 3.0),
        VectorCompareMode::DotProduct => (a.dot(b), threshold),
        VectorCompareMode::Direction => {
            // Blender's angle_normalized_v3v3 uses the half-chord for stability near 0 and pi.
            let u = a.normalize_or_zero();
            let v = b.normalize_or_zero();
            let angle = |v| 2.0 * (u.distance(v) * 0.5).min(1.0).asin();
            let result = if u.dot(v) < 0.0 {
                std::f32::consts::PI - angle(-v)
            } else {
                angle(v)
            };
            (result, threshold)
        }
        VectorCompareMode::Luminance => {
            // Blender's default scene-linear Rec.709 working space.
            let weights = Vec3::new(0.2126, 0.7152, 0.0722);
            (a.dot(weights), b.dot(weights))
        }
    };
    eval_compare_f32(op, lhs, rhs, epsilon)
}

/// Alpha of a color Mix, as Blender's `ramp_blend`: the `MIX` mode interpolates alpha,
/// every other mode keeps the alpha of `A`. `clamp` saturates it like the RGB result.
pub fn blend_alpha(t: f32, a: f32, b: f32, mix: bool, clamp: bool) -> f32 {
    let alpha = if mix { (1.0 - t) * a + t * b } else { a };
    if clamp { alpha.clamp(0.0, 1.0) } else { alpha }
}
