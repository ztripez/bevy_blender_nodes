//! Safe typed AST, parser, evaluator, and dependency analyzer for Blender F-Curve
//! driver expressions (on object transforms, modifiers, shape keys, and shader sockets).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};
use thiserror::Error;

/// Arithmetic binary operator inside a [`DriverExprIr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriverBinOp {
    /// `lhs + rhs`
    Add,
    /// `lhs - rhs`
    Sub,
    /// `lhs * rhs`
    Mul,
    /// Safe `lhs / rhs` (`0.0` when `|rhs| < 1e-12`).
    Div,
    /// Safe `lhs % rhs`.
    Rem,
    /// `lhs ** rhs`
    Pow,
}

/// Comparison operator inside a conditional [`DriverExprIr::Select`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriverCmpOp {
    /// `lhs < rhs`
    Lt,
    /// `lhs <= rhs`
    Le,
    /// `lhs > rhs`
    Gt,
    /// `lhs >= rhs`
    Ge,
    /// `|lhs - rhs| <= 1e-6`
    Eq,
    /// `|lhs - rhs| > 1e-6`
    Ne,
}

/// Built-in math function supported in Blender driver expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriverFunc {
    /// Variadic minimum `min(a, b, ...)`.
    Min,
    /// Variadic maximum `max(a, b, ...)`.
    Max,
    /// Three-argument clamp `clamp(x, lo, hi)`.
    Clamp,
    /// Linear interpolation `lerp(a, b, t)`.
    Lerp,
    /// `abs(x)`
    Abs,
    /// `sin(x)`
    Sin,
    /// `cos(x)`
    Cos,
    /// `tan(x)`
    Tan,
    /// `sqrt(max(0, x))`
    Sqrt,
    /// `floor(x)`
    Floor,
    /// `ceil(x)`
    Ceil,
    /// `round(x)`
    Round,
    /// `exp(x)`
    Exp,
    /// `ln(max(1e-20, x))`
    Log,
    /// `radians(deg)`
    Radians,
    /// `degrees(rad)`
    Degrees,
}

/// Typed AST representing a parsed Blender F-Curve Python driver expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DriverExprIr {
    /// Floating-point numeric constant.
    Literal(f32),
    /// A driver variable (e.g. `"value"`) or Blender's built-in `frame`.
    Var(String),
    /// Unary negation `-expr`.
    UnaryNeg(Box<Self>),
    /// Binary arithmetic operation.
    Binary {
        /// Operator.
        op: DriverBinOp,
        /// Left operand.
        lhs: Box<Self>,
        /// Right operand.
        rhs: Box<Self>,
    },
    /// Built-in mathematical function call.
    Call {
        /// Function identifier.
        func: DriverFunc,
        /// Positional argument expressions.
        args: Vec<Self>,
    },
    /// Python conditional ternary `<if_true> if <lhs> <cond_op> <rhs> else <if_false>`.
    Select {
        /// Comparison operator.
        cond_op: DriverCmpOp,
        /// Left comparison operand.
        lhs: Box<Self>,
        /// Right comparison operand.
        rhs: Box<Self>,
        /// Expression evaluated when the condition holds.
        if_true: Box<Self>,
        /// Expression evaluated when the condition does not hold.
        if_false: Box<Self>,
    },
}

// Exporters can send the authored Blender expression. Persisted IR also accepts
// the typed AST so deserializing and serializing a project is lossless.
fn deserialize_driver_expr<'de, D>(deserializer: D) -> Result<DriverExprIr, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Expression {
        Source(String),
        Parsed(DriverExprIr),
    }
    match Expression::deserialize(deserializer)? {
        Expression::Source(source) => parse_driver_expr(&source).map_err(serde::de::Error::custom),
        Expression::Parsed(expr) => Ok(expr),
    }
}

/// Object transform channel targeted by an [`ObjectTransformDriverIr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransformChannelIr {
    /// `location[axis]` in meters.
    Location,
    /// Extrinsic `XYZ` `rotation_euler[axis]` in radians.
    RotationEuler,
    /// `scale[axis]` multiplier.
    Scale,
    /// `hide_viewport` / `hide_render` boolean flag (`!= 0.0` hides the object).
    HideViewport,
}

/// Blender F-Curve driver bound to an object's location, Euler rotation, scale, or visibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectTransformDriverIr {
    /// Driven transform channel.
    pub channel: TransformChannelIr,
    /// Component index (`0 = X`, `1 = Y`, `2 = Z`; `0` for `HideViewport`).
    pub axis: u8,
    /// Map from driver local variable name (e.g. `"value"`) to canonical asset input name.
    pub variables: BTreeMap<String, String>,
    /// Parsed driver expression.
    #[serde(deserialize_with = "deserialize_driver_expr")]
    pub expr: DriverExprIr,
}

/// Blender F-Curve driver bound to a mesh shape key (`key_blocks[name].value`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeKeyDriverIr {
    /// Target shape key name on the mesh.
    pub shape_key_name: String,
    /// Map from driver local variable name to canonical asset input name.
    pub variables: BTreeMap<String, String>,
    /// Parsed driver expression producing the morph weight.
    #[serde(deserialize_with = "deserialize_driver_expr")]
    pub expr: DriverExprIr,
}

/// Blender F-Curve driver bound to a Geometry Nodes modifier input socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModifierInputDriverIr {
    /// Target modifier socket identifier (e.g. `"Socket_26"`).
    pub socket_identifier: String,
    /// Human-readable target socket name.
    pub socket_name: String,
    /// Map from driver local variable name to canonical asset input name.
    pub variables: BTreeMap<String, String>,
    /// Parsed driver expression.
    #[serde(deserialize_with = "deserialize_driver_expr")]
    pub expr: DriverExprIr,
}

/// Blender F-Curve driver bound to a `ShaderNodeTree` input socket's `default_value`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderSocketDriverIr {
    /// Target shader node name.
    pub node_name: String,
    /// Target socket identifier.
    pub socket_identifier: String,
    /// Target socket display name.
    pub socket_name: String,
    /// Zero-based RGB or XYZ channel for array-valued sockets. Scalar
    /// sockets omit this field, as in the original schema-2 exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array_index: Option<u8>,
    /// Map from driver local variable name to canonical asset input name.
    pub variables: BTreeMap<String, String>,
    /// Parsed driver expression.
    #[serde(deserialize_with = "deserialize_driver_expr")]
    pub expr: DriverExprIr,
}

/// Error returned when a Blender driver expression uses unsupported Python syntax.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unsupported driver expression `{expr}`: {reason}")]
pub struct DriverParseError {
    /// Raw expression string.
    pub expr: String,
    /// Parse failure reason.
    pub reason: String,
}

impl DriverExprIr {
    /// Evaluates this driver expression given `variables` (local var -> asset parameter name)
    /// and `params` (asset parameter name -> runtime scalar value).
    pub fn eval(
        &self,
        variables: &BTreeMap<String, String>,
        params: &BTreeMap<String, f32>,
    ) -> f32 {
        self.eval_with(variables, &|name| params.get(name).copied().unwrap_or(0.0))
    }

    /// Evaluates this driver expression using a zero-allocation parameter lookup closure.
    pub fn eval_with(
        &self,
        variables: &BTreeMap<String, String>,
        param_lookup: &dyn Fn(&str) -> f32,
    ) -> f32 {
        match self {
            Self::Literal(v) => *v,
            Self::Var(vname) => variables
                .get(vname)
                .map_or_else(|| param_lookup(vname), |pname| param_lookup(pname)),
            Self::UnaryNeg(inner) => -inner.eval_with(variables, param_lookup),
            Self::Binary { op, lhs, rhs } => {
                let a = lhs.eval_with(variables, param_lookup);
                let b = rhs.eval_with(variables, param_lookup);
                match op {
                    DriverBinOp::Add => a + b,
                    DriverBinOp::Sub => a - b,
                    DriverBinOp::Mul => a * b,
                    DriverBinOp::Div => {
                        if b.abs() < 1e-12 {
                            0.0
                        } else {
                            a / b
                        }
                    }
                    DriverBinOp::Rem => {
                        if b.abs() < 1e-12 {
                            0.0
                        } else {
                            a % b
                        }
                    }
                    DriverBinOp::Pow => {
                        if (a < 0.0 && b.fract() != 0.0) || (a == 0.0 && b <= 0.0) {
                            0.0
                        } else {
                            a.powf(b)
                        }
                    }
                }
            }
            Self::Call { func, args } => eval_driver_call(*func, args, variables, param_lookup),
            Self::Select {
                cond_op,
                lhs,
                rhs,
                if_true,
                if_false,
            } => {
                let a = lhs.eval_with(variables, param_lookup);
                let b = rhs.eval_with(variables, param_lookup);
                let take_true = match cond_op {
                    DriverCmpOp::Lt => a < b,
                    DriverCmpOp::Le => a <= b,
                    DriverCmpOp::Gt => a > b,
                    DriverCmpOp::Ge => a >= b,
                    DriverCmpOp::Eq => (a - b).abs() <= 1e-6,
                    DriverCmpOp::Ne => (a - b).abs() > 1e-6,
                };
                if take_true {
                    if_true.eval_with(variables, param_lookup)
                } else {
                    if_false.eval_with(variables, param_lookup)
                }
            }
        }
    }

    /// Collects all canonical asset parameter names referenced by this expression through `variables`.
    pub fn referenced_params(&self, variables: &BTreeMap<String, String>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.collect_params(variables, &mut out);
        out
    }

    /// The names this expression uses, such as a driver variable or Blender's `frame`.
    pub fn names(&self) -> BTreeSet<String> {
        self.referenced_params(&BTreeMap::new())
    }

    fn collect_params(&self, variables: &BTreeMap<String, String>, out: &mut BTreeSet<String>) {
        match self {
            Self::Literal(_) => {}
            Self::Var(v) => {
                if let Some(p) = variables.get(v) {
                    out.insert(p.clone());
                } else {
                    out.insert(v.clone());
                }
            }
            Self::UnaryNeg(x) => x.collect_params(variables, out),
            Self::Binary { lhs, rhs, .. } => {
                lhs.collect_params(variables, out);
                rhs.collect_params(variables, out);
            }
            Self::Call { args, .. } => {
                for a in args {
                    a.collect_params(variables, out);
                }
            }
            Self::Select {
                lhs,
                rhs,
                if_true,
                if_false,
                ..
            } => {
                lhs.collect_params(variables, out);
                rhs.collect_params(variables, out);
                if_true.collect_params(variables, out);
                if_false.collect_params(variables, out);
            }
        }
    }
}

fn eval_driver_call(
    func: DriverFunc,
    args: &[DriverExprIr],
    variables: &BTreeMap<String, String>,
    param_lookup: &dyn Fn(&str) -> f32,
) -> f32 {
    let ev = |idx: usize| {
        args.get(idx)
            .map_or(0.0, |e| e.eval_with(variables, param_lookup))
    };
    match func {
        DriverFunc::Min => args
            .iter()
            .map(|a| a.eval_with(variables, param_lookup))
            .fold(f32::INFINITY, f32::min),
        DriverFunc::Max => args
            .iter()
            .map(|a| a.eval_with(variables, param_lookup))
            .fold(f32::NEG_INFINITY, f32::max),
        DriverFunc::Clamp => {
            let lo = ev(1);
            let hi = ev(2);
            ev(0).clamp(lo.min(hi), lo.max(hi))
        }
        DriverFunc::Lerp => {
            let a = ev(0);
            let b = ev(1);
            a + (b - a) * ev(2)
        }
        DriverFunc::Abs => ev(0).abs(),
        DriverFunc::Sin => ev(0).sin(),
        DriverFunc::Cos => ev(0).cos(),
        DriverFunc::Tan => ev(0).tan(),
        DriverFunc::Sqrt => ev(0).max(0.0).sqrt(),
        DriverFunc::Floor => ev(0).floor(),
        DriverFunc::Ceil => ev(0).ceil(),
        DriverFunc::Round => ev(0).round(),
        DriverFunc::Exp => ev(0).exp(),
        DriverFunc::Log => {
            let x = ev(0);
            if x > 0.0 { x.ln() } else { 0.0 }
        }
        DriverFunc::Radians => ev(0).to_radians(),
        DriverFunc::Degrees => ev(0).to_degrees(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f32),
    Ident(String),
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Percent,
    LParen,
    RParen,
    Comma,
    Cmp(DriverCmpOp),
    KwIf,
    KwElse,
}

fn tokenize_driver(src: &str) -> Result<Vec<Tok>, DriverParseError> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    let err = |reason: &str| DriverParseError {
        expr: src.to_string(),
        reason: reason.to_string(),
    };

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_digit() || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || bytes[i] == b'.'
                    || bytes[i] == b'e'
                    || bytes[i] == b'E'
                    || ((bytes[i] == b'+' || bytes[i] == b'-')
                        && matches!(bytes[i - 1], b'e' | b'E')))
            {
                i += 1;
            }
            let val = src[start..i]
                .parse::<f32>()
                .map_err(|_| err("invalid numeric literal"))?;
            out.push(Tok::Num(val));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            match &src[start..i] {
                "if" => out.push(Tok::KwIf),
                "else" => out.push(Tok::KwElse),
                "pi" | "PI" => out.push(Tok::Num(PI)),
                "tau" | "TAU" => out.push(Tok::Num(TAU)),
                "True" | "true" => out.push(Tok::Num(1.0)),
                "False" | "false" => out.push(Tok::Num(0.0)),
                ident => out.push(Tok::Ident(ident.to_string())),
            }
            continue;
        }
        let (tok, step) = match (b, bytes.get(i + 1).copied()) {
            (b'*', Some(b'*')) => (Tok::StarStar, 2),
            (b'<', Some(b'=')) => (Tok::Cmp(DriverCmpOp::Le), 2),
            (b'>', Some(b'=')) => (Tok::Cmp(DriverCmpOp::Ge), 2),
            (b'=', Some(b'=')) => (Tok::Cmp(DriverCmpOp::Eq), 2),
            (b'!', Some(b'=')) => (Tok::Cmp(DriverCmpOp::Ne), 2),
            (b'<', _) => (Tok::Cmp(DriverCmpOp::Lt), 1),
            (b'>', _) => (Tok::Cmp(DriverCmpOp::Gt), 1),
            (b'+', _) => (Tok::Plus, 1),
            (b'-', _) => (Tok::Minus, 1),
            (b'*', _) => (Tok::Star, 1),
            (b'/', _) => (Tok::Slash, 1),
            (b'%', _) => (Tok::Percent, 1),
            (b'(', _) => (Tok::LParen, 1),
            (b')', _) => (Tok::RParen, 1),
            (b',', _) => (Tok::Comma, 1),
            _ => return Err(err("unexpected character in driver expression")),
        };
        out.push(tok);
        i += step;
    }
    Ok(out)
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser<'_> {
    fn err(&self, reason: &str) -> DriverParseError {
        DriverParseError {
            expr: self.src.to_string(),
            reason: reason.to_string(),
        }
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_ternary(&mut self) -> Result<DriverExprIr, DriverParseError> {
        let first = self.parse_add()?;
        if self.peek() == Some(&Tok::KwIf) {
            let _ = self.next();
            let lhs = self.parse_add()?;
            let (cond_op, rhs) = if let Some(Tok::Cmp(op)) = self.peek().cloned() {
                let _ = self.next();
                (op, self.parse_add()?)
            } else {
                (DriverCmpOp::Ne, DriverExprIr::Literal(0.0))
            };
            if self.next() != Some(Tok::KwElse) {
                return Err(self.err("expected `else` in conditional driver expression"));
            }
            let if_false = self.parse_ternary()?;
            Ok(DriverExprIr::Select {
                cond_op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                if_true: Box::new(first),
                if_false: Box::new(if_false),
            })
        } else {
            Ok(first)
        }
    }

    fn parse_add(&mut self) -> Result<DriverExprIr, DriverParseError> {
        let mut lhs = self.parse_mul()?;
        while let Some(op) = match self.peek() {
            Some(Tok::Plus) => Some(DriverBinOp::Add),
            Some(Tok::Minus) => Some(DriverBinOp::Sub),
            _ => None,
        } {
            let _ = self.next();
            let rhs = self.parse_mul()?;
            lhs = DriverExprIr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<DriverExprIr, DriverParseError> {
        let mut lhs = self.parse_unary()?;
        while let Some(op) = match self.peek() {
            Some(Tok::Star) => Some(DriverBinOp::Mul),
            Some(Tok::Slash) => Some(DriverBinOp::Div),
            Some(Tok::Percent) => Some(DriverBinOp::Rem),
            _ => None,
        } {
            let _ = self.next();
            let rhs = self.parse_unary()?;
            lhs = DriverExprIr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<DriverExprIr, DriverParseError> {
        match self.peek() {
            Some(Tok::Plus) => {
                let _ = self.next();
                self.parse_unary()
            }
            Some(Tok::Minus) => {
                let _ = self.next();
                Ok(DriverExprIr::UnaryNeg(Box::new(self.parse_unary()?)))
            }
            _ => self.parse_pow(),
        }
    }

    fn parse_pow(&mut self) -> Result<DriverExprIr, DriverParseError> {
        let base = self.parse_primary()?;
        if self.peek() == Some(&Tok::StarStar) {
            let _ = self.next();
            let exp = self.parse_unary()?;
            Ok(DriverExprIr::Binary {
                op: DriverBinOp::Pow,
                lhs: Box::new(base),
                rhs: Box::new(exp),
            })
        } else {
            Ok(base)
        }
    }

    fn parse_primary(&mut self) -> Result<DriverExprIr, DriverParseError> {
        match self.next() {
            Some(Tok::Num(v)) => Ok(DriverExprIr::Literal(v)),
            Some(Tok::LParen) => {
                let inner = self.parse_ternary()?;
                if self.next() != Some(Tok::RParen) {
                    return Err(self.err("unclosed `(`"));
                }
                Ok(inner)
            }
            Some(Tok::Ident(name)) => {
                if self.peek() == Some(&Tok::LParen) {
                    let _ = self.next();
                    let func = resolve_driver_func(&name)
                        .ok_or_else(|| self.err(&format!("unknown driver function `{name}`")))?;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            args.push(self.parse_ternary()?);
                            if self.peek() == Some(&Tok::Comma) {
                                let _ = self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if self.next() != Some(Tok::RParen) {
                        return Err(self.err("unclosed function argument list"));
                    }
                    Ok(DriverExprIr::Call { func, args })
                } else {
                    Ok(DriverExprIr::Var(name))
                }
            }
            _ => Err(self.err("expected number, variable, or `(`")),
        }
    }
}

fn resolve_driver_func(name: &str) -> Option<DriverFunc> {
    Some(match name {
        "min" => DriverFunc::Min,
        "max" => DriverFunc::Max,
        "clamp" => DriverFunc::Clamp,
        "lerp" | "mix" => DriverFunc::Lerp,
        "abs" | "fabs" => DriverFunc::Abs,
        "sin" => DriverFunc::Sin,
        "cos" => DriverFunc::Cos,
        "tan" => DriverFunc::Tan,
        "sqrt" => DriverFunc::Sqrt,
        "floor" => DriverFunc::Floor,
        "ceil" => DriverFunc::Ceil,
        "round" => DriverFunc::Round,
        "exp" => DriverFunc::Exp,
        "log" | "ln" => DriverFunc::Log,
        "radians" => DriverFunc::Radians,
        "degrees" => DriverFunc::Degrees,
        _ => return None,
    })
}

/// Parses a Blender Python F-Curve driver expression string into a safe [`DriverExprIr`] AST.
///
/// # Errors
///
/// Returns [`DriverParseError`] if `src` is empty, contains unsupported Python syntax, or calls
/// an unknown function outside the supported math subset.
pub fn parse_driver_expr(src: &str) -> Result<DriverExprIr, DriverParseError> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err(DriverParseError {
            expr: src.to_string(),
            reason: "empty driver expression".to_string(),
        });
    }
    let toks = tokenize_driver(trimmed)?;
    let mut parser = Parser {
        src: trimmed,
        toks,
        pos: 0,
    };
    let expr = parser.parse_ternary()?;
    if parser.pos != parser.toks.len() {
        return Err(parser.err("trailing tokens after driver expression"));
    }
    Ok(expr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_evaluates_blender_driver_expressions() {
        let vars = BTreeMap::from([("value".to_string(), "Fruit size".to_string())]);
        let params = BTreeMap::from([("Fruit size".to_string(), 0.0_f32)]);
        let Ok(e1) = parse_driver_expr("max(0.003,value)") else {
            panic!("expected max(0.003,value) to parse");
        };
        assert!((e1.eval(&vars, &params) - 0.003).abs() < 1e-6);

        let Ok(e2) = parse_driver_expr("1.0 if value > 0.5 else 0.25 * value") else {
            panic!("expected ternary driver expression to parse");
        };
        let p_hi = BTreeMap::from([("Fruit size".to_string(), 0.8_f32)]);
        let p_lo = BTreeMap::from([("Fruit size".to_string(), 0.4_f32)]);
        assert!((e2.eval(&vars, &p_hi) - 1.0).abs() < 1e-6);
        assert!((e2.eval(&vars, &p_lo) - 0.1).abs() < 1e-6);
    }
}
